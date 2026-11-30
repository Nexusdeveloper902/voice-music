#!/usr/bin/env python3
"""Build microWakeWord feature mmaps from Piper + VoxCPM + device positives.

The training workspace keeps the datasets outside git.  This script links the
three positive sources into one directory (microWakeWord's Clips loader takes a
single directory) and regenerates the augmented train/validation/test features.

Run from the workspace's training venv:

    ~/src/microwakeword/.venv/bin/python tools/wakeword/prepare_features.py
"""

from __future__ import annotations

import argparse
import os
import shutil
from pathlib import Path


def build_combined(workspace: Path, sources: list[str], dest: Path) -> int:
    if dest.exists():
        shutil.rmtree(dest)
    dest.mkdir(parents=True)
    count = 0
    for source in sources:
        src = workspace / source
        if not src.is_dir():
            print(f"missing positive source: {src}")
            continue
        for wav in sorted(src.glob("*.wav")):
            name = wav.name
            if (dest / name).exists():
                name = f"{src.parent.name}_{name}"
            os.symlink(wav.resolve(), dest / name)
            count += 1
    return count


def main() -> int:
    ap = argparse.ArgumentParser()
    ap.add_argument("--workspace", default=os.path.expanduser("~/src/microwakeword"))
    ap.add_argument(
        "--input-dirs",
        default="generated_pos,generated_vox/wav,generated_user/wav",
        help="comma-separated positive directories relative to the workspace",
    )
    ap.add_argument("--output", default="train/generated_augmented_features_v2")
    ap.add_argument("--combined", default="train/generated_all")
    args = ap.parse_args()

    workspace = Path(args.workspace).expanduser().resolve()
    os.chdir(workspace)

    from mmap_ninja.ragged import RaggedMmap
    from microwakeword.audio.augmentation import Augmentation
    from microwakeword.audio.clips import Clips
    from microwakeword.audio.spectrograms import SpectrogramGeneration

    sources = [s.strip() for s in args.input_dirs.split(",") if s.strip()]
    combined = Path(args.combined)
    count = build_combined(workspace, sources, combined)
    print(f"combined {count} positive clips -> {combined}", flush=True)
    if count == 0:
        return 1

    clips = Clips(
        input_directory=str(combined),
        file_pattern="*.wav",
        max_clip_duration_s=None,
        remove_silence=False,
        random_split_seed=10,
        split_count=0.1,
    )
    print(f"clips after split: {len(clips.clips)}", flush=True)

    augmenter = Augmentation(
        augmentation_duration_s=3.2,
        augmentation_probabilities={
            "SevenBandParametricEQ": 0.1,
            "TanhDistortion": 0.1,
            "PitchShift": 0.1,
            "BandStopFilter": 0.1,
            "AddColorNoise": 0.1,
            "AddBackgroundNoise": 0.75,
            "Gain": 1.0,
            "RIR": 0.0,
        },
        impulse_paths=[],
        background_paths=["fma_16k"],
        background_min_snr_db=-5,
        background_max_snr_db=10,
        min_jitter_s=0.195,
        max_jitter_s=0.205,
    )

    output_dir = Path(args.output)
    if output_dir.exists():
        shutil.rmtree(output_dir)
    output_dir.mkdir(parents=True)

    for split, split_name, repetition, slide in [
        ("training", "train", 2, 10),
        ("validation", "validation", 1, 10),
        ("testing", "test", 1, 1),
    ]:
        out = output_dir / split
        out.mkdir(parents=True)
        spectrograms = SpectrogramGeneration(
            clips=clips,
            augmenter=augmenter,
            slide_frames=slide,
            step_ms=10,
        )
        print(f"generating {split}", flush=True)
        RaggedMmap.from_generator(
            out_dir=str(out / "wakeword_mmap"),
            sample_generator=spectrograms.spectrogram_generator(
                split=split_name, repeat=repetition
            ),
            batch_size=100,
            verbose=True,
        )
    print(f"done -> {output_dir}", flush=True)
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
