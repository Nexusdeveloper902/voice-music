#pragma once

#include "esp_err.h"

#ifdef __cplusplus
extern "C" {
#endif

esp_err_t voice_session_start(void);
void voice_session_notify_wake(void);

#ifdef __cplusplus
}
#endif
