# microWakeWord training workspace

The firmware runtime is in `firmware/main/wakeword/` and uses the TFLite
preprocessor model plus the trained streaming model. The training data and
checkpoints live outside the git tree:

```text
~/src/microwakeword/
  .venv                  # Python 3.13: TensorFlow, microWakeWord
  .venv-piper            # Python 3.10: Piper sample generator
  generated_pos/         # 1200 synthetic "hey real quick" clips
  negative_datasets/     # pre-generated microWakeWord negative mmaps
  fma_16k/               # FMA-XS background clips at 16 kHz
  train/                 # generated features + checkpoints
```

Setup summary:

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

Generate positives (the LibriTTS-R generator is ~195 MB):

```bash
cd ~/src/microwakeword
source .venv-piper/bin/activate
PYTHONPATH="$PWD/piper-sample-generator" \
  python -m piper_sample_generator 'hey real quick' \
  --model piper-sample-generator/models/en_US-libritts_r-medium.pt \
  --max-samples 1200 --batch-size 40 --output-dir generated_pos
```

Unzip the negative feature sets (`dinner_party`, `dinner_party_eval`,
`no_speech`, `speech`) under `negative_datasets/`. The `speech` archive had one
truncated mmap in the local download (`voices_lav_far_training_mmap`); it was
excluded rather than used.

Prepare features and train:

```bash
cd ~/src/microwakeword/train
source ../.venv/bin/activate
python prepare_features.py
python -m microwakeword.model_train_eval \
  --training_config=training_parameters.yaml --train 1 \
  --restore_checkpoint 1 --test_tflite_streaming_quantized 1 \
  --use_weights best_weights mixednet \
  --pointwise_filters '64,64,64,64' --repeat_in_block '1, 1, 1, 1' \
  --mixconv_kernel_sizes '[5], [7,11], [9,15], [23]' \
  --residual_connection '0,0,0,0' --first_conv_filters 32 \
  --first_conv_kernel_size 5 --stride 3
```

The output is
`trained_models/wakeword/tflite_stream_state_internal_quant/stream_state_internal_quant.tflite`.
Copy it to `firmware/main/models/wake_model.tflite` and update the cutoff /
sliding-window / arena constants in `firmware/main/wakeword/wakeword.cpp` if
the manifest differs. The model file is git-ignored by `*.tflite`; add it with
`git add -f` when it is final.

The temporary runtime sanity test used the public `Hey Jarvis` model; the
trained model replaces it once evaluation is acceptable.
