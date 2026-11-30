#pragma once

// Copy to secrets.h and fill in local values. secrets.h is git-ignored.
#define DEVICE_ID "esp32-s3-device-id"
#define DEVICE_PSK "replace-with-the-hex-psk-from-the-daemon"
#define DAEMON_WS_URI "ws://192.0.2.10:8765/"

// Optional: if the stock "wifi" NVS namespace is unavailable, define these.
// #define WIFI_SSID "your-ssid"
// #define WIFI_PASS "your-password"
