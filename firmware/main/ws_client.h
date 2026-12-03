#pragma once

#include <stdbool.h>
#include <stddef.h>
#include <stdint.h>

#include "esp_err.h"

typedef void (*ws_feedback_cb_t)(const char *state, const char *text);
typedef void (*ws_tts_done_cb_t)(void);

typedef struct {
    char clock[12];
    char status[16];
    char title[64];
    char artist[64];
    char album[48];
    uint32_t duration_ms;
    uint32_t position_ms;
    uint8_t volume;
    bool is_playing;
    bool has_track;
} ws_media_state_t;

typedef void (*ws_media_cb_t)(const ws_media_state_t *state);

esp_err_t ws_client_start(void);
void ws_client_supervise(void);
bool ws_client_ready(void);
void ws_client_set_feedback_callback(ws_feedback_cb_t callback);
void ws_client_set_tts_callback(ws_tts_done_cb_t callback);
void ws_client_set_media_callback(ws_media_cb_t callback);
bool ws_client_tts_enabled(void);esp_err_t ws_client_send_tts_done(const char *id, const char *reason);
void ws_client_abort_tts(void);

esp_err_t ws_client_send_session_start(const char *reason);
esp_err_t ws_client_send_utterance_start(uint32_t utterance_id,
                                         uint32_t pre_roll_ms,
                                         uint32_t wake_offset_ms);
esp_err_t ws_client_send_utterance_end(uint32_t utterance_id,
                                       const char *reason,
                                       uint32_t sample_offset);
esp_err_t ws_client_send_media(const char *action);
esp_err_t ws_client_send_followup_end(void);
esp_err_t ws_client_send_audio(const int16_t *samples, size_t count,
                               uint32_t sequence, uint32_t sample_offset,
                               uint16_t flags);
