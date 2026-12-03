#include "audio.h"
#include "board_xh_s3e_ai.h"
#include "buttons.h"
#include "esp_chip_info.h"
#include "esp_err.h"
#include "esp_heap_caps.h"
#include "esp_log.h"
#include "esp_mac.h"
#include "esp_system.h"
#include "esp_timer.h"
#include "freertos/FreeRTOS.h"
#include "freertos/task.h"
#include "nvs_flash.h"
#include "oled.h"
#include "soak.h"
#include "voice_session.h"
#include "wakeword.h"
#include "wifi.h"
#include "ws_client.h"

static const char *TAG = "app";
static volatile bool s_wifi_animation_done = true;

static void wifi_connecting_task(void *arg) {
    (void)arg;
    while (!s_wifi_animation_done) {
        oled_show_notice(OLED_NOTICE_CONNECTING, "Wi-Fi",
                         (uint32_t)(esp_timer_get_time() / 1000));
        vTaskDelay(pdMS_TO_TICKS(150));
    }
    vTaskDelete(NULL);
}

void app_main(void) {
    esp_log_level_set("*", ESP_LOG_INFO);

    esp_err_t err = nvs_flash_init();
    if (err == ESP_ERR_NVS_NO_FREE_PAGES || err == ESP_ERR_NVS_NEW_VERSION_FOUND) {
        ESP_ERROR_CHECK(nvs_flash_erase());
        err = nvs_flash_init();
    }
    ESP_ERROR_CHECK(err);

    ESP_LOGI(TAG, "reset reason: %d", (int)esp_reset_reason());
    soak_init();

    esp_chip_info_t chip;
    esp_chip_info(&chip);
    uint8_t mac[6] = {0};
    esp_read_mac(mac, ESP_MAC_WIFI_STA);
    ESP_LOGI(TAG, "voice-music bring-up: %s, %d core(s), MAC %02x:%02x:%02x:%02x:%02x:%02x",
             CONFIG_IDF_TARGET, chip.cores, mac[0], mac[1], mac[2], mac[3], mac[4], mac[5]);
    ESP_LOGI(TAG, "internal heap=%u, PSRAM free=%u",
             (unsigned)heap_caps_get_free_size(MALLOC_CAP_INTERNAL),
             (unsigned)heap_caps_get_free_size(MALLOC_CAP_SPIRAM));

    // Shut the speaker before anything else can enable it.
    audio_amp_shutdown();

    err = oled_init();
    if (err != ESP_OK) {
        ESP_LOGE(TAG, "OLED init failed: %s", esp_err_to_name(err));
    } else if (!voice_session_restore_sleep_state()) {
        oled_boot_screen();
    }

    ESP_ERROR_CHECK(buttons_init());
    buttons_start();

    err = audio_init();
    if (err != ESP_OK) {
        ESP_LOGE(TAG, "audio init failed: %s", esp_err_to_name(err));
    } else {
        // Boot chime is intentionally disabled while the terminal is being
        // brought up; the amp stays muted until TTS is implemented.
        audio_start_mic_task();
        err = wakeword_start();
        if (err != ESP_OK) {
            ESP_LOGE(TAG, "wakeword start failed: %s", esp_err_to_name(err));
        }
    }

    s_wifi_animation_done = false;
    if (xTaskCreate(wifi_connecting_task, "wifi_anim", 2048, NULL, 3, NULL) == pdPASS) {
        // The connecting animation runs while wifi_connect() blocks.
    } else {
        s_wifi_animation_done = true;
        oled_show_notice(OLED_NOTICE_CONNECTING, "Wi-Fi", 0);
    }
    err = wifi_connect();
    s_wifi_animation_done = true;
    vTaskDelay(pdMS_TO_TICKS(200));
    if (err != ESP_OK) {
        ESP_LOGE(TAG, "wifi connect failed: %s", esp_err_to_name(err));
        oled_show_notice(OLED_NOTICE_OFFLINE, "Wi-Fi connection failed", 0);
    } else {
        oled_show_notice(OLED_NOTICE_CONNECTING, "Connecting to daemon", 0);
        err = ws_client_start();
        if (err != ESP_OK) {
            ESP_LOGE(TAG, "websocket start failed: %s", esp_err_to_name(err));
            oled_show_notice(OLED_NOTICE_ERROR, "WebSocket start failed", 0);
        } else {
            ESP_ERROR_CHECK(voice_session_start());
        }
    }

    ESP_LOGI(TAG, "ready: hold BOOT to talk; tap BOOT for play/pause");
    while (true) {
        soak_tick();
        vTaskDelay(pdMS_TO_TICKS(1000));
    }
}
