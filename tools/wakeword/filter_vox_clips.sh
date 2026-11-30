#!/usr/bin/env bash
# Reject VoxCPM clips whose transcript is not the wake phrase.
#
# A few voice designs/very fast tempos collapse to just "Hey" or mispronounce
# "real quick" as another word.  Training on those teaches the classifier to
# fire on "Hey", so they are moved out of the positive directory.
set -euo pipefail

dir="${1:-$HOME/src/microwakeword/generated_vox/wav}"
server="${ASR_SERVER:-http://127.0.0.1:8080/inference}"
rejected="${dir%/}/../rejected"
mkdir -p "$rejected"

total=0; kept=0; dropped=0
for f in "$dir"/*.wav; do
    [[ -e "$f" ]] || continue
    total=$((total + 1))
    text=$(curl -s --max-time 20 -F "file=@$f" "$server" | jq -r '.text // ""' 2>/dev/null | tr -d '\n')
    if grep -qiE 'real|quick' <<<"$text"; then
        kept=$((kept + 1))
    else
        dropped=$((dropped + 1))
        mv -- "$f" "$rejected/$(basename "$f")"
        printf 'drop %-40s :: %s\n' "$(basename "$f")" "$text"
    fi
done

echo "total=$total kept=$kept dropped=$dropped -> $rejected"
