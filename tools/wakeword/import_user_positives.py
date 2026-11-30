#!/usr/bin/env python3
"""Convert device captures into microWakeWord-positive clips.

The collector saves raw 16 kHz mono ESP32 push-to-talk dumps, which include
lead-in silence and the TTS tail from the previous command.  This trims them,
caps them to the 1.5 s training window, and emits fast tempo variants.

A few source takes are held out (not trained on) so we can measure the real
false-reject rate on the actual microphone and room.

    python tools/wakeword/import_user_positives.py
"""

from __future__ import annotations

import argparse
import json
import os
from pathlib import Path

import numpy as np
import soundfile as sf


def energy_trim(y: np.ndarray, sr: int = 16000, rel: float = 0.15,
                margin: float = 0.05) -> np.ndarray:
    """Trim to the active speech region using a simple RMS gate.

    librosa.effects.trim() does nothing on these dumps: the ESP32 pre-roll and
    room noise keep the whole clip above the dB threshold.  A relative RMS gate
    finds the actual phrase without needing webrtcvad.
    """
    import librosa

    y = np.asarray(y, dtype=np.float32).reshape(-1)
    if y.size == 0:
        return y
    rms = librosa.feature.rms(y=y, frame_length=320, hop_length=160)[0]
    peak = float(rms.max()) if rms.size else 0.0
    if peak <= 0:
        return y
    idx = np.where(rms >= peak * rel)[0]
    if idx.size == 0:
        return y
    start = max(0, int(idx[0]) * 160 - int(margin * sr))
    end = min(len(y), int(idx[-1]) * 160 + 320 + int(margin * sr))
    return y[start:end]


def trim_pad(y: np.ndarray, sr: int = 16000, top_db: float = 30.0) -> np.ndarray:
    y = energy_trim(y, sr)
    pad = np.zeros(int(0.02 * sr), dtype=np.float32)
    return np.concatenate([pad, y, pad])


def fit(y: np.ndarray, sr: int, max_s: float) -> np.ndarray | None:
    import librosa

    y = energy_trim(y, sr)
    if y.size == 0:
        return None
    target = max_s - 0.04
    if len(y) / sr > target:
        rate = (len(y) / sr) / target
        if rate > 2.2:
            return None
        y = librosa.effects.time_stretch(y, rate=rate)
        y = energy_trim(y, sr)
    pad = np.zeros(int(0.02 * sr), dtype=np.float32)
    y = np.concatenate([pad, y, pad])
    if not (0.30 <= len(y) / sr <= max_s):
        return None
    return y


def main() -> int:
    ap = argparse.ArgumentParser()
    ap.add_argument("--raw", default=os.path.expanduser("~/src/microwakeword/user_raw"))
    ap.add_argument("--out", default=os.path.expanduser("~/src/microwakeword/generated_user"))
    ap.add_argument("--tempos", default="1.0,1.15,1.3")
    ap.add_argument("--holdout-every", type=int, default=5,
                    help="put every Nth source take in the held-out eval set")
    ap.add_argument("--max-clip-s", type=float, default=1.45)
    args = ap.parse_args()

    import librosa

    raw = Path(args.raw).expanduser()
    out = Path(args.out).expanduser()
    wav_dir = out / "wav"
    eval_dir = Path(os.path.expanduser("~/src/microwakeword/user_eval"))
    wav_dir.mkdir(parents=True, exist_ok=True)
    eval_dir.mkdir(parents=True, exist_ok=True)
    tempos = [float(t) for t in args.tempos.split(",") if t.strip()]

    files = sorted(raw.glob("*.wav"))
    if not files:
        print(f"no wav files in {raw}")
        return 1

    meta = (out / "metadata.jsonl").open("w", encoding="utf-8")
    kept = held = 0
    for i, src in enumerate(files):
        y, sr = librosa.load(str(src), sr=16000, mono=True)
        y = trim_pad(y, 16000)
        y = fit(y, 16000, args.max_clip_s)
        if y is None:
            print(f"skip {src.name}: {len(y or []) / 16000:.2f}s after trim")
            continue
        y = y / max(float(np.max(np.abs(y))), 1e-6) * 0.90

        if args.holdout_every and i % args.holdout_every == 0:
            name = f"user_eval_{i:03d}.wav"
            sf.write(eval_dir / name, y.astype(np.float32), 16000, subtype="PCM_16")
            held += 1
            print(f"held out {name} ({len(y) / 16000:.2f}s)")
            continue

        for tempo in tempos:
            z = y if tempo == 1.0 else librosa.effects.time_stretch(y, rate=tempo)
            z = trim_pad(z, 16000)
            z = fit(z, 16000, args.max_clip_s)
            if z is None:
                continue
            z = z / max(float(np.max(np.abs(z))), 1e-6) * 0.90
            name = f"user_{i:03d}_t{tempo:.2f}.wav"
            sf.write(wav_dir / name, z.astype(np.float32), 16000, subtype="PCM_16")
            meta.write(json.dumps({
                "file": name,
                "source": src.name,
                "tempo": tempo,
                "duration_s": round(len(z) / 16000, 3),
            }) + "\n")
        kept += 1
        print(f"kept {src.name} ({len(y) / 16000:.2f}s)")

    meta.close()
    print(f"done: {kept} source takes -> {wav_dir} ({held} held out in {eval_dir})")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
