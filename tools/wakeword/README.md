# microWakeWord training workspace

The firmware runtime is in `firmware/main/wakeword/` and uses the TFLite
preprocessor model plus the trained streaming model.  Training data and
checkpoints live outside the git tree:

```text
~/src/microwakeword/
  .venv                  # Python 3.13: TensorFlow, microWakeWord
  .venv-piper            # Python 3.10: Piper sample generator
  generated_pos/         # 1200 Piper "hey real quick" clips (old set)
  generated_vox/         # VoxCPM2 voice-design clips (new set)
  generated_user/        # ESP32 push-to-talk clips (real mic/room)
  user_raw/              # raw ESP32 dumps awaiting import
  user_eval/             # held-out device takes (not trained on)
  negative_datasets/     # pre-generated microWakeWord negative mmaps
  fma_16k/               # FMA-XS background clips at 16 kHz
  train/                 # generated features + checkpoints
```

## VoxCPM2 positives

VoxCPM2 is a 2B multilingual TTS with **voice design**: a natural-language
description creates a fresh voice, so 80 descriptions cover a much wider
speaker/accent/pace range than the old single-voice Piper set.  It is a
throwaway data generator, not part of the runtime.

The local install is Python 3.14 + the Arch `python-pytorch-rocm` package
(`/usr/lib/python3.14/site-packages/torch`), plus `librosa` and
`transformers==4.57.1`:

```bash
/usr/bin/python3.14 -m venv --system-site-packages ~/src/voxcpm-venv
git clone --depth 1 https://github.com/OpenBMB/VoxCPM.git ~/src/voxcpm-src
cd ~/src/voxcpm-src
git apply ~/Documents/voice-music/tools/wakeword/patches/voxcpm-low-ram.patch
VIRTUAL_ENV=~/src/voxcpm-venv uv pip install --no-deps -e .
VIRTUAL_ENV=~/src/voxcpm-venv uv pip install \
  'transformers==4.57.1' librosa einops safetensors soundfile \
  inflect wetext simplejson sortedcontainers addict regex
```

The patch loads safetensors straight to VRAM instead of staging a second
4.3 GB copy in host RAM.  Without it a 16 GB desktop swaps hard (114 s load).
A max-length runaway also leaves VoxCPM's streaming state unusable, so
`run_vox_batch.sh` gives each voice its own fresh process and skips voices that
cannot produce a clean 0.35–2.6 s render.

Generate or resume (existing clip names are skipped; one fresh process per
voice, so a bad render cannot poison the rest):

```bash
cd ~/Documents/voice-music
./tools/wakeword/run_vox_batch.sh
```

The underlying command is:

```bash
OMP_NUM_THREADS=4 MKL_NUM_THREADS=4 TQDM_DISABLE=1 \
TORCH_ROCM_AOTRITON_ENABLE_EXPERIMENTAL=1 \
HF_HOME=$HOME/.cache/huggingface \
nice -n 10 ~/src/voxcpm-venv/bin/python -u tools/wakeword/generate_voxcpm.py \
  --out ~/src/microwakeword/generated_vox --seeds 3 --tempos 1.0,1.15,1.3
```

Each render produces a 48 kHz source and 16 kHz clips at 1.0/1.15/1.3/1.45×
tempo.  The user speaks fast, so the fast variants are intentional.  The
generator skips renders longer than 2.6 s (bad VoxCPM seeds) and retries with a
different seed.

## Device positives (your voice/room)

Hold BOOT and say “Hey, real quick”.  `voicemusicd` writes each utterance to
`/tmp/opencode/utterance-*.wav` (`VOICEMUSIC_DUMP_AUDIO=1` is set in the user
service).  Start the collector first, then do roughly 20 takes: 5 normal and 5
fast close to the board, then 5 normal and 5 fast at ~2 m.  Ignore TTS replies.

```bash
cd ~/Documents/voice-music
./tools/wakeword/collect_device_positives.sh
```

Import them (trims silence, caps to 1.45 s, emits fast tempo variants, and holds
out every 5th take in `user_eval/`):

```bash
python3 tools/wakeword/import_user_positives.py
```

## Features and training

Piper (1200) + VoxCPM2 + device clips are linked into `train/generated_all`,
augmented with FMA background noise, and split 90/5/5:

```bash
cd ~/Documents/voice-music
./tools/wakeword/train_wakeword.sh
```

This runs `tools/wakeword/prepare_features.py`, then 6000 steps of mixednet
(`64,64,64,64`, mixconv `[5],[7,11],[9,15],[23]`, stride 3) using
`tools/wakeword/training_parameters.yaml`.  If the run is interrupted, resume
from the checkpoint without rebuilding features:

```bash
RESUME=1 ./tools/wakeword/train_wakeword.sh
```

Output:

```text
~/src/microwakeword/train/trained_models/wakeword_v3/
  tflite_stream_state_internal_quant/stream_state_internal_quant.tflite
  tflite_stream_state_internal_quant/tflite_streaming_roc.txt
```

Evaluate on real device takes (and real command negatives):

```bash
~/src/microwakeword/.venv/bin/python tools/wakeword/eval_model.py \
  --model ~/src/microwakeword/train/trained_models/wakeword_v3/tflite_stream_state_internal_quant/stream_state_internal_quant.tflite \
  --positives ~/src/microwakeword/user_eval \
  --negatives /tmp/opencode
```

`eval_model.py` creates a fresh TFLite interpreter for every clip. The streaming
model carries convolution/resource-variable state; sharing one interpreter makes
the score depend on the previous clip and produces misleading “4/4” results.
The firmware does the same reset in `wakeword_set_enabled(true)` via
`MicroInterpreter::Reset()`.

## Hard negatives and state reset

The firmware resets the TFLite state whenever the wake word is re-enabled. If
you add a new false-wake recording:

```bash
cd ~/Documents/voice-music
# Put raw 16 kHz mono clips here (not committed):
mkdir -p ~/src/microwakeword/user_false_wakes/wav
cp /tmp/opencode/utterance-*-pre-*.wav ~/src/microwakeword/user_false_wakes/wav/
```

Generate negative features and add a provider to
`training_parameters.yaml`:

```bash
~/src/microwakeword/.venv/bin/python tools/wakeword/prepare_features.py \
  --workspace ~/src/microwakeword \
  --input-dirs user_false_wakes/wav \
  --combined user_false_wakes/all \
  --output negative_datasets/user_false_wakes
```

```yaml
  - features_dir: negative_datasets/user_false_wakes
    sampling_weight: 30.0
    penalty_weight: 1.0
    truth: false
    truncation_strategy: random
    type: mmap
```

Real device wake pre-rolls can be added as a separate positive provider with
`truth: true` (for example `train/generated_device_new_features`). Keep the raw
audio and feature mmaps outside git; only the final `.tflite` and the training
manifest are committed.

Copy the TFLite to `firmware/main/models/wake_model.tflite`, then update
`kProbabilityCutoff`, `kSlidingWindow`, and the arena sizes in
`firmware/main/wakeword/wakeword.cpp` from the trained manifest/ROC report.
The model file is git-ignored by `*.tflite`; add it with `git add -f` when it is
final.

## Legacy Piper setup

```bash
uv python install 3.13 3.10
git clone --depth 1 https://github.com/kahrendt/microWakeWord.git \
  ~/src/microwakeword/microWakeWord
git clone --depth 1 https://github.com/rhasspy/piper-sample-generator.git \
  ~/src/microwakeword/piper-sample-generator
uv venv --python 3.13 ~/src/microwakeword/.venv
uv pip install --python ~/src/microwakeword/.venv/bin/python \
  -e ~/src/microwakeword/microWakeWord tensorboard
uv venv --python 3.10 ~/src/microwakeword/.venv-piper
uv pip install --python ~/src/microwakeword/.venv-piper/bin/python \
  --index-url https://download.pytorch.org/whl/cpu torch torchaudio
uv pip install --python ~/src/microwakeword/.venv-piper/bin/python \
  piper-sample-generator
```

```bash
cd ~/src/microwakeword
source .venv-piper/bin/activate
PYTHONPATH="$PWD/piper-sample-generator" \
  python -m piper_sample_generator 'hey real quick' \
  --model piper-sample-generator/models/en_US-libritts_r-medium.pt \
  --max-samples 1200 --batch-size 40 --output-dir generated_pos
```
