# voice-music

Local, voice-controlled Spotify for a single home network.

An ESP32-S3 board acts as an always-on microphone/UI terminal. A Rust daemon on an Arch Linux desktop does wake-word follow-up, ASR, intent parsing, Spotify catalog search, and playback control. Audio never goes to a cloud speech service.

**Status:** engineering specification v0.4; daemon working, firmware Wi-Fi/WebSocket/Push-to-talk verified end-to-end. Wake word, VAD/pre-roll, and TTS remain. The stock firmware was backed up before the bring-up image was flashed.

## Implementation status

Working in `daemon/`:

- Config loading/validation, PSK/HMAC WebSocket authentication, replay protection, protocol codec, session limits.
- Deterministic parser for the core command set, including TTS on/off, volume, mute/unmute, transport, queue, seek, shuffle/repeat, and playback transfer.
- Soloist WebSocket client for state, play/pause, next/previous, volume, seek, and `activate`.
- Playback controller for BOOT `play_pause_or_last`, persisted last context, mute/unmute restore, and state confirmation.
- ASR adapter that invokes the HIP `whisper-cli` and returns a transcript; end-to-end voice → parser → player path is tested with mocks. A live synthetic-speech test (`flite` → daemon → Whisper → parser → `config.set`) is also verified.
- 48 unit tests and 3 integration tests passing.
- Live Soloist verification: logged in/active, play/pause, next/previous, playlist-context playback, queue add, and voice “move playback here” → `activate`. Idle RSS ~53 MB, CPU ~0.2%.
- Live Web API verification: PKCE auth, refresh-token rotation, track/artist/playlist search, personal playlists, and voice playback of “The Rumbling by SiM”, “some music by Soda Stereo”, “add The Rumbling to the queue”, and “play my playlist Rock”.
- Warm ASR: `whisper-server` keeps the pre-quantized **Large-v3-turbo q5_0** loaded at `127.0.0.1:8080`; “play the album El regreso” resolves to Andrés Calamaro’s saved album in ~0.9 s end-to-end.
- Resource note: q5_0 is 548 MB on disk, ~386–411 MB RSS, and ~2.0 GB total VRAM used; f16 was 1.6 GB / ~374 MB / ~2.9 GB. It transcribed the 11 s JFK clip in 0.35 s. This is still above the 300 MB Small idle target, but the quantization saves roughly 0.9 GB VRAM with the same transcripts in our tests.

In `firmware/`:

- Wi-Fi station connect using the stock NVS `wifi` credentials, with an optional compile-time fallback.
- WebSocket client to the daemon with the challenge/auth HMAC-SHA256 handshake; the daemon enforces replay protection and session limits.
- Hold BOOT ≥350 ms to stream 20 ms PCM frames; release to send `utterance.end`. Single/double/triple BOOT taps send `play_pause_or_last`/`next`/`previous`.
- OLED status text and feedback text, with the Adafruit 5×7 font vendored under its BSD license.
- Verified on the board: NVS Wi-Fi join (`PEREZ`, WPA3-SAE, RSSI -46, IP `192.168.40.221`) and the full challenge/HMAC handshake (`authenticated; session=...`); the daemon shows the TCP session from the board. The NS4168 amp enable (GPIO17) is held low and the boot chime is disabled; speaker output will be enabled only for TTS. Build is clean against ESP-IDF v5.5.6 with `espressif/esp_websocket_client` 1.8.0; app image 0xedb90 bytes.

Verified locally:

- `whisper.cpp` built with HIP; `ggml-small.bin` smoke test transcribed 11 s of JFK audio in ~0.86 s on the RX 9060 XT. Large-v3-turbo took ~3.33 s plus ~2.2 s load on the same clip; this supports keeping Small warm, not a corpus result.
- `ggml-large-v3-turbo.bin` downloaded for the corpus benchmark.
- Spotify Soloist 1.4.0.23 installed and running its WS on `127.0.0.1:9091` (port 9090 is Cockpit). Its official WS reference documents `play.uri` for track/album/playlist/episode and an `activate` command; live playback still needs Spotify Connect login. `scripts/run-soloist.sh` filters `getifaddrs` so Soloist advertises the LAN address instead of a Docker bridge.

Board bring-up is also flashed: ESP-IDF v5.5.6, SSD1306 OLED, NS4168 speaker path, I2S microphone, BOOT/Vol+/Vol− inputs, 8 MB PSRAM. The first audio pass uses the stock 32-bit I2S slot format and reports ~1.5–2.5k AC RMS in a quiet room. The boot beep and OLED pattern were confirmed by the user. The Wi-Fi/WebSocket transport is flashed and authenticated; hold-BOOT streaming has played “The Rumbling by SiM” end-to-end. The Soda Stereo failure was a parser bug, not ASR: the transcript was exact, but “some music” was parsed as a track title; the artist regex is fixed.

Not implemented yet: wake word, firmware VAD/pre-roll trimming, TTS audio, semantic router, systemd units, and the 24 h soak. See [`docs/spec.md`](docs/spec.md) for the full design.

### Run the daemon

```bash
# Warm Large-v3-turbo ASR on 127.0.0.1:8080:
scripts/run-asr-server.sh

# Soloist reads its API key from its data dir; never pass it on the command line.
scripts/run-soloist.sh

# In another terminal:
scripts/run-daemon.sh --check
scripts/run-daemon.sh
```

The default config is `~/.config/voice-music/config.toml`; the PSK is read from
`~/.config/voice-music/psk` (mode 0600). The daemon listens on `0.0.0.0:8765`
only on a trusted LAN; set `daemon.bind` accordingly.

### Model resource modes

Two desktop entries are installed/refreshed with:

```bash
scripts/install-desktop-entries.sh
```

- **Voice Music: Normal Operation** starts the warm q5_0 whisper-server and the
  daemon pointed at it. The model stays resident for low command latency.
- **Voice Music: Offload Models** stops the warm server and starts the daemon in
  on-demand mode. No ASR model is resident; each request runs `whisper-cli`
  against the q5_0 model and the process exits immediately afterward.

Both entries call `scripts/voice-music-mode.sh`, which is serialized with
`flock`, verifies the listener, and is idempotent: clicking the current mode
twice does not restart anything. Mode state and logs live in
`~/.local/state/voice-music/`.

The on-demand path currently covers ASR. TTS/LLM processes are not implemented
yet; when they are, their lifecycle should use the same mode switch.

### Build and flash the firmware

```bash
cp firmware/main/secrets.example.h firmware/main/secrets.h
# Set DEVICE_PSK from ~/.config/voice-music/psk and DAEMON_WS_URI to the PC IP.
chmod 600 firmware/main/secrets.h
. ~/esp/esp-idf/export.sh
cd firmware
idf.py build
idf.py -p /dev/ttyACM0 flash monitor
```

`firmware/main/secrets.h` is git-ignored. The firmware first reads the stock
`wifi` NVS namespace (`ssid`, `password`); if that is unavailable, define
`WIFI_SSID`/`WIFI_PASS` in `secrets.h`. The first flash must not erase NVS.
Hold BOOT for at least 350 ms to talk; release to submit. A quick tap is
play/pause, two taps next, three taps previous.

## Hardware

- **Terminal:** ESP32-S3 `XH-S3E-AI V1.0` (N16R8), 8 MB PSRAM, 16 MB flash, 2.4 GHz Wi-Fi.
- **Verified I/O:** I2S mic on GPIO 4/5/6; NS4168 I2S amp on 7/15/16; SSD1306 128×64 OLED on I2C 41/42; buttons on 0/40/39; WS2812 LED on 48.
- **Host:** Arch Linux, Ryzen 5 5600G, 16 GB RAM, RX 9060 XT (`gfx1200`, 16 GB), ROCm 10.1, PipeWire 1.6.11.
- **Playback:** Spotify Soloist (official headless Connect client), with the Spotify Web API for catalog/search/library and the `PlayerBackend` trait for fallbacks.

## Architecture at a glance

```text
ESP32-S3: wake word → mic capture + pre-roll + VAD → WebSocket PCM
PC:       WS/auth → session/utterance FSM → whisper.cpp worker
          → parser (optional semantic router → LLM fallback)
          → Spotify search/resolver → Soloist playback
          → state confirmation → OLED feedback
```

No microservices. One Rust daemon, one native ASR worker process (for crash/VRAM isolation), and the third-party Soloist process.

## Documentation

- [`docs/spec.md`](docs/spec.md) — full engineering specification: architecture, firmware, daemon, protocol, state machines, ASR/backend comparisons, catalog resolution, command design, error handling, testing, roadmap.
- [`docs/verification.md`](docs/verification.md) — what is verified vs assumed vs unknown, with evidence and dates.
- [`docs/protocol.md`](docs/protocol.md) — wire protocol quick reference.
- [`docs/adr/`](docs/adr/) — architecture decision records.

## Safety and secrets

- The full 16 MB stock flash image is at `backups/xh-s3e-ai-stock-2026-11-27.bin` (mode `0600`). It may contain Wi-Fi credentials and device tokens. `backups/` is gitignored; do not share or commit it.
- Restore only when needed:
  ```bash
  esptool --port /dev/ttyACM0 --baud 921600 write-flash 0 backups/xh-s3e-ai-stock-2026-11-27.bin
  ```
- Never commit Spotify tokens, the Soloist API key, or the device PSK.
- Bind the Soloist WebSocket to `127.0.0.1`; it has no built-in auth.
- Speech is never executed as shell. Only typed, validated commands reach the player.

## Decisions (2026-11-27)

- Wake phrase: **“Hey, real quick”**, provisional. It is three syllables but still a common conversational phrase, so false accepts are the main risk; retrain a longer phrase if FAR is too high.
- Button mapping: BOOT single tap = play/pause, or resume the last context when idle; double tap = next; triple tap = previous; long press = listen/PTT. Vol+/− are unbound.
- Volume: voice-only (“volume up/down”, “volume 40”, “louder”, “quieter”, “mute”, “unmute”). No physical volume controls.
- Phone transfer: voice “move playback here” via the Spotify Web API; manual Connect also works.
- TTS: optional Piper on the PC, default on; enable/disable by voice (“disable your voice” / “you can talk again”); OLED remains the primary feedback channel.
- Last context: the daemon persists the last successfully started playlist/album/artist; one tap after idle resumes it.
- LLM: GPU preferred, CPU fallback, both loaded on demand and unloaded when idle.
- Intent routing: parser first; optional embedding router for no-slot command paraphrases (TTS/volume/transport); the LLM keeps entity/slot extraction. See ADR-009; disabled until the Phase 2 gate.

## Next step

Phase 0 verification spikes, in this order:

1. Soloist: install, API key, WS capability test (URI/context play, queue, state, sink following, RSS/CPU).
2. Spotify Web API: create the developer app, PKCE, verify search/playlists/device transfer in 2026.
3. `whisper.cpp`: build HIP/Vulkan/CPU, benchmark Small vs Large-v3-turbo on the 100+ corpus.
4. microWakeWord: train “Hey, real quick”, integrate, measure FAR/FRR; have a longer phrase ready as fallback.
5. Board: loopback, OLED/buttons, Wi-Fi latency, wake-word trim.
