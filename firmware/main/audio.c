#include "audio.h"

#include <math.h>
#include <stdint.h>
#include <string.h>

#include "board_xh_s3e_ai.h"
#include "driver/i2s_std.h"
#include "esp_check.h"
#include "esp_heap_caps.h"
#include "esp_log.h"
#include "freertos/FreeRTOS.h"
#include "freertos/semphr.h"
#include "freertos/task.h"
#include "soc/soc_caps.h"
#include "wakeword.h"

static const char *TAG = "audio";

static i2s_chan_handle_t s_rx = NULL;
static i2s_chan_handle_t s_tx = NULL;
static volatile bool s_streaming;
static bool s_amp_ready;
static audio_frame_cb_t s_frame_cb;
static audio_vad_cb_t s_vad_cb;

#define FRAME_SAMPLES 320
#define PREROLL_FRAMES 50 // 1 s
#define VAD_ON_RMS 700
#define VAD_OFF_RMS 600
#define VAD_ON_FRAMES 3
#define VAD_OFF_FRAMES 25

static int16_t s_preroll[PREROLL_FRAMES][FRAME_SAMPLES];
static volatile int s_preroll_head;
static volatile int s_preroll_count;
static volatile bool s_preroll_pending;
static volatile bool s_vad_speech;
static int s_vad_speech_frames;
static int s_vad_silence_frames;
static volatile uint8_t s_mic_level;
static int s_mic_level_filtered;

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

// TTS is buffered: the WebSocket task only appends, and a dedicated task
// drains at the I2S rate. This absorbs network jitter (the docs require a
// 200-500 ms device buffer).
#define TTS_RATE_MAX 24000
#define TTS_RING_SAMPLES (TTS_RATE_MAX * 2) // 2 s
#define TTS_PREBUFFER_SAMPLES (TTS_RATE_MAX / 5) // 200 ms
#define TTS_CHUNK 480

static int16_t *s_tts_ring;
static size_t s_tts_head;
static size_t s_tts_tail;
static size_t s_tts_count;
static SemaphoreHandle_t s_tts_lock;
static TaskHandle_t s_tts_task;
static audio_tts_done_cb_t s_tts_done_cb;
static volatile bool s_tts_active;
static volatile bool s_tts_end;
static volatile bool s_tts_abort;

static void tts_write_i2s(const int16_t *pcm, size_t count) {
    static int32_t samples[TTS_CHUNK];
    for (size_t i = 0; i < count; i++) {
        samples[i] = (int32_t)pcm[i] * 65536;
    }
    size_t written = 0;
    esp_err_t err = i2s_channel_write(s_tx, samples, count * sizeof(int32_t),
                                      &written, pdMS_TO_TICKS(1000));
    if (err != ESP_OK && err != ESP_ERR_TIMEOUT) {
        ESP_LOGW(TAG, "tts write failed: %s", esp_err_to_name(err));
    }
}

static size_t tts_pop(int16_t *out, size_t want) {
    if (s_tts_lock == NULL ||
        xSemaphoreTake(s_tts_lock, pdMS_TO_TICKS(50)) != pdTRUE) {
        return 0;
    }
    size_t n = s_tts_count < want ? s_tts_count : want;
    for (size_t i = 0; i < n; i++) {
        out[i] = s_tts_ring[s_tts_tail];
        s_tts_tail = (s_tts_tail + 1) % TTS_RING_SAMPLES;
    }
    s_tts_count -= n;
    xSemaphoreGive(s_tts_lock);
    return n;
}

static void tts_task(void *arg) {
    (void)arg;
    int16_t chunk[TTS_CHUNK];
    while (true) {
        ulTaskNotifyTake(pdTRUE, portMAX_DELAY);
        if (!s_tts_active) {
            continue;
        }
        // Wait for a 200 ms cushion before starting the I2S clock drain.
        while (s_tts_active && !s_tts_end &&
               s_tts_count < TTS_PREBUFFER_SAMPLES) {
            vTaskDelay(pdMS_TO_TICKS(5));
        }
        while (s_tts_active) {
            size_t n = tts_pop(chunk, TTS_CHUNK);
            if (n == 0) {
                if (s_tts_end) {
                    break;
                }
                // Underrun mid-reply: keep the clock fed with silence.
                memset(chunk, 0, sizeof(chunk));
                n = TTS_CHUNK;
            }
            tts_write_i2s(chunk, n);
        }
        vTaskDelay(pdMS_TO_TICKS(60));
        i2s_channel_disable(s_tx);
        audio_amp_shutdown();
        i2s_std_clk_config_t clk =
            I2S_STD_CLK_DEFAULT_CONFIG(BOARD_AUDIO_OUTPUT_RATE);
        i2s_channel_reconfig_std_clock(s_tx, &clk);
        s_tts_active = false;
        ESP_LOGI(TAG, "tts playback finished");
        if (s_tts_done_cb != NULL && !s_tts_abort) {
            s_tts_done_cb();
        }
        s_tts_abort = false;
    }
}

bool audio_tts_active(void) { return s_tts_active; }

void audio_tts_set_done_callback(audio_tts_done_cb_t callback) {
    s_tts_done_cb = callback;
}

esp_err_t audio_tts_start(uint32_t sample_rate) {
    if (s_tx == NULL) {
        return ESP_ERR_INVALID_STATE;
    }
    if (s_tts_ring == NULL) {
        s_tts_ring = heap_caps_malloc(TTS_RING_SAMPLES * sizeof(int16_t),
                                      MALLOC_CAP_SPIRAM);
        if (s_tts_ring == NULL) {
            ESP_LOGE(TAG, "tts ring allocation failed");
            return ESP_ERR_NO_MEM;
        }
    }
    if (s_tts_lock == NULL) {
        s_tts_lock = xSemaphoreCreateMutex();
        if (s_tts_lock == NULL) {
            return ESP_ERR_NO_MEM;
        }
    }
    if (s_tts_task == NULL &&
        xTaskCreate(tts_task, "tts", 6144, NULL, 5, &s_tts_task) != pdPASS) {
        return ESP_ERR_NO_MEM;
    }
    if (s_tts_active) {
        return ESP_OK;
    }
    audio_amp_shutdown();
    i2s_std_clk_config_t clk = I2S_STD_CLK_DEFAULT_CONFIG(sample_rate);
    esp_err_t err = i2s_channel_reconfig_std_clock(s_tx, &clk);
    if (err != ESP_OK) {
        ESP_LOGW(TAG, "tts clock reconfig failed: %s", esp_err_to_name(err));
        return err;
    }
    gpio_set_level(BOARD_AMP_EN_GPIO, 1);
    vTaskDelay(pdMS_TO_TICKS(10));
    err = i2s_channel_enable(s_tx);
    if (err != ESP_OK) {
        ESP_LOGW(TAG, "tts enable failed: %s", esp_err_to_name(err));
        audio_amp_shutdown();
        return err;
    }
    s_tts_head = 0;
    s_tts_tail = 0;
    s_tts_count = 0;
    s_tts_end = false;
    s_tts_abort = false;
    s_tts_active = true;
    xTaskNotifyGive(s_tts_task);
    ESP_LOGI(TAG, "tts playback started at %lu Hz", (unsigned long)sample_rate);
    return ESP_OK;
}

esp_err_t audio_tts_write(const int16_t *pcm, size_t count) {
    if (!s_tts_active || s_tts_lock == NULL || pcm == NULL || count == 0) {
        return ESP_ERR_INVALID_STATE;
    }
    if (xSemaphoreTake(s_tts_lock, pdMS_TO_TICKS(100)) != pdTRUE) {
        return ESP_ERR_TIMEOUT;
    }
    size_t free = TTS_RING_SAMPLES - s_tts_count;
    size_t n = count < free ? count : free;
    for (size_t i = 0; i < n; i++) {
        s_tts_ring[s_tts_head] = pcm[i];
        s_tts_head = (s_tts_head + 1) % TTS_RING_SAMPLES;
    }
    s_tts_count += n;
    xSemaphoreGive(s_tts_lock);
    if (n < count) {
        ESP_LOGW(TAG, "tts ring full; dropped %lu samples",
                 (unsigned long)(count - n));
    }
    if (s_tts_task != NULL) {
        xTaskNotifyGive(s_tts_task);
    }
    return n == count ? ESP_OK : ESP_ERR_NO_MEM;
}

void audio_tts_end(void) {
    s_tts_end = true;
    if (s_tts_task != NULL) {
        xTaskNotifyGive(s_tts_task);
    }
}

void audio_tts_stop(void) {
    if (!s_tts_active) {
        return;
    }
    s_tts_abort = true;
    s_tts_active = false;
    if (s_tts_lock != NULL &&
        xSemaphoreTake(s_tts_lock, pdMS_TO_TICKS(50)) == pdTRUE) {
        s_tts_count = 0;
        xSemaphoreGive(s_tts_lock);
    }
    if (s_tts_task != NULL) {
        xTaskNotifyGive(s_tts_task);
    }
    ESP_LOGI(TAG, "tts playback stopped");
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

/// Two short tones: rising for voice on, falling for voice off.  This is a
/// local chime, so it still works when the TTS model server is stopped.
void audio_play_chime(bool engaged) {
    if (s_tx == NULL) {
        return;
    }
    enum { SAMPLES = 3200, SEG1 = 1440, GAP = 160 };
    static int32_t samples[SAMPLES];
    const double two_pi = 6.283185307179586;
    const double f1 = engaged ? 660.0 : 880.0;
    const double f2 = engaged ? 880.0 : 660.0;

    for (int i = 0; i < SAMPLES; i++) {
        double value = 0.0;
        if (i < SEG1) {
            const double ramp = i < 80 ? i / 80.0
                                       : (SEG1 - i < 80 ? (SEG1 - i) / 80.0 : 1.0);
            value = sin(two_pi * f1 * i / BOARD_AUDIO_OUTPUT_RATE) * ramp;
        } else if (i >= SEG1 + GAP) {
            const int pos = i - (SEG1 + GAP);
            const int len = SAMPLES - (SEG1 + GAP);
            const double ramp = pos < 80 ? pos / 80.0
                                         : (len - pos < 80 ? (len - pos) / 80.0 : 1.0);
            value = sin(two_pi * f2 * pos / BOARD_AUDIO_OUTPUT_RATE) * ramp;
        }
        samples[i] = (int32_t)(value * 3000.0) * 65536;
    }

    audio_amp_shutdown();
    gpio_set_level(BOARD_AMP_EN_GPIO, 1);
    vTaskDelay(pdMS_TO_TICKS(10));
    esp_err_t err = i2s_channel_enable(s_tx);
    if (err != ESP_OK) {
        ESP_LOGW(TAG, "chime enable failed: %s", esp_err_to_name(err));
        audio_amp_shutdown();
        return;
    }
    size_t written = 0;
    err = i2s_channel_write(s_tx, samples, sizeof(samples), &written,
                            pdMS_TO_TICKS(1000));
    if (err != ESP_OK) {
        ESP_LOGW(TAG, "chime write failed: %s", esp_err_to_name(err));
    }
    vTaskDelay(pdMS_TO_TICKS(250));
    err = i2s_channel_disable(s_tx);
    if (err != ESP_OK) {
        ESP_LOGW(TAG, "chime disable failed: %s", esp_err_to_name(err));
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
        int64_t frame_sq = 0;
        for (int i = 0; i < samples; i++) {
            int sample = (int)frame16[i] - dc;
            if (sample > INT16_MAX) {
                sample = INT16_MAX;
            } else if (sample < INT16_MIN) {
                sample = INT16_MIN;
            }
            frame16[i] = (int16_t)sample;
            frame_sq += (int64_t)sample * sample;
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
        const int frame_rms =
            samples > 0 ? (int)sqrt((double)frame_sq / samples) : 0;

        // Map RMS to a smoothed 0..100 level for the listening meter. Speech
        // typically lands around -35..-20 dBFS; the useful range is -60..0.
        const double dbfs =
            frame_rms > 0 ? 20.0 * log10((double)frame_rms / 32768.0) : -96.0;
        int target = (int)((dbfs + 60.0) * 100.0 / 60.0);
        if (target < 0) {
            target = 0;
        } else if (target > 100) {
            target = 100;
        }
        const int response = target > s_mic_level_filtered ? 65 : 12;
        s_mic_level_filtered +=
            (target - s_mic_level_filtered) * response / 100;
        s_mic_level = (uint8_t)s_mic_level_filtered;

        // Keep a rolling half-second of audio. A PTT press or a wake-word
        // detection can then prepend the audio that preceded the trigger.
        {
            const int slot = s_preroll_head;
            const int copy = samples < FRAME_SAMPLES ? samples : FRAME_SAMPLES;
            memcpy(s_preroll[slot], frame16, (size_t)copy * sizeof(int16_t));
            if (copy < FRAME_SAMPLES) {
                memset(s_preroll[slot] + copy, 0,
                       (size_t)(FRAME_SAMPLES - copy) * sizeof(int16_t));
            }
            s_preroll_head = (slot + 1) % PREROLL_FRAMES;
            if (s_preroll_count < PREROLL_FRAMES) {
                s_preroll_count++;
            }
        }

        // Feed the wake-word frontend even while idle. It drops frames when
        // disabled during an active utterance.
        wakeword_feed(frame16, (size_t)samples);

        // Simple energy VAD. It is intentionally conservative; the wake-word
        // path uses the same state to close an utterance after silence.
        if (!s_vad_speech) {
            if (frame_rms >= VAD_ON_RMS) {
                if (++s_vad_speech_frames >= VAD_ON_FRAMES) {
                    s_vad_speech = true;
                    s_vad_silence_frames = 0;
                    if (s_vad_cb != NULL) {
                        s_vad_cb(true);
                    }
                }
            } else {
                s_vad_speech_frames = 0;
            }
        } else {
            if (frame_rms < VAD_OFF_RMS) {
                if (++s_vad_silence_frames >= VAD_OFF_FRAMES) {
                    s_vad_speech = false;
                    s_vad_speech_frames = 0;
                    if (s_vad_cb != NULL) {
                        s_vad_cb(false);
                    }
                }
            } else {
                s_vad_silence_frames = 0;
            }
        }

        if (s_streaming && s_frame_cb != NULL && samples > 0) {
            if (s_preroll_pending) {
                s_preroll_pending = false;
                const int total = s_preroll_count;
                const int start =
                    (s_preroll_head - total + PREROLL_FRAMES) % PREROLL_FRAMES;
                for (int i = 0; i < total; i++) {
                    const int index = (start + i) % PREROLL_FRAMES;
                    s_frame_cb(s_preroll[index], FRAME_SAMPLES,
                               AUDIO_FRAME_FLAG_PREROLL);
                }
            } else {
                s_frame_cb(frame16, (size_t)samples, 0);
            }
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
    xTaskCreate(mic_task, "mic_task", 8192, NULL, 5, NULL);
}

void audio_set_frame_callback(audio_frame_cb_t callback) {
    s_frame_cb = callback;
}

void audio_set_vad_callback(audio_vad_cb_t callback) {
    s_vad_cb = callback;
}

void audio_set_streaming(bool enabled) {
    if (enabled && !s_streaming) {
        s_preroll_pending = true;
    } else if (!enabled) {
        s_preroll_pending = false;
    }
    s_streaming = enabled;
}

bool audio_is_streaming(void) { return s_streaming; }

uint32_t audio_preroll_ms(void) {
    return (uint32_t)PREROLL_FRAMES * 20;
}

bool audio_vad_speech(void) { return s_vad_speech; }

uint8_t audio_mic_level(void) { return s_mic_level; }

/// True when the last pre-roll second contains sustained speech. Used to
/// reject a wake-word hit caused by a short click/breath in the silence just
/// before a command.
bool audio_preroll_has_speech(int min_frames) {
    const int total = s_preroll_count;
    if (total <= 0 || min_frames <= 0) {
        return false;
    }
    const int start = (s_preroll_head - total + PREROLL_FRAMES) % PREROLL_FRAMES;
    int speech_frames = 0;
    for (int i = 0; i < total; i++) {
        const int16_t *frame = s_preroll[(start + i) % PREROLL_FRAMES];
        int64_t sum = 0;
        for (int j = 0; j < FRAME_SAMPLES; j++) {
            const int32_t value = frame[j];
            sum += value * value;
        }
        const double rms = sqrt((double)sum / FRAME_SAMPLES);
        if (rms >= VAD_ON_RMS) {
            speech_frames++;
        }
    }
    return speech_frames >= min_frames;
}
