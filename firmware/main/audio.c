#include "audio.h"

#include <math.h>
#include <stdint.h>

#include "board_xh_s3e_ai.h"
#include "driver/i2s_std.h"
#include "esp_check.h"
#include "esp_log.h"
#include "freertos/FreeRTOS.h"
#include "freertos/task.h"
#include "soc/soc_caps.h"

static const char *TAG = "audio";

static i2s_chan_handle_t s_rx = NULL;
static i2s_chan_handle_t s_tx = NULL;
static volatile bool s_streaming;
static bool s_amp_ready;
static audio_frame_cb_t s_frame_cb;

// The stock board codec uses 32-bit I2S slots even though the application
// samples are s16. The microphone data is left-aligned; shift it down before
// converting to s16, and shift s16 up before writing to the speaker.
static i2s_std_config_t make_std_config(uint32_t sample_rate, gpio_num_t bclk,
                                        gpio_num_t ws, gpio_num_t dout,
                                        gpio_num_t din) {
    i2s_std_config_t cfg = {
        .clk_cfg =
            {
                .sample_rate_hz = sample_rate,
                .clk_src = I2S_CLK_SRC_DEFAULT,
#if SOC_I2S_HW_VERSION_2
                .ext_clk_freq_hz = 0,
#endif
                .mclk_multiple = I2S_MCLK_MULTIPLE_256,
            },
        .slot_cfg =
            {
                .data_bit_width = I2S_DATA_BIT_WIDTH_32BIT,
                .slot_bit_width = I2S_SLOT_BIT_WIDTH_AUTO,
                .slot_mode = I2S_SLOT_MODE_MONO,
                .slot_mask = I2S_STD_SLOT_LEFT,
                .ws_width = I2S_DATA_BIT_WIDTH_32BIT,
                .ws_pol = false,
                .bit_shift = true,
#if SOC_I2S_HW_VERSION_2
                .left_align = true,
                .big_endian = false,
                .bit_order_lsb = false,
#endif
            },
        .gpio_cfg =
            {
                .mclk = I2S_GPIO_UNUSED,
                .bclk = bclk,
                .ws = ws,
                .dout = dout,
                .din = din,
                .invert_flags =
                    {
                        .mclk_inv = false,
                        .bclk_inv = false,
                        .ws_inv = false,
                    },
            },
    };
    return cfg;
}

static esp_err_t init_rx(void) {
    i2s_chan_config_t chan_cfg =
        I2S_CHANNEL_DEFAULT_CONFIG(I2S_NUM_1, I2S_ROLE_MASTER);
    ESP_RETURN_ON_ERROR(i2s_new_channel(&chan_cfg, NULL, &s_rx), TAG,
                        "i2s_new_channel rx");

    i2s_std_config_t std_cfg = make_std_config(
        BOARD_AUDIO_INPUT_RATE, BOARD_MIC_SCK_GPIO, BOARD_MIC_WS_GPIO,
        I2S_GPIO_UNUSED, BOARD_MIC_DIN_GPIO);
    ESP_RETURN_ON_ERROR(i2s_channel_init_std_mode(s_rx, &std_cfg), TAG,
                        "i2s_channel_init_std_mode rx");
    return i2s_channel_enable(s_rx);
}

static esp_err_t init_tx(void) {
    i2s_chan_config_t chan_cfg =
        I2S_CHANNEL_DEFAULT_CONFIG(I2S_NUM_0, I2S_ROLE_MASTER);
    ESP_RETURN_ON_ERROR(i2s_new_channel(&chan_cfg, &s_tx, NULL), TAG,
                        "i2s_new_channel tx");

    i2s_std_config_t std_cfg = make_std_config(
        BOARD_AUDIO_OUTPUT_RATE, BOARD_SPK_BCLK_GPIO, BOARD_SPK_LRCK_GPIO,
        BOARD_SPK_DOUT_GPIO, I2S_GPIO_UNUSED);
    ESP_RETURN_ON_ERROR(i2s_channel_init_std_mode(s_tx, &std_cfg), TAG,
                        "i2s_channel_init_std_mode tx");
    // Keep TX disabled while idle. An enabled TX with no DMA data underruns,
    // and the NS4168 turns that into audible hiss.
    return ESP_OK;
}

void audio_amp_shutdown(void) {
    if (!s_amp_ready) {
        gpio_config_t cfg = {
            .pin_bit_mask = (1ULL << BOARD_AMP_EN_GPIO),
            .mode = GPIO_MODE_OUTPUT,
            .pull_up_en = GPIO_PULLUP_DISABLE,
            .pull_down_en = GPIO_PULLDOWN_DISABLE,
            .intr_type = GPIO_INTR_DISABLE,
        };
        if (gpio_config(&cfg) != ESP_OK) {
            ESP_LOGW(TAG, "amp GPIO config failed");
            return;
        }
        s_amp_ready = true;
    }
    gpio_set_level(BOARD_AMP_EN_GPIO, 0);
}

esp_err_t audio_init(void) {
    // Mute the class-D amplifier first; an enabled amp with no I2S clock is
    // audible as hiss.
    audio_amp_shutdown();
    ESP_RETURN_ON_ERROR(init_rx(), TAG, "init rx");
    ESP_RETURN_ON_ERROR(init_tx(), TAG, "init tx");
    ESP_LOGI(TAG, "I2S mic and speaker initialized (32-bit slots)");
    return ESP_OK;
}

void audio_play_beep(void) {
    if (s_tx == NULL) {
        return;
    }
    enum { SAMPLES = 3200 }; // 200 ms at 16 kHz
    static int32_t samples[SAMPLES];
    const double two_pi = 6.283185307179586;
    for (int i = 0; i < SAMPLES; i++) {
        const int16_t value =
            (int16_t)(sin(two_pi * 440.0 * i / BOARD_AUDIO_OUTPUT_RATE) * 3000.0);
        samples[i] = (int32_t)value * 65536;
    }

    audio_amp_shutdown();
    gpio_set_level(BOARD_AMP_EN_GPIO, 1);
    vTaskDelay(pdMS_TO_TICKS(10));
    esp_err_t err = i2s_channel_enable(s_tx);
    if (err != ESP_OK) {
        ESP_LOGW(TAG, "beep enable failed: %s", esp_err_to_name(err));
        audio_amp_shutdown();
        return;
    }
    size_t written = 0;
    err = i2s_channel_write(s_tx, samples, sizeof(samples), &written,
                            pdMS_TO_TICKS(1000));
    if (err != ESP_OK) {
        ESP_LOGW(TAG, "beep write failed: %s", esp_err_to_name(err));
    }
    // Let the short chime drain, then stop the clock so the amplifier cannot
    // amplify an underrun.
    vTaskDelay(pdMS_TO_TICKS(250));
    err = i2s_channel_disable(s_tx);
    if (err != ESP_OK) {
        ESP_LOGW(TAG, "beep disable failed: %s", esp_err_to_name(err));
    }
    audio_amp_shutdown();
}

static void mic_task(void *arg) {
    (void)arg;
    int32_t frame32[320]; // 20 ms at 16 kHz
    int16_t frame16[320];
    int frames = 0;
    int64_t sum = 0;
    int64_t sum_sq = 0;
    int count = 0;
    int min_sample = 32767;
    int max_sample = -32768;

    while (true) {
        size_t bytes_read = 0;
        esp_err_t err =
            i2s_channel_read(s_rx, frame32, sizeof(frame32), &bytes_read,
                             pdMS_TO_TICKS(1000));
        if (err != ESP_OK || bytes_read == 0) {
            ESP_LOGW(TAG, "mic read failed: %s", esp_err_to_name(err));
            vTaskDelay(pdMS_TO_TICKS(100));
            continue;
        }
        const int samples = bytes_read / sizeof(int32_t);
        int64_t frame_sum = 0;
        for (int i = 0; i < samples; i++) {
            int32_t value = frame32[i] >> 12;
            if (value > INT16_MAX) {
                value = INT16_MAX;
            } else if (value < INT16_MIN) {
                value = INT16_MIN;
            }
            frame16[i] = (int16_t)value;
            frame_sum += value;
        }
        // The codec has a large DC offset. Remove the per-frame mean before
        // sending to ASR; speech stays centered and the ASR input is cleaner.
        const int16_t dc = samples > 0 ? (int16_t)(frame_sum / samples) : 0;
        for (int i = 0; i < samples; i++) {
            int sample = (int)frame16[i] - dc;
            if (sample > INT16_MAX) {
                sample = INT16_MAX;
            } else if (sample < INT16_MIN) {
                sample = INT16_MIN;
            }
            frame16[i] = (int16_t)sample;
            sum += sample;
            sum_sq += (int32_t)sample * sample;
            if (sample < min_sample) {
                min_sample = sample;
            }
            if (sample > max_sample) {
                max_sample = sample;
            }
            count++;
        }

        if (s_streaming && s_frame_cb != NULL && samples > 0) {
            s_frame_cb(frame16, (size_t)samples);
        }

        frames++;
        if (frames % 50 == 0 && count > 0) {
            const double mean = (double)sum / count;
            const double variance = (double)sum_sq / count - mean * mean;
            const int ac_rms = (int)sqrt(variance > 0.0 ? variance : 0.0);
            ESP_LOGI(TAG, "mic dc=%d ac_rms=%d min=%d max=%d samples=%d",
                     (int)mean, ac_rms, min_sample, max_sample, count);
            sum = 0;
            sum_sq = 0;
            count = 0;
            min_sample = 32767;
            max_sample = -32768;
        }
    }
}

void audio_start_mic_task(void) {
    xTaskCreate(mic_task, "mic_task", 4096, NULL, 5, NULL);
}

void audio_set_frame_callback(audio_frame_cb_t callback) {
    s_frame_cb = callback;
}

void audio_set_streaming(bool enabled) { s_streaming = enabled; }

bool audio_is_streaming(void) { return s_streaming; }
