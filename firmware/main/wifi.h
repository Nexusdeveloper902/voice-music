#pragma once

#include <stdbool.h>

#include "esp_err.h"

// Connect to the configured station network. Credentials are read from the
// existing "wifi" NVS namespace (the stock firmware used keys "ssid" and
// "password") or, if present, the compile-time WIFI_SSID/WIFI_PASS fallback.
esp_err_t wifi_connect(void);
bool wifi_is_connected(void);
