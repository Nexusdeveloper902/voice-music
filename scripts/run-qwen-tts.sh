#!/usr/bin/env bash
# Qwen3-TTS C++/GGUF server (ES+EN code-switching), Apache 2.0.
set -euo pipefail

# The CPU build is the working one. The Vulkan build crashes on RADV
# gfx1200 (and MangoHud must be disabled); keep QWEN_TTS_BIN to switch.
export MANGOHUD=0

ROOT="${QWEN_TTS_DIR:-$HOME/apps/qwen-tts-cpp-server}"
if [ -z "${QWEN_TTS_BIN:-}" ] && [ -x "$ROOT/build-hip/tts-server" ]; then
  # ROCm/HIP build for AMD GPUs (gfx1200 works).
  QWEN_TTS_BIN="$ROOT/build-hip/tts-server"
  export GGML_BACKEND="${GGML_BACKEND:-ROCm0}"
fi
BIN="${QWEN_TTS_BIN:-$ROOT/build/tts-server}"
MODEL="${QWEN_TTS_MODEL:-$ROOT/models/qwen-talker-0.6b-customvoice-Q4_K_M.gguf}"
CODEC="${QWEN_TTS_CODEC:-$ROOT/models/qwen-tokenizer-12hz-Q4_K_M.gguf}"

exec "$BIN" \
  --model "$MODEL" \
  --codec "$CODEC" \
  --host "${TTS_HOST:-127.0.0.1}" \
  --port "${TTS_PORT:-8870}" \
  "$@"
