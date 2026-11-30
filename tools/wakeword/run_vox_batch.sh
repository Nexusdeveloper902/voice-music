#!/usr/bin/env bash
# Generate VoxCPM positives one voice at a time.
#
# A fresh process per description keeps peak RAM bounded (the in-process reload
# leaked ~5 GB per retry) and isolates a bad render: the generator skips that
# voice and exits; the driver moves on.  Existing clips are skipped.
#
# Only 1.0/1.15/1.3 tempo variants are produced; 1.45x sounded artifacty.
set -uo pipefail

out="${1:-$HOME/src/microwakeword/generated_vox}"
log="${2:-/tmp/opencode/voxgen4.log}"
repo="$(cd "$(dirname "$0")/../.." && pwd)"
py="$HOME/src/voxcpm-venv/bin/python"
total="${TOTAL:-80}"
seeds="${SEEDS:-3}"

: >"$log"

complete() {
    local off=$1 seed pi t f
    for ((seed = 0; seed < seeds; seed++)); do
        for pi in 0 1; do
            for t in 1.00 1.15 1.30; do
                printf -v f "vox_%03d_%d_%d_t%s.wav" "$off" "$seed" "$pi" "$t"
                [[ -e "$out/wav/$f" ]] || return 1
            done
        done
    done
    return 0
}

for ((off = 0; off < total; off++)); do
    if complete "$off"; then
        continue
    fi
    echo "=== voice $off ===" | tee -a "$log"
    timeout 300 env \
        OMP_NUM_THREADS=4 MKL_NUM_THREADS=4 TQDM_DISABLE=1 \
        TORCH_ROCM_AOTRITON_ENABLE_EXPERIMENTAL=1 \
        HF_HOME="$HOME/.cache/huggingface" \
        nice -n 10 "$py" -u "$repo/tools/wakeword/generate_voxcpm.py" \
        --out "$out" --offset "$off" --limit 1 --seeds "$seeds" \
        --tempos "1.0,1.15,1.3" >>"$log" 2>&1
    code=$?
    echo "=== voice $off exit $code ===" | tee -a "$log"
done

echo "clips: $(find "$out/wav" -name '*.wav' | wc -l)"
