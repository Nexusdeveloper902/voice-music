#include "voice_session.h"

#include <stdio.h>
#include <string.h>

#include "audio.h"
#include "buttons.h"
#include "esp_log.h"
#include "esp_timer.h"
#include "nvs.h"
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
#define CONFIRM_MAX_US 6000000
#define FOLLOWUP_GUARD_US 600000
// Keep the microphone deaf for a moment after TTS drains so the tail of the
// reply cannot retrigger the wake word.
#define TTS_WAKE_GUARD_US 800000
// Hold Vol+ this long to toggle voice and unload/reload the TTS model.
#define TTS_TOGGLE_HOLD_US 1800000

static volatile bool s_boot_down;
static volatile bool s_release_pending;
static volatile bool s_hold_started;
static int64_t s_press_us;
static int64_t s_release_us;

static volatile bool s_vol_up_down;
static volatile bool s_vol_toggle_sent;
static int64_t s_vol_up_press_us;

static volatile bool s_utterance_active;
static volatile bool s_wake_pending;
static volatile bool s_vad_end_pending;
static volatile bool s_wake_speech_seen;
static bool s_wake_mode;
static bool s_confirm_mode;
static volatile bool s_confirm_pending;
static volatile bool s_confirm_listen;
static char s_confirm_label[96];
static bool s_clarify_mode;
static volatile bool s_clarify_pending;
static volatile bool s_clarify_listen;
static volatile bool s_followup_pending;
static bool s_followup_mode;
static uint32_t s_followup_duration_ms;
static int64_t s_followup_until_us;
static int64_t s_tts_guard_until_us;
static bool s_session_open;
static uint32_t s_utterance_id;
static uint32_t s_sequence;
static uint32_t s_sample_offset;
static int64_t s_utterance_start_us;

static int s_tap_count;
static int64_t s_tap_deadline;
static int64_t s_error_clear_us;

typedef enum {
    UI_MODE_IDLE,
    UI_MODE_MEDIA,
    UI_MODE_LISTENING,
    UI_MODE_THINKING,
    UI_MODE_PROMPT,
    UI_MODE_VOICE,
    UI_MODE_NOTICE,
    UI_MODE_CONNECTING,
    UI_MODE_SLEEP,
    UI_MODE_WAKE,
    UI_MODE_OFF,
} ui_mode_t;

static ui_mode_t s_ui_mode = UI_MODE_NOTICE;
static bool s_ui_transient = true;
static int64_t s_ui_last_draw_us;
static int64_t s_ui_clear_us;
static char s_ui_text[128];
static oled_notice_t s_ui_notice_kind = OLED_NOTICE_INFO;
static bool s_ui_voice_enabled;
static bool s_media_pending;
static bool s_display_asleep;
static int64_t s_sleep_until_us;
static int64_t s_wake_until_us;
static bool s_media_valid;
static ws_media_state_t s_media;
static int64_t s_media_rx_us;
static char s_clock[12] = "--:--";

// The SSD1306 font is ASCII-only.  Fold UTF-8 accents (á, é, ñ, ü, …) to
// their base letters instead of letting each byte render as '?'.
static void ascii_fold(const char *src, char *dst, size_t cap) {
    size_t used = 0;
    while (*src != '\0' && used + 1 < cap) {
        unsigned char c = (unsigned char)*src++;
        if (c < 0x80) {
            dst[used++] = (char)c;
            continue;
        }
        unsigned int cp = 0;
        int extra = 0;
        if ((c & 0xE0) == 0xC0) {
            cp = c & 0x1F;
            extra = 1;
        } else if ((c & 0xF0) == 0xE0) {
            cp = c & 0x0F;
            extra = 2;
        } else if ((c & 0xF8) == 0xF0) {
            cp = c & 0x07;
            extra = 3;
        } else {
            continue;
        }
        bool ok = true;
        for (int i = 0; i < extra; i++) {
            if (((unsigned char)*src & 0xC0) != 0x80) {
                ok = false;
                break;
            }
            cp = (cp << 6) | ((unsigned char)*src & 0x3F);
            src++;
        }
        if (!ok) {
            continue;
        }
        char out = 0;
        if (cp >= 0xC0 && cp <= 0xFF) {
            if (cp <= 0xC5) out = 'A';
            else if (cp == 0xC6) out = 'A';
            else if (cp == 0xC7) out = 'C';
            else if (cp <= 0xCB) out = 'E';
            else if (cp <= 0xCF) out = 'I';
            else if (cp == 0xD0) out = 'D';
            else if (cp == 0xD1) out = 'N';
            else if (cp <= 0xD6) out = 'O';
            else if (cp == 0xD7) out = 'x';
            else if (cp == 0xD8) out = 'O';
            else if (cp <= 0xDC) out = 'U';
            else if (cp == 0xDD) out = 'Y';
            else if (cp == 0xDE) out = 'T';
            else if (cp == 0xDF) out = 's';
            else if (cp <= 0xE5) out = 'a';
            else if (cp == 0xE6) out = 'a';
            else if (cp == 0xE7) out = 'c';
            else if (cp <= 0xEB) out = 'e';
            else if (cp <= 0xEF) out = 'i';
            else if (cp == 0xF0) out = 'd';
            else if (cp == 0xF1) out = 'n';
            else if (cp <= 0xF6) out = 'o';
            else if (cp == 0xF7) out = '/';
            else if (cp == 0xF8) out = 'o';
            else if (cp <= 0xFC) out = 'u';
            else if (cp <= 0xFE) out = 'y';
            else out = 'y';
        } else if (cp == 0x100 || cp == 0x102 || cp == 0x104) out = 'A';
        else if (cp == 0x101 || cp == 0x103 || cp == 0x105) out = 'a';
        else if (cp == 0x106 || cp == 0x108 || cp == 0x10A || cp == 0x10C) out = 'C';
        else if (cp == 0x107 || cp == 0x109 || cp == 0x10B || cp == 0x10D) out = 'c';
        else if (cp >= 0x10E && cp <= 0x111) out = (cp & 1) ? 'd' : 'D';
        else if (cp >= 0x112 && cp <= 0x11B) out = (cp & 1) ? 'e' : 'E';
        else if (cp >= 0x11C && cp <= 0x123) out = (cp & 1) ? 'g' : 'G';
        else if (cp == 0x130) out = 'I';
        else if (cp == 0x131) out = 'i';
        else if (cp == 0x141 || cp == 0x13D) out = 'L';
        else if (cp == 0x142 || cp == 0x13E) out = 'l';
        else if (cp >= 0x143 && cp <= 0x148) out = (cp & 1) ? 'n' : 'N';
        else if (cp == 0x152) out = 'O';
        else if (cp == 0x153) out = 'o';
        else if (cp >= 0x154 && cp <= 0x159) out = (cp & 1) ? 'r' : 'R';
        else if (cp >= 0x15A && cp <= 0x161) out = (cp & 1) ? 's' : 'S';
        else if (cp >= 0x162 && cp <= 0x167) out = (cp & 1) ? 't' : 'T';
        else if (cp >= 0x168 && cp <= 0x173) out = (cp & 1) ? 'u' : 'U';
        else if (cp >= 0x174 && cp <= 0x177) out = (cp & 1) ? 'w' : 'W';
        else if (cp == 0x178) out = 'Y';
        else if (cp >= 0x179 && cp <= 0x17E) out = (cp & 1) ? 'z' : 'Z';
        else if (cp == 0xA0) out = ' ';
        else if (cp == 0xBF) out = '?';
        else if (cp == 0xA1) out = '!';
        else if (cp == 0x2018 || cp == 0x2019) out = '\'';
        else if (cp == 0x201C || cp == 0x201D) out = '"';
        else if (cp == 0x2013 || cp == 0x2014) out = '-';
        else if (cp == 0x2026) out = '.';
        else if (cp == 0x20AC) out = 'E';
        // Emoji / unknown scripts: drop rather than print a wall of '?'.
        if (out != 0) {
            dst[used++] = out;
        }
    }
    dst[used] = '\0';
}

static uint32_t media_position_ms(int64_t now) {
    uint32_t position = s_media.position_ms;
    if (s_media.is_playing && s_media_rx_us != 0 && now > s_media_rx_us) {
        position += (uint32_t)((now - s_media_rx_us) / 1000);
    }
    if (s_media.duration_ms > 0 && position > s_media.duration_ms) {
        position = s_media.duration_ms;
    }
    return position;
}

static void ui_draw_media(int64_t now) {
    oled_media_t media = {
        .duration_ms = s_media.duration_ms,
        .position_ms = media_position_ms(now),
        .volume = s_media.volume,
        .playing = s_media.is_playing,
    };
    snprintf(media.title, sizeof(media.title), "%s", s_media.title);
    snprintf(media.artist, sizeof(media.artist), "%s", s_media.artist);
    snprintf(media.album, sizeof(media.album), "%s", s_media.album);
    s_ui_mode = UI_MODE_MEDIA;
    s_ui_last_draw_us = now;
    oled_show_media(&media, (uint32_t)(now / 1000));
}

static void ui_draw_idle(int64_t now) {
    s_ui_mode = UI_MODE_IDLE;
    s_ui_last_draw_us = now;
    oled_show_idle(s_clock, (uint32_t)(now / 1000));
}

static void ui_draw_listening(int64_t now) {
    s_ui_mode = UI_MODE_LISTENING;
    s_ui_last_draw_us = now;
    oled_show_listening(audio_mic_level());
}

static void ui_draw_thinking(int64_t now) {
    s_ui_mode = UI_MODE_THINKING;
    s_ui_last_draw_us = now;
    oled_show_thinking((uint32_t)(now / 1000));
}

static void ui_draw_prompt(void) {
    s_ui_mode = UI_MODE_PROMPT;
    s_ui_last_draw_us = esp_timer_get_time();
    oled_show_prompt(s_ui_text);
}

static void ui_draw_voice(void) {
    s_ui_mode = UI_MODE_VOICE;
    s_ui_last_draw_us = esp_timer_get_time();
    oled_show_voice(s_ui_voice_enabled);
}

static void ui_draw_notice(int64_t now) {
    s_ui_mode = UI_MODE_NOTICE;
    s_ui_last_draw_us = now;
    oled_show_notice(s_ui_notice_kind, s_ui_text, (uint32_t)(now / 1000));
}

static void ui_draw_connecting(int64_t now) {
    s_ui_mode = UI_MODE_CONNECTING;
    s_ui_last_draw_us = now;
    oled_show_notice(OLED_NOTICE_CONNECTING, "Connecting",
                     (uint32_t)(now / 1000));
}

static void persist_display_asleep(bool asleep) {
    nvs_handle_t handle;
    if (nvs_open("voice", NVS_READWRITE, &handle) == ESP_OK) {
        nvs_set_u8(handle, "asleep", asleep ? 1 : 0);
        nvs_commit(handle);
        nvs_close(handle);
    }
}

bool voice_session_restore_sleep_state(void) {
    nvs_handle_t handle;
    uint8_t asleep = 0;
    if (nvs_open("voice", NVS_READONLY, &handle) == ESP_OK) {
        nvs_get_u8(handle, "asleep", &asleep);
        nvs_close(handle);
    }
    s_display_asleep = asleep != 0;
    if (s_display_asleep) {
        s_ui_mode = UI_MODE_OFF;
        s_ui_transient = true;
        oled_display_off();
    }
    return s_display_asleep;
}

static void ui_draw_sleep(int64_t now) {
    s_ui_mode = UI_MODE_SLEEP;
    s_ui_last_draw_us = now;
    oled_show_sleep((uint32_t)(now / 1000));
}

static void ui_draw_wake(int64_t now) {
    s_ui_mode = UI_MODE_WAKE;
    s_ui_last_draw_us = now;
    oled_show_wake((uint32_t)(now / 1000));
}

static void ui_render_default(void) {
    if (s_display_asleep) {
        return;
    }
    const int64_t now = esp_timer_get_time();
    s_ui_transient = false;
    s_ui_clear_us = 0;
    if (s_media_valid && s_media.has_track) {
        ui_draw_media(now);
    } else if (s_media_pending) {
        // A play command is confirmed but its media snapshot has not arrived
        // yet. Show the compact text instead of flashing the idle face.
        s_ui_notice_kind = OLED_NOTICE_INFO;
        ui_draw_notice(now);
    } else {
        ui_draw_idle(now);
    }
}

static void media_state_cb(const ws_media_state_t *state) {
    ws_media_state_t media = *state;
    // Keep the OLED font path ASCII-only, just like the status screens.
    ascii_fold(state->title, media.title, sizeof(media.title));
    ascii_fold(state->artist, media.artist, sizeof(media.artist));
    ascii_fold(state->album, media.album, sizeof(media.album));
    if (state->clock[0] != '\0') {
        snprintf(s_clock, sizeof(s_clock), "%s", state->clock);
    }
    s_media = media;
    s_media_valid = state->has_track;
    s_media_pending = false;
    s_media_rx_us = esp_timer_get_time();
    if (!s_ui_transient && !s_display_asleep) {
        ui_render_default();
    }
}

static void ui_set(const char *state, const char *body) {
    if (state != NULL && strcmp(state, "error") == 0) {
        s_error_clear_us = esp_timer_get_time() + 8000000;
    } else {
        s_error_clear_us = 0;
    }

    char body_ascii[128];
    ascii_fold(body != NULL ? body : "", body_ascii, sizeof(body_ascii));
    const int64_t now = esp_timer_get_time();
    s_ui_clear_us = 0;

    if (state != NULL && strcmp(state, "sleep") == 0) {
        s_ui_transient = true;
        s_sleep_until_us = now + 1500000;
        s_ui_last_draw_us = now;
        ui_draw_sleep(now);
        return;
    }
    if (state != NULL && strcmp(state, "wake") == 0) {
        oled_display_on();
        s_display_asleep = false;
        persist_display_asleep(false);
        s_ui_transient = true;
        s_wake_until_us = now + 1200000;
        s_ui_last_draw_us = now;
        ui_draw_wake(now);
        return;
    }
    if (s_display_asleep || s_ui_mode == UI_MODE_OFF ||
        s_ui_mode == UI_MODE_SLEEP || s_ui_mode == UI_MODE_WAKE) {
        // A ready/media/status message must not cut the sleep or wake
        // transition short; only a new sleep/wake command may interrupt it.
        return;
    }

    if (state != NULL && strcmp(state, "stopped") == 0) {
        s_media_valid = false;
        s_media_pending = false;
        ui_render_default();
        return;
    }
    if (state != NULL &&
        (strcmp(state, "ready") == 0 || strcmp(state, "silent") == 0)) {
        ui_render_default();
        return;
    }
    if (state != NULL && s_media_valid &&
        (strcmp(state, "playing") == 0 || strcmp(state, "paused") == 0 ||
         strcmp(state, "now_playing") == 0 || strcmp(state, "sent") == 0 ||
         strcmp(state, "volume") == 0)) {
        s_media_pending = false;
        ui_render_default();
        return;
    }

    if (state != NULL && strcmp(state, "listening") == 0) {
        s_ui_transient = true;
        ui_draw_listening(now);
    } else if (state != NULL && strcmp(state, "thinking") == 0) {
        s_ui_transient = true;
        ui_draw_thinking(now);
    } else if (state != NULL &&
               (strcmp(state, "confirm") == 0 || strcmp(state, "clarify") == 0)) {
        s_ui_transient = true;
        snprintf(s_ui_text, sizeof(s_ui_text), "%s", body_ascii);
        ui_draw_prompt();
    } else if (state != NULL && strcmp(state, "voice") == 0) {
        s_ui_transient = true;
        s_ui_voice_enabled = strstr(body_ascii, "off") == NULL;
        s_ui_clear_us = now + 2500000;
        ui_draw_voice();
    } else if (state != NULL && strcmp(state, "connecting") == 0) {
        s_ui_transient = true;
        s_media_pending = false;
        ui_draw_connecting(now);
    } else if (state != NULL && strcmp(state, "offline") == 0) {
        s_ui_transient = true;
        s_media_pending = false;
        s_ui_notice_kind = OLED_NOTICE_OFFLINE;
        snprintf(s_ui_text, sizeof(s_ui_text), "%s",
                 body_ascii[0] != '\0' ? body_ascii : "Reconnecting");
        ui_draw_notice(now);
    } else if (state != NULL && strcmp(state, "error") == 0) {
        s_ui_transient = true;
        s_media_pending = false;
        s_ui_clear_us = now + 4000000;
        s_ui_notice_kind = OLED_NOTICE_ERROR;
        snprintf(s_ui_text, sizeof(s_ui_text), "%s",
                 body_ascii[0] != '\0' ? body_ascii : "Something went wrong");
        ui_draw_notice(now);
    } else {
        // Playing/sent/volume normally switch to the media screen as soon as
        // the next media_state arrives. Until then, keep it short and clean.
        s_ui_transient = false;
        s_media_pending = state != NULL &&
                          (strcmp(state, "playing") == 0 ||
                           strcmp(state, "paused") == 0 ||
                           strcmp(state, "now_playing") == 0 ||
                           strcmp(state, "sent") == 0);
        s_ui_notice_kind = OLED_NOTICE_INFO;
        snprintf(s_ui_text, sizeof(s_ui_text), "%s",
                 body_ascii[0] != '\0' ? body_ascii : "Ready");
        s_ui_clear_us = s_media_pending ? 0 : now + 1500000;
        ui_draw_notice(now);
    }
}

static void play_voice_chime(bool engaged) {
    if (audio_tts_active()) {
        return;
    }
    // Do not let the chime or the user's immediate next phrase trigger the
    // wake word. The guard also stops followup.end from re-arming early.
    s_tts_guard_until_us = esp_timer_get_time() + 2000000;
    wakeword_set_enabled(false);
    audio_play_chime(engaged);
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
    } else if (strcmp(title, "silent") == 0) {
        // A dropped acknowledgement should return to READY without resetting
        // the audio session (unlike the ready handshake).
        title = "ready";
        body = "Hold BOOT and speak";
    } else if (strcmp(title, "tts") == 0) {
        title = "voice";
        if (body != NULL) {
            // Rising chime for voice on, falling for voice off.
            play_voice_chime(strncmp(body, "Voice on", 8) == 0);
        }
    } else if (strcmp(title, "confirm") == 0) {
        // Keep the actual question on the OLED; without TTS the user has no
        // other clue what they are confirming.
        snprintf(s_confirm_label, sizeof(s_confirm_label), "%s",
                 body != NULL && body[0] != '\0' ? body : "Say yes or no");
        // The spoken question plays first; the follow-up microphone window
        // starts when the daemon sends tts.end.
        s_confirm_pending = ws_client_tts_enabled();
        s_confirm_listen = !s_confirm_pending;
    } else if (strcmp(title, "clarify") == 0) {
        // "What would you like to play?" — answer it without another wake.
        s_clarify_pending = ws_client_tts_enabled();
        s_clarify_listen = !s_clarify_pending;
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
    ws_client_abort_tts();
    s_utterance_id++;
    s_utterance_start_us = esp_timer_get_time();
    s_tap_count = 0;

    s_wake_mode = strcmp(reason, "wake") == 0;
    s_confirm_mode = strcmp(reason, "confirm") == 0;
    s_clarify_mode = strcmp(reason, "clarify") == 0;
    s_followup_mode = strcmp(reason, "followup") == 0;
    // A confirmation/clarify/follow-up answer starts right after the spoken
    // reply; any pre-roll would contain the reply itself.
    s_wake_speech_seen =
        (s_confirm_mode || s_clarify_mode || s_followup_mode) ? false
                                                              : audio_vad_speech();
    s_vad_end_pending = false;
    wakeword_set_enabled(false);
    const uint32_t pre_roll_ms =
        (s_confirm_mode || s_clarify_mode || s_followup_mode)
            ? 0
            : audio_preroll_ms();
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
    ui_set(s_confirm_mode ? "confirm" : "listening",
           s_confirm_mode
               ? (s_confirm_label[0] != '\0' ? s_confirm_label
                                              : "Say yes or no")
               : s_clarify_mode ? "Say a song"
               : s_followup_mode ? "Listening"
                                 : "Release to send");
}

void voice_session_notify_tts_done(void) {
    if (s_confirm_pending) {
        s_confirm_pending = false;
        s_confirm_listen = true;
        return;
    }
    if (s_clarify_pending) {
        s_clarify_pending = false;
        s_clarify_listen = true;
        return;
    }
    if (s_followup_pending) {
        s_followup_until_us = esp_timer_get_time() + FOLLOWUP_GUARD_US;
        return;
    }
    if (!s_utterance_active) {
        // Do not re-arm the wake word immediately: the last syllable / room
        // tail of the reply can look like "Hey, real quick" to the model.
        s_tts_guard_until_us = esp_timer_get_time() + TTS_WAKE_GUARD_US;
        if (s_error_clear_us == 0) {
            ui_set("ready", "Hold BOOT or say Hey, real quick");
        }
    }
}

static void end_utterance(const char *reason) {
    if (!s_utterance_active) {
        return;
    }
    s_utterance_active = false;
    audio_set_streaming(false);
    // A silent confirmation window must not reach ASR: Whisper hallucinates
    // phrases on near-silence ("¿Estás listo? Sí.").
    const char *final_reason =
        ((s_confirm_mode || s_clarify_mode || s_followup_mode) && !s_wake_speech_seen)
            ? "no_speech"
        : s_clarify_mode ? "clarify"
        : s_followup_mode ? "followup"
        : reason;
    const bool was_followup = s_followup_mode;
    const bool had_speech = s_wake_speech_seen;
    if (ws_client_send_utterance_end(s_utterance_id, final_reason,
                                     s_sample_offset) != ESP_OK) {
        ESP_LOGW(TAG, "failed to send utterance.end");
    }
    s_hold_started = false;
    s_wake_mode = false;
    s_confirm_mode = false;
    s_clarify_mode = false;
    s_followup_mode = false;
    s_wake_speech_seen = false;
    s_vad_end_pending = false;
    wakeword_set_enabled(true);
    ESP_LOGI(TAG, "utterance %lu ended: %s (%lu samples)",
             (unsigned long)s_utterance_id, reason,
             (unsigned long)s_sample_offset);
    if (was_followup && !had_speech) {
        s_followup_pending = false;
        s_followup_until_us = 0;
        ws_client_send_followup_end();
    }
    if (strcmp(final_reason, "no_speech") == 0) {
        ui_set("ready", "Hold BOOT or say Hey, real quick");
    } else {
        ui_set("thinking", "Transcribing");
    }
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
        if ((s_confirm_mode || s_clarify_mode || s_followup_mode) &&
            s_utterance_active && s_wake_speech_seen) {
            // A yes/no, clarify, or short control is closed on first silence.
            s_vad_end_pending = true;
        } else if (s_wake_mode && s_utterance_active && s_wake_speech_seen) {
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
    const int64_t now = esp_timer_get_time();
    if (id == BUTTON_VOL_UP || id == BUTTON_VOL_DOWN) {
        if (id == BUTTON_VOL_UP) {
            if (pressed) {
                // Defer the volume step until release: a long hold is the
                // voice on/off toggle and should not also change volume.
                s_vol_up_down = true;
                s_vol_up_press_us = now;
                s_vol_toggle_sent = false;
                return;
            }
            s_vol_up_down = false;
            if (s_vol_toggle_sent) {
                return;
            }
            if (!ws_client_ready()) {
                ui_set("offline", "Daemon not ready");
                return;
            }
            if (ws_client_send_media("volume_up") != ESP_OK) {
                ui_set("error", "Send failed");
            }
            return;
        }
        if (!pressed) {
            return;
        }
        if (!ws_client_ready()) {
            ui_set("offline", "Daemon not ready");
            return;
        }
        ESP_LOGI(TAG, "VOL button -> volume_down");
        if (ws_client_send_media("volume_down") != ESP_OK) {
            ui_set("error", "Send failed");
        }
        return;
    }
    if (id != BUTTON_BOOT) {
        return; // Volume and voice toggle are handled above.
    }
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
        ws_client_supervise();

        if (s_ui_clear_us != 0 && now >= s_ui_clear_us) {
            s_ui_clear_us = 0;
            ui_render_default();
        }

        if (s_ui_mode == UI_MODE_SLEEP) {
            if (now >= s_sleep_until_us) {
                oled_display_off();
                s_display_asleep = true;
                persist_display_asleep(true);
                s_ui_mode = UI_MODE_OFF;
            } else if (now - s_ui_last_draw_us >= 100000) {
                ui_draw_sleep(now);
            }
        } else if (s_ui_mode == UI_MODE_WAKE) {
            if (now >= s_wake_until_us) {
                ui_render_default();
            } else if (now - s_ui_last_draw_us >= 100000) {
                ui_draw_wake(now);
            }
        } else if (s_ui_mode == UI_MODE_LISTENING &&
            now - s_ui_last_draw_us >= 100000) {
            ui_draw_listening(now);
        } else if (s_ui_mode == UI_MODE_THINKING &&
                   now - s_ui_last_draw_us >= 150000) {
            ui_draw_thinking(now);
        } else if (s_ui_mode == UI_MODE_CONNECTING &&
                   now - s_ui_last_draw_us >= 300000) {
            ui_draw_connecting(now);
        } else if (!s_ui_transient) {
            if (s_ui_mode == UI_MODE_MEDIA &&
                now - s_ui_last_draw_us >= 100000) {
                ui_draw_media(now);
            } else if (s_ui_mode == UI_MODE_IDLE &&
                       now - s_ui_last_draw_us >= 120000) {
                ui_draw_idle(now);
            }
        }

        // The speaker feeds the microphone: never listen to our own reply.
        if (audio_tts_active()) {
            wakeword_set_enabled(false);
        } else if (s_tts_guard_until_us != 0 && now >= s_tts_guard_until_us) {
            s_tts_guard_until_us = 0;
            if (!s_utterance_active && !s_confirm_listen &&
                !s_clarify_listen && !s_followup_pending) {
                wakeword_set_enabled(true);
            }
        }

        if (s_error_clear_us != 0 && now >= s_error_clear_us &&
            !s_utterance_active && !audio_tts_active()) {
            s_error_clear_us = 0;
            wakeword_set_enabled(true);
            ui_set("ready", "Hold BOOT or say Hey, real quick");
        }

        // Vol+ held for ~1.8 s toggles voice on/off. The single volume step
        // from the initial press is harmless.
        if (s_vol_up_down && !s_vol_toggle_sent &&
            now - s_vol_up_press_us >= TTS_TOGGLE_HOLD_US) {
            s_vol_toggle_sent = true;
            if (ws_client_ready()) {
                ESP_LOGI(TAG, "VOL+ hold -> toggle TTS");
                if (ws_client_send_media("toggle_tts") != ESP_OK) {
                    ui_set("error", "Send failed");
                } else {
                    ui_set("voice", "Toggling voice");
                }
            } else {
                ui_set("offline", "Daemon not ready");
            }
        }

        if (s_wake_pending && !s_utterance_active && !s_boot_down &&
            ws_client_ready()) {
            s_wake_pending = false;
            start_utterance("wake");
        }

        if (s_confirm_listen && !s_utterance_active && !s_boot_down &&
            ws_client_ready()) {
            s_confirm_listen = false;
            start_utterance("confirm");
        }

        if (s_clarify_listen && !s_utterance_active && !s_boot_down &&
            ws_client_ready()) {
            s_clarify_listen = false;
            start_utterance("clarify");
        }

        if (s_followup_pending && !s_utterance_active && !s_boot_down &&
            ws_client_ready()) {
            if (audio_tts_active()) {
                // Wait for the reply to drain; tts.done sets the guard.
            } else {
                if (s_followup_until_us == 0) {
                    s_followup_until_us = now + FOLLOWUP_GUARD_US;
                }
                if (now >= s_followup_until_us) {
                    s_followup_pending = false;
                    s_followup_until_us = 0;
                    start_utterance("followup");
                }
            }
        }

        if (s_boot_down && s_followup_pending) {
            s_followup_pending = false;
            s_followup_until_us = 0;
            ws_client_send_followup_end();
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
            } else if ((s_confirm_mode || s_clarify_mode) &&
                       now - s_utterance_start_us > CONFIRM_MAX_US) {
                end_utterance(s_clarify_mode ? "clarify_timeout" : "confirm_timeout");
            } else if (s_followup_mode &&
                       now - s_utterance_start_us >
                           (int64_t)s_followup_duration_ms * 1000) {
                end_utterance("followup_timeout");
            } else if (!s_boot_down && !s_wake_mode && !s_confirm_mode &&
                       !s_clarify_mode && !s_followup_mode) {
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

void voice_session_followup_start(uint32_t duration_ms) {
    s_followup_pending = true;
    s_followup_duration_ms = duration_ms ? duration_ms : 8000;
    s_followup_until_us = 0;
    wakeword_set_enabled(false);
    ESP_LOGI(TAG, "follow-up window armed (%lu ms)",
             (unsigned long)s_followup_duration_ms);
}

void voice_session_followup_end(void) {
    s_followup_pending = false;
    s_followup_until_us = 0;
    if (!s_utterance_active && !audio_tts_active() && !s_confirm_pending &&
        !s_clarify_pending && s_tts_guard_until_us == 0) {
        wakeword_set_enabled(true);
        if (s_error_clear_us == 0) {
            ui_set("ready", "Hold BOOT or say Hey, real quick");
        }
    }
}

esp_err_t voice_session_start(void) {
    buttons_set_callback(button_cb);
    audio_set_frame_callback(audio_frame_cb);
    audio_set_vad_callback(vad_cb);
    ws_client_set_feedback_callback(feedback_cb);
    ws_client_set_tts_callback(voice_session_notify_tts_done);
    ws_client_set_media_callback(media_state_cb);
    if (!ws_client_ready()) {
        ui_set("connecting", "Network");
    }

    if (xTaskCreate(voice_task, "voice", 6144, NULL, 5, NULL) != pdPASS) {
        return ESP_ERR_NO_MEM;
    }
    return ESP_OK;
}
