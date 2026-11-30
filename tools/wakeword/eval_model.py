#!/usr/bin/env python3
"""Score a trained microWakeWord TFLite model on real clips.

Reports the same 5-frame moving-average score the firmware uses, so a cutoff
tuned here maps directly to wakeword.cpp.

    ~/src/microwakeword/.venv/bin/python tools/wakeword/eval_model.py \
        --model .../stream_state_internal_quant.tflite \
        --positives ~/src/microwakeword/user_eval \
        --negatives /tmp/opencode
"""

from __future__ import annotations

import argparse
import os
from pathlib import Path

import numpy as np


def smoothed_max(preds: list[float], window: int = 5) -> float:
    if not preds:
        return 0.0
    a = np.asarray(preds, dtype=np.float32)
    if len(a) < window:
        return float(a.max())
    kern = np.ones(window, dtype=np.float32) / window
    return float(np.convolve(a, kern, mode="valid").max())


def main() -> int:
    ap = argparse.ArgumentParser()
    ap.add_argument("--model", required=True)
    ap.add_argument("--positives", nargs="*", default=[])
    ap.add_argument("--negatives", nargs="*", default=[])
    ap.add_argument("--cutoff", type=float, default=0.90)
    ap.add_argument("--window", type=int, default=5)
    ap.add_argument("--step-ms", type=int, default=10)
    args = ap.parse_args()

    import librosa
    from microwakeword.inference import Model

    def load_audio(path: Path) -> np.ndarray | None:
        try:
            audio, _ = librosa.load(str(path), sr=16000, mono=True)
        except Exception as exc:
            print(f"  skip {path.name}: {exc}")
            return None
        # The TFLite frontend expects 16-bit PCM; librosa returns float32 in
        # [-1, 1].  Feeding raw floats produces meaningless scores.
        if audio.dtype != np.int16:
            audio = np.clip(audio, -1.0, 1.0)
            audio = (audio * 32767.0).astype(np.int16)
        return audio

    def score(path: Path) -> float | None:
        audio = load_audio(path)
        if audio is None or len(audio) < 0.3 * 16000:
            return None
        # TFLite streaming state must be fresh for each clip; otherwise one
        # wake phrase contaminates the scores of every clip after it.
        clip_model = Model(args.model, stride=3)
        return smoothed_max(
            clip_model.predict_clip(audio, step_ms=args.step_ms), args.window
        )

    def run(label: str, dirs: list[str]) -> list[tuple[Path, float]]:
        rows: list[tuple[Path, float]] = []
        for d in dirs:
            p = Path(d).expanduser()
            if not p.exists():
                print(f"missing {p}")
                continue
            files = sorted(p.rglob("*.wav"))
            for f in files:
                s = score(f)
                if s is not None:
                    rows.append((f, s))
        if not rows:
            return rows
        vals = np.array([s for _, s in rows])
        accepted = (vals >= args.cutoff).sum()
        print(f"\n{label}: {len(rows)} clips, cutoff {args.cutoff:.2f}, "
              f"accept {accepted}/{len(rows)} ({100*accepted/len(rows):.1f}%)")
        print(f"  min {vals.min():.3f}  p10 {np.percentile(vals,10):.3f}  "
              f"median {np.median(vals):.3f}  max {vals.max():.3f}")
        for f, s in sorted(rows, key=lambda r: -r[1]):
            mark = "PASS" if s >= args.cutoff else "miss"
            print(f"  {mark} {s:.3f}  {f.name}")
        return rows

    pos = run("positives", args.positives)
    neg = run("negatives", args.negatives)

    if pos:
        print("\ncutoff sweep on positives:")
        vals = np.array([s for _, s in pos])
        for c in [0.80, 0.85, 0.88, 0.90, 0.92, 0.94, 0.96, 0.98]:
            print(f"  {c:.2f}: accept {100*(vals>=c).mean():5.1f}%")
    if neg:
        print("\nnegatives above cutoff:")
        for f, s in sorted(neg, key=lambda r: -r[1]):
            if s >= args.cutoff:
                print(f"  {s:.3f}  {f.name}")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
