#include "soak.h"

#include <stdio.h>

#include "esp_heap_caps.h"
#include "esp_log.h"
#include "esp_system.h"
#include "esp_timer.h"
#include "freertos/FreeRTOS.h"
#include "freertos/semphr.h"
#include "nvs.h"

static const char *TAG = "soak";

static nvs_handle_t s_nvs;
static SemaphoreHandle_t s_lock;
static uint32_t s_boots;
static uint32_t s_wifi_connects;
static uint32_t s_ws_connects;
static uint32_t s_wakes;
static uint32_t s_min_heap;
static uint32_t s_max_uptime_s;
static uint32_t s_reset_reason;
static uint32_t s_last_persist_s;

static void load_u32(const char *key, uint32_t *value) {
    uint32_t stored = 0;
    if (nvs_get_u32(s_nvs, key, &stored) == ESP_OK) {
        *value = stored;
    }
}

static void save_u32(const char *key, uint32_t value) {
    esp_err_t err = nvs_set_u32(s_nvs, key, value);
    if (err == ESP_OK) {
        err = nvs_commit(s_nvs);
    }
    if (err != ESP_OK) {
        ESP_LOGW(TAG, "NVS write %s failed: %s", key, esp_err_to_name(err));
    }
}

void soak_init(void) {
    if (nvs_open("soak", NVS_READWRITE, &s_nvs) != ESP_OK) {
        ESP_LOGW(TAG, "could not open soak NVS namespace");
        return;
    }
    s_lock = xSemaphoreCreateMutex();
    load_u32("boots", &s_boots);
    load_u32("wifi", &s_wifi_connects);
    load_u32("ws", &s_ws_connects);
    load_u32("wakes", &s_wakes);
    load_u32("minheap", &s_min_heap);
    load_u32("uptime", &s_max_uptime_s);
    load_u32("reset", &s_reset_reason);

    s_boots++;
    s_reset_reason = (uint32_t)esp_reset_reason();
    save_u32("boots", s_boots);
    save_u32("reset", s_reset_reason);
    ESP_LOGI(TAG, "boot=%lu wifi=%lu ws=%lu wakes=%lu minheap=%lu uptime=%lus reset=%lu",
             (unsigned long)s_boots, (unsigned long)s_wifi_connects,
             (unsigned long)s_ws_connects, (unsigned long)s_wakes,
             (unsigned long)s_min_heap, (unsigned long)s_max_uptime_s,
             (unsigned long)s_reset_reason);
}

static bool take_lock(void) {
    return s_lock == NULL ||
           xSemaphoreTake(s_lock, pdMS_TO_TICKS(100)) == pdTRUE;
}

static void give_lock(void) {
    if (s_lock != NULL) {
        xSemaphoreGive(s_lock);
    }
}

void soak_note_wifi_connect(void) {
    if (!take_lock()) {
        return;
    }
    s_wifi_connects++;
    save_u32("wifi", s_wifi_connects);
    give_lock();
}

void soak_note_ws_connect(void) {
    if (!take_lock()) {
        return;
    }
    s_ws_connects++;
    save_u32("ws", s_ws_connects);
    give_lock();
}

void soak_note_wake(void) {
    if (!take_lock()) {
        return;
    }
    s_wakes++;
    save_u32("wakes", s_wakes);
    give_lock();
}

void soak_tick(void) {
    const uint32_t uptime_s = (uint32_t)(esp_timer_get_time() / 1000000);
    const uint32_t heap =
        (uint32_t)heap_caps_get_minimum_free_size(MALLOC_CAP_INTERNAL);
    bool changed = false;
    if (take_lock()) {
        if (s_min_heap == 0 || heap < s_min_heap) {
            s_min_heap = heap;
            changed = true;
        }
        if (uptime_s > s_max_uptime_s) {
            s_max_uptime_s = uptime_s;
            changed = true;
        }
        if (changed && uptime_s - s_last_persist_s >= 300) {
            save_u32("minheap", s_min_heap);
            save_u32("uptime", s_max_uptime_s);
            s_last_persist_s = uptime_s;
        }
        give_lock();
    }
}

void soak_report_json(char *out, size_t out_len) {
    if (out == NULL || out_len == 0) {
        return;
    }
    if (take_lock()) {
        snprintf(out, out_len,
                 "{\"boots\":%lu,\"wifi_connects\":%lu,\"ws_connects\":%lu,"
                 "\"wake_detections\":%lu,\"min_free_heap\":%lu,"
                 "\"max_uptime_s\":%lu,\"reset_reason\":%lu}",
                 (unsigned long)s_boots, (unsigned long)s_wifi_connects,
                 (unsigned long)s_ws_connects, (unsigned long)s_wakes,
                 (unsigned long)s_min_heap, (unsigned long)s_max_uptime_s,
                 (unsigned long)s_reset_reason);
        give_lock();
    }
}
