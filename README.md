# voice-music

Local, voice-controlled Spotify for a home network. An ESP32-S3 board is the
microphone, speaker, OLED, and button terminal; a Rust daemon on a Linux desktop
runs the wake word, local speech-to-text, intent parsing, Spotify search, and
playback control.

No cloud speech services. Audio stays on the LAN.

> **Status:** working prototype. Wake word, streaming ASR, local TTS, Spotify
> playback, OLED, buttons, and TTS model offload are implemented. The Phase 1
> hardware-in-the-loop exit gate passed 23/23 on 2026-11-30. Phase 2 accuracy
> (real-command corpus, language benchmark) and Phase 3 soak/ops remain. Wake-word
> false accepts are an active tuning area; see [Known issues](#known-issues).

## Features

- **Local wake word** — custom microWakeWord model for “Hey, real quick”.
- **Local ASR** — `whisper.cpp` Large-v3-turbo q5_0 over ROCm/HIP, kept warm by a
  small HTTP server.
- **Local TTS** — Qwen3-TTS 0.6B custom voice over ROCm/HIP, with Piper as a
  fallback. Voice can be disabled from the device, which stops the TTS service
  and unloads its RAM/VRAM.
- **Spanish, English, and mixed commands** — deterministic parser for playback,
  transport, volume, queue, seek, repeat/shuffle, now-playing, and TTS control.
- **Spotify via Soloist** — Spotify Connect playback through the official
  headless Soloist client, plus the Spotify Web API for catalog/search/library.
- **Likes and Liked Songs** — like the current track, remove it from Liked Songs,
  and start the Liked Songs context by voice.
- **OLED + physical controls** — square standby eyes that look around and blink,
  a tiny 12-hour clock at the top, a minimal now-playing screen with
  title/artist/progress and a play/pause marker beside the progress bar, a
  mic-driven listening meter, thinking dots, WiFi connecting animation, and
  dedicated prompt, voice, offline, and error screens. Long titles and artists
  scroll continuously through their full text. Push-to-talk, media taps, volume
  buttons, and a long-press TTS toggle with rising/falling confirmation chimes.
- **Authenticated device link** — preshared-key HMAC handshake, replay
  protection, session limits, and a single-device default.
- **Desktop media controls** — a small MPRIS bridge exposes Soloist as
  `voicemusic`, so Quickshell/waybar, `playerctl`, media keys, and other MPRIS
  clients can display and control the same Spotify playback.
- **Systemd-friendly** — ASR, TTS, Soloist, MPRIS bridge, and daemon run as user
  services.

## Architecture

```text
┌──────────────────────── ESP32-S3 ────────────────────────┐
│ I2S mic → pre-roll ring → VAD → wake word → PCM over WS   │
│ OLED status / BOOT taps / Vol+ / Vol− / PTT               │
│ I2S amp ← TTS PCM or local chime                          │
└───────────────────────────┬──────────────────────────────┘
                            │ authenticated WebSocket (trusted LAN)
┌───────────────────────────▼──────────────────────────────┐
│ Rust daemon (voicemusicd)                                 │
│  session FSM → Whisper HTTP → parser → catalog search     │
│  → Soloist WebSocket → feedback → optional Qwen TTS       │
└───────────────┬───────────────────────────┬──────────────┘
                │                           │
      ┌─────────▼─────────┐       ┌─────────▼─────────┐
      │ whisper-server    │       │ Qwen TTS server   │
      │ (ROCm/HIP)        │       │ (ROCm/HIP)        │
      └───────────────────┘       └───────────────────┘
```

The daemon is one process. Whisper and TTS are separate native servers so their
GPU models can be restarted or unloaded independently. Soloist is the third-party
Spotify Connect backend.

## Hardware

Reference build:

- **Terminal:** ESP32-S3 `XH-S3E-AI V1.0` (N16R8), 8 MB PSRAM, 16 MB flash.
- **Audio:** I2S microphone on GPIO 4/5/6; NS4168 I2S amplifier on GPIO 7/15/16.
- **Display:** SSD1306 128×64 OLED on I2C GPIO 41/42.
- **Buttons:** BOOT on GPIO 0, Vol+ on 40, Vol− on 39. WS2812 LED on 48.
- **Host (tested):** Arch Linux, Ryzen 5 5600G, 16 GB RAM, Radeon RX 9060 XT
  (16 GB, `gfx1200`), ROCm, PipeWire. A CPU-only host works for the daemon but
  Whisper/TTS will be much slower.

You do not need the same board, but the pin map and I2S format live in
`firmware/main/board_xh_s3e_ai.h`.

## Repository layout

```text
daemon/          Rust WebSocket daemon, parser, ASR/TTS clients, Spotify adapters
firmware/        ESP-IDF C/C++ firmware, wake model, OLED, audio, buttons
docs/            Specification, verification log, protocol, ADRs, install guide
scripts/         ASR/TTS/Soloist/daemon launch scripts and desktop helpers
tools/           Spotify auth, playlist sync, wake-word training/eval utilities
deploy/systemd/  Example user services
```

## Quick start

See [docs/install.md](docs/install.md) for the full setup. The short version:

```bash
git clone https://github.com/Nexusdeveloper902/voice-music.git
cd voice-music
```

1. **Install the host services** — Spotify Premium, a Spotify Developer app,
   Soloist, `whisper.cpp` with a HIP/CPU build, and the Qwen TTS server.
2. **Authenticate Spotify** with PKCE:

   ```bash
   python3 tools/spotify_auth.py
   ```

3. **Create the config**:

   ```bash
   mkdir -p ~/.config/voice-music
   cp daemon/config.example.toml ~/.config/voice-music/config.toml
   $EDITOR ~/.config/voice-music/config.toml
   ```

4. **Create the device PSK** (32 random bytes, hex or text):

   ```bash
   openssl rand -hex 32 > ~/.config/voice-music/psk
   chmod 600 ~/.config/voice-music/psk
   ```

5. **Start the model servers and daemon**:

   ```bash
   scripts/run-soloist.sh
   scripts/run-asr-server.sh
   scripts/run-qwen-tts.sh
   scripts/run-daemon.sh --check
   scripts/run-daemon.sh
   ```

6. **Flash the board** following [firmware/README.md](firmware/README.md).
   Put the same PSK and the daemon URL in `firmware/main/secrets.h`.

For repeatable startup, copy and adjust the units in
[`deploy/systemd/`](deploy/systemd/).

## Controls

| Control | Action |
|---|---|
| Say “Hey, real quick”, then a command | Voice command |
| Hold BOOT ≥350 ms | Push-to-talk; release to send |
| BOOT 1 tap | Play/pause, or resume the last context |
| BOOT 2 taps | Next track |
| BOOT 3 taps | Previous track |
| Vol+ / Vol− | Volume up/down |
| “Stop” / “Stop the music” / “Turn off the music” | Stop playback and return the OLED to standby |
| “Go to sleep” / “Sleep” / “Good night” | Play the sleep animation, then turn the OLED off; the state survives daemon restarts and board reboots |
| “Wake up” / “Good morning” / “Screen on” | Turn the OLED on and play the wake animation |
| Desktop media widget / media keys | Play/pause, next, previous, seek, volume, shuffle, and repeat through MPRIS (`voicemusic`) |
| Hold Vol+ ~1.8 s | Toggle voice; stops/starts the TTS service and unloads/reloads the model. Rising chime = on, falling = off. |
| “Turn off your voice” / “Apaga tu voz” | Same as hold Vol+ |
| “Turn your voice back on” / “Enciende tu voz” | Re-enable voice |

“Previous” is sent to Spotify twice when the current track is past 3 seconds,
because Spotify’s first previous press restarts the current track.

The open follow-up window is disabled by default. New song/artist requests
always require a fresh wake word (or BOOT push-to-talk).

## Example commands

```text
Play Crimen by Gustavo Cerati
Play my main playlist
Play some music by Soda Stereo
Next / previous / pause / resume
Volume 40 / louder / quieter / mute
Add The Rumbling to the queue
What's playing?
Move playback here
I like this song
Play my liked songs
Turn off your voice
```

The parser is deterministic and local; it does not send text to an LLM by
default.

## Configuration

Start from [`daemon/config.example.toml`](daemon/config.example.toml). Important
sections:

- `[daemon]` — bind address, device allowlist, PSK source, session limit.
- `[asr]` — warm `whisper-server` URL or CLI mode, model path, language, known
  artist list.
- `[tts]` — Qwen endpoint, voice, service name, persisted on/off state file,
  optional Piper fallback.
- `[spotify]` — client ID, token file, market.
- `[player]` — Soloist WebSocket URL.
- `[audio]` — sample format, VAD, pre-roll, and the follow-up window.

The default main-playlist aliases (“my main playlist”, “mi playlist principal”)
resolve to a playlist named **Musica**. Rename your playlist or change the alias
in `daemon/src/intent/parser.rs` if you use a different name.

## Privacy and security

- The daemon has **no TLS** in the default configuration. Run it only on a
  trusted LAN, or put it behind a TLS reverse proxy/VPN.
- The PSK is never stored in the repo. Use `VOICEMUSIC_PSK` or a mode-0600
  `~/.config/voice-music/psk`.
- Spotify tokens live outside the repo in
  `~/.local/share/voice-music/spotify_tokens.json` and are written with mode 0600.
- Never commit `firmware/main/secrets.h`, Wi-Fi credentials, the stock flash
  backup, or captured audio.
- The Soloist WebSocket should bind to `127.0.0.1`; it has no authentication of
  its own.

See [SECURITY.md](SECURITY.md) for the threat model and reporting guidance.

## Testing

```bash
cd daemon
cargo test --lib
cargo test
```

The library suite covers the parser, resolver, protocol, auth, and player
adapters without requiring Spotify or the model servers. Live end-to-end tests
require the services above.

Phase 2 real-command corpus:

```bash
python3 tools/corpus_check.py --output docs/corpus-results-$(date +%F).md
```

This runs 50 English, Spanish, mixed, and ASR-stress prompts, records the
transcript, parsed intent, resolved entity, feedback, and latency, and writes a
per-language/per-category report. Use `--list`, `--start`, `--limit`,
`--category`, or `--language` to run a subset. To rerun only the failures from a
previous report:

```bash
python3 tools/corpus_check.py --failed docs/corpus-results-2026-11-30.md \
  --output docs/corpus-rerun-$(date +%F).md
```

Phase 1 hardware-in-the-loop checks:

```bash
python3 tools/hil_check.py --board-ip <board-ip> --wlan-iface <wifi-interface>
```

This prompts 20 voice commands, the three BOOT gestures, an ICMP jitter/loss
check, RSSI when `--wlan-iface` is given, and a daemon-reconnect check. It writes
a Markdown report and measures wake → transcript → feedback latency from the
daemon journal. Use `--skip-*` to omit a section. The harness needs the daemon’s
debug log line `device feedback sent`; set `RUST_LOG=debug` if it is not already
enabled.

### Soak testing

**Board-only overnight soak** (PC can be off):

- Leave the board on its charger for 24 h. The firmware keeps counters in NVS:
  boots, Wi-Fi connects, WebSocket authenticated connects, wake detections,
  minimum free heap, and maximum uptime.
- When the PC returns, the next connection logs `device diag` with those
  counters. A boot count unchanged from the post-flash value and uptime at least
  24 h means the board survived without a crash/reset. The firmware recreates a
  wedged WebSocket client after two minutes offline, so a sleeping/absent host
  does not require a board reboot.
- **Result:** PASS on 2026-12-01 — 24 h 13 m, boot count unchanged at 2, Wi-Fi
  stable, heap stable after the early drop. Report:
  [`board-soak-2026-12-01.md`](docs/board-soak-2026-12-01.md).

**Host-stack soak** (PC must stay on):

```bash
python3 tools/soak_check.py --hours 2 --interval 60 \
  --board-ip <board-ip> --output ~/voice-music-soak/host
```

It samples daemon/ASR/TTS/Soloist memory and CPU, GPU VRAM, system memory/load,
periodic ASR and TTS health, board ping, and daemon journal events. Add
`--faults` to restart a service every four hours. A full-stack 24 h result still
requires leaving the PC on for 24 h.

Automated fault injection (no speaking required):

```bash
python3 tools/fault_check.py
```

It restarts ASR, the MPRIS bridge, and the daemon, verifies health and board
reconnect, and leaves Soloist and TTS alone so playback is not interrupted.

GitHub Actions runs the daemon library tests and formatting check on pushes and
pull requests.

## Known issues

- **Wake-word false accepts**: the custom model can fire on music, lyrics, or
  short room sounds. The firmware now resets the TFLite streaming state whenever
  the detector returns to idle; this was the cause of repeated “Hmm”/“Okay”
  triggers after a command. A 300 ms pre-roll speech gate rejects clicks/breaths,
  and the v3 model was fine-tuned with those device hard negatives. Disabling the
  wake word during playback remains an option if music is audible to the
  microphone.
- **No AEC**: voice control over loud speakers is unreliable; headphones are the
  primary use case.
- **Follow-up windows** are intentionally off. Clarify/confirm prompts still
  listen for their short answer.
- **TTS model reload** can take seconds when the model files are evicted from
  the page cache. Keeping TTS warm is the default; disabling it frees roughly
  1.0 GiB host RAM and 2.2 GiB VRAM.
- Clear-queue is not implemented because Spotify does not expose a clear-queue
  command. “Dislike” removes the current track from Liked Songs; it does not
  teach Spotify’s recommendations.
- The 24-hour soak and fault-injection suite are not complete.

## Roadmap

1. Wake-word reliability: collect false accepts, retrain hard negatives, and
   optionally add a “wake word off while playing” mode.
2. Phase 1 exit gate: 20 scripted commands, BOOT gestures, latency, RSSI/jitter,
   reconnect, and recorded results.
3. Phase 2 accuracy: real-command corpus, language benchmark, queue/likes,
   playlist edge cases.
4. Phase 3 robustness: 24 h soak, fault injection, circuit breakers, health
   metrics, systemd hardening.
5. Phase 4 polish: AEC, OTA, podcasts/likes, multi-device support.

## Documentation

- [docs/install.md](docs/install.md) — host, Spotify, model, and firmware setup.
- [docs/spec.md](docs/spec.md) — full engineering specification and design rationale.
- [docs/verification.md](docs/verification.md) — verified vs. assumed vs. unknown.
- [docs/protocol.md](docs/protocol.md) — wire protocol reference.
- [docs/adr/](docs/adr/) — architecture decision records.

## License

MIT. See [LICENSE](LICENSE).
