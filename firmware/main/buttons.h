#pragma once

#include <stdbool.h>

#include "esp_err.h"

enum {
    BUTTON_BOOT = 0,
    BUTTON_VOL_UP = 1,
    BUTTON_VOL_DOWN = 2,
};

typedef void (*button_event_cb_t)(int id, bool pressed);

esp_err_t buttons_init(void);
void buttons_start(void);
void buttons_set_callback(button_event_cb_t callback);
