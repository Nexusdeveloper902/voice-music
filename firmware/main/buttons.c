#include "buttons.h"

#include "board_xh_s3e_ai.h"
#include "driver/gpio.h"
#include "esp_check.h"
#include "esp_log.h"
#include "esp_timer.h"
#include "freertos/FreeRTOS.h"
#include "freertos/task.h"

static const char *TAG = "buttons";

typedef struct {
    int id;
    gpio_num_t gpio;
    const char *name;
    bool stable;
    int64_t changed_us;
} button_t;

static button_event_cb_t s_callback;

static button_t s_buttons[] = {
    {.id = BUTTON_BOOT, .gpio = BOARD_BOOT_GPIO, .name = "BOOT"},
    {.id = BUTTON_VOL_UP, .gpio = BOARD_VOL_UP_GPIO, .name = "VOL+"},
    {.id = BUTTON_VOL_DOWN, .gpio = BOARD_VOL_DOWN_GPIO, .name = "VOL-"},
};

esp_err_t buttons_init(void) {
    gpio_config_t cfg = {
        .pin_bit_mask = (1ULL << BOARD_BOOT_GPIO) |
                        (1ULL << BOARD_VOL_UP_GPIO) |
                        (1ULL << BOARD_VOL_DOWN_GPIO),
        .mode = GPIO_MODE_INPUT,
        .pull_up_en = GPIO_PULLUP_ENABLE,
        .pull_down_en = GPIO_PULLDOWN_DISABLE,
        .intr_type = GPIO_INTR_DISABLE,
    };
    ESP_RETURN_ON_ERROR(gpio_config(&cfg), TAG, "gpio_config");
    for (size_t i = 0; i < sizeof(s_buttons) / sizeof(s_buttons[0]); i++) {
        s_buttons[i].stable = gpio_get_level(s_buttons[i].gpio) != 0;
        s_buttons[i].changed_us = 0;
    }
    ESP_LOGI(TAG, "buttons initialized (active low)");
    return ESP_OK;
}

static void buttons_task(void *arg) {
    (void)arg;
    while (true) {
        int64_t now = esp_timer_get_time();
        for (size_t i = 0; i < sizeof(s_buttons) / sizeof(s_buttons[0]); i++) {
            bool level = gpio_get_level(s_buttons[i].gpio) != 0;
            if (level != s_buttons[i].stable) {
                if (s_buttons[i].changed_us == 0) {
                    s_buttons[i].changed_us = now;
                } else if (now - s_buttons[i].changed_us > 30000) {
                    s_buttons[i].stable = level;
                    s_buttons[i].changed_us = 0;
                    ESP_LOGI(TAG, "%s %s", s_buttons[i].name,
                             level ? "released" : "pressed");
                    if (s_callback != NULL) {
                        s_callback(s_buttons[i].id, !level);
                    }
                }
            } else {
                s_buttons[i].changed_us = 0;
            }
        }
        vTaskDelay(pdMS_TO_TICKS(10));
    }
}

void buttons_set_callback(button_event_cb_t callback) {
    s_callback = callback;
}

void buttons_start(void) {
    xTaskCreate(buttons_task, "buttons", 3072, NULL, 4, NULL);
}
