#pragma once

#include <stdbool.h>
#include <stddef.h>
#include <stdint.h>

#include "esp_err.h"

#ifdef __cplusplus
extern "C" {
#endif

// Starts the continuous microWakeWord feature/inference task. The audio task
// feeds 20 ms frames with wakeword_feed(); detections are delivered through
// voice_session_notify_wake().
esp_err_t wakeword_start(void);
void wakeword_feed(const int16_t *samples, size_t count);
void wakeword_set_enabled(bool enabled);
bool wakeword_is_enabled(void);

#ifdef __cplusplus
}
#endif
