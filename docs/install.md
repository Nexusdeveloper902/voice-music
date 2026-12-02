# Installation

This is the long-form setup guide. The scripts assume a Linux desktop and
`bash`; most paths are overridable with environment variables.

## 1. Host prerequisites

- Rust 1.85+ (edition 2024) and Cargo.
- A C/C++ toolchain, `pkg-config`, `cmake`, `git`, `ffmpeg`, `openssl`.
- Python 3.10+ for the Spotify, wake-word, and MPRIS tools.
- `python-dbus-fast` and `python-websockets` for the MPRIS bridge.
- Optional but strongly recommended: an AMD GPU with ROCm/HIP for Whisper and
  Qwen TTS. The daemon itself is CPU-only.
- ESP-IDF 5.5.x for the firmware.
- Spotify Premium account and a Spotify Developer app.
- [Soloist](https://github.com/Killersmath/soloist) (headless Spotify Connect
  client) installed and logged in.

On Arch Linux the desktop-side packages are roughly:

```bash
sudo pacman -S --needed base-devel cmake git ffmpeg openssl python \
  python-dbus-fast python-websockets
```

## 2. Clone and build the daemon

```bash
git clone https://github.com/Nexusdeveloper902/voice-music.git
cd voice-music/daemon
cargo build --release
```

For development, `scripts/run-daemon.sh` uses `cargo run` and accepts
`--check` to validate the config.

## 3. Create the Spotify Developer app

1. Open the Spotify Developer Dashboard and create an app.
2. Add this redirect URI exactly:
   `http://127.0.0.1:8888/callback`
3. Copy the **Client ID** (not the secret; the PKCE flow does not use a secret).
4. Save it outside the repo:

```bash
mkdir -p ~/.config/voice-music
printf '%s\n' 'YOUR_CLIENT_ID' > ~/.config/voice-music/spotify_client_id
chmod 600 ~/.config/voice-music/spotify_client_id
```

Alternatively set `SPOTIFY_CLIENT_ID` in the environment.

Authenticate:

```bash
python3 tools/spotify_auth.py
```

The tool opens a browser, captures the callback on `127.0.0.1:8888`, and writes
`~/.local/share/voice-music/spotify_tokens.json` with mode 0600.

## 4. Configure the daemon

```bash
mkdir -p ~/.config/voice-music
cp daemon/config.example.toml ~/.config/voice-music/config.toml
$EDITOR ~/.config/voice-music/config.toml
```

At minimum set:

```toml
[daemon]
device_allowlist = ["esp32-s3-device-id"] # the ID you put in firmware secrets.h
psk_env = "VOICEMUSIC_PSK"
# psk_file = "~/.config/voice-music/psk"

[asr]
server_url = "http://127.0.0.1:8080/inference"

[tts]
enabled = true
engine = "qwen"
url = "http://127.0.0.1:8870/v1/audio/speech"
service = "voice-music-tts.service"
state_file = "~/.local/state/voice-music/tts_enabled"

[spotify]
client_id = "YOUR_CLIENT_ID"
tokens_file = "~/.local/share/voice-music/spotify_tokens.json"

[player]
soloist_ws = "ws://127.0.0.1:9091"
```

Create the PSK:

```bash
openssl rand -hex 32 > ~/.config/voice-music/psk
chmod 600 ~/.config/voice-music/psk
```

The same string must be compiled into the firmware as `DEVICE_PSK` (or
provisioned another way).

Validate:

```bash
cd daemon
cargo run -- --config ~/.config/voice-music/config.toml --check
```

## 5. Whisper ASR server

Build `whisper.cpp` with the backend you want. The reference scripts expect:

```text
~/src/whisper.cpp/build-hip/bin/whisper-server
~/src/whisper.cpp/models/ggml-large-v3-turbo-q5_0.bin
```

Override with:

```bash
export WHISPER_BIN=/path/to/whisper-server
export ASR_MODEL=/path/to/ggml-large-v3-turbo-q5_0.bin
scripts/run-asr-server.sh
```

The server listens on `127.0.0.1:8080` and keeps the model warm. `[asr]
server_url` must point at it. If you prefer the CLI/on-demand mode, leave
`server_url` empty; the daemon invokes `whisper-cli` per utterance.

## 6. Qwen TTS server

The daemon expects an OpenAI-compatible endpoint at
`http://127.0.0.1:8870/v1/audio/speech`. `scripts/run-qwen-tts.sh` expects:

```text
~/apps/qwen-tts-cpp-server/build-hip/tts-server
~/apps/qwen-tts-cpp-server/models/qwen-talker-0.6b-customvoice-Q4_K_M.gguf
~/apps/qwen-tts-cpp-server/models/qwen-tokenizer-12hz-Q4_K_M.gguf
```

Override with `QWEN_TTS_DIR`, `QWEN_TTS_BIN`, `QWEN_TTS_MODEL`, or
`QWEN_TTS_CODEC`. The default voice is `vivian`; change `[tts] voice` after
listening to the available voices in the server.

Piper is an optional CPU fallback. Set `[tts] fallback_piper = true` and point
`command`/`piper_voice` at a local Piper install if you want speech when the
Qwen server is unavailable.

## 7. Soloist

Install Soloist and create its API key/data directory. The run script uses
`SOLOIST_BIN` and `SOLOIST_WS`:

```bash
export SOLOIST_BIN="$HOME/apps/soloist/soloist"
export SOLOIST_WS="127.0.0.1:9091"
scripts/run-soloist.sh
```

Soloist’s mDNS advertisement can pick a Docker/ZeroTier bridge address. The
script builds a small `getifaddrs` filter and binds the advertisement to the LAN
interface; set `SOLOIST_LAN_IFACE` if auto-detection is wrong.

In Spotify, open the Connect device picker and select **Voice Music** once.

## 8. Run the daemon

```bash
scripts/run-daemon.sh --check
scripts/run-daemon.sh
```

The daemon listens on `0.0.0.0:8765` by default. This is a trusted-LAN service
with no TLS; change `[daemon] bind` to `127.0.0.1:8765` if you use a tunnel or
reverse proxy.

## 9. Systemd user services

Example units are in [`deploy/systemd/`](../deploy/systemd/). Adjust paths, then:

```bash
mkdir -p ~/.config/systemd/user
cp deploy/systemd/*.service ~/.config/systemd/user/
systemctl --user daemon-reload
systemctl --user enable --now voice-music-asr voice-music-tts soloist \
  voice-music-mpris voicemusicd
```

The TTS unit is intentionally started/stopped by the daemon when voice is
toggled. Leave it enabled if you want it available at login; the persisted
`tts_enabled` state overrides it at daemon startup.

`voice-music-mpris` registers `org.mpris.MediaPlayer2.voicemusic` with the
session bus. The bar's existing MPRIS media widget, `playerctl`, and media keys
should list and control `voicemusic` after the service starts.

## 10. Build and flash the firmware

```bash
cp firmware/main/secrets.example.h firmware/main/secrets.h
chmod 600 firmware/main/secrets.h
$EDITOR firmware/main/secrets.h
```

Set:

- `DEVICE_ID` — a stable ID, also listed in `[daemon] device_allowlist`.
- `DEVICE_PSK` — the same PSK as `~/.config/voice-music/psk`.
- `DAEMON_WS_URI` — `ws://<daemon-lan-ip>:8765/`.
- Optional Wi-Fi fallback credentials if the stock NVS namespace is empty.

Build and flash:

```bash
. ~/esp/esp-idf/export.sh
cd firmware
idf.py build
idf.py -p /dev/ttyACM0 flash monitor
```

Do **not** erase the NVS partition on first flash: the firmware reads the stock
`wifi` NVS namespace (`ssid`, `password`) for provisioning. See
[firmware/README.md](../firmware/README.md) for board details.

## 11. Verify

```bash
cd daemon
cargo test --lib
cargo test
```

Then:

1. Watch the OLED for `READY`.
2. Hold BOOT and say “play The Rumbling by SiM”; release.
3. Verify the daemon log shows the transcript and Soloist starts playback.
4. Say “turn off your voice”; you should hear the falling chime and the OLED
   should show `VOICE / Voice off`. Confirm `voice-music-tts` stops.
5. Long-press Vol+; you should hear the rising chime and the unit should start
   again.

## Troubleshooting

- **`device authenticated` never appears:** check the PSK, device ID allowlist,
  daemon bind address, and that the board can reach the host.
- **ASR HTTP errors:** `curl http://127.0.0.1:8080/` and check the ASR service.
- **TTS is silent:** verify the Qwen server on port 8870 and that
  `[tts] enabled = true`; check `~/.local/state/voice-music/tts_enabled`.
- **Wrong Spotify device:** select **Voice Music** in Spotify Connect; the daemon
  can send a transfer command but Soloist must be logged in.
- **No wake word:** check the wake model and serial log; the phrase is
  “Hey, real quick”.
