#!/usr/bin/env bash
# Collect fresh ESP32 push-to-talk captures for the wake-word dataset.
#
# Run this in a terminal, then hold BOOT, say "Hey, real quick", release, and
# repeat.  The daemon writes each utterance to /tmp/opencode/utterance-*.wav
# (VOICEMUSIC_DUMP_AUDIO=1 is already set in the user service).  This script
# copies only captures created after it starts.
set -euo pipefail

dst="${1:-$HOME/src/microwakeword/user_raw}"
mkdir -p "$dst"
start=$(date +%s)

echo "Collecting new captures into: $dst"
echo "Hold BOOT, say 'Hey, real quick', release. Ctrl-C when done."
echo

while :; do
    shopt -s nullglob
    for f in /tmp/opencode/utterance-*.wav; do
        mtime=$(stat -c %Y "$f")
        (( mtime >= start )) || continue
        base=$(basename "$f")
        [[ -e "$dst/$base" ]] && continue
        cp -- "$f" "$dst/$base"
        dur=$(ffprobe -v error -show_entries format=duration \
              -of default=nw=1:nk=1 "$f" 2>/dev/null || echo "?")
        echo "  saved $base (${dur}s)"
    done
    sleep 1
done
