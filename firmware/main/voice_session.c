#include "voice_session.h"

#include <stdio.h>
#include <string.h>

#include "audio.h"
#include "buttons.h"
#include "esp_log.h"
#include "esp_timer.h"
#include "freertos/FreeRTOS.h"
#include "freertos/task.h"
#include "oled.h"
#include "wakeword.h"
#include "ws_client.h"

static const char *TAG = "voice";

#define HOLD_TO_TALK_US 350000
#define TAP_GAP_US 500000
#define MAX_UTTERANCE_US 25000000
#define WAKE_MAX_US 5000000
#define WAKE_COMMAND_GRACE_US 3000000

static volatile bool s_boot_down;
static volatile bool s_release_pending;
static volatile bool s_hold_started;
static int64_t s_press_us;
static int64_t s_release_us;

static volatile bool s_utterance_active;
static volatile bool s_wake_pending;
static volatile bool s_vad_end_pending;
static volatile bool s_wake_speech_seen;
static bool s_wake_mode;
static bool s_session_open;
static uint32_t s_utterance_id;
static uint32_t s_sequence;
static uint32_t s_sample_offset;
static int64_t s_utterance_start_us;

static int s_tap_count;
static int64_t s_tap_deadline;

static void ui_set(const char *state, const char *body) {
    char title[24];
    size_t n = 0;
    if (state != NULL) {
        for (; state[n] != '\0' && n + 1 < sizeof(title); n++) {
            char c = state[n];
            if (c >= 'a' && c <= 'z') {
                c = (char)(c - 'a' + 'A');
            }
            title[n] = c;
        }
    }
    title[n] = '\0';
    oled_show_status(title, body);
}

static void feedback_cb(const char *state, const char *text) {
    const char *title = state != NULL ? state : "info";
    const char *body = text;
    if (strcmp(title, "ready") == 0) {
        body = "Hold BOOT and speak";
        s_session_open = true;
        s_sequence = 0;
        s_sample_offset = 0;
    } else if (strcmp(title, "connecting") == 0) {
        s_session_open = false;
        body = "Handshake";
    } else if (strcmp(title, "offline") == 0) {
        body = "Reconnecting";
        s_session_open = false;
    } else if (strcmp(title, "thinking") == 0) {
        body = "Transcribing";
    } else if (strcmp(title, "tts") == 0) {
        title = "voice";
    }
    ESP_LOGI(TAG, "ui %s: %s", title, body != NULL ? body : "");
    ui_set(title, body);
}

static void start_utterance(const char *reason) {
    if (!ws_client_ready()) {
        ui_set("offline", "Daemon not ready");
        return;
    }
    if (!s_session_open) {
        // The daemon's audio tracker is monotonic for the life of the WS
        // session; only a new handshake resets sequence and sample offset.
        s_sequence = 0;
        s_sample_offset = 0;
        s_session_open = true;
    }
    s_utterance_id++;
    s_utterance_start_us = esp_timer_get_time();
    s_tap_count = 0;

    s_wake_mode = strcmp(reason, "wake") == 0;
    s_wake_speech_seen = audio_vad_speech();
    s_vad_end_pending = false;
    wakeword_set_enabled(false);
    const uint32_t pre_roll_ms = audio_preroll_ms();
    const uint32_t wake_offset_ms = s_wake_mode ? pre_roll_ms : 0;
    if (ws_client_send_session_start(reason) != ESP_OK ||
        ws_client_send_utterance_start(s_utterance_id, pre_roll_ms,
                                       wake_offset_ms) != ESP_OK) {
        ESP_LOGE(TAG, "failed to start utterance");
        ui_set("error", "Send failed");
        return;
    }

    s_utterance_active = true;
    audio_set_streaming(true);
    ESP_LOGI(TAG, "utterance %lu started",
             (unsigned long)s_utterance_id);
    ui_set("listening", "Release to send");
}

static void end_utterance(const char *reason) {
    if (!s_utterance_active) {
        return;
    }
    s_utterance_active = false;
    audio_set_streaming(false);
    if (ws_client_send_utterance_end(s_utterance_id, reason, s_sample_offset) !=
        ESP_OK) {
        ESP_LOGW(TAG, "failed to send utterance.end");
    }
    s_hold_started = false;
    s_wake_mode = false;
    s_wake_speech_seen = false;
    s_vad_end_pending = false;
    wakeword_set_enabled(true);
    ESP_LOGI(TAG, "utterance %lu ended: %s (%lu samples)",
             (unsigned long)s_utterance_id, reason,
             (unsigned long)s_sample_offset);
    ui_set("thinking", "Transcribing");
}

static void audio_frame_cb(const int16_t *samples, size_t count,
                           uint16_t flags) {
    if (!s_utterance_active || count == 0) {
        return;
    }
    if (ws_client_send_audio(samples, count, s_sequence, s_sample_offset,
                             flags) == ESP_OK) {
        s_sequence++;
        s_sample_offset += (uint32_t)count;
    } else {
        ESP_LOGW(TAG, "audio send failed; keeping sequence");
    }
}

static void vad_cb(bool speech) {
    ESP_LOGI(TAG, "VAD %s", speech ? "speech" : "silence");
    if (!speech) {
        if (s_wake_mode && s_utterance_active && s_wake_speech_seen) {
            // People naturally pause between "Hey, real quick" and the
            // command. Do not close the utterance during that gap.
            if (esp_timer_get_time() - s_utterance_start_us >=
                WAKE_COMMAND_GRACE_US) {
                s_vad_end_pending = true;
            }
        }
    } else {
        s_wake_speech_seen = true;
    }
}

static void button_cb(int id, bool pressed) {
    if (id != BUTTON_BOOT) {
        return; // Volume is voice-only by design.
    }
    const int64_t now = esp_timer_get_time();
    if (pressed) {
        s_press_us = now;
        s_boot_down = true;
        s_release_pending = false;
        s_hold_started = false;
    } else {
        s_boot_down = false;
        s_release_us = now;
        s_release_pending = true;
    }
}

static void send_tap_action(int count) {
    if (!ws_client_ready()) {
        ui_set("offline", "Daemon not ready");
        return;
    }
    const char *action = "play_pause_or_last";
    if (count == 2) {
        action = "next";
    } else if (count >= 3) {
        action = "previous";
    }
    ESP_LOGI(TAG, "BOOT tap x%d -> %s", count, action);
    if (ws_client_send_media(action) != ESP_OK) {
        ui_set("error", "Send failed");
    }
}

static void voice_task(void *arg) {
    (void)arg;
    while (true) {
        const int64_t now = esp_timer_get_time();

        if (s_wake_pending && !s_utterance_active && !s_boot_down &&
            ws_client_ready()) {
            s_wake_pending = false;
            start_utterance("wake");
        }

        if (s_boot_down && !s_hold_started && !s_utterance_active &&
            now - s_press_us >= HOLD_TO_TALK_US) {
            s_hold_started = true;
            start_utterance("ptt");
        }

        if (s_vad_end_pending && s_utterance_active) {
            s_vad_end_pending = false;
            end_utterance("vad_silence");
        }

        if (s_utterance_active) {
            if (s_boot_down && now - s_utterance_start_us > MAX_UTTERANCE_US) {
                end_utterance("max_duration");
            } else if (!s_boot_down && !s_wake_mode) {
                end_utterance("button_release");
            } else if (s_wake_mode &&
                       now - s_utterance_start_us > WAKE_MAX_US) {
                end_utterance("wake_timeout");
            }
        }

        if (s_release_pending) {
            s_release_pending = false;
            const int64_t duration = s_release_us - s_press_us;
            if (!s_hold_started && !s_utterance_active &&
                duration < HOLD_TO_TALK_US) {
                if (s_tap_count < 3) {
                    s_tap_count++;
                }
                s_tap_deadline = now + TAP_GAP_US;
            }
        }

        if (s_tap_count > 0 && !s_boot_down && now >= s_tap_deadline) {
            const int count = s_tap_count;
            s_tap_count = 0;
            send_tap_action(count);
        }

        vTaskDelay(pdMS_TO_TICKS(10));
    }
}

void voice_session_notify_wake(void) { s_wake_pending = true; }

esp_err_t voice_session_start(void) {
    buttons_set_callback(button_cb);
    audio_set_frame_callback(audio_frame_cb);
    audio_set_vad_callback(vad_cb);
    ws_client_set_feedback_callback(feedback_cb);
    if (!ws_client_ready()) {
        ui_set("connecting", "Network");
    }

    if (xTaskCreate(voice_task, "voice", 6144, NULL, 5, NULL) != pdPASS) {
        return ESP_ERR_NO_MEM;
    }
    return ESP_OK;
}
