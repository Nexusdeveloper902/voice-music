#pragma once

#include "driver/gpio.h"

// XH-S3E-AI V1.0 / ESP32-S3-N16R8.
// Pin map verified from the stock XiaoZhi bread-compact-wifi board config.
#define BOARD_MIC_WS_GPIO       GPIO_NUM_4
#define BOARD_MIC_SCK_GPIO      GPIO_NUM_5
#define BOARD_MIC_DIN_GPIO      GPIO_NUM_6

#define BOARD_SPK_DOUT_GPIO     GPIO_NUM_7
#define BOARD_SPK_BCLK_GPIO     GPIO_NUM_15
#define BOARD_SPK_LRCK_GPIO     GPIO_NUM_16

#define BOARD_OLED_SDA_GPIO     GPIO_NUM_41
#define BOARD_OLED_SCL_GPIO     GPIO_NUM_42
#define BOARD_OLED_I2C_ADDR     0x3C

#define BOARD_BOOT_GPIO         GPIO_NUM_0
#define BOARD_VOL_UP_GPIO       GPIO_NUM_40
#define BOARD_VOL_DOWN_GPIO     GPIO_NUM_39
#define BOARD_TOUCH_GPIO        GPIO_NUM_47
#define BOARD_LED_GPIO          GPIO_NUM_48

#define BOARD_AUDIO_INPUT_RATE  16000
#define BOARD_AUDIO_OUTPUT_RATE 16000
