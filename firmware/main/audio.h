#pragma once

#include "esp_err.h"

esp_err_t audio_init(void);
void audio_play_beep(void);
void audio_start_mic_task(void);
