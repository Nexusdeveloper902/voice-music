#!/usr/bin/env bash
set -euo pipefail

SOLOIST_BIN="${SOLOIST_BIN:-$HOME/apps/soloist/soloist}"
DEVICE_NAME="${SOLOIST_DEVICE_NAME:-Voice Music}"
WS_ADDR="${SOLOIST_WS:-127.0.0.1:9091}"

if [[ ! -x "$SOLOIST_BIN" ]]; then
  echo "Soloist binary not found: $SOLOIST_BIN" >&2
  exit 1
fi

# The API key is stored by: soloist setup-api-key --data-dir ~/.local/share/soloist
# Never pass it on the command line; it would appear in `ps`.
exec "$SOLOIST_BIN" -n "$DEVICE_NAME" -w "$WS_ADDR" -v "$@"
