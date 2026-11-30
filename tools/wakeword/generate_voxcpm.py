#!/usr/bin/env python3
"""Generate "Hey, real quick" positives with VoxCPM2 voice design.

VoxCPM2 creates a fresh voice from a natural-language description, so a small
number of descriptions plus seeds covers far more speakers than a fixed-voice
TTS.  The output is 16 kHz mono PCM, trimmed and capped to the microWakeWord
1.5 s clip window.  Each base render is also emitted at several tempo rates so
the classifier sees fast, clipped speech (the user speaks quickly).

Run with the VoxCPM virtualenv:

    ~/src/voxcpm-venv/bin/python tools/wakeword/generate_voxcpm.py \
        --out ~/src/microwakeword/generated_vox --seeds 2

The script is resumable: existing output names are skipped.
"""

from __future__ import annotations

import argparse
import json
import os
import random
import re
import sys
import time
from pathlib import Path

import numpy as np
import soundfile as sf

# Descriptions are deliberately varied: age, gender, accent, timbre, room, and
# pace.  Half of them ask for fast/clipped delivery.  Spanish-accented English
# gets extra weight because the speaker's first language is Spanish.
VOICES: list[str] = [
    "A young American man, casual, speaking quickly",
    "A young American woman, casual, speaking quickly",
    "A teenage boy, mumbling quickly",
    "A teenage girl, energetic and fast",
    "A middle-aged American man with a deep voice, speaking fast",
    "A middle-aged American woman, brisk and clear",
    "An older American man with a gravelly voice, speaking slowly",
    "An older American woman, clear and normal paced",
    "A British man, clipped and fast",
    "A British woman, quick and casual",
    "An Australian man, casual and fast",
    "An Australian woman, fast and cheerful",
    "An Irish man, fast and chatty",
    "A Scottish woman, fast and direct",
    "A Southern US man with a drawl, but speaking quickly",
    "A New York woman, fast and blunt",
    "A Canadian man, fast and friendly",
    "An Indian man speaking fast English",
    "An Indian woman speaking quick English",
    "A Nigerian man speaking fast English",
    "A South African woman speaking fast English",
    "A Jamaican man speaking fast English",
    "A young Colombian man speaking English with a light Spanish accent, fast and clipped",
    "A Colombian woman in her twenties speaking English with a Spanish accent, fast and casual",
    "A Colombian man in his forties speaking English with a Spanish accent, brisk",
    "A Mexican man speaking English with a Spanish accent, fast",
    "A Mexican woman speaking English with a Spanish accent, quick",
    "An Argentine man speaking English with a Spanish accent, brisk",
    "An Argentine woman speaking English with a Spanish accent, fast",
    "A man from Spain speaking English with a Spanish accent, fast",
    "A woman from Spain speaking English with a Spanish accent, fast",
    "A Chilean man speaking English with a Spanish accent, fast",
    "A Peruvian woman speaking English with a Spanish accent, fast",
    "A Venezuelan man speaking English with a Spanish accent, fast",
    "A Brazilian man speaking English with a Portuguese accent, fast",
    "A Brazilian woman speaking English with a Portuguese accent, fast",
    "An Italian man speaking English with an Italian accent, fast",
    "A French woman speaking English with a French accent, fast",
    "A German man speaking English with a German accent, fast",
    "A Chinese man speaking English with a Mandarin accent, fast",
    "A Chinese woman speaking English with a Mandarin accent, fast",
    "A Japanese woman speaking English with a Japanese accent, fast",
    "A Korean man speaking English with a Korean accent, fast",
    "A Filipino woman speaking English with a Filipino accent, fast",
    "A Vietnamese man speaking English with a Vietnamese accent, fast",
    "A Turkish man speaking English with a Turkish accent, fast",
    "A Russian woman speaking English with a Russian accent, fast",
    "A Polish man speaking English with a Polish accent, fast",
    "An Arabic man speaking English with an Arabic accent, fast",
    "A fast-talking salesman, energetic and pushy",
    "A nervous person speaking rapidly",
    "A tired person speaking fast and mumbling",
    "An angry man shouting quickly",
    "A happy woman speaking fast",
    "A person whispering quickly",
    "A person far from the microphone, speaking fast in a roomy space",
    "A person on a phone call, speaking fast with narrowband audio",
    "A person with a cold, stuffy voice, speaking fast",
    "A person with a deep raspy voice, speaking fast",
    "A person with a high-pitched voice, speaking fast",
    "A person speaking very fast, almost running the words together",
    "A woman speaking slowly and clearly",
    "An elderly man speaking slowly and frailly",
    "An elderly woman speaking quickly",
    "A child speaking fast",
    "A young man with a monotone voice, speaking fast",
    "A young woman with an expressive voice, speaking fast",
    "A military cadence caller, clipped and loud",
    "A rapper speaking fast and rhythmically",
    "A podcast host speaking fast and casually",
    "An auctioneer speaking extremely fast",
    "A bored teenager speaking fast",
    "An excited sports commentator speaking fast",
    "A calm person speaking quickly but quietly",
    "A person laughing while speaking quickly",
    "A person sighing while speaking quickly",
    "A person speaking fast with a slight lisp",
    "A person speaking fast with a stuffy nose",
    "A person speaking fast in a large empty hall",
]

PHRASES: list[str] = [
    "Hey, real quick.",
    "Hey, real quick",
]


def rss_kb() -> str:
    try:
        for line in open("/proc/self/status"):
            if line.startswith("VmRSS:"):
                return line.split()[1]
    except OSError:
        pass
    return "?"


def slug(text: str) -> str:
    return re.sub(r"[^a-z0-9]+", "_", text.lower()).strip("_")[:40]


def trim_pad(y: np.ndarray, sr: int, top_db: float = 30.0) -> np.ndarray:
    import librosa

    if y.size == 0:
        return y
    y = y - float(np.mean(y))
    y, _ = librosa.effects.trim(y, top_db=top_db)
    pad = np.zeros(int(0.03 * sr), dtype=np.float32)
    return np.concatenate([pad, y.astype(np.float32), pad])


def fit(y: np.ndarray, sr: int, max_s: float) -> np.ndarray | None:
    """Trim to <= max_s, returning None when it cannot be done sanely."""
    import librosa

    if y.size == 0:
        return None
    if len(y) / sr > max_s:
        rate = (len(y) / sr) / max_s
        if rate > 1.8:
            return None
        y = librosa.effects.time_stretch(y, rate=rate)
        y = trim_pad(y, sr)
    if len(y) / sr > max_s or len(y) / sr < 0.30:
        return None
    return y


def main() -> int:
    ap = argparse.ArgumentParser()
    ap.add_argument("--out", default=os.path.expanduser("~/src/microwakeword/generated_vox"))
    ap.add_argument("--device", default="cuda")
    ap.add_argument("--timesteps", type=int, default=10)
    ap.add_argument("--cfg", type=float, default=2.0)
    ap.add_argument("--seeds", type=int, default=2, help="renders per description")
    ap.add_argument("--tempos", default="1.0,1.15,1.3,1.45")
    ap.add_argument("--max-clip-s", type=float, default=1.45)
    ap.add_argument("--max-len", type=int, default=32, help="token cap; 6.25 tokens/s")
    ap.add_argument("--limit", type=int, default=0, help="only the first N descriptions")
    ap.add_argument("--offset", type=int, default=0, help="skip the first N descriptions")
    ap.add_argument("--model", default="openbmb/VoxCPM2")
    args = ap.parse_args()

    import torch
    import librosa
    from voxcpm import VoxCPM

    torch.set_num_threads(4)
    out = Path(args.out).expanduser()
    raw_dir = out / "raw"
    wav_dir = out / "wav"
    raw_dir.mkdir(parents=True, exist_ok=True)
    wav_dir.mkdir(parents=True, exist_ok=True)
    meta_path = out / "metadata.jsonl"
    tempos = [float(t) for t in args.tempos.split(",") if t.strip()]

    descriptions = VOICES[args.offset:]
    if args.limit:
        descriptions = descriptions[: args.limit]
    total = len(descriptions) * args.seeds * len(PHRASES)

    def load_model() -> VoxCPM:
        print(f"loading {args.model} on {args.device} ...", flush=True)
        t = time.time()
        m = VoxCPM.from_pretrained(
            args.model,
            load_denoiser=False,
            optimize=False,
            device=args.device,
        )
        # The safetensors state dict is freed when from_pretrained returns, but
        # the HIP caching allocator keeps the blocks reserved.  Release them so
        # whisper/Qwen and a second chunk are not squeezed out.
        torch.cuda.empty_cache()
        print(f"loaded in {time.time() - t:.1f}s, rss={rss_kb()}kB", flush=True)
        return m

    model = load_model()
    sr_out = model.tts_model.sample_rate

    # One throwaway render compiles the HIP kernels; without it the first real
    # clip takes ~15 s instead of ~1.5 s.
    print("warming up ...", flush=True)
    model.generate(text="Hey, real quick.", cfg_value=args.cfg,
                   inference_timesteps=args.timesteps, max_len=24, seed=1)
    print(f"warm, rss={rss_kb()}kB", flush=True)

    meta = meta_path.open("a", encoding="utf-8")
    done = skipped = 0
    bad_desc: set[int] = set()
    t_start = time.time()
    try:
        for di, desc in enumerate(descriptions):
            di_abs = args.offset + di
            if di_abs in bad_desc:
                continue
            for seed_i in range(args.seeds):
                if di_abs in bad_desc:
                    break
                for pi, phrase in enumerate(PHRASES):
                    stem = f"vox_{di_abs:03d}_{seed_i}_{pi}"
                    if all((wav_dir / f"{stem}_t{t:.2f}.wav").exists() for t in tempos):
                        skipped += 1
                        continue
                    text = f"({desc}){phrase}"
                    # A small fraction of seeds produce a runaway render. Retry
                    # once with a distant seed; if it still fails, the chunked
                    # driver moves on to a fresh process for the next voice.
                    wav = None
                    gen_s = 0.0
                    raw_s = 0.0
                    for attempt in range(2):
                        render_seed = 1000 * di_abs + 10 * seed_i + pi + attempt * 7919
                        try:
                            t = time.time()
                            candidate = model.generate(
                                text=text,
                                cfg_value=args.cfg,
                                inference_timesteps=args.timesteps,
                                max_len=args.max_len,
                                seed=render_seed,
                            )
                            gen_s = time.time() - t
                        except Exception as exc:  # a bad render must not kill the batch
                            print(f"  FAIL {stem}/{attempt}: {exc}", file=sys.stderr, flush=True)
                            break
                        candidate = np.nan_to_num(
                            np.asarray(candidate, dtype=np.float32).reshape(-1),
                            nan=0.0, posinf=0.0, neginf=0.0,
                        )
                        raw_s = len(candidate) / sr_out
                        if 0.35 <= raw_s <= 2.6:
                            wav = candidate
                            break
                        print(f"  retry {stem}: raw {raw_s:.2f}s (seed {render_seed})", file=sys.stderr, flush=True)

                    if wav is None:
                        print(f"  skip {stem}: no usable render", file=sys.stderr, flush=True)
                        bad_desc.add(di_abs)
                        print(f"  giving up on description {di_abs}: {desc}", file=sys.stderr, flush=True)
                        break

                    # Save the 48 kHz render once; tempo derivatives come from
                    # the 16 kHz copy below.
                    sf.write(raw_dir / f"{stem}.wav", wav, sr_out, subtype="PCM_16")

                    base16 = librosa.resample(
                        trim_pad(wav, sr_out),
                        orig_sr=sr_out,
                        target_sr=16000,
                    )
                    if not np.isfinite(base16).all():
                        print(f"  skip {stem}: non-finite audio", file=sys.stderr, flush=True)
                        continue
                    for tempo in tempos:
                        y = base16
                        if tempo != 1.0:
                            y = librosa.effects.time_stretch(y, rate=tempo)
                        y = trim_pad(y, 16000)
                        y = fit(y, 16000, args.max_clip_s)
                        if y is None:
                            continue
                        peak = float(np.max(np.abs(y)))
                        if peak > 0:
                            y = (y / peak * 0.90).astype(np.float32)
                        name = f"{stem}_t{tempo:.2f}.wav"
                        sf.write(wav_dir / name, y, 16000, subtype="PCM_16")
                        meta.write(json.dumps({
                            "file": name,
                            "description": desc,
                            "phrase": phrase,
                            "seed": render_seed,
                            "tempo": tempo,
                            "duration_s": round(len(y) / 16000, 3),
                            "raw_s": round(raw_s, 3),
                            "gen_s": round(gen_s, 2),
                        }) + "\n")
                    meta.flush()
                    done += 1
                    if done % 10 == 0:
                        rate = (time.time() - t_start) / done
                        print(f"{done}/{total} clips, {rate:.2f}s/render, rss={rss_kb()}kB", flush=True)
    except KeyboardInterrupt:
        print("interrupted", flush=True)
    finally:
        meta.close()

    print(f"done: {done} renders, {skipped} already present, "
          f"{time.time() - t_start:.0f}s, output={wav_dir}", flush=True)
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
