#pragma once

#include <stdbool.h>
#include <stdint.h>

#include "esp_err.h"

typedef struct {
    char title[64];
    char artist[64];
    char album[64];
    uint32_t duration_ms;
    uint32_t position_ms;
    uint8_t volume;
    bool playing;
} oled_media_t;

esp_err_t oled_init(void);
void oled_boot_screen(void);
void oled_clear(void);
void oled_flush(void);
void oled_show_status(const char *title, const char *body);
void oled_show_media(const oled_media_t *media, uint32_t tick_ms);
void oled_show_idle(const char *clock, uint32_t tick_ms);
