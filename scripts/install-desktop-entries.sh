#!/usr/bin/env bash
# Install or refresh the Voice Music desktop entries. Idempotent.
set -euo pipefail
ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
APPS="${XDG_DATA_HOME:-$HOME/.local/share}/applications"
mkdir -p "$APPS"
for name in voice-music-ondemand voice-music-normal; do
    sed "s|@ROOT@|$ROOT|g" "$ROOT/scripts/desktop/$name.desktop.in" \
        > "$APPS/$name.desktop"
    chmod 644 "$APPS/$name.desktop"
done
echo "installed desktop entries in $APPS"
