#pragma once

#include "esp_err.h"

esp_err_t oled_init(void);
void oled_boot_screen(void);
void oled_clear(void);
void oled_flush(void);
