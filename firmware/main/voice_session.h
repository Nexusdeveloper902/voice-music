#pragma once

#include <stdbool.h>

#include "esp_err.h"

#ifdef __cplusplus
extern "C" {
#endif

bool voice_session_restore_sleep_state(void);
esp_err_t voice_session_start(void);
void voice_session_notify_wake(void);
void voice_session_followup_start(uint32_t duration_ms);
void voice_session_followup_end(void);

#ifdef __cplusplus
}
#endif
