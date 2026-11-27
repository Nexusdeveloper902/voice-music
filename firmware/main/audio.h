#pragma once

#include <stdbool.h>
#include <stddef.h>
#include <stdint.h>

#include "esp_err.h"

#define AUDIO_FRAME_FLAG_PREROLL 0x01
#define AUDIO_FRAME_FLAG_LAST 0x02

typedef void (*audio_frame_cb_t)(const int16_t *samples, size_t count,
                                 uint16_t flags);
typedef void (*audio_vad_cb_t)(bool speech);

esp_err_t audio_init(void);
void audio_amp_shutdown(void);
void audio_play_beep(void);
void audio_start_mic_task(void);
void audio_set_frame_callback(audio_frame_cb_t callback);
void audio_set_vad_callback(audio_vad_cb_t callback);
void audio_set_streaming(bool enabled);
bool audio_is_streaming(void);
uint32_t audio_preroll_ms(void);
bool audio_vad_speech(void);
