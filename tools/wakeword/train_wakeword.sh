#!/usr/bin/env bash
# Build features and retrain the "Hey, real quick" microWakeWord model.
#
# Assumes the datasets live under ~/src/microwakeword:
#   generated_pos/       Piper positives
#   generated_vox/wav/   VoxCPM2 positives
#   generated_user/wav/  device (ESP32) positives
#   negative_datasets/   microWakeWord negative mmaps
#   fma_16k/             background audio
#
# Usage: tools/wakeword/train_wakeword.sh [workspace]
set -euo pipefail

ws="${1:-$HOME/src/microwakeword}"
repo="$(cd "$(dirname "$0")/../.." && pwd)"
venv="$ws/.venv"

if [[ ! -x "$venv/bin/python" ]]; then
    echo "missing $venv; see tools/wakeword/README.md" >&2
    exit 1
fi

echo "== preparing features =="
cd "$repo"
resume="${RESUME:-0}"
if [[ "$resume" == "1" ]]; then
    echo "RESUME=1: keeping existing features/checkpoints"
else
    OMP_NUM_THREADS=6 TF_CPP_MIN_LOG_LEVEL=2 nice -n 10 \
        "$venv/bin/python" tools/wakeword/prepare_features.py \
        --workspace "$ws" \
        --input-dirs "generated_pos,generated_vox/wav,generated_user/wav" \
        --combined "train/generated_all" \
        --output "train/generated_augmented_features_v2"
fi

echo "== training (resume=$resume) =="
cd "$ws/train"
cp "$repo/tools/wakeword/training_parameters.yaml" training_parameters_v2.yaml
OMP_NUM_THREADS=6 TF_NUM_INTRAOP_THREADS=6 TF_NUM_INTEROP_THREADS=2 \
TF_CPP_MIN_LOG_LEVEL=2 nice -n 10 \
    "$venv/bin/python" -m microwakeword.model_train_eval \
    --training_config=training_parameters_v2.yaml \
    --train 1 --restore_checkpoint "$resume" \
    --test_tflite_streaming_quantized 1 \
    --use_weights best_weights mixednet \
    --pointwise_filters '64,64,64,64' \
    --repeat_in_block '1, 1, 1, 1' \
    --mixconv_kernel_sizes '[5], [7,11], [9,15], [23]' \
    --residual_connection '0,0,0,0' \
    --first_conv_filters 32 --first_conv_kernel_size 5 --stride 3

model="$ws/train/trained_models/wakeword_v2/tflite_stream_state_internal_quant/stream_state_internal_quant.tflite"
echo
echo "== result =="
ls -lh "$model"
echo "ROC report:"
cat "$ws/train/trained_models/wakeword_v2/tflite_stream_state_internal_quant/tflite_streaming_roc.txt"
