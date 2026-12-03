#include "wakeword.h"

#include <cstring>
#include <new>

#include "esp_log.h"
#include "freertos/FreeRTOS.h"
#include "freertos/queue.h"
#include "freertos/task.h"
#include "micro_features_generator.h"
#include "tensorflow/lite/micro/micro_allocator.h"
#include "tensorflow/lite/micro/micro_interpreter.h"
#include "tensorflow/lite/micro/micro_mutable_op_resolver.h"
#include "tensorflow/lite/micro/micro_resource_variable.h"
#include "audio.h"
#include "soak.h"
#include "voice_session.h"

extern "C" const uint8_t wake_model_tflite_start[]
    asm("_binary_wake_model_tflite_start");
extern "C" const uint8_t wake_model_tflite_end[]
    asm("_binary_wake_model_tflite_end");

static const char *TAG = "wakeword";

// Values come from the wake model manifest. They must be updated together with
// firmware/main/models/wake_model.tflite.
static constexpr uint8_t kProbabilityCutoff = 235; // 0.92 * 255; VoxCPM/Piper/device model
static constexpr size_t kSlidingWindow = 5;
static constexpr size_t kTensorArenaSize = 32768;
static constexpr size_t kVariableArenaSize = 1024;
static constexpr int kFrameSamples = 320;
static constexpr int kWindowSamples = 480; // 30 ms
static constexpr int kFeatureSamples = 160; // 10 ms
static constexpr int kMinSlicesBeforeDetection = 100;

static QueueHandle_t s_queue;
static volatile bool s_enabled = true;
static volatile bool s_started;

static tflite::MicroInterpreter *s_interpreter;
alignas(16) static uint8_t s_tensor_arena[kTensorArenaSize];
alignas(16) static uint8_t s_variable_arena[kVariableArenaSize];
static uint8_t s_probabilities[kSlidingWindow];
static size_t s_probability_index;
static uint8_t s_stride_step;
static uint32_t s_feature_count;
static uint32_t s_inference_count;
static uint32_t s_cooldown_features;

static bool register_ops(tflite::MicroMutableOpResolver<24> &resolver) {
    if (resolver.AddCallOnce() != kTfLiteOk) return false;
    if (resolver.AddVarHandle() != kTfLiteOk) return false;
    if (resolver.AddReshape() != kTfLiteOk) return false;
    if (resolver.AddReadVariable() != kTfLiteOk) return false;
    if (resolver.AddStridedSlice() != kTfLiteOk) return false;
    if (resolver.AddConcatenation() != kTfLiteOk) return false;
    if (resolver.AddAssignVariable() != kTfLiteOk) return false;
    if (resolver.AddConv2D() != kTfLiteOk) return false;
    if (resolver.AddMul() != kTfLiteOk) return false;
    if (resolver.AddAdd() != kTfLiteOk) return false;
    if (resolver.AddMean() != kTfLiteOk) return false;
    if (resolver.AddFullyConnected() != kTfLiteOk) return false;
    if (resolver.AddLogistic() != kTfLiteOk) return false;
    if (resolver.AddQuantize() != kTfLiteOk) return false;
    if (resolver.AddDepthwiseConv2D() != kTfLiteOk) return false;
    if (resolver.AddAveragePool2D() != kTfLiteOk) return false;
    if (resolver.AddMaxPool2D() != kTfLiteOk) return false;
    if (resolver.AddPad() != kTfLiteOk) return false;
    if (resolver.AddPack() != kTfLiteOk) return false;
    if (resolver.AddSplitV() != kTfLiteOk) return false;
    return true;
}

static bool init_wake_model(void) {
    const size_t model_size =
        (size_t)(wake_model_tflite_end - wake_model_tflite_start);
    if (model_size < 8) {
        ESP_LOGE(TAG, "wake model is empty");
        return false;
    }
    const tflite::Model *model = tflite::GetModel(wake_model_tflite_start);
    if (model->version() != TFLITE_SCHEMA_VERSION) {
        ESP_LOGE(TAG, "wake model schema %d is not supported",
                 (int)model->version());
        return false;
    }

    static tflite::MicroMutableOpResolver<24> resolver;
    if (!register_ops(resolver)) {
        ESP_LOGE(TAG, "failed to register wake model ops");
        return false;
    }

    tflite::MicroAllocator *allocator =
        tflite::MicroAllocator::Create(s_variable_arena, sizeof(s_variable_arena));
    if (allocator == nullptr) {
        ESP_LOGE(TAG, "failed to create variable allocator");
        return false;
    }
    tflite::MicroResourceVariables *variables =
        tflite::MicroResourceVariables::Create(allocator, 20);
    if (variables == nullptr) {
        ESP_LOGE(TAG, "failed to create resource variables");
        return false;
    }

    s_interpreter = new (std::nothrow) tflite::MicroInterpreter(
        model, resolver, s_tensor_arena, sizeof(s_tensor_arena), variables);
    if (s_interpreter == nullptr) {
        ESP_LOGE(TAG, "failed to allocate wake interpreter");
        return false;
    }
    if (s_interpreter->AllocateTensors() != kTfLiteOk) {
        ESP_LOGE(TAG, "AllocateTensors failed for wake model");
        return false;
    }

    TfLiteTensor *input = s_interpreter->input(0);
    TfLiteTensor *output = s_interpreter->output(0);
    if (input == nullptr || output == nullptr || input->dims->size != 3 ||
        input->dims->data[0] != 1 || input->dims->data[2] != kFeatureSize ||
        input->type != kTfLiteInt8 || output->type != kTfLiteUInt8) {
        ESP_LOGE(TAG, "wake model tensor shape/type mismatch");
        return false;
    }
    s_stride_step = 0;
    s_probability_index = 0;
    s_feature_count = 0;
    s_inference_count = 0;
    s_cooldown_features = 0;
    memset(s_probabilities, 0, sizeof(s_probabilities));
    ESP_LOGI(TAG, "model loaded (%u bytes, stride %d)", (unsigned)model_size,
             (int)input->dims->data[1]);
    return true;
}

static void process_feature(const int8_t *features) {
    if (!s_enabled || s_interpreter == nullptr) {
        return;
    }
    if (s_feature_count < kMinSlicesBeforeDetection) {
        s_feature_count++;
        return;
    }
    if (s_cooldown_features > 0) {
        s_cooldown_features--;
        return;
    }

    TfLiteTensor *input = s_interpreter->input(0);
    const uint8_t stride = (uint8_t)input->dims->data[1];
    if (stride == 0) {
        return;
    }
    s_stride_step %= stride;
    int8_t *input_data = tflite::GetTensorData<int8_t>(input);
    memcpy(input_data + s_stride_step * kFeatureSize, features, kFeatureSize);
    s_stride_step++;
    if (s_stride_step < stride) {
        return;
    }

    if (s_interpreter->Invoke() != kTfLiteOk) {
        ESP_LOGW(TAG, "wake model invoke failed");
        return;
    }
    TfLiteTensor *output = s_interpreter->output(0);
    const uint8_t probability = tflite::GetTensorData<uint8_t>(output)[0];
    s_probabilities[s_probability_index] = probability;
    s_probability_index = (s_probability_index + 1) % kSlidingWindow;

    uint32_t sum = 0;
    for (size_t i = 0; i < kSlidingWindow; i++) {
        sum += s_probabilities[i];
    }
    s_inference_count++;
    if (probability >= 64 || (s_inference_count % 100 == 0)) {
        ESP_LOGI(TAG, "prob=%u avg=%u inferences=%lu", probability,
                 (unsigned)(sum / kSlidingWindow),
                 (unsigned long)s_inference_count);
    }
    if (sum > (uint32_t)kProbabilityCutoff * kSlidingWindow) {
        // The model can fire on a click or breath in the silence just before
        // a command. A real "Hey, real quick" fills most of the pre-roll with
        // speech, so require at least 300 ms of it.
        if (!audio_preroll_has_speech(15)) {
            ESP_LOGW(TAG, "wake rejected: no sustained speech in pre-roll");
            memset(s_probabilities, 0, sizeof(s_probabilities));
            s_probability_index = 0;
            s_cooldown_features = 200;
            return;
        }
        ESP_LOGI(TAG, "wake word detected (avg=%u)", (unsigned)(sum / kSlidingWindow));
        memset(s_probabilities, 0, sizeof(s_probabilities));
        s_probability_index = 0;
        s_cooldown_features = 200; // 2 s of 10 ms features
        soak_note_wake();
        voice_session_notify_wake();
    }
}

static void wake_task(void *arg) {
    (void)arg;
    if (InitializeMicroFeatures() != kTfLiteOk) {
        ESP_LOGE(TAG, "feature preprocessor init failed");
        vTaskDelete(nullptr);
        return;
    }
    if (!init_wake_model()) {
        ESP_LOGE(TAG, "wake model init failed");
        vTaskDelete(nullptr);
        return;
    }

    int16_t ring[kWindowSamples] = {0};
    int ring_pos = 0;
    int since_feature = 0;
    int16_t frame[kFrameSamples];

    while (true) {
        if (xQueueReceive(s_queue, frame, portMAX_DELAY) != pdTRUE) {
            continue;
        }
        for (int i = 0; i < kFrameSamples; i++) {
            ring[ring_pos] = frame[i];
            ring_pos = (ring_pos + 1) % kWindowSamples;
            if (++since_feature >= kFeatureSamples) {
                since_feature = 0;
                int16_t window[kWindowSamples];
                for (int j = 0; j < kWindowSamples; j++) {
                    window[j] = ring[(ring_pos + j) % kWindowSamples];
                }
                Features features;
                if (GenerateFeatures(window, kWindowSamples, &features) ==
                    kTfLiteOk) {
                    static uint32_t debug_features = 0;
                    if (debug_features < 10 || debug_features % 500 == 0) {
                        int sum = 0;
                        for (int k = 0; k < kFeatureSize; k++) {
                            sum += features[0][k];
                        }
                        ESP_LOGI(TAG, "feature[%lu] sum=%d first=%d,%d,%d,%d",
                                 (unsigned long)debug_features, sum,
                                 features[0][0], features[0][1],
                                 features[0][2], features[0][3]);
                    }
                    debug_features++;
                    process_feature(features[0]);
                }
            }
        }
    }
}

esp_err_t wakeword_start(void) {
    if (s_started) {
        return ESP_OK;
    }
    s_queue = xQueueCreate(8, sizeof(int16_t) * kFrameSamples);
    if (s_queue == nullptr) {
        return ESP_ERR_NO_MEM;
    }
    if (xTaskCreate(wake_task, "wakeword", 8192, nullptr, 4, nullptr) != pdPASS) {
        vQueueDelete(s_queue);
        s_queue = nullptr;
        return ESP_ERR_NO_MEM;
    }
    s_started = true;
    return ESP_OK;
}

void wakeword_feed(const int16_t *samples, size_t count) {
    if (!s_enabled || s_queue == nullptr || samples == nullptr || count == 0) {
        return;
    }
    // Never block the audio task. A dropped inference frame is preferable to
    // corrupting the microphone timeline.
    if (count >= (size_t)kFrameSamples) {
        xQueueSend(s_queue, samples, 0);
    }
}

void wakeword_set_enabled(bool enabled) {
    s_enabled = enabled;
    if (enabled) {
        // A streaming TFLite model keeps convolution/resource-variable state
        // from the previous wake phrase. Without this reset, a short "Hmm" or
        // "Okay" after a real command can inherit enough state to fire again.
        if (s_interpreter != nullptr) {
            const TfLiteStatus reset = s_interpreter->Reset();
            if (reset != kTfLiteOk) {
                ESP_LOGW(TAG, "wake model state reset failed");
            }
        }
        s_stride_step = 0;
        s_probability_index = 0;
        memset(s_probabilities, 0, sizeof(s_probabilities));
        s_cooldown_features = 100; // 1 s after returning to idle
    }
}

bool wakeword_is_enabled(void) { return s_enabled; }
