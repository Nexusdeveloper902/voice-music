#!/usr/bin/env bash
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
CONFIG="${VOICEMUSIC_CONFIG:-$HOME/.config/voice-music/config.toml}"

exec cargo run --quiet --manifest-path "$ROOT/daemon/Cargo.toml" -- --config "$CONFIG" "$@"
