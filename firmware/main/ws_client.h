#pragma once

#include <stdbool.h>
#include <stddef.h>
#include <stdint.h>

#include "esp_err.h"

typedef void (*ws_feedback_cb_t)(const char *state, const char *text);

esp_err_t ws_client_start(void);
bool ws_client_ready(void);
void ws_client_set_feedback_callback(ws_feedback_cb_t callback);

esp_err_t ws_client_send_session_start(const char *reason);
esp_err_t ws_client_send_utterance_start(uint32_t utterance_id,
                                         uint32_t pre_roll_ms,
                                         uint32_t wake_offset_ms);
esp_err_t ws_client_send_utterance_end(uint32_t utterance_id,
                                       const char *reason,
                                       uint32_t sample_offset);
esp_err_t ws_client_send_media(const char *action);
esp_err_t ws_client_send_audio(const int16_t *samples, size_t count,
                               uint32_t sequence, uint32_t sample_offset,
                               uint16_t flags);
