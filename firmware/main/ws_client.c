#include "ws_client.h"

#include <stdio.h>
#include <string.h>

#include "audio.h"
#include "soak.h"
#include "cJSON.h"
#include "esp_check.h"
#include "esp_log.h"
#include "esp_random.h"
#include "esp_timer.h"
#include "esp_websocket_client.h"
#include "freertos/FreeRTOS.h"
#include "freertos/semphr.h"
#include "mbedtls/md.h"
#include "secrets.h"
#include "voice_session.h"
#include "wakeword.h"

static const char *TAG = "ws";

static esp_websocket_client_handle_t s_client;
static SemaphoreHandle_t s_send_lock;
static volatile bool s_ready;
static int64_t s_offline_since_us;
static ws_feedback_cb_t s_feedback_cb;
static ws_tts_done_cb_t s_tts_cb;
static ws_media_cb_t s_media_cb;
static bool s_tts_enabled = true;
static char s_tts_id[24];

static char s_rx[4096];
static size_t s_rx_len;
static uint8_t s_tx_frame[16 + 1280]; // protected by s_send_lock

static void notify(const char *state, const char *text) {
    if (s_feedback_cb != NULL) {
        s_feedback_cb(state, text);
    }
}

static esp_err_t send_text_locked(const char *text) {
    if (s_client == NULL || s_send_lock == NULL) {
        return ESP_ERR_INVALID_STATE;
    }
    if (xSemaphoreTake(s_send_lock, pdMS_TO_TICKS(2000)) != pdTRUE) {
        return ESP_ERR_TIMEOUT;
    }
    const int sent = esp_websocket_client_send_text(
        s_client, text, (int)strlen(text), pdMS_TO_TICKS(2000));
    xSemaphoreGive(s_send_lock);
    if (sent < 0) {
        ESP_LOGW(TAG, "send failed: %d", sent);
        return ESP_FAIL;
    }
    return ESP_OK;
}

static esp_err_t send_json(cJSON *root, const char *kind) {
    if (root == NULL) {
        return ESP_ERR_NO_MEM;
    }
    cJSON_AddNumberToObject(root, "v", 1);
    cJSON_AddStringToObject(root, "type", kind);
    char *text = cJSON_PrintUnformatted(root);
    cJSON_Delete(root);
    if (text == NULL) {
        return ESP_ERR_NO_MEM;
    }
    const esp_err_t err = send_text_locked(text);
    cJSON_free(text);
    return err;
}

static void hex_encode(const unsigned char *in, size_t len, char *out) {
    static const char digits[] = "0123456789abcdef";
    for (size_t i = 0; i < len; i++) {
        out[i * 2] = digits[in[i] >> 4];
        out[i * 2 + 1] = digits[in[i] & 0x0f];
    }
    out[len * 2] = '\0';
}

static bool compute_hmac(const char *device_id, const char *server_nonce,
                         const char *client_nonce, int64_t timestamp,
                         char *out_hex, size_t out_len) {
    char material[320];
    const int n = snprintf(material, sizeof(material), "%s%s%s%lld", device_id,
                           server_nonce, client_nonce, (long long)timestamp);
    if (n <= 0 || (size_t)n >= sizeof(material)) {
        return false;
    }
    const mbedtls_md_info_t *info =
        mbedtls_md_info_from_type(MBEDTLS_MD_SHA256);
    if (info == NULL) {
        return false;
    }
    unsigned char digest[32];
    const int rc = mbedtls_md_hmac(info, (const unsigned char *)DEVICE_PSK,
                                   strlen(DEVICE_PSK),
                                   (const unsigned char *)material, (size_t)n,
                                   digest);
    if (rc != 0) {
        return false;
    }
    if (out_len < sizeof(digest) * 2 + 1) {
        return false;
    }
    hex_encode(digest, sizeof(digest), out_hex);
    return true;
}

static void send_hello(void) {
    cJSON *root = cJSON_CreateObject();
    cJSON_AddStringToObject(root, "device_id", DEVICE_ID);
    cJSON_AddStringToObject(root, "fw_version", "0.1.0");
    cJSON_AddNumberToObject(root, "proto_version", 1);
    if (send_json(root, "hello") != ESP_OK) {
        ESP_LOGE(TAG, "failed to send hello");
    }
}

static void handle_challenge(const cJSON *root) {
    const cJSON *nonce = cJSON_GetObjectItemCaseSensitive(root, "server_nonce");
    const cJSON *time = cJSON_GetObjectItemCaseSensitive(root, "server_time");
    if (!cJSON_IsString(nonce) || !cJSON_IsNumber(time)) {
        ESP_LOGE(TAG, "malformed challenge");
        return;
    }

    unsigned char random[16];
    esp_fill_random(random, sizeof(random));
    char client_nonce[sizeof(random) * 2 + 1];
    hex_encode(random, sizeof(random), client_nonce);
    const int64_t timestamp = (int64_t)time->valuedouble;

    char hmac[65];
    if (!compute_hmac(DEVICE_ID, nonce->valuestring, client_nonce, timestamp,
                      hmac, sizeof(hmac))) {
        ESP_LOGE(TAG, "failed to compute HMAC");
        return;
    }

    cJSON *auth = cJSON_CreateObject();
    cJSON_AddStringToObject(auth, "client_nonce", client_nonce);
    cJSON_AddNumberToObject(auth, "timestamp", (double)timestamp);
    cJSON_AddStringToObject(auth, "hmac", hmac);
    if (send_json(auth, "auth") != ESP_OK) {
        ESP_LOGE(TAG, "failed to send auth");
    } else {
        ESP_LOGI(TAG, "auth sent for device %s", DEVICE_ID);
    }
}

static void copy_json_string(const cJSON *root, const char *key, char *dst,
                             size_t cap) {
    const cJSON *item = cJSON_GetObjectItemCaseSensitive(root, key);
    if (cJSON_IsString(item) && item->valuestring != NULL) {
        snprintf(dst, cap, "%s", item->valuestring);
    } else {
        dst[0] = '\0';
    }
}

static void handle_media_state(const cJSON *root) {
    ws_media_state_t state = {0};
    copy_json_string(root, "clock", state.clock, sizeof(state.clock));
    copy_json_string(root, "status", state.status, sizeof(state.status));
    copy_json_string(root, "title", state.title, sizeof(state.title));
    copy_json_string(root, "artist", state.artist, sizeof(state.artist));
    copy_json_string(root, "album", state.album, sizeof(state.album));
    const cJSON *duration = cJSON_GetObjectItemCaseSensitive(root, "duration_ms");
    const cJSON *position = cJSON_GetObjectItemCaseSensitive(root, "position_ms");
    const cJSON *volume = cJSON_GetObjectItemCaseSensitive(root, "volume");
    const cJSON *playing = cJSON_GetObjectItemCaseSensitive(root, "is_playing");
    state.duration_ms = cJSON_IsNumber(duration) ? (uint32_t)duration->valuedouble : 0;
    state.position_ms = cJSON_IsNumber(position) ? (uint32_t)position->valuedouble : 0;
    state.volume = cJSON_IsNumber(volume) ? (uint8_t)volume->valuedouble : 0;
    state.is_playing = cJSON_IsTrue(playing);
    state.has_track = state.title[0] != '\0';
    ESP_LOGD(TAG, "media state=%s title=%s pos=%lu/%lu", state.status,
             state.title, (unsigned long)state.position_ms,
             (unsigned long)state.duration_ms);
    if (s_media_cb != NULL) {
        s_media_cb(&state);
    }
}

static void handle_feedback(const cJSON *root) {
    const cJSON *state = cJSON_GetObjectItemCaseSensitive(root, "state");
    const cJSON *text = cJSON_GetObjectItemCaseSensitive(root, "text");
    const char *state_str = cJSON_IsString(state) ? state->valuestring : "info";
    const char *text_str = cJSON_IsString(text) ? text->valuestring : NULL;
    ESP_LOGI(TAG, "feedback state=%s text=%s", state_str,
             text_str != NULL ? text_str : "");
    notify(state_str, text_str);
}

static void handle_text(const char *text, size_t len) {
    (void)len;
    cJSON *root = cJSON_Parse(text);
    if (root == NULL) {
        ESP_LOGW(TAG, "invalid JSON from daemon");
        return;
    }
    const cJSON *type = cJSON_GetObjectItemCaseSensitive(root, "type");
    if (!cJSON_IsString(type)) {
        cJSON_Delete(root);
        return;
    }
    const char *kind = type->valuestring;

    if (strcmp(kind, "challenge") == 0) {
        handle_challenge(root);
    } else if (strcmp(kind, "hello_ok") == 0) {
        s_ready = true;
        const cJSON *session = cJSON_GetObjectItemCaseSensitive(root, "session_id");
        ESP_LOGI(TAG, "authenticated; session=%s",
                 cJSON_IsString(session) ? session->valuestring : "?");
        s_ready = true;
        s_offline_since_us = 0;
        notify("ready", "Voice music");
        soak_note_ws_connect();
        char soak_json[256];
        soak_report_json(soak_json, sizeof(soak_json));
        cJSON *diag = cJSON_CreateObject();
        cJSON_AddStringToObject(diag, "soak", soak_json);
        send_json(diag, "diag");
    } else if (strcmp(kind, "feedback") == 0) {
        handle_feedback(root);
    } else if (strcmp(kind, "media_state") == 0) {
        handle_media_state(root);
    } else if (strcmp(kind, "error") == 0) {
        const cJSON *code = cJSON_GetObjectItemCaseSensitive(root, "code");
        const cJSON *message = cJSON_GetObjectItemCaseSensitive(root, "message");
        const char *code_str = cJSON_IsString(code) ? code->valuestring : "error";
        const char *msg_str = cJSON_IsString(message) ? message->valuestring : "";
        ESP_LOGE(TAG, "daemon error %s: %s", code_str, msg_str);
        if (strcmp(code_str, "auth") == 0) {
            s_ready = false;
        }
        notify("error", msg_str);
    } else if (strcmp(kind, "config.set") == 0) {
        const cJSON *enabled =
            cJSON_GetObjectItemCaseSensitive(root, "tts_enabled");
        if (cJSON_IsBool(enabled)) {
            s_tts_enabled = cJSON_IsTrue(enabled);
            cJSON *echo = cJSON_CreateObject();
            cJSON_AddBoolToObject(echo, "tts_enabled", s_tts_enabled);
            send_json(echo, "config.set");
        }
    } else if (strcmp(kind, "ping") == 0) {
        cJSON *pong = cJSON_CreateObject();
        send_json(pong, "pong");
    } else if (strcmp(kind, "tts.start") == 0) {
        const cJSON *id = cJSON_GetObjectItemCaseSensitive(root, "id");
        const cJSON *rate = cJSON_GetObjectItemCaseSensitive(root, "sample_rate");
        const cJSON *text = cJSON_GetObjectItemCaseSensitive(root, "text");
        const uint32_t sample_rate =
            cJSON_IsNumber(rate) ? (uint32_t)rate->valuedouble : 24000;
        if (cJSON_IsString(id)) {
            snprintf(s_tts_id, sizeof(s_tts_id), "%s", id->valuestring);
        } else {
            s_tts_id[0] = '\0';
        }
        ESP_LOGI(TAG, "tts.start id=%s rate=%lu text=%s", s_tts_id,
                 (unsigned long)sample_rate,
                 cJSON_IsString(text) ? text->valuestring : "");
        // The ESP32 would otherwise hear its own reply and re-trigger the wake
        // word; keep the detector off until playback drains.
        wakeword_set_enabled(false);
        if (audio_tts_start(sample_rate) != ESP_OK) {
            ESP_LOGE(TAG, "tts playback start failed");
            wakeword_set_enabled(true);
        }
    } else if (strcmp(kind, "tts.end") == 0) {
        // The buffered playback task sends tts.done when it drains.
        audio_tts_end();
    } else if (strcmp(kind, "followup.start") == 0) {
        const cJSON *duration =
            cJSON_GetObjectItemCaseSensitive(root, "duration_ms");
        uint32_t ms = cJSON_IsNumber(duration) ? (uint32_t)duration->valuedouble : 8000;
        voice_session_followup_start(ms);
    } else if (strcmp(kind, "followup.end") == 0) {
        voice_session_followup_end();
    } else {
        ESP_LOGD(TAG, "daemon message %s", kind);
    }
    cJSON_Delete(root);
}

static void tts_finished(void) {
    ws_client_send_tts_done(s_tts_id, "completed");
    if (s_tts_cb != NULL) {
        s_tts_cb();
    }
}

static void ws_event_handler(void *arg, esp_event_base_t base, int32_t event_id,
                             void *event_data) {
    (void)arg;
    (void)base;
    esp_websocket_event_data_t *data = (esp_websocket_event_data_t *)event_data;

    switch (event_id) {
    case WEBSOCKET_EVENT_CONNECTED:
        ESP_LOGI(TAG, "websocket connected to %s", DAEMON_WS_URI);
        s_ready = false;
        notify("connecting", "Handshake");
        send_hello();
        break;
    case WEBSOCKET_EVENT_DISCONNECTED:
        ESP_LOGW(TAG, "websocket disconnected");
        s_ready = false;
        if (s_offline_since_us == 0) {
            s_offline_since_us = esp_timer_get_time();
        }
        notify("offline", "Reconnecting");
        break;
    case WEBSOCKET_EVENT_ERROR:
        ESP_LOGE(TAG, "websocket error");
        s_ready = false;
        if (s_offline_since_us == 0) {
            s_offline_since_us = esp_timer_get_time();
        }
        notify("error", "Network error");
        break;
    case WEBSOCKET_EVENT_DATA:
        if (data == NULL) {
            break;
        }
        if (data->op_code == 0x02) {
            // Binary audio downlink: 16-byte header, type 2 = TTS.
            const size_t len = (size_t)data->data_len;
            if (len > 16) {
                static int16_t pcm[480];
                const uint8_t *raw = (const uint8_t *)data->data_ptr;
                const uint16_t magic = (uint16_t)(raw[0] | (raw[1] << 8));
                if (magic == 0x564D && raw[3] == 2) {
                    size_t samples = (len - 16) / 2;
                    if (samples > sizeof(pcm) / sizeof(pcm[0])) {
                        samples = sizeof(pcm) / sizeof(pcm[0]);
                    }
                    memcpy(pcm, raw + 16, samples * sizeof(int16_t));
                    if (audio_tts_active()) {
                        audio_tts_write(pcm, samples);
                    }
                }
            }
            break;
        }
        if (data->op_code == 0x01 || data->op_code == 0x00) {
            const size_t offset = (size_t)data->payload_offset;
            const size_t len = (size_t)data->data_len;
            if (offset + len < sizeof(s_rx)) {
                memcpy(s_rx + offset, data->data_ptr, len);
                s_rx[offset + len] = '\0';
                s_rx_len = offset + len;
            } else {
                ESP_LOGW(TAG, "daemon message too large");
                s_rx_len = 0;
            }
            if (data->fin) {
                handle_text(s_rx, s_rx_len);
                s_rx_len = 0;
            }
        }
        break;
    default:
        break;
    }
}

static esp_err_t client_start(void) {
    esp_websocket_client_config_t cfg = {
        .uri = DAEMON_WS_URI,
        .reconnect_timeout_ms = 2000,
        .network_timeout_ms = 5000,
        .buffer_size = 2048,
        .task_stack = 6144,
        .task_prio = 5,
    };
    s_client = esp_websocket_client_init(&cfg);
    if (s_client == NULL) {
        return ESP_FAIL;
    }
    esp_err_t err = esp_websocket_register_events(
        s_client, WEBSOCKET_EVENT_ANY, ws_event_handler, NULL);
    if (err != ESP_OK) {
        esp_websocket_client_destroy(s_client);
        s_client = NULL;
        return err;
    }
    s_rx_len = 0;
    s_offline_since_us = esp_timer_get_time();
    return esp_websocket_client_start(s_client);
}

esp_err_t ws_client_start(void) {
    if (s_send_lock == NULL) {
        s_send_lock = xSemaphoreCreateMutex();
        if (s_send_lock == NULL) {
            return ESP_ERR_NO_MEM;
        }
    }
    audio_tts_set_done_callback(tts_finished);
    return client_start();
}

void ws_client_supervise(void) {
    if (s_ready || s_client == NULL) {
        return;
    }
    const int64_t now = esp_timer_get_time();
    if (s_offline_since_us == 0) {
        s_offline_since_us = now;
        return;
    }
    // The underlying client can wedge after a host suspend or a half-open TCP
    // socket. Recreate it after two minutes instead of waiting for a reboot.
    if (now - s_offline_since_us < 120LL * 1000 * 1000) {
        return;
    }
    ESP_LOGW(TAG, "websocket offline for 2 min; restarting client");
    esp_websocket_client_stop(s_client);
    esp_websocket_client_destroy(s_client);
    s_client = NULL;
    s_ready = false;
    notify("offline", "Reconnecting");
    if (client_start() != ESP_OK) {
        ESP_LOGE(TAG, "websocket restart failed");
    }
}

bool ws_client_ready(void) { return s_ready; }

void ws_client_set_feedback_callback(ws_feedback_cb_t callback) {
    s_feedback_cb = callback;
}

void ws_client_set_tts_callback(ws_tts_done_cb_t callback) {
    s_tts_cb = callback;
}

void ws_client_set_media_callback(ws_media_cb_t callback) {
    s_media_cb = callback;
}

bool ws_client_tts_enabled(void) { return s_tts_enabled; }

esp_err_t ws_client_send_tts_done(const char *id, const char *reason) {
    cJSON *root = cJSON_CreateObject();
    cJSON_AddStringToObject(root, "id", id != NULL ? id : "");
    cJSON_AddStringToObject(root, "reason",
                            reason != NULL ? reason : "completed");
    return send_json(root, "tts.done");
}

void ws_client_abort_tts(void) {
    if (!audio_tts_active()) {
        return;
    }
    audio_tts_stop();
    ws_client_send_tts_done(s_tts_id, "barge_in");
}

esp_err_t ws_client_send_session_start(const char *reason) {
    cJSON *root = cJSON_CreateObject();
    cJSON_AddStringToObject(root, "reason", reason);
    return send_json(root, "session.start");
}

esp_err_t ws_client_send_utterance_start(uint32_t utterance_id,
                                         uint32_t pre_roll_ms,
                                         uint32_t wake_offset_ms) {
    char id[16];
    snprintf(id, sizeof(id), "u%lu", (unsigned long)utterance_id);
    cJSON *root = cJSON_CreateObject();
    cJSON_AddStringToObject(root, "utterance_id", id);
    cJSON_AddNumberToObject(root, "pre_roll_ms", pre_roll_ms);
    cJSON_AddNumberToObject(root, "wake_offset_ms", wake_offset_ms);
    return send_json(root, "utterance.start");
}

esp_err_t ws_client_send_utterance_end(uint32_t utterance_id,
                                       const char *reason,
                                       uint32_t sample_offset) {
    char id[16];
    snprintf(id, sizeof(id), "u%lu", (unsigned long)utterance_id);
    cJSON *root = cJSON_CreateObject();
    cJSON_AddStringToObject(root, "utterance_id", id);
    cJSON_AddStringToObject(root, "reason", reason);
    cJSON_AddNumberToObject(root, "sample_offset", sample_offset);
    return send_json(root, "utterance.end");
}

esp_err_t ws_client_send_media(const char *action) {
    cJSON *root = cJSON_CreateObject();
    cJSON_AddStringToObject(root, "action", action);
    cJSON_AddStringToObject(root, "source", "boot");
    return send_json(root, "media");
}

esp_err_t ws_client_send_followup_end(void) {
    cJSON *root = cJSON_CreateObject();
    return send_json(root, "followup.end");
}

esp_err_t ws_client_send_audio(const int16_t *samples, size_t count,
                               uint32_t sequence, uint32_t sample_offset,
                               uint16_t flags) {
    if (s_client == NULL || samples == NULL || count == 0 ||
        count > 640 / sizeof(int16_t) * 2) {
        return ESP_ERR_INVALID_ARG;
    }
    const size_t payload = count * sizeof(int16_t);

    if (s_send_lock == NULL ||
        xSemaphoreTake(s_send_lock, pdMS_TO_TICKS(100)) != pdTRUE) {
        return ESP_ERR_TIMEOUT;
    }
    uint8_t *frame = s_tx_frame;
    frame[0] = 0x4d; // little-endian 0x564d
    frame[1] = 0x56;
    frame[2] = 1; // version
    frame[3] = 1; // type: mic
    frame[4] = (uint8_t)(flags & 0xff);
    frame[5] = (uint8_t)((flags >> 8) & 0xff);
    frame[6] = (uint8_t)(sequence & 0xff);
    frame[7] = (uint8_t)((sequence >> 8) & 0xff);
    frame[8] = (uint8_t)((sequence >> 16) & 0xff);
    frame[9] = (uint8_t)((sequence >> 24) & 0xff);
    frame[10] = (uint8_t)(sample_offset & 0xff);
    frame[11] = (uint8_t)((sample_offset >> 8) & 0xff);
    frame[12] = (uint8_t)((sample_offset >> 16) & 0xff);
    frame[13] = (uint8_t)((sample_offset >> 24) & 0xff);
    frame[14] = (uint8_t)(payload & 0xff);
    frame[15] = (uint8_t)((payload >> 8) & 0xff);
    memcpy(frame + 16, samples, payload);

    const int sent = esp_websocket_client_send_bin(
        s_client, (const char *)frame, (int)(16 + payload),
        pdMS_TO_TICKS(100));
    xSemaphoreGive(s_send_lock);
    return sent < 0 ? ESP_FAIL : ESP_OK;
}
