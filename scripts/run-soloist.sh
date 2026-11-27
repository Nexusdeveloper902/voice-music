#!/usr/bin/env bash
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
SOLOIST_BIN="${SOLOIST_BIN:-$HOME/apps/soloist/soloist}"
DEVICE_NAME="${SOLOIST_DEVICE_NAME:-Voice Music}"
WS_ADDR="${SOLOIST_WS:-127.0.0.1:9091}"

if [[ ! -x "$SOLOIST_BIN" ]]; then
  echo "Soloist binary not found: $SOLOIST_BIN" >&2
  exit 1
fi

# Soloist has no option to choose its mDNS interface. When Docker/ZeroTier
# interfaces exist it can advertise an unreachable bridge address. The shim
# limits getifaddrs() to the LAN interface plus loopback.
LAN_IFACE="${SOLOIST_LAN_IFACE:-}"
if [[ -z "$LAN_IFACE" ]]; then
  LAN_IFACE="$(ip -4 route get 1.1.1.1 2>/dev/null | awk '{for (i=1;i<=NF;i++) if ($i=="dev") { print $(i+1); exit }}')"
fi
LAN_IFACE="${LAN_IFACE:-enp7s0}"

FILTER_SO="${SOLOIST_FILTER_SO:-$HOME/.local/lib/voicemusic/libfilterifaddrs.so}"
if [[ ! -f "$FILTER_SO" ]]; then
  mkdir -p "$(dirname "$FILTER_SO")"
  gcc -shared -fPIC -O2 -o "$FILTER_SO" \
    "$ROOT/scripts/soloist_ifaddrs_filter.c" -ldl
fi

export LD_PRELOAD="$FILTER_SO"
export SOLOIST_LAN_IFACE="$LAN_IFACE"

# The API key is stored by: soloist setup-api-key --data-dir ~/.local/share/soloist
# Never pass it on the command line; it would appear in `ps`.
exec "$SOLOIST_BIN" -n "$DEVICE_NAME" -w "$WS_ADDR" -v "$@"
