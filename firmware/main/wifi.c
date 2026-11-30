#include "wifi.h"

#include <string.h>

#include "esp_check.h"
#include "esp_event.h"
#include "esp_log.h"
#include "esp_netif.h"
#include "esp_wifi.h"
#include "freertos/FreeRTOS.h"
#include "freertos/event_groups.h"
#include "freertos/task.h"
#include "nvs.h"
#include "soak.h"
#include "secrets.h"

static const char *TAG = "wifi";

static EventGroupHandle_t s_events;
static esp_netif_t *s_netif;
static volatile bool s_connected;
static int s_retries;

#define WIFI_CONNECTED_BIT BIT0
#define WIFI_FAIL_BIT BIT1
#define WIFI_MAX_RETRIES 12

static void set_field(char *dst, size_t dst_len, const char *src) {
    if (dst_len == 0) {
        return;
    }
    const size_t n = strnlen(src, dst_len - 1);
    memcpy(dst, src, n);
    dst[n] = '\0';
}

static bool load_nvs_credentials(char *ssid, size_t ssid_len, char *password,
                                 size_t password_len) {
    nvs_handle_t handle;
    esp_err_t err = nvs_open("wifi", NVS_READONLY, &handle);
    if (err != ESP_OK) {
        ESP_LOGW(TAG, "no wifi NVS namespace: %s", esp_err_to_name(err));
        return false;
    }

    size_t len = ssid_len;
    err = nvs_get_str(handle, "ssid", ssid, &len);
    if (err != ESP_OK || ssid[0] == '\0') {
        ESP_LOGW(TAG, "no wifi ssid in NVS: %s", esp_err_to_name(err));
        nvs_close(handle);
        return false;
    }

    len = password_len;
    err = nvs_get_str(handle, "password", password, &len);
    if (err != ESP_OK) {
        ESP_LOGW(TAG, "no wifi password in NVS: %s", esp_err_to_name(err));
        password[0] = '\0';
    }
    nvs_close(handle);
    return true;
}

static void event_handler(void *arg, esp_event_base_t base, int32_t id,
                          void *data) {
    (void)arg;
    (void)data;

    if (base == WIFI_EVENT && id == WIFI_EVENT_STA_START) {
        ESP_LOGI(TAG, "station started, connecting");
        esp_wifi_connect();
    } else if (base == WIFI_EVENT && id == WIFI_EVENT_STA_DISCONNECTED) {
        s_connected = false;
        if (s_retries < WIFI_MAX_RETRIES) {
            s_retries++;
            ESP_LOGW(TAG, "disconnected; retry %d/%d", s_retries,
                     WIFI_MAX_RETRIES);
            esp_wifi_connect();
        } else {
            ESP_LOGW(TAG, "still disconnected; retrying in 5 s");
            vTaskDelay(pdMS_TO_TICKS(5000));
            s_retries = 0;
            esp_wifi_connect();
        }
    } else if (base == IP_EVENT && id == IP_EVENT_STA_GOT_IP) {
        const ip_event_got_ip_t *event = (const ip_event_got_ip_t *)data;
        ESP_LOGI(TAG, "got IPv4 " IPSTR, IP2STR(&event->ip_info.ip));
        s_retries = 0;
        s_connected = true;
        soak_note_wifi_connect();
        xEventGroupSetBits(s_events, WIFI_CONNECTED_BIT);
    }
}

esp_err_t wifi_connect(void) {
    char ssid[33] = {0};
    char password[65] = {0};

    bool have_credentials =
        load_nvs_credentials(ssid, sizeof(ssid), password, sizeof(password));
#if defined(WIFI_SSID) && defined(WIFI_PASS)
    if (!have_credentials) {
        set_field(ssid, sizeof(ssid), WIFI_SSID);
        set_field(password, sizeof(password), WIFI_PASS);
        have_credentials = true;
        ESP_LOGI(TAG, "using compile-time wifi credentials");
    }
#endif
    if (!have_credentials) {
        ESP_LOGE(TAG, "no wifi credentials available");
        return ESP_ERR_NOT_FOUND;
    }

    s_events = xEventGroupCreate();
    if (s_events == NULL) {
        return ESP_ERR_NO_MEM;
    }

    ESP_RETURN_ON_ERROR(esp_netif_init(), TAG, "esp_netif_init");
    ESP_RETURN_ON_ERROR(esp_event_loop_create_default(), TAG,
                        "esp_event_loop_create_default");
    s_netif = esp_netif_create_default_wifi_sta();
    if (s_netif == NULL) {
        return ESP_ERR_NO_MEM;
    }

    wifi_init_config_t init_cfg = WIFI_INIT_CONFIG_DEFAULT();
    ESP_RETURN_ON_ERROR(esp_wifi_init(&init_cfg), TAG, "esp_wifi_init");
    // Keep the stock NVS credentials untouched; our fallback is read-only.
    ESP_RETURN_ON_ERROR(esp_wifi_set_storage(WIFI_STORAGE_RAM), TAG,
                        "esp_wifi_set_storage");
    ESP_RETURN_ON_ERROR(esp_event_handler_register(WIFI_EVENT, ESP_EVENT_ANY_ID,
                                                   &event_handler, NULL),
                        TAG, "register wifi events");
    ESP_RETURN_ON_ERROR(esp_event_handler_register(IP_EVENT,
                                                   IP_EVENT_STA_GOT_IP,
                                                   &event_handler, NULL),
                        TAG, "register ip events");

    wifi_config_t cfg = {0};
    set_field((char *)cfg.sta.ssid, sizeof(cfg.sta.ssid), ssid);
    set_field((char *)cfg.sta.password, sizeof(cfg.sta.password), password);
    cfg.sta.threshold.authmode = WIFI_AUTH_WPA2_PSK;

    ESP_LOGI(TAG, "connecting to SSID %s", ssid);
    ESP_RETURN_ON_ERROR(esp_wifi_set_mode(WIFI_MODE_STA), TAG,
                        "esp_wifi_set_mode");
    ESP_RETURN_ON_ERROR(esp_wifi_set_config(WIFI_IF_STA, &cfg), TAG,
                        "esp_wifi_set_config");
    ESP_RETURN_ON_ERROR(esp_wifi_start(), TAG, "esp_wifi_start");
    ESP_ERROR_CHECK_WITHOUT_ABORT(esp_wifi_set_ps(WIFI_PS_NONE));

    EventBits_t bits = xEventGroupWaitBits(
        s_events, WIFI_CONNECTED_BIT | WIFI_FAIL_BIT, pdFALSE, pdFALSE,
        pdMS_TO_TICKS(20000));
    if (bits & WIFI_CONNECTED_BIT) {
        return ESP_OK;
    }
    ESP_LOGE(TAG, "wifi connection failed");
    return ESP_ERR_TIMEOUT;
}

bool wifi_is_connected(void) { return s_connected; }
