#pragma once

#include <stdbool.h>
#include <stddef.h>
#include <stdint.h>

#include "esp_err.h"

#ifdef __cplusplus
extern "C" {
#endif

#define AUDIO_FRAME_FLAG_PREROLL 0x01
#define AUDIO_FRAME_FLAG_LAST 0x02

typedef void (*audio_frame_cb_t)(const int16_t *samples, size_t count,
                                 uint16_t flags);
typedef void (*audio_vad_cb_t)(bool speech);

esp_err_t audio_init(void);
void audio_amp_shutdown(void);
void audio_play_beep(void);
void audio_play_chime(bool engaged);
// TTS downlink playback (24 kHz mono s16le from the daemon).
typedef void (*audio_tts_done_cb_t)(void);

esp_err_t audio_tts_start(uint32_t sample_rate);
esp_err_t audio_tts_write(const int16_t *pcm, size_t count);
void audio_tts_end(void);
void audio_tts_stop(void);
bool audio_tts_active(void);
void audio_tts_set_done_callback(audio_tts_done_cb_t callback);
void audio_start_mic_task(void);
void audio_set_frame_callback(audio_frame_cb_t callback);
void audio_set_vad_callback(audio_vad_cb_t callback);
void audio_set_streaming(bool enabled);
bool audio_is_streaming(void);
uint32_t audio_preroll_ms(void);
bool audio_vad_speech(void);
uint8_t audio_mic_level(void);
bool audio_preroll_has_speech(int min_frames);

#ifdef __cplusplus
}
#endif
