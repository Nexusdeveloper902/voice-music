#!/usr/bin/env bash
set -euo pipefail

WHISPER_BIN="${WHISPER_BIN:-$HOME/src/whisper.cpp/build-hip/bin/whisper-server}"
MODEL="${ASR_MODEL:-$HOME/src/whisper.cpp/models/ggml-large-v3-turbo-q5_0.bin}"
HOST="${ASR_HOST:-127.0.0.1}"
PORT="${ASR_PORT:-8080}"
THREADS="${ASR_THREADS:-4}"

if [[ ! -x "$WHISPER_BIN" ]]; then
  echo "whisper-server not found: $WHISPER_BIN" >&2
  exit 1
fi
if [[ ! -f "$MODEL" ]]; then
  echo "ASR model not found: $MODEL" >&2
  exit 1
fi

# The server keeps the model warm. The daemon points at
# http://127.0.0.1:8080/inference via asr.server_url.
exec "$WHISPER_BIN" \
  -m "$MODEL" \
  -l en \
  -t "$THREADS" \
  --host "$HOST" \
  --port "$PORT" \
  -nt
