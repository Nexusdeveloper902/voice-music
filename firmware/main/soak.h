#pragma once

#include <stddef.h>
#include <stdint.h>

#ifdef __cplusplus
extern "C" {
#endif

/// Initialize persistent soak counters. Call after nvs_flash_init().
void soak_init(void);

/// Record a successful Wi-Fi IP acquisition (includes the first connection).
void soak_note_wifi_connect(void);

/// Record a successful daemon authentication/WebSocket connection.
void soak_note_ws_connect(void);

/// Record a wake-word detection that passed the pre-roll gate.
void soak_note_wake(void);

/// Update min-free-heap and max-uptime; call about once per second.
void soak_tick(void);

/// Write the counters as a JSON object (for the daemon's `diag` message).
void soak_report_json(char *out, size_t out_len);

#ifdef __cplusplus
}
#endif
