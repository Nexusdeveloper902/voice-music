# Local Voice-Controlled Spotify System — Engineering Specification

**Status:** Draft v0.4 — architecture and technical investigation only. No production implementation yet.
**Date:** 2026-11-27
**v0.4 changes:** optional embedding intent router for no-slot command paraphrases added as a Phase 2 experiment; parser remains first, and the LLM keeps entity/slot extraction.
**v0.3 changes:** wake phrase “Hey, real quick”; BOOT media gestures (1 tap = play/pause or resume last context, 2 = next, 3 = previous); TTS is enabled/disabled by voice. **v0.4 changes:** Vol+/− adjust volume; hold Vol+ for ~1.8 s toggles TTS, stopping the model server and freeing its RAM/VRAM; the runtime choice persists across restarts.
**Target:** ESP32-S3 `XH-S3E-AI V1.0` voice terminal + Arch Linux desktop
**Companion document:** [`verification.md`](verification.md) — verified facts, sources, assumptions, unknowns.

---

## 0. Reading guide

This document is deliberately opinionated, but it distinguishes four kinds of statements:

- **Verified** — measured on this machine or documented by a primary source. See `verification.md`.
- **Chosen** — an architectural decision made here, with alternatives and trade-offs.
- **Provisional** — a decision that depends on a Phase 0 measurement.
- **Unknown** — explicitly flagged; do not build a hard dependency on it yet.

The system is a local appliance, not a cloud platform. The design therefore favours one daemon, one native ASR worker, and one third-party playback process over a mesh of services.

---

## 1. Executive summary

The system turns an ESP32-S3 board into a wireless microphone/UI terminal and keeps all recognition, language understanding, catalog search, and playback control on the desktop.

Data path:

1. The ESP32 continuously runs a small wake-word model.
2. On wake, it opens (or reuses) a WebSocket to the PC and streams 16 kHz mono PCM, including a short pre-roll.
3. The PC daemon buffers the audio, runs VAD, and sends the utterance to a local `whisper.cpp` worker.
4. A deterministic parser turns the transcript into a typed command. An optional semantic intent router handles no-slot command paraphrases; a small local LLM is the fallback for entity slots and unusual phrasing. The parser is always tried first.
5. The catalog resolver searches Spotify and ranks candidates. Ambiguous results trigger a clarification instead of a wrong track.
6. The player adapter sends the resolved URI/context to Spotify Soloist (official headless Connect client), or falls back to the Spotify Web API for operations Soloist does not expose.
7. The daemon confirms the resulting state, then updates the ESP32 OLED/LED and keeps the session open briefly for follow-ups ("skip", "louder").

Key verified facts:

- The board is an ESP32-S3 with **8 MB PSRAM**, **16 MB flash**, a working I2S microphone on GPIO 4/5/6, an NS4168 I2S amplifier on GPIO 7/15/16, a 128×64 SSD1306 OLED on I2C GPIO 41/42, and buttons on GPIO 0/40/39.
- The desktop runs Arch Linux, a Ryzen 5 5600G, an RX 9060 XT (`gfx1200`, 16 GB VRAM), **ROCm 10.1**, and a HIP-enabled `llama.cpp`. `whisper.cpp` HIP is therefore plausible but still unproven.
- Spotify Soloist is an **official** headless Connect client with a local WebSocket API. It is the primary backend candidate, subject to a Phase 0 capability test.
- The stock XiaoZhi firmware was backed up in full before the bring-up image was flashed. Its assets contain the stock `wn9_alexa` wake-word model; the user wants a custom phrase.

Key risks:

- Soloist may not expose arbitrary-URI playback through its WebSocket API; the Web API may be required for that.
- Spotify Web API access rules for a newly created app in 2026 are unverified.
- `microWakeWord` training/integration is real work; there is no runtime "any word" model.
- Whisper Small may be too weak for code-switched foreign names; a larger model or escalation policy may be required.
- The PC has 16 GB RAM and the GPU is shared with games; resource policy must be explicit.
- Acoustic echo is manageable with headphones, but not solved for speaker playback.

---

## 2. Goals, non-goals, constraints

### 2.1 Goals

- Natural-language voice control of Spotify Premium with arbitrary song, artist, album, and playlist names.
- English command language, with Spanish/Japanese/Korean names preserved rather than translated.
- Fully local ASR and intent processing; no cloud speech services.
- Always-on wake word on the ESP32; no PC-side continuous audio upload.
- Lightweight idle behaviour: daemon stays resident, ASR model unloads or stays small, GPU not held unnecessarily.
- Clear separation between capture, ASR, intent, catalog, playback, and UI.
- OLED feedback with expressions, status, now-playing metadata, progress, and physical media controls.
- Replaceable backends: Soloist today, librespot/Web API alternatives without redesign.
- Testable components and a measurable acceptance gate before "it works".

### 2.2 Non-goals (for the first usable version)

- Multi-room audio, multi-user profiles, or a mobile app.
- A full Spotify browsing UI on the PC.
- Cloud ASR/TTS, LangChain-style agents, or a distributed service mesh.
- Bit-perfect/lossless guarantees. Soloist may provide lossless; it is not a requirement.
- Arbitrary shell command execution from speech.
- Home-automation control beyond Spotify.
- Wake-word detection on the PC as the primary path (allowed only as a fallback experiment).

### 2.3 Constraints

- ESP32-S3: 8 MB PSRAM, 16 MB flash, 2.4 GHz Wi-Fi only, single omnidirectional MEMS mic, small speaker amplifier.
- Desktop: Arch Linux, Hyprland/Wayland, PipeWire, Ryzen 5 5600G, RX 9060 XT 16 GB, 16 GB DDR4, ROCm 10.1.
- GPU is shared with games and other inference; VRAM availability cannot be assumed.
- The PC is normally on, but the design must not depend on the Hyprland session for playback.
- The user mostly uses headphones; speaker playback is a degraded mode until AEC is addressed.
- The user can provide 100+ recorded utterances for benchmarking.

### 2.4 Proposed acceptance criteria

These are targets to confirm, not measured results.

| Criterion | Target |
|---|---|
| Intent accuracy on the 100+ corpus | ≥ 95% |
| Entity recall (song/artist/album) | ≥ 90% |
| Resolver top-1 when the request is unambiguous | ≥ 90% |
| End-of-speech to Spotify action, GPU, p95 | ≤ 4 s |
| Same, CPU fallback, p95 | ≤ 8 s |
| False wakes, headphones, music playing | ≤ 1 per hour |
| Idle daemon RSS | ≤ 100 MB |
| Idle total with warm Small model | ≤ 300 MB |
| Session reconnect after Wi-Fi drop | ≤ 5 s |
| Unconfirmed success claims | zero |
| Semantic router wrong execution (if enabled) | zero on held-out no-slot set |
| Semantic router p95 inference (if enabled) | ≤ 200 ms |
| 24 h soak | no crash, no leaked sessions, bounded memory |

---

## 3. Verified baseline

Full evidence is in [`verification.md`](verification.md). Summary:

### 3.1 Desktop

- Arch Linux, kernel 7.3.5, Ryzen 5 5600G (6C/12T), 15 GiB RAM, RX 9060 XT (`gfx1200`, 16 GB), ROCm **10.1**.
- `llama.cpp` is built with HIP and sees the GPU; 16,206 MiB free at inspection.
- PipeWire 1.6.11 + WirePlumber + EasyEffects; default sink is analog stereo; HDMI sink is the monitor.
- Rust 1.95, Python 3.14, CMake 4.5, ffmpeg 9.1, Opus, ONNX Runtime ROCm, PyTorch ROCm.
- No Spotify client, no `whisper.cpp`, no ESP-IDF installed.

### 3.2 Board

- ESP32-S3 QFN56 v0.2, 240 MHz, 8 MB PSRAM, 16 MB flash, MAC `84:c7:bb:59:84:0c`.
- Stock firmware (backup): XiaoZhi `bread-compact-wifi`, SSD1306 128×64, WakeNet `wn9_alexa`, cloud endpoint `wss://api.tenclass.net/xiaozhi/v1/`.
- Pins: mic 4/5/6; amp 7/15/16; OLED 41/42; BOOT 0; Vol+ 40; Vol− 39; LED 48; touch 47 (possibly unpopulated).
- Full flash backup: `backups/xh-s3e-ai-stock-2026-11-27.bin`, 16 MiB, SHA-256 `9347ce3b...`, mode `0600`.

---

## 4. Overall architecture

```text
┌─────────────────────────────┐            Wi-Fi 2.4 GHz             ┌────────────────────────────────────┐
│ ESP32-S3 XH-S3E-AI          │   WebSocket: JSON control + PCM      │ Arch Linux desktop                 │
│                             │ ◄──────────────────────────────────► │                                    │
│  I2S mic ──► VAD ──► frames │                                      │  voicemusicd (Rust, tokio)         │
│      │                      │                                      │   ├─ WS server + auth              │
│      └─► wake word          │                                      │   ├─ connection/session manager    │
│                             │                                      │   ├─ utterance buffer + VAD        │
│  SSD1306 OLED (128×64)      │                                      │   ├─ ASR manager ──► asr-worker    │
│  buttons: BOOT media        │                                      │   ├─ intent: parser → router → LLM  │
│  WS2812 LED                 │                                      │   ├─ catalog: Spotify Web API      │
│  NS4168 amp (chimes/TTS)    │                                      │   └─ player: Soloist WS / Web API  │
└─────────────────────────────┘                                      │              │                     │
                                                                     │              ▼                     │
                                                                     │        Spotify Soloist             │
                                                                     │              │                     │
                                                                     │              ▼                     │
                                                                     │        PipeWire → headphones       │
                                                                     └────────────────────────────────────┘
```

The daemon is the only component that talks to Spotify. The ESP32 never sees Spotify credentials, catalog data, or shell access.

### 4.1 Why this shape

- One Rust daemon keeps session state, audio buffers, and orchestration in one address space; no unnecessary microservices.
- The ASR worker is a child process because native inference can crash and because killing it is the cleanest way to release VRAM. It is an internal worker, not a network service.
- Soloist is a separate third-party process because it owns the Spotify Connect session and playback lifecycle. The daemon supervises/reconnects to it rather than reimplementing Spotify.
- The firmware owns only capture, wake word, transport, and UI. Moving ASR or Spotify to the ESP32 would be both infeasible and architecturally wrong.

---

## 5. Component responsibilities and boundaries

| Component | Owns | Must not own |
|---|---|---|
| ESP32 firmware | Wake word, mic capture, pre-roll, VAD hints, framing, WS client, OLED/LED/buttons, session UI | ASR, Spotify auth, catalog search, command interpretation |
| `voicemusicd` | Connections, auth, sessions, buffers, timeouts, orchestration, confirmation, logging | Audio hardware, Spotify protocol internals, model inference |
| `voicemusic-asr` | Model load/unload, whisper.cpp inference, confidence metadata | Intent, catalog, playback |
| Intent module | Transcript → typed `Command`, confidence, clarification request | Catalog search, URI selection, playback |
| Catalog module | Spotify search, metadata, ranking, ambiguity, caching | Playback control |
| Player module | Soloist/Web API calls, device/state cache, confirmation | Search, intent, audio capture |
| Soloist | Spotify Connect session, audio decoding/playback, queue execution | Our policy, search, UI |
| OLED UI | State, expressions, now-playing, progress, errors | Business logic |

### 5.1 Interfaces

The daemon is internally composed of traits, not network services:

```rust
trait Transcriber {
    async fn transcribe(&self, audio: &[i16], opts: AsrOptions) -> Result<Transcript, AsrError>;
}

trait Interpreter {
    async fn interpret(&self, text: &str, ctx: &IntentContext) -> Result<CommandEnvelope, IntentError>;
}

trait Catalog {
    async fn search_tracks(&self, q: &TrackQuery) -> Result<Vec<TrackCandidate>, CatalogError>;
    async fn search_artists(&self, q: &str) -> Result<Vec<ArtistCandidate>, CatalogError>;
    async fn search_albums(&self, q: &str) -> Result<Vec<AlbumCandidate>, CatalogError>;
    async fn user_playlists(&self) -> Result<Vec<Playlist>, CatalogError>;
}

trait PlayerBackend {
    async fn play_uri(&self, uri: &str) -> Result<(), PlayerError>;
    async fn play_context(&self, uri: &str) -> Result<(), PlayerError>;
    async fn pause(&self) -> Result<(), PlayerError>;
    async fn resume(&self) -> Result<(), PlayerError>;
    async fn next(&self) -> Result<(), PlayerError>;
    async fn previous(&self) -> Result<(), PlayerError>;
    async fn seek(&self, position_ms: u64) -> Result<(), PlayerError>;
    async fn set_volume(&self, volume: u8) -> Result<(), PlayerError>;
    async fn set_shuffle(&self, on: bool) -> Result<(), PlayerError>;
    async fn set_repeat(&self, mode: RepeatMode) -> Result<(), PlayerError>;
    async fn add_to_queue(&self, uri: &str) -> Result<(), PlayerError>;
    async fn state(&self) -> Result<PlayerState, PlayerError>;
    async fn devices(&self) -> Result<Vec<Device>, PlayerError>;
    async fn transfer(&self, device_id: &str) -> Result<(), PlayerError>;
}
```

`PlayerBackend` is intentionally capability-oriented. A backend that cannot implement an operation returns `Unsupported`, and the controller either composes another backend or reports the limitation. It never pretends the operation succeeded.

---

## 6. Project structure

```text
voice-music/
├── README.md
├── docs/
│   ├── spec.md                  # this document
│   ├── verification.md          # facts, sources, unknowns
│   ├── protocol.md              # wire protocol reference (derived from §9)
│   └── adr/                     # decision records, one per major choice
├── firmware/                    # ESP-IDF project (C11)
│   ├── CMakeLists.txt
│   ├── partitions.csv
│   ├── sdkconfig.defaults
│   ├── main/
│   │   ├── app_main.c
│   │   ├── board_xh_s3e_ai.c/.h
│   │   ├── audio_capture.c/.h
│   │   ├── wake_word.c/.h
│   │   ├── vad.c/.h
│   │   ├── ws_client.c/.h
│   │   ├── session.c/.h
│   │   ├── ui_oled.c/.h
│   │   ├── buttons.c/.h
│   │   └── feedback.c/.h
│   └── components/              # esp-sr, tflite-micro, u8g2, model blobs
├── daemon/                      # Rust binary crate
│   ├── Cargo.toml
│   ├── src/
│   │   ├── main.rs
│   │   ├── config.rs
│   │   ├── net/                 # ws server, auth, protocol codec
│   │   ├── session/             # manager, state, buffers
│   │   ├── audio/               # ring buffer, vad, optional aec
│   │   ├── asr/                 # manager, worker client, model registry
│   │   ├── intent/              # parser, semantic router, llm fallback, schema
│   │   ├── catalog/             # spotify web api, resolver
│   │   ├── player/              # trait, soloist, web api, mock
│   │   ├── feedback/            # device messages
│   │   └── observability.rs
│   ├── tests/
│   └── benches/
├── asr-worker/                  # small Rust/C++ worker using whisper.cpp
├── tools/
│   ├── corpus/                  # prompt player, recorder, ground-truth schema
│   ├── bench/                   # ASR/resolver/end-to-end benchmarks
│   ├── soloist/                 # key setup, build-age check, smoke test
│   └── provision/               # PSK provisioning over USB serial
├── scripts/
│   ├── install.sh
│   └── systemd/
│       ├── voicemusicd.service
│       ├── soloist.service
│       └── soloist-update-check.timer
└── backups/                     # flash backups, gitignored, mode 0600
```

Notes:

- A single Rust binary crate with modules is preferred over a workspace. Split into crates only if compile times or test isolation demand it.
- `asr-worker` is a separate binary because of crash isolation and VRAM release, not because it is a service.
- `backups/` must be in `.gitignore`; the flash image may contain Wi-Fi credentials and device tokens.

---

## 7. ESP32 firmware architecture

### 7.1 Framework decision

**Chosen:** ESP-IDF v5.x with C11. **Alternative:** fork the XiaoZhi firmware (Arduino/C++), or use PlatformIO.

Why ESP-IDF:

- First-class ESP-SR (WakeNet/VAD) and `esp-tflite-micro` support.
- Direct control of I2S, Wi-Fi, WebSocket, NVS, OTA, and power management.
- No cloud protocol or XiaoZhi application code to strip out.
- Easier to keep the firmware small and auditable.

Why not fork XiaoZhi:

- Its board init and OLED code are useful references, but its application layer is built around the XiaoZhi cloud protocol and a large feature set.
- Forking would inherit maintenance burden and unrelated dependencies.
- We will reuse the **pin map** and hardware knowledge, not the application.

Trade-off: more bring-up work in Phase 0/1. Mitigation: copy the small board-init patterns (I2S simplex, SSD1306 I2C, button GPIOs) from the verified config; keep the firmware modular.

Current transport implementation: the firmware reads Wi-Fi credentials from the stock `wifi` NVS namespace, connects as a station, opens a WebSocket to `DAEMON_WS_URI`, sends `hello`, computes the challenge HMAC-SHA256, streams 20 ms PCM frames while BOOT is held, and renders daemon feedback on the OLED. Wake word, firmware VAD/pre-roll, TTS downlink, and OTA remain open. The image is flashed; Wi-Fi join and the challenge/HMAC handshake are verified on the board. The hold-BOOT audio path and OLED text still need physical verification.

ESP-IDF v5.5.6 is installed at `~/esp/esp-idf`; the firmware README records the build and flash steps. The current transport implementation is in `firmware/main/` (`wifi.c`, `ws_client.c`, `voice_session.c`); hardware verification is pending board reconnect.

### 7.2 Board initialization

| Peripheral | Configuration |
|---|---|
| Mic | I2S RX, 16 kHz, mono, 16-bit, WS 4, BCLK 5, DIN 6 |
| Speaker amp | I2S TX, 24 kHz (or 16 kHz for chimes), DOUT 7, BCLK 15, LRCK 16; NS4168 enable if required |
| OLED | I2C master, 400 kHz, SDA 41, SCL 42, SSD1306 128×64, address 0x3C, mirror X/Y as in stock firmware |
| Buttons | BOOT 0, Vol+ 40, Vol− 39; active-low with pull-ups; debounce 20–30 ms |
| LED | WS2812 on GPIO 48 (RMT or SPI) |
| Touch | GPIO 47; treat as optional/unpopulated until tested |

The XH-S3E-AI issue report identifies GPIO17 as the active-high NS4168 amplifier enable. The current firmware drives it low at boot, disables I2S TX while idle, and does not play a boot chime; drive it high only when TTS/chime output is actually being written. This avoids audible hiss from an enabled amp with no I2S clock.

### 7.3 Tasks and memory

| Task | Priority | Approx. stack | Responsibility |
|---|---|---|---|
| `audio_in` | 20 | 8 KB | I2S read, ring buffer, VAD, frame production |
| `wake_word` | 18 | 8 KB | Wake-word inference, detection event |
| `ws_tx` | 15 | 6 KB | Binary audio frames, backpressure |
| `ws_rx` | 15 | 6 KB | Control messages, auth, feedback |
| `ui` | 5 | 6 KB | OLED rendering, button events, animations |
| `supervisor` | 1 | 2 KB | Watchdog, reconnect, health |

Memory budget (to be measured):

- Internal RAM: Wi-Fi/TLS/WebSocket stacks, task stacks, DMA descriptors.
- PSRAM: audio ring buffers, wake-word model, UI assets, optional TTS buffers.
- Flash: current bring-up layout is a 4 MB factory app plus a 1 MB SPIFFS storage partition; the stock 16 MB backup has two 4 MB OTA slots. If OTA or larger assets are needed, repartition (16 MB total gives room).
- Keep at least 100 KB internal RAM free and 1 MB PSRAM free at runtime.

### 7.4 Audio capture

- Format: 16 kHz, mono, signed 16-bit little-endian.
- Frame: 20 ms = 320 samples = 640 bytes. A 40 ms frame is allowed if Wi-Fi overhead benefits; start with 20 ms for latency.
- I2S DMA: 4–8 buffers of 320 samples; read in `audio_in`.
- Pre-roll ring: 500 ms (8,000 samples, 16 KB) continuously overwritten.
- On wake:
  1. Mark the detection sample offset.
  2. Send `utterance.start` with pre-roll metadata.
  3. Send the pre-roll and live frames.
  4. The PC trims the wake-word tail using the detection offset and VAD. Tune the trim on the corpus; if it clips the first phoneme, use a short UI cue ("listening") and start the command after it.
- No compression initially. 16 kHz × 16-bit mono = 256 kbit/s, trivial for 2.4 GHz Wi-Fi. Opus is only justified if measurements show loss/jitter that buffering cannot fix.

### 7.5 VAD and utterance boundaries

- Run a lightweight VAD on the ESP32 (ESP-SR VAD or energy + zero-crossing with hangover).
- Speech start: VAD probability above threshold for 2–3 frames.
- Speech end: 700 ms of silence (configurable 500–1000 ms), or 30 s maximum utterance.
- Send `utterance.end` with reason and sample offset. The PC may refine boundaries with Silero VAD, but the ESP32 hint drives the session timing.
- Do not send the wake word as part of the command. The firmware marks the wake detection offset; the PC trims.

### 7.6 Wake word

**Chosen for a custom phrase:** microWakeWord (open source, TFLite Micro, runs on the S3).
**Fallback:** stock ESP-SR WakeNet model (the stock firmware used `wn9_alexa`).
**Alternatives:** Espressif custom WakeNet (paid service), Picovoice Porcupine (commercial custom keyword generation; ESP32-S3 support/licensing unverified), PC-side openWakeWord (continuous streaming; heavier).

There is no on-device engine that accepts an arbitrary phrase at runtime. A wake-word model is a small classifier trained for one phrase. The phrase is part of the model.

Why microWakeWord:

- Open source and local.
- Designed for always-on MCU inference.
- Training pipeline uses synthetic speech plus background noise; a custom phrase is feasible without a large recording campaign.
- Runs on ESP32-S3 with TFLite Micro.

Costs/risks:

- One-time training and integration work.
- Performance depends on the phrase; must measure FAR/FRR.
- The model must be retrained if the phrase changes.
- Integration with ESP-IDF/`esp-tflite-micro` must be proven in Phase 0.

Phrase decision (provisional, revised 2026-11-27):

- Chosen phrase: **“Hey, real quick”**.
- The comma is orthographic; the model sees the phoneme sequence “hey real quick” (three syllables, three words).
- It meets the 3–4 syllable guidance better than a two-syllable phrase, but it is still a common conversational phrase. False accepts are the main risk, not training feasibility.
- Train with hard negatives that contain “hey real quick” in conversation, music, podcasts, and other contexts; measure FAR before freezing the phrase.
- If FAR exceeds 1/hour with headphones, switch to a longer phrase (e.g., “Hey, real quick, maestro” or “Okay studio”) and retrain. The firmware/model interface does not change.
- The household is mostly non-English-speaking. An English phrase does not by itself stop other people from triggering it; if that becomes a problem, choose a distinctive name or add a second-stage confirmation.
- Short-phrase risk: the wake word and the command may run together. Tune the pre-roll/trim on real recordings; if the first phoneme is clipped, use a short listening chime/OLED cue and ask the user to wait for it. Do not simply increase the trim without measuring.

Training and evaluation:

- Generate positive samples with several TTS voices, speaking rates, and noise conditions.
- Mine negatives from music, podcasts, and household noise; include the phrase's phonemes in other contexts.
- Evaluate on real recordings from the board, not only synthetic data.
- Metrics: false accepts per hour with music playing; false rejects at 0.5/1.5/3 m; detection latency.
- Target: ≤1 false accept/hour with headphones; ≥95% detection at 0.5–2 m in quiet.

Fallback behavior if training stalls:

- Use a stock WakeNet word (Alexa/Jarvis/whatever the ESP-SR version ships).
- Or use the BOOT button as push-to-talk; the rest of the system is unchanged.

### 7.7 Session and UI state machine

Firmware states:

```text
BOOT → WIFI → IDLE ──wake──► CONNECTING → LISTENING → UTTERANCE
                    ▲                              │
                    │                              ▼
                 TIMEOUT ◄── FOLLOW_UP ◄── PROCESSING/PLAYING
                    │           ▲                  │
                    │           └──── SPEAKING ◄───┘
                    └──► IDLE
```

- `IDLE`: wake word only; OLED shows a calm face/status; LED dim.
- `CONNECTING`: WebSocket/auth; OLED "connecting"; LED blue pulse.
- `LISTENING`: streaming; OLED "listening" face; LED green.
- `UTTERANCE`: VAD speech; same UI, maybe a level meter.
- `PROCESSING`: waiting for transcript/command; OLED "thinking" animation.
- `PLAYING`/`FOLLOW_UP`: session stays open for 20 s (configurable 15–30 s); OLED shows now playing/progress; a new utterance does not need the wake word.
- `SPEAKING`: optional TTS reply; a new wake word, button press, or detected speech stops it (barge-in) and returns to listening. If TTS is disabled, this state is skipped.
- `TIMEOUT`: close session; return to `IDLE`.
- `ERROR`: show a brief error face; return to `IDLE`; retry connection with backoff.

Barge-in: if the user speaks while a chime/TTS is playing, stop the feedback and listen. With headphones, echo is minimal. With speakers, barge-in is a degraded mode until AEC exists.

### 7.8 OLED UI

Hardware: SSD1306 128×64, I2C, monochrome.

Library: **u8g2** (lightweight, good monochrome support). Alternative: `esp_lcd` + custom drawing (current XiaoZhi approach) or LVGL (overkill for 128×64 mono).

Screens/states:

- **Idle:** simple face (eyes + mouth), "Ready"; small Wi-Fi/connection icon.
- **Listening:** attentive face, "Listening…", optional mic level bar.
- **Thinking:** animated dots/eyes, "Thinking…".
- **Playing:** track title (scrolling if long), artist, progress bar, elapsed/total, play/pause icon, volume indicator.
- **Clarification:** "Did you mean?" + 2–3 numbered options; select by voice ("the first one", "the second", or the exact name). Say "cancel" to abort.
- **Error:** sad/confused face, short error text, retry hint.
- **Volume:** transient overlay with percentage.
- **Voice off:** muted-speaker badge or “Voice off” until re-enabled; TTS state is visible without spoken feedback.

Rendering:

- 10–20 FPS for animations; 1–2 FPS for static now-playing updates.
- I2C at 400 kHz; full 128×64 frame is 1 KB; ~30 FPS theoretical, so 10–20 FPS is safe.
- Run UI in its own task; never block audio.
- Use a small state snapshot protected by a mutex/queue; the UI task reads the latest state.

### 7.9 Buttons and media controls

Mapping (revised 2026-11-27):

| Input | Gesture | Action |
|---|---|---|
| BOOT (0) | 1 tap | Pause if playing; resume if paused with a current item; if nothing is loaded, play the persisted last context (playlist/album/artist). |
| BOOT (0) | 2 quick taps | Next track. |
| BOOT (0) | 3 quick taps | Previous track. |
| BOOT (0) | Long press (≥600 ms) | Start/stop voice session (push-to-talk recovery; optional). |
| Vol+ (40) | — | Unbound. Volume is voice-only. |
| Vol− (39) | — | Unbound. Volume is voice-only. |
| Touch (47, if present) | — | Unbound/optional PTT. |

Behavior:

- The firmware recognizes 1/2/3 taps with a 350 ms inter-tap window. A single tap is delayed up to 350 ms so it can be distinguished from a double/triple. Double/triple fire after 350 ms with no further tap. A long press is held for at least 600 ms and is not counted as taps. This is the cost of multi-tap on one button.
- The firmware sends `media {action:"play_pause_or_last"|"next"|"previous", source:"boot"}` to the daemon. It updates the OLED optimistically and reconciles with `feedback`.
- `play_pause_or_last` is a daemon-side decision:
  1. If `is_playing` → pause.
  2. Else if a current item exists (paused/stopped) → resume.
  3. Else if `last_context` exists → play it (the “last playlist” in the common case).
  4. Else if `default_playlist_uri` is configured → play it.
  5. Else → report “nothing to resume” on the OLED; do not claim success.
- The daemon persists the last successfully started context (playlist, album, or artist) in `last_context.json`. When the user says “play my playlist Coding”, that playlist becomes the last context; one tap after idle resumes it. This is what “last playlist” means in practice.
- If the last context is unavailable (deleted playlist, expired URI, auth error), fall back to `default_playlist_uri` once, then report “nothing to resume”; do not loop.
- Volume: “volume up”, “volume down”, “volume 40”, “louder”, “quieter”, “mute”, “unmute”, or the Vol+/− buttons. Holding Vol+ for ~1.8 s toggles TTS and unloads the model.
- TTS is voice-controlled, not a button gesture: “disable your voice” / “enable your voice” (see §7.10 and §15).
- Long-press BOOT remains a PTT recovery path; it does not interfere with tap gestures. Remove it if the user wants only the three tap gestures.
- If the daemon is disconnected, buttons show an error; they do not pretend to control playback.

### 7.10 Feedback

- LED colors: idle (dim white/blue), listening (green), thinking (amber pulse), playing (soft blue), error (red).
- Chimes through the NS4168 amp: short success/error/listening cues. Keep them quiet and short; they are not a substitute for the OLED.
- TTS is optional (Piper on the PC). When implemented, it is **on by default**.
- Enable/disable by voice: “disable your voice”, “turn off your voice”, “stop talking”, “be quiet”, “mute yourself”, “voice off”; re-enable with “enable your voice”, “turn your voice back on”, “you can talk again”, “voice on”, “unmute yourself”. The parser handles common variants; the optional semantic intent router (§15.7) handles no-slot paraphrases; the LLM fallback handles unusual wording.
- A voice command `SetTts { enabled }` updates the daemon state and sends `config.set {tts_enabled}` to the device; the device applies it, persists it in NVS, shows “Voice off/on” on the OLED, and echoes the value. If disabling, use a chime/OLED (no spoken confirmation after the voice is off); if enabling, a short spoken confirmation is allowed. If the requested state already matches, confirm without sending a redundant config change.
- The daemon stops current TTS immediately on disable or barge-in. A new wake word, button press, or detected speech also stops TTS.
- The OLED remains the primary, always-available feedback channel. TTS is never the only way to learn what happened.
- If TTS is off or unavailable, clarification is visual: numbered options on the OLED; the user answers by voice and can say “cancel”.
- The enable/disable commands are recognized whether TTS is currently on or off. The ASR/parser path is never disabled by TTS being off.
- Disabling TTS does not disable chimes, the LED, or the OLED; it disables spoken replies only.
- If TTS is not implemented or Piper is unavailable, a `SetTts` command reports “TTS not available” on the OLED; it does not claim the state changed.
- MVP may ship without TTS; the protocol, config, and UI reserve the path. TTS lands in Phase 2.

### 7.11 Power, reliability, OTA

- Powered by USB-C; always-on. No battery requirement.
- Disable Wi-Fi modem sleep (`WIFI_PS_NONE`) for latency; the device is mains-powered.
- Watchdog on all tasks; reboot on hang.
- Reconnect with exponential backoff (1, 2, 4, … 30 s) and jitter.
- OTA: optional for MVP. The 16 MB flash and the stock backup’s two 4 MB OTA slots support it; the current bring-up layout uses a single factory slot. USB flashing is acceptable initially. If OTA is added, sign images and keep a rollback slot.
- Secure boot/flash encryption: optional; if the device leaves the home, enable. For a home appliance, PSK + NVS is the baseline.

---

## 8. PC daemon architecture

### 8.1 Language and runtime

**Chosen:** Rust 1.95 (installed), tokio, `axum`/`tokio-tungstenite` for WebSocket, `serde` for JSON, `tracing` for logs, `config`/TOML for settings.

Why Rust:

- The user prefers it; strong concurrency, memory safety, single static binary.
- Good ecosystem for WebSocket, HTTP, JSON, and process supervision.
- No runtime dependency; easy systemd integration.

Alternatives: Python (faster to prototype, heavier idle, GIL/async complexity), Go (simple concurrency, less familiar), C++ (unnecessary). Rust wins on the stated preferences.

### 8.2 Process model

- `voicemusicd` — the resident daemon (Rust).
- `voicemusic-asr` — a child worker (Rust or C++) that owns the whisper.cpp context. Started on demand, killed to unload, restarted on crash.
- `soloist` — third-party Spotify Connect client, managed by a systemd user service, not by the daemon. The daemon connects to its loopback WebSocket.
- Optional `llama-server` — existing llama.cpp server for the LLM fallback, started on demand; or an in-process `llama.cpp` binding. Prefer a child process for the same isolation reasons.

Why not put ASR in the daemon:

- Native inference can segfault; a worker crash should not kill session state or the UI.
- Killing the worker is the cleanest way to release VRAM.
- The worker can be swapped (whisper.cpp HIP/Vulkan/CPU) without touching the daemon.

Why not a separate Spotify service we write:

- Soloist is already a process; wrapping it in another service adds no value. The daemon supervises and reconnects.

### 8.3 Modules

| Module | Responsibility |
|---|---|
| `config` | TOML config, defaults, validation, paths |
| `net::server` | WebSocket accept, TLS (optional), connection registry |
| `net::auth` | PSK/HMAC challenge-response, replay cache, allowlist |
| `net::protocol` | Message types, binary frame codec, bounds |
| `session` | Per-device session actor, utterance buffers, timers, follow-up |
| `audio` | Ring buffer, VAD, optional AEC, debug WAV dump |
| `asr` | Worker lifecycle, model registry, GPU probe, queue, timeouts |
| `intent` | Parser, optional semantic router, LLM fallback, schema validation, clarification state |
| `catalog` | Spotify Web API client, search, resolver, cache |
| `player` | `PlayerBackend` trait, Soloist adapter, Web API adapter, state cache |
| `feedback` | OLED/LED/chime messages, error surfaces |
| `observability` | `tracing`, metrics, health endpoint, redaction |

### 8.4 Configuration

Example `~/.config/voice-music/config.toml`:

```toml
[daemon]
bind = "0.0.0.0:8765"          # LAN only; firewall restricted
device_allowlist = ["esp32-s3-device-id"]
max_sessions = 1
log_level = "info"

[audio]
sample_rate = 16000
channels = 1
frame_ms = 20
pre_roll_ms = 500
vad_silence_ms = 700
max_utterance_ms = 30000
session_idle_ms = 20000
max_buffer_ms = 60000

[asr]
worker = "/usr/local/bin/voicemusic-asr"
server_url = "http://127.0.0.1:8080/inference"   # warm whisper-server; empty = per-utterance CLI
server_model_path = "~/.local/share/voice-music/models/ggml-large-v3-turbo-q5_0.bin"
models_dir = "~/.local/share/voice-music/models"
warm_model = "large-v3-turbo-q5_0"   # current deployment; Small CLI remains the fallback
fallback_model = "small-q5_1"
escalation_model = "large-v3-turbo-q5_0"
idle_unload_ms = 300000
gpu_min_free_mb = 2500

[intent]
llm_enabled = true
llm_model = "gemma-4-e2b-q4"
llm_gpu_preferred = true
llm_on_demand = true          # load only when parser + semantic router cannot resolve; unload after idle
llm_gpu_min_free_mb = 2000
llm_cpu_fallback = true
llm_idle_unload_ms = 120000
llm_timeout_ms = 3000

[intent.semantic]
enabled = false               # opt-in after the Phase 2 gate
model = "all-MiniLM-L6-v2-int8"
backend = "onnx-cpu"
confidence_threshold = 0.80
margin_threshold = 0.08
load_policy = "resident-if-fits"  # else on-demand; measure RSS/latency
max_inference_ms = 200

[tts]
enabled = true                # default; the device's persisted value wins at hello
engine = "piper"
voice = "en_US-lessac-medium"
sample_rate = 24000           # resampled for the ESP32 amp
max_chars = 300
barge_in = true

[controls]
multi_tap_window_ms = 350
long_press_ms = 600
volume_buttons = "disabled"    # volume is voice-only

[playback]
last_context_file = "~/.local/state/voice-music/last_context.json"
default_playlist_uri = ""      # optional fallback for one-tap when no last context
unmute_default_percent = 30    # used only if the previous volume is unknown

[spotify]
soloist_ws = "ws://127.0.0.1:9091"
client_id = ""                 # Spotify Developer app client ID; not a secret
redirect_uri = "http://127.0.0.1:8888/callback"
tokens_file = "~/.local/share/voice-music/spotify_tokens.json"
market = "US"
explicit = false

[player]
follow_default_sink = true
bypass_easyeffects = true
```

Both the GPU and CPU LLM are loaded on demand; the GPU is preferred when it has free VRAM. No resident CPU LLM by default, so the idle-memory target still holds. Vol+/− adjust volume; holding Vol+ for ~1.8 s toggles TTS and stops the TTS model service. `[controls]` values are firmware build constants (the tap recognizer runs on the ESP32) and are recorded here for build/test parity; they are not hot-reloaded. The semantic router is disabled until the Phase 2 gate; if its model is missing or fails, the daemon falls back to parser + LLM.

Secrets are not in this file:

- Spotify OAuth refresh token: Secret Service/keyring, or `~/.config/voice-music/secrets/spotify.json` with mode 0600.
- Soloist API key: environment variable for the Soloist service, or a 0600 file read by systemd.
- Device PSK: NVS on the ESP32; the daemon stores the same PSK in a 0600 file/keyring.

### 8.5 Connection and session handling

- One task per WebSocket connection; a connection registry maps `device_id` → session actor.
- Authentication completes before any audio is accepted.
- Each device has at most one active session; a second connection replaces the old one with an explicit error.
- Sessions are bounded: max 5 minutes, max 60 s buffered audio, max 30 s utterance.
- The session actor owns the utterance queue and the follow-up timer. It serializes commands per device; a new command cancels a pending clarification but not an in-flight playback call.
- On disconnect: finalize the current utterance if enough audio exists; otherwise discard; notify the UI; clean up.

### 8.6 Audio pipeline

- Receive binary frames; validate header, sequence, and sample offset.
- Insert into a jitter/ring buffer; detect gaps.
- Optionally run Silero VAD to refine utterance boundaries; the ESP32 hint is authoritative for session timing.
- Optional AEC (speakers mode): use the known playback signal as the reference. This is a Phase 3/4 feature; headphones do not need it.
- Debug mode: dump raw PCM to `~/.local/share/voice-music/debug/` only when explicitly enabled; delete after N days; never enable by default.
- Normalize to 16 kHz mono s16le for whisper.cpp; no resampling needed if the device sends 16 kHz.

### 8.7 ASR worker protocol

The target worker protocol is a Unix socket with length-prefixed JSON control messages and raw PCM payloads. The current implementation also supports an interim warm `whisper-server` over loopback HTTP (`asr.server_url`), which keeps Large-v3-turbo loaded and avoids per-utterance model loads. The Unix-socket worker remains the tighter-control target; the server path is an explicit deployment option, not a hidden fallback.

```text
→ {"cmd":"load","model":"small-q5_1","backend":"hip"}
← {"ok":true,"model":"small-q5_1","backend":"hip","vram_mb":260}
→ {"cmd":"transcribe","id":"u-42","language":"en","prompt":"...","pcm_len":96000}
  <96000 bytes s16le>
← {"ok":true,"id":"u-42","text":"play the rumbling by sim","language":"en",
   "avg_logprob":-0.31,"no_speech_prob":0.02,"duration_ms":3000}
→ {"cmd":"unload"}
← {"ok":true}
```

- The worker exits after `unload`; the supervisor waits for exit and confirms VRAM release.
- If the worker crashes, the daemon restarts it with backoff (max 3 restarts in 5 minutes) and reports a degraded state.
- The worker is single-job; the daemon queues utterances. This avoids concurrent GPU memory spikes.
- Timeout: 15 s GPU, 60 s CPU; kill the worker on timeout.

### 8.8 Intent pipeline

1. Normalize transcript (case, punctuation, filler words).
2. Parser: deterministic patterns for common intents; entity extraction.
3. If parser confidence is high, resolve (if needed) and execute.
4. If the parser is low/unknown and the optional semantic router is enabled, classify the command intent. If the label is no-slot, confidence and margin clear the thresholds, and the no-slot guard passes, map the label to a `Command` and execute it.
5. If still unresolved (router disabled/unavailable, low confidence, or `NeedsSlots`), call the LLM fallback (if enabled and resources allow).
6. Validate LLM JSON against the schema; reject unknown intents, missing fields, URIs, or shell-like strings.
7. Resolve entities through the catalog.
8. If ambiguous, ask a clarification; store pending options.
9. Execute and confirm.

The parser is always tried first. The LLM never executes anything directly; it only produces a typed command proposal. TTS enable/disable is a typed command that skips catalog resolution and updates the device config.

The semantic router classifies command intent only. It never extracts title/artist/album, never produces a URI, and never rewrites an entity string. Any slot-bearing command goes to the parser's entity extraction or the LLM.

### 8.9 Spotify controller

The controller composes two adapters:

- `SoloistBackend`: playback transport, volume, shuffle/repeat, queue add, state/events, device identity, `play` with a playable URI/context, and `activate`.
- `WebApiBackend`: catalog search, user playlists, liked songs, like/dislike, device transfer, and any playback operation Soloist's WS API does not expose.

The controller chooses the adapter per operation, not per command. For example, "play track X" = Web API search + Soloist WS `play` with the resolved URI (fallback: Web API `PUT /me/player/play` with the Soloist device ID). The user sees one command.

The controller also implements the BOOT media action:

- `play_pause_or_last`: query the current player state first; if state is unknown, report “state unavailable” rather than guessing. If playing, pause; if a current item is paused/stopped, resume; otherwise play the persisted `last_context`; otherwise play `default_playlist_uri`; otherwise report “nothing to resume”. It confirms the resulting state.
- `next`/`previous`: call the backend and confirm the track/position change; if confirmation is impossible, report “sent, not confirmed”.
- `last_context` is written on every successful `play_context` (playlist/album/artist) to `last_context.json` with URI, type, name, and timestamp. This is what the one-tap “resume the last playlist” uses in the common case.
- `Mute` stores the current Spotify player volume and sets it to 0; `Unmute` restores the stored value. If the previous value is unknown, `Unmute` uses a configured default and says so.
- TTS enable/disable is a daemon setting, not a Spotify operation. The daemon stops any in-flight TTS, sends `config.set {tts_enabled}` to the device, and waits for the device echo before claiming the new state.

### 8.10 Observability and operations

- `tracing` JSON logs to journald; redact tokens, PSKs, and full transcripts at `info` (transcripts at `debug` only).
- Metrics: sessions, utterances, ASR latency, ASR errors, semantic-router path/confidence/margin, LLM invocation rate, resolver top-1, playback latency, confirmations, button media actions, TTS state changes, GPU free, RSS.
- Health endpoint on `127.0.0.1` (not LAN): `/healthz` and `/metrics` (Prometheus text or JSON).
- systemd user service `voicemusicd.service` with `Restart=on-failure`, `RestartSec=2`, `After=pipewire.service`.
- Soloist service `soloist.service` with `Restart=always`; the daemon detects its absence and reports "Spotify backend offline".
- A weekly `soloist-update-check.timer` checks the build age and notifies; it does not silently download unless the user opts in.

---

## 9. Audio communication protocol

### 9.1 Transport decision

**Chosen:** WebSocket over the local LAN, with JSON text frames for control and binary frames for audio.

Why:

- Simple, well-supported on ESP32 (`esp_websocket_client`) and Rust.
- TCP reliability is useful for control and acceptable for short utterances.
- 256 kbit/s audio is trivial; head-of-line blocking is unlikely on a healthy LAN.
- One connection carries auth, session, audio, and feedback.

Alternatives:

- **UDP/RTP:** lower latency, no head-of-line blocking, but adds jitter buffers, loss concealment, and NAT/connection tracking. Not justified initially.
- **Opus:** saves bandwidth and adds loss tolerance, but adds encoder complexity/CPU on the MCU and is unnecessary at this bitrate. Revisit only if measurements show Wi-Fi problems.
- **HTTP chunked upload:** simpler but no bidirectional feedback/session control; worse fit.

TLS (`wss://`) is optional. On a trusted home LAN, PSK + HMAC over plain WS is the baseline; if the network is shared/untrusted, use TLS with a pinned self-signed certificate. The ESP32 has enough flash/RAM for mbedTLS, but certificate provisioning adds work. Decide in Phase 0.

### 9.2 Handshake and authentication

```text
ESP32 → PC: hello {device_id, fw_version, proto_version}
PC → ESP32: challenge {server_nonce, server_time}
ESP32 → PC: auth {client_nonce, timestamp, hmac}
PC → ESP32: hello_ok {session_id, audio_params, limits, server_time}
```

- `hmac = HMAC-SHA256(PSK, device_id || server_nonce || client_nonce || timestamp)`.
- The PSK is never sent over the wire.
- The server rejects timestamps outside ±30 s and reuses of `(device_id, server_nonce)`.
- The device is allowlisted by `device_id` (MAC-derived or provisioned).
- On failure: `error {code:"auth_failed"}` and close; the device backs off and retries.

Provisioning: write the PSK to NVS over USB Serial/JTAG with a small host script. Do not commit it to git. A build-time `secrets.h` is acceptable for a first prototype but is not the target design.

### 9.3 Messages

| Type | Direction | Purpose |
|---|---|---|
| `hello` | device → PC | Identify device/firmware |
| `challenge` | PC → device | Server nonce |
| `auth` | device → PC | HMAC proof |
| `hello_ok` | PC → device | Session parameters and limits |
| `session.start` | device → PC | Wake-word session begins |
| `session.started` | PC → device | Session accepted |
| `utterance.start` | device → PC | Utterance begins, pre-roll metadata |
| `utterance.end` | device → PC | VAD/button end, reason, sample offset |
| `media` | device → PC | BOOT gesture: play_pause_or_last, next, previous |
| `audio` | device → PC | Binary PCM frame (type 1) |
| `tts.start` | PC → device | TTS reply begins: id, sample rate, format, text |
| `tts.end` | PC → device | TTS reply ends |
| `tts.done` | device → PC | TTS playback finished/stopped: id, reason |
| `config.set` | both | Persisted device config, e.g. `tts_enabled` |
| `ack` | PC → device | Optional diagnostic ack |
| `feedback` | PC → device | UI state, text, track metadata, error |
| `ping` / `pong` | both | Liveness |
| `session.end` | both | Session closed, reason |
| `error` | PC → device | Code, message, retryable |

All control messages are JSON objects with a `type` field and a `v` (protocol version). Unknown fields are ignored; unknown types are rejected with `error`.

After `hello_ok`, the device sends `config.set {tts_enabled}` with its persisted preference; the daemon mirrors it for the session. For a voice command, the daemon sends `config.set {tts_enabled}` to the device; the device applies it, persists it, and echoes it back. The device is the source of truth for its persisted state; the daemon does not claim the change until the echo, or reports “not confirmed” on timeout. `tts.done.reason` is one of `completed`, `barge_in`, `disabled`, `error`.

`media` payload: `{action:"play_pause_or_last"|"next"|"previous", source:"boot"}`. The daemon answers with `feedback` after execution/confirmation. `media` is valid on an authenticated connection even when no voice session is active.

### 9.4 Binary audio frame

Little-endian header, 16 bytes:

| Offset | Size | Field |
|---|---|---|
| 0 | 2 | magic `0x564D` ("VM") |
| 2 | 1 | version (1) |
| 3 | 1 | type (1 = mic audio device→PC, 2 = TTS audio PC→device) |
| 4 | 2 | flags (bit 0 = pre-roll, bit 1 = last frame) |
| 6 | 4 | sequence number (u32) |
| 10 | 4 | sample offset (u32; session start for type 1, TTS start for type 2) |
| 14 | 2 | payload length (u16) |
| 16 | N | PCM s16le |

- 20 ms frame = 320 samples = 640 bytes payload; 656 bytes total.
- Max payload: 1,280 bytes (40 ms).
- Sequence starts at 0 per session; gaps are detected.
- Sample offset is cumulative from session start; it lets the PC reconstruct timing and trim the wake word.
- A frame with `last` set is followed by `utterance.end`; the flag is diagnostic, not a substitute for the control message.
- TTS frames use type 2, 24 kHz mono s16le, 20 ms = 480 samples = 960 bytes; max payload 1,920 bytes (40 ms). Sequence starts at 0 per TTS reply; sample offset is from TTS start.
- The device buffers 200–500 ms of TTS audio, plays it through I2S, and sends `tts.done` after the buffer drains or on barge-in.
- On a TTS disable or barge-in, the daemon stops type-2 frames and sends `tts.end`; the device flushes its buffer and reports `tts.done` with `disabled` or `barge_in`.

### 9.5 Bounds and validation

- Max frame: 2 KB (header + payload).
- Max utterance: 30 s (960,000 bytes of PCM).
- Max session: 5 min.
- Max buffered audio per device: 60 s.
- Max TTS reply: 30 s; max TTS text 300 chars; device TTS buffer 500 ms.
- Max message rate: 100 frames/s (20 ms frames = 50/s; headroom).
- Reject invalid magic/version/length, out-of-order sequence beyond a window, and sample offsets that jump backwards.
- On gap: insert silence for the missing samples, log, and mark the utterance degraded. If the gap exceeds 500 ms, end the utterance with an error and ask the user to repeat.

### 9.6 Reconnection

- Device detects WebSocket close or heartbeat timeout (5 s) and reconnects with exponential backoff + jitter.
- A reconnect starts a new session; audio is not resumed.
- The PC keeps the device's last known state for UI, but does not claim playback succeeded.
- If the PC is offline, the device shows "PC offline" and retries; wake word remains local.

### 9.7 Example flow

```text
ESP32: hello
PC:    challenge
ESP32: auth
PC:    hello_ok
ESP32: session.start {reason:"wake"}
PC:    session.started
ESP32: utterance.start {utterance_id:"u1", pre_roll_ms:500, wake_offset_ms:120}
ESP32: audio frames (pre-roll + live)
ESP32: utterance.end {utterance_id:"u1", reason:"vad_silence", sample_offset:...}
PC:    feedback {state:"thinking"}
PC:    feedback {state:"playing", track:{title:"The Rumbling", artist:"SiM", ...}}
PC:    tts.start {id:"t1", sample_rate:24000, format:"s16le", text:"Playing The Rumbling by SiM"}
PC:    tts audio frames (type 2)
PC:    tts.end {id:"t1"}
ESP32: tts.done {id:"t1", reason:"completed"}
ESP32: (session stays open 20 s)
ESP32: utterance.start {utterance_id:"u2"}  // "skip"
...
ESP32: session.end {reason:"timeout"}
```

---

## 10. Session and utterance state machines

### 10.1 Connection

```text
DISCONNECTED
   │ connect
   ▼
CONNECTING ──fail──► BACKOFF ──retry──► CONNECTING
   │
   ▼
HANDSHAKING ──auth fail──► ERROR ──► BACKOFF
   │
   ▼
READY ◄──────────────────────────────┐
   │ session.start                    │ session.end / timeout
   ▼                                  │
SESSION_ACTIVE ───────────────────────┘
   │ close/error
   ▼
CLOSING → DISCONNECTED
```

### 10.2 Session

```text
IDLE
  │ wake word
  ▼
LISTENING
  │ VAD speech
  ▼
UTTERANCE
  │ VAD silence / max length
  ▼
PROCESSING
  │ command executed
  ▼
FOLLOW_UP (20 s)
  │ speech              │ timeout
  ▼                     ▼
LISTENING              IDLE
```

- A session can contain multiple utterances. Each utterance is a separate ASR request; the session keeps the ASR model warm and the Spotify state cached.
- The follow-up window is reset by each successful command. A clarification also resets it.
- If the user says "stop" or "never mind", end the session immediately.
- If the PC cannot process (ASR down), keep the session for one retry, then end with an error.

### 10.3 Utterance

```text
PRE_ROLL → SPEECH → SILENCE → FINALIZED → SENT → TRANSCRIBED → PARSED → RESOLVED → EXECUTED → CONFIRMED
                                   │                                      │
                                   └── timeout/cancel ────────────────────┴──► FAILED
```

- `PRE_ROLL` is captured before wake; it is sent with the first frames.
- `FINALIZED` when VAD silence or max length.
- `TRANSCRIBED` when the ASR worker returns; store text + confidence.
- `PARSED` when the intent is typed; `RESOLVED` when catalog entities map to URIs. No-slot commands (TTS, volume, transport) skip `RESOLVED`.
- `EXECUTED` when the player accepts the command; `CONFIRMED` when state matches.
- `FAILED` carries a user-visible reason; never a false success.

### 10.4 Command

```text
PENDING → RESOLVING → EXECUTING → CONFIRMING → DONE
              │            │           │
              └─ ambiguous ┴─ error ───┴─► CLARIFY / FAILED
```

- Commands are serialized per device. A clarification pauses the queue; a new command cancels a pending clarification.
- `next`/`previous` are not automatically retried (non-idempotent). `pause`, `set_volume`, and `seek` may be retried once if the backend returns a transient error.
- TTS enable/disable skips catalog resolution; it executes against the device config and confirms the device echo.
- The optional semantic router runs between the parser and the LLM; it does not change the command FSM.
- Button media actions enter the same pipeline with source `media`; `play_pause_or_last` targets the current player state or the persisted last context.
- Confirmation queries the player state with a short timeout. If the state cannot be confirmed, the result is "sent, not confirmed" — not success.

### 10.5 Timeouts

| Stage | Timeout |
|---|---|
| WS connect | 5 s |
| Auth | 2 s |
| Wake → session accepted | 2 s |
| Silence end | 700 ms |
| Max utterance | 30 s |
| ASR GPU | 15 s |
| ASR CPU | 60 s |
| Catalog search | 5 s |
| Playback command | 5 s |
| State confirmation | 3 s |
| TTS config echo | 2 s |
| Semantic intent inference | 200 ms (target) |
| Follow-up window | 20 s |
| Session max | 5 min |

---

## 11. ASR engine and model comparison

### 11.1 Requirements

- Multilingual recognition, especially Spanish, Japanese, and Korean names inside English commands.
- Preserve original-language names; do not translate them into English.
- Handle code-switching as well as the model allows.
- Run locally on CPU and, where practical, on the AMD GPU.
- CPU fallback.
- Reasonable latency (2–4 s end-to-end target).
- Stable timestamps/confidence for the intent layer.

### 11.2 Candidates

| Engine | Multilingual | GPU on AMD | CPU | Notes |
|---|---|---|---|---|
| **whisper.cpp** | Yes (Whisper models) | HIP and Vulkan backends | Yes | Primary candidate; ggml-based, same family as the working HIP `llama.cpp`; must build/test on `gfx1200` |
| faster-whisper (CTranslate2) | Yes | CUDA primarily; ROCm not first-class | Yes | Fast CPU, but AMD GPU path is weak; extra Python runtime |
| ONNX Runtime + Whisper | Yes | ROCm EP installed (`onnxruntime-rocm`) | Yes | More glue; model export/quantization work; possible fallback |
| sherpa-onnx | Yes (Whisper and others) | ONNX Runtime | Yes | Streaming-friendly; good VAD; more integration work |
| NVIDIA Parakeet/Canary | Limited (European languages) | NVIDIA-oriented | Yes | Not suitable for Japanese/Korean; exclude |
| Moonshine | English-centric | — | Yes | Exclude for multilingual names |
| Cloud APIs | Yes | — | — | Excluded by the local-only requirement |

**Decision:** whisper.cpp is the baseline. Alternatives are evaluated only if whisper.cpp fails the accuracy or latency gate.

### 11.3 Whisper models

| Model | Params | Multilingual | Approx. size (q5/int8) | Role |
|---|---|---|---|---|
| `tiny` | 39 M | Yes | ~40–80 MB | Too weak; not a candidate |
| `base` | 74 M | Yes | ~80–150 MB | Existing OpenWhispr model; likely too weak |
| `small` | 244 M | Yes | ~250–500 MB | Warm/default candidate for latency/idle |
| `medium` | 769 M | Yes | ~750 MB–1.5 GB | Middle ground; benchmark |
| `large-v3-turbo` | 809 M | Yes | ~800 MB–1.6 GB | Accuracy candidate; escalation model |
| `large-v3` | 1.55 B | Yes | ~1.6–3 GB | Best accuracy; likely too slow/heavy for default |

Exact sizes depend on quantization; measure the actual files. Do not assume a model fits the 300 MB idle target until measured.

### 11.4 Backends

- **HIP:** primary GPU path. `llama.cpp` HIP works; `whisper.cpp` uses ggml, so the build is plausible. Build with the appropriate `GGML_HIP`/`WHISPER_HIP` flags and `AMDGPU_TARGETS=gfx1200`. Verify the exact option names for the pinned whisper.cpp version.
- **Vulkan:** fallback GPU path via Mesa RADV. Often easier than HIP for ggml; performance may be lower. Build with `GGML_VULKAN=ON`.
- **CPU:** fallback. Use AVX2; limit threads to avoid starving the desktop. Small model only for interactive use; larger models may exceed the latency budget.

### 11.5 Language strategy

The user speaks English commands, but names may be Spanish/Japanese/Korean.

- Do **not** force translation. Use `task=transcribe`, not `translate`.
- Two candidate policies:
  1. `language=en`: likely transcribes foreign names phonetically in English. Good for command parsing, potentially bad for exact names.
  2. `language=auto`: may preserve the original script/name but can misdetect short English commands.
- Use an `initial_prompt` with music-domain examples and common name spellings; this biases formatting without forcing translation.
- Benchmark both policies on the 100+ corpus, scoring **entity recall**, not just WER.
- If Small fails on foreign names, escalate to Large-v3-turbo for utterances with low confidence or failed resolution. Do not silently translate.
- The resolver can bridge transliteration/romanization; see §14.

### 11.6 Model lifecycle

- At daemon start: do not load a large model. Optionally load `small` if the user chose "warm small" and resources allow.
- On first session: if no model is loaded, start the ASR worker and load `small`; buffer audio while loading.
- Reuse the worker across utterances in the session.
- If confidence is low or the resolver fails, load `large-v3-turbo` (if GPU free) and re-transcribe; unload after the session.
- After 5 minutes idle: unload the worker (exit process) to release VRAM/RAM.
- If the GPU is busy or free VRAM is below threshold: use CPU Small; if CPU is also overloaded, report "I can't transcribe right now" rather than blocking.
- Never hold a large model indefinitely "just in case".

### 11.7 Benchmark plan

- Same audio files across models/backends; warm and cold runs.
- Metrics: WER, CER, entity recall (exact/fuzzy), intent accuracy downstream, RTF, load time, peak VRAM/RSS, p50/p95 latency.
- Conditions: quiet/headphones, music/headphones, quiet/speakers, music/speakers, background noise.
- Report medians and p95; include the exact model hash, backend, driver/ROCm version, and command line.
- Gate: if Small meets entity recall and latency targets, keep it; otherwise use Large-v3-turbo or the escalation policy. The current deployment warms the pre-quantized Large-v3-turbo q5_0 because Small misheard synthetic Spanish names; q5_0 preserved the tested f16 transcripts while saving ~0.9 GB VRAM.

---

## 12. GPU and CPU resource management

### 12.1 Budgets

| State | Target |
|---|---|
| Idle daemon RSS | ≤ 100 MB |
| Idle total with warm Small | ≤ 300 MB (host RSS + VRAM accounting; measure both) |
| Warm Large q5_0 (current) | ~386 MB RSS + ~2.0 GB total VRAM; accuracy/resource tradeoff |
| Session (Small, GPU) | ~0.3–1 GB VRAM |
| Session (Large-v3-turbo, GPU) | ~1–2 GB VRAM |
| LLM fallback (GPU) | ~1–2 GB VRAM |
| Semantic router (CPU, if resident) | Report; must fit the idle budget or load on demand |
| CPU fallback (Small) | ~0.3–0.6 GB RAM |
| Headroom for games | At least 2.5 GB free VRAM and 4 GB available RAM before GPU inference |

These are planning numbers; measure actual usage.

### 12.2 Probes

- VRAM: read the AMD dGPU sysfs (`mem_info_vram_total`, `mem_info_vram_used`) or `rocm-smi --showmeminfo vram --json`. Discover the correct card by PCI vendor/device, not a hardcoded `card0`.
- RAM: `/proc/meminfo` `MemAvailable`.
- CPU load: `/proc/loadavg` and per-core utilization; avoid running ASR on all cores during a game.
- GPU process usage: `rocm-smi --showpids` (optional); do not kill other processes.
- If a probe fails, treat resources as unavailable and use the CPU path.

### 12.3 Policy

```text
on utterance:
  if gpu_free_mb >= asr.gpu_min_free_mb and mem_available_mb >= 4096:
      use GPU model (warm small or escalation)
  else if mem_available_mb >= 2048 and cpu_load < threshold:
      use CPU small
  else:
      report "resources busy"; keep session open for one retry
```

- The policy is intentionally simple. No preemptive scheduling, no VRAM reservation daemon, no priority inversion tricks.
- The ASR worker is single-job; the daemon queues. This avoids concurrent model loads.
- Unload after idle; do not keep a large model warm across unrelated work.
- If a game is running, prefer CPU Small or refuse; never cause the game to stutter or OOM.
- The LLM fallback follows the same logic: GPU preferred and loaded on demand when free, CPU on demand otherwise, parser + semantic router if neither. Both are unloaded after idle; a resident CPU LLM would violate the 300 MB idle target.
- The semantic router is CPU-only and never uses VRAM. If resident, it counts against the idle RSS budget; otherwise it is loaded on demand and unloaded after idle.

### 12.4 Failure modes

| Failure | Detection | Response |
|---|---|---|
| GPU OOM | HIP error / worker exit | Kill worker, fall back to CPU Small, report degraded |
| Driver reset | Worker crash, `rocm-smi` error | Restart worker with backoff; use CPU |
| CPU overload | Load average high, ASR timeout | Skip LLM; use parser; report slow |
| VRAM fragmentation | Allocation failure despite free total | Unload/reload worker; try CPU |
| Model file missing/corrupt | Hash check fails | Refuse to load; report; do not download silently |

---

## 13. Spotify playback backend comparison

### 13.1 Candidates

| Backend | Type | Local playback | Headless | API | Resource | Maintenance | Verdict |
|---|---|---|---|---|---|---|---|
| **Spotify Soloist** | Official Spotify Connect client | Yes (PipeWire/Pulse) | Yes | Local WebSocket + `soloist ctl` | Low (headless; measure) | 90-day build expiry; official | **Primary** |
| Spotifast | Native GUI client | Yes (librespot or Soloist) | No (GUI) | `playerctl`, internal | 100–250 MB | Active, frequent releases | Manual UI/fallback |
| spotifyd / librespot | Unofficial Connect receiver | Yes | Yes | MPRIS/D-Bus | Low | Unpredictable protocol/DRM breakage | Fallback |
| Official desktop app | Electron client | Yes | No | MPRIS/Connect | 600 MB–1 GB+ | Official | Last resort |

### 13.2 Soloist: verified capabilities and constraints

Verified from Spotify's documentation (2026-08-13 announcement and current docs):

- Headless Spotify Connect client for Linux x86_64, macOS, Windows.
- Linux audio via PipeWire, PulseAudio fallback.
- Local WebSocket API: play, pause, seek, volume, shuffle, repeat, add to queue; playback events; queue metadata for up to 80 upcoming tracks.
- `soloist ctl` for status/observe/control.
- Single-track mode: `--single-track URI`.
- Requires a Spotify for Developers account and an API key; the account creating the key must have Premium.
- Builds expire 90 days after build date; expired builds exit with code 10.
- The WebSocket API has no built-in auth/TLS/Origin validation; it is a local integration surface. Bind to `127.0.0.1`.
- Does not read a config file; configure via CLI flags, environment, and systemd.

Unverified and critical:

- Whether the WS API can play an arbitrary **track URI** or **context URI** (album/playlist/artist). The docs list playback control but the exact command schema must be read and tested.
- Whether Soloist follows the PipeWire default sink when it changes.
- Idle/session RSS and CPU.
- Whether it appears as a Web API device for transfer (`GET /me/player/devices`).
- Queue clear support (likely absent).

If Soloist cannot play a URI, the Web API `PUT /me/player/play` with `device_id` and `uris`/`context_uri` is the fallback. That requires user OAuth, which is already needed for search/playlists.

### 13.3 Decision

**Chosen:** Soloist as the primary playback backend, because the user prioritizes predictable maintenance and Soloist is official. Keep a `PlayerBackend` trait and a Phase 0 bake-off against spotifyd/librespot.

Phase 0 must answer:

1. Can Soloist play an arbitrary track URI via WS? If yes, use it for play.
2. Can it play a context URI (album/artist/playlist)? If yes, use it; if not, use Web API for context playback.
3. Does it expose queue add and state? If not, use Web API where possible.
4. What are idle RSS/CPU and session RSS/CPU?
5. Does it follow the default sink? If not, can we move the stream with `pactl`/`pw-link`?
6. Does the Web API see it as a device? Can we transfer to it?
7. What happens on build expiry? Does the daemon get exit code 10 and a clear log?

If Soloist fails a critical capability, the fallback is:

- Web API for search/playback control (user OAuth) + Soloist for audio output; or
- spotifyd/librespot for playback + Web API for search; or
- Spotifast as a manual GUI fallback.

### 13.4 Authentication

- **Soloist:** API key from the Spotify for Developers dashboard; store in the Soloist service environment (systemd `EnvironmentFile` with mode 0600) or a keyring. Never put it in the repo.
- **Web API:** Authorization Code with PKCE, loopback redirect `http://127.0.0.1:8888/callback`. Store the refresh token in Secret Service or a 0600 file. Access tokens in memory.
- **Scopes (MVP):** `user-read-playback-state`, `user-modify-playback-state`, `user-read-currently-playing`, `playlist-read-private`, `playlist-read-collaborative`, `user-read-private`.
- **Later:** `user-library-read`, `user-library-modify` for liked songs/like/dislike.
- **App registration:** create a Spotify Developer app; add the loopback redirect; keep it in development mode with the user's account allowlisted. Verify search access in 2026 before hard-depending on it.

### 13.5 Audio routing

- Soloist outputs to the PipeWire default sink; no `--pipewire-device` by default.
- The user chose "follow the physical default sink" and bypass EasyEffects.
- Implement a `SinkWatcher`:
  - Subscribe to PipeWire/PulseAudio events (`pactl subscribe` or `pw-mon`).
  - On default-sink change, find Soloist's sink-input and move it (`pactl move-sink-input <id> <new_sink>`), or use `pw-link`/`pw-metadata`.
  - If the move fails, restart Soloist (brief gap) and report.
- Verify in Phase 0 whether Soloist follows automatically; if it does, the watcher is only a safety net.
- If the user later wants EQ, route Soloist through the EasyEffects sink instead; this is a config option, not a redesign.

### 13.6 Phone transfer and personal playlists

- **Phone transfer (manual):** Soloist advertises as a Connect device; the phone's Spotify app can select it. No code required.
- **Phone transfer (voice, in MVP):** “move playback here” → Soloist WS `activate` first; if that fails, Web API `GET /me/player/devices` → find the Soloist device by name/ID → `PUT /me/player` with `device_ids:[id], play:true`. Requires user OAuth for the fallback. Confirm the active device and playback state; if the device is not found or the transfer fails, say so and do not claim success.
- **Soloist discovery workaround:** Soloist has no CLI option to choose its mDNS interface. On a host with Docker/ZeroTier bridges it can advertise a `172.x` address that phones cannot reach. `scripts/run-soloist.sh` uses a small `getifaddrs` LD_PRELOAD shim to expose only the LAN interface plus loopback. This is a local deployment workaround, not part of the application protocol.
- **Personal playlists:** Web API `GET /me/playlists`; play the playlist context URI via Soloist WS `play` with `uri`; fallback to Web API `PUT /me/player/play` with `context_uri`.
- **MVP scope:** personal playlists + voice phone transfer. Like/dislike, liked songs, podcasts, and clear queue are later. Clear queue is likely unsupported; verify before promising it.

### 13.7 Build expiry operations

- `soloist --version` includes the build timestamp; the update checker parses it and warns at 75 days, 85 days, and 89 days.
- On exit code 10, the daemon reports "Spotify Soloist build expired; update required" on the OLED and in logs.
- Store the API key with `soloist setup-api-key`; never pass it via `-k`, because process arguments are visible in `ps`.
- Do not redistribute Soloist binaries; download from Spotify's official page with the user's key.
- A systemd timer can notify; automatic download is optional and must respect Spotify's terms.

---

## 14. Music catalog resolution

### 14.1 Interfaces

- `search_tracks(TrackQuery) -> Vec<TrackCandidate>`
- `search_artists(query) -> Vec<ArtistCandidate>`
- `search_albums(query) -> Vec<AlbumCandidate>`
- `search_playlists(query) -> Vec<PlaylistCandidate>`
- `user_playlists() -> Vec<Playlist>`
- `track(uri) -> TrackMetadata` (for confirmation/now playing)

The catalog module is independent of the player. It returns candidates with metadata; the resolver ranks them; the controller decides.

### 14.2 Query construction

Use Spotify Web API `/v1/search` with field filters where possible:

- Track: `track:"The Rumbling" artist:"SiM"`
- Album: `album:"Random Access Memories"`
- Artist: `artist:"Juanes"`
- Playlist: `playlist:"Road Trip"`
- Fallback: plain `q` with the raw text if field filters return nothing.
- `type=track,artist,album,playlist`, `limit=10`, `market=<user country>`.
- Do not include the command words ("play", "put on") in the query.

### 14.3 Ranking

For tracks:

```text
score = 0.45 * title_sim
      + 0.30 * artist_sim
      + 0.10 * album_sim       (if album specified)
      + 0.10 * duration_sim    (if duration known/specified)
      + 0.05 * popularity_norm
```

- If the artist is not specified, redistribute the artist weight to title (0.75 title).
- If the album is not specified, redistribute album weight to title/artist.
- `title_sim`/`artist_sim`: normalized token-set similarity + Levenshtein ratio; take the max over candidate artists.
- Normalize: Unicode NFKC, casefold, collapse whitespace, strip punctuation, remove "feat.", "ft.", "with", and bracketed suffixes for comparison.
- Latin diacritics: compare both accented and stripped forms.
- CJK: compare native script; optional romanization for ASR output that lost the script.
- Explicit filter: if `explicit=false`, down-rank or exclude explicit tracks (configurable).
- Availability: exclude tracks not available in the market.

Ambiguity:

- If top score < 0.80, or the margin between top two < 0.05, ask for clarification.
- If the top result is an exact title+artist match, play it even if the score is not perfect.
- If the query is only an artist name and multiple artists match, ask.
- If the query is only a title and multiple well-known tracks share it, ask.

### 14.4 Clarification

- Store the top 2–3 candidates with short labels (title — artist — album).
- OLED shows numbered options; the user says "the first one", "the one by Juanes", or "cancel".
- Expire after 30 s or on a new command.
- Never silently pick a low-confidence result. A wrong song is worse than a question.

### 14.5 Non-Latin names

- Whisper may output native script (Spanish accents, Japanese kana/kanji, Korean hangul) or a romanized/phonetic approximation.
- Query both the raw transcript and a normalized variant.
- Add a small alias table for common artist/title spellings; allow user overrides.
- Romanization (e.g., Japanese/Korean) is a Phase 2 enhancement; do not block MVP on it.
- Score exact native-script matches higher than phonetic approximations.

### 14.6 Caching and rate limits

- Search cache: 5 min TTL, LRU 500 entries.
- Metadata cache: 1 h TTL.
- User playlists: 5 min TTL, invalidate on change.
- Handle HTTP 429 with `Retry-After`; exponential backoff; circuit breaker after repeated failures.
- Do not hammer the API for every utterance; cache by normalized query.

### 14.7 Examples

| Utterance | Query | Resolution |
|---|---|---|
| "Play The Rumbling by SiM" | `track:"The Rumbling" artist:"SiM"` | Track |
| "Put on some music from Juanes" | `artist:"Juanes"` | Artist context / top tracks |
| "Play the album Random Access Memories" | `album:"Random Access Memories"` | Album context |
| "Add La Camisa Negra to the queue" | `track:"La Camisa Negra"` | Queue track |
| "Play my playlist Coding" | user playlists + fuzzy match | Personal playlist |
| "Play some music" | no entity | Ask genre/mood or play a default; do not guess a specific track |

---

## 15. Command representation and interpretation

### 15.1 Command type

```rust
pub struct CommandEnvelope {
    pub id: String,
    pub source_text: String,
    pub command: Command,
    pub confidence: f32,
}

pub enum Command {
    PlayTrack { query: TrackQuery },
    PlayArtist { query: String },
    PlayAlbum { query: String },
    PlayPlaylist { query: String, personal: bool },
    PlayLikedSongs,
    QueueTrack { query: TrackQuery },
    Pause,
    Resume,
    Next,
    Previous,
    SetVolume { percent: u8 },
    AdjustVolume { delta: i16 },
    Mute,
    Unmute,
    SetTts { enabled: bool },
    Seek { position_ms: u64 },
    SeekRelative { delta_ms: i64 },
    Shuffle { on: bool },
    Repeat { mode: RepeatMode },
    Like,
    Dislike,
    NowPlaying,
    ClearQueue,
    TransferHere,
    Clarify { question: String, options: Vec<String> },
    Unknown { text: String },
}

pub struct TrackQuery {
    pub title: String,
    pub artist: Option<String>,
    pub album: Option<String>,
}
```

Every command carries its source text and confidence for logging, clarification, and tests.

### 15.2 Parser

The parser is deterministic and testable:

- Normalize: lowercase for matching, strip filler ("please", "can you", "could you", "I want to"), normalize whitespace.
- Intent patterns (ordered, most specific first):
  - `play (the )?(track|song) <title> by <artist>`
  - `play <title> by <artist>`
  - `play (the )?album <album> (by <artist>)?`
  - `play (some )?music (from|by) <artist>`
  - `play (my )?playlist <name>`
  - `add <title> (by <artist>)? to the queue`
  - `queue <title> (by <artist>)?`
  - `play <title> next`
  - `(disable|turn off|mute|silence|stop) (your |the )?(voice|tts|speaking|talking)`, `mute yourself`, `be quiet`, `don't (talk|speak)`, `stop talking`, `shut up`, `voice off` → `SetTts { enabled:false }`
  - `(enable|re-?enable|turn on|unmute|restore) (your |the )?(voice|tts|speaking|talking)`, `turn (your |the )?(voice|tts) back on`, `unmute yourself`, `you can talk again`, `start talking`, `speak again`, `voice on` → `SetTts { enabled:true }`
  - `pause`, `resume`, `play`, `stop`
  - `next`, `skip`, `skip this`, `previous`, `go back`
  - `volume <n>`, `turn it (up|down)`, `louder`, `quieter`, `mute`, `unmute`
  - `seek to <time>`, `jump to <time>`, `go back <n> seconds`
  - `shuffle (on|off)`, `repeat (track|album|off)`
  - `like this`, `dislike this`
  - `what('s| is) playing`, `what song is this`
  - `clear the queue`
  - `move playback here`, `play on the pc`
- TTS patterns are checked before the generic `stop`/`pause` and the bare `mute`/`unmute` patterns. "Stop" alone means pause playback; "stop talking" means TTS off; "mute" alone means volume mute; "mute yourself" means TTS off.
- Entity extraction: title/artist/album as raw strings; do not resolve in the parser.
- Confidence: pattern specificity + entity presence + ambiguity flags. A bare "play X" is lower confidence than "play the album X by Y".
- Unknown text → `Unknown`; the pipeline may try the semantic router and then the LLM.

### 15.3 LLM fallback

Purpose: handle unusual phrasing and entity/slot extraction that the parser and optional semantic router miss, not replace them.

Constraints:

- Runs only when the parser returns `Unknown` or low confidence, and the semantic router is disabled, unavailable, below threshold, or returns `NeedsSlots`.
- Model: small instruct model (e.g., Gemma-4-E2B or a 1–3B Qwen/Llama variant) via `llama.cpp`.
- GPU when free VRAM ≥ threshold; otherwise CPU on demand; otherwise skip.
- Output constrained by a GBNF grammar/JSON schema; `temperature=0`, max 256 tokens, timeout 3 s.
- The LLM returns only the typed command proposal. It never receives Spotify URIs, credentials, or shell access.
- Validate with `serde`; reject unknown intents, missing required fields, extra fields, strings that look like URIs/shell commands, and confidence below threshold. For `set_tts`, require a boolean `enabled`; reject anything else.
- If validation fails, ask the user to rephrase; do not guess.

Example output:

```json
{
  "intent": "play_track",
  "title": "La Camisa Negra",
  "artist": "Juanes",
  "album": null,
  "confidence": 0.91
}
```

Prompt sketch:

```text
You convert a voice command into JSON. Allowed intents: play_track, play_artist,
play_album, play_playlist, queue_track, pause, resume, next, previous, set_volume,
adjust_volume, mute, unmute, set_tts, seek, shuffle, repeat, like, dislike,
now_playing, clear_queue, transfer_here. Do not invent URIs. Do not output shell
commands. If unsure, use intent "unknown" and confidence below 0.5.
Examples:
"put on some juanes" -> {"intent":"play_artist","query":"Juanes","confidence":0.9}
"add la camisa negra to the queue" -> {"intent":"queue_track","title":"La Camisa Negra","confidence":0.95}
"disable your voice" -> {"intent":"set_tts","enabled":false,"confidence":0.98}
"you can talk again" -> {"intent":"set_tts","enabled":true,"confidence":0.95}
"stop yapping" -> {"intent":"set_tts","enabled":false,"confidence":0.9}
"speak to me again" -> {"intent":"set_tts","enabled":true,"confidence":0.9}
Command: <transcript>
```

### 15.4 Confidence and escalation

```text
parser high confidence ─────────────────────────────► resolve ──► execute
parser low/unknown ──► semantic router (optional)
                         ├─ clear margin + no-slot ──► execute
                         └─ needs slots / low confidence ──► LLM ──► validate ──► resolve
LLM low/invalid ──► clarify or ask to repeat
resolver ambiguous ──► clarify
```

- The semantic router handles no-slot command paraphrases (transport, volume, TTS on/off, now playing, clear queue, transfer, shuffle/repeat) before the LLM. It never extracts entities or URIs.
- Do not run the LLM for no-slot commands that the parser or semantic router resolves; the LLM is for slot-bearing commands and the long tail.
- Log which path handled each command (parser, semantic, LLM, fallback) plus confidence/margin; use it to improve the parser.

### 15.5 Extensibility

Adding a command:

1. Add a `Command` variant.
2. Add parser patterns and tests.
3. If the command has no entity slots, add a semantic-router label, mapping, and exemplars (optional); slot-bearing commands do not get a router label.
4. Add the executor method (player/catalog).
5. Add an LLM schema entry if the fallback should handle it.
6. Add corpus utterances and acceptance tests.

No architectural change is required.

### 15.6 Examples

| Utterance | Parsed command | Notes |
|---|---|---|
| "Play The Rumbling by SiM" | `PlayTrack { title:"The Rumbling", artist:"SiM" }` | Exact |
| "Put on some music from Juanes" | `PlayArtist { query:"Juanes" }` | Artist |
| "Play the album Random Access Memories" | `PlayAlbum { query:"Random Access Memories" }` | Album |
| "Add La Camisa Negra to the queue" | `QueueTrack { title:"La Camisa Negra" }` | Queue |
| "Skip this song" | `Next` | Transport |
| "Turn the volume down a little" | `AdjustVolume { delta:-10 }` | Spotify volume |
| "Mute" | `Mute` | Spotify volume |
| "Unmute" | `Unmute` | Spotify volume |
| "Disable your voice" | `SetTts { enabled:false }` | TTS off |
| "Turn your voice back on" | `SetTts { enabled:true }` | TTS on |
| "What song is playing right now?" | `NowPlaying` | State |
| "Play my playlist Coding" | `PlayPlaylist { query:"Coding", personal:true }` | User OAuth |
| "Move playback here" | `TransferHere` | Web API transfer |

### 15.7 Optional semantic intent router

**Scope:** optional, disabled by default, Phase 2 experiment (ADR-009). It classifies **command intent only**; it never extracts title/artist/album, never produces a URI, and never rewrites an entity string. It runs only when the parser returns `Unknown` or low confidence; it never overrides a high-confidence parser result.

Purpose: catch paraphrases of commands that have no entity slots before paying for the LLM. This is aimed at “disable your voice” / “you can talk again” and volume/transport phrasing, not at track lookup.

Executable labels (safe no-slot set):

| Label | Command |
|---|---|
| pause / resume | `Pause` / `Resume` |
| next / previous | `Next` / `Previous` |
| volume_up / volume_down | `AdjustVolume { +10 / -10 }` |
| mute / unmute | `Mute` / `Unmute` |
| tts_off / tts_on | `SetTts { enabled:false/true }` |
| now_playing | `NowPlaying` |
| clear_queue | `ClearQueue` |
| transfer_here | `TransferHere` |
| shuffle_on / shuffle_off | `Shuffle { on }` |
| repeat_track / repeat_album / repeat_off | `Repeat { mode }` |

All executable labels are catalog-free; if a label would need catalog resolution, it is not in the set.

Never executable from the router:

- `PlayTrack`, `PlayArtist`, `PlayAlbum`, `PlayPlaylist`, `QueueTrack` — these carry entity slots.
- `Seek`, `SeekRelative`, `SetVolume { percent }` — these carry time/number slots.
- `Like` / `Dislike` — “I like this song” is a statement; the parser handles the explicit “like this”.
- Clarification answers — they depend on pending options.
- Any utterance that trips the no-slot guard.

No-slot guard:

- The selected label must be in the table above.
- Reject if the text contains a likely entity marker: `by`, quoted/title-like text, a clock time or number, or an unrecognized content word beyond the command vocabulary.
- If the nearest label is a slot-bearing family, return `NeedsSlots`; the pipeline goes to the parser/LLM. The router never invents the missing entity.
- Confidence and margin must both clear thresholds; otherwise route to the LLM or clarify.

Classifier:

- Small quantized sentence-embedding model (MiniLM/E5-small class) on CPU ONNX; candidate, measure.
- Commands are English; foreign entity names are not a router concern. The no-slot guard routes text with likely entity spans away from the router.
- Start with kNN over curated exemplars; a trained linear head is optional later.
- Output is a closed enum plus confidence; a code mapping produces the `Command`. No free-form text, URI, or shell.
- The interface is deliberately small; the caller applies the no-slot guard and thresholds:

```rust
pub trait IntentModel {
    fn classify(&self, text: &str) -> Result<Vec<IntentScore>, IntentError>;
}

pub struct IntentScore {
    pub label: NoSlotLabel,   // closed enum; no entity strings
    pub confidence: f32,
}
```

`NoSlotLabel` is a closed enum covering the table above plus `NeedsSlots`. `NeedsSlots` is a routing signal only; it is never executed. `IntentError` triggers the parser + LLM fallback; it never produces a command.

- Execution goes through the same confirmation path as parser commands; a high-confidence label is not a substitute for state confirmation.

Resources:

- CPU only; no GPU/VRAM; must not compete with ASR or the LLM.
- Run inference on a blocking thread/worker; never block the tokio reactor or session timers.
- `resident-if-fits`; if it violates the idle RSS target, load on demand and unload after idle. Measure both.
- Model missing/load/inference failure falls back to parser + LLM; no user-visible failure unless both fail.

Evaluation and gate:

- Hard negatives: “stop” vs “stop talking”, “mute” vs “mute yourself”, “turn it up” vs “turn on”, “turn off repeat” vs “turn off your voice”, “play” vs “playlist”, “repeat that” vs “repeat the album”, “go back” vs “go back 10 seconds”, “next” vs “next song by X”, negations, and foreign names.
- Metrics: no-slot intent accuracy, wrong-execution rate, LLM invocation rate, p95 latency, RSS.
- Enable by default only if the wrong-execution rate is zero on the held-out no-slot set and it materially reduces LLM calls/latency. Otherwise keep parser + LLM.

---

## 16. Error handling, security, and recovery

### 16.1 Failure matrix

| Failure | Detection | User feedback | Recovery |
|---|---|---|---|
| Wi-Fi drop | WS close/heartbeat timeout | OLED "PC offline", LED red | Reconnect with backoff; new session |
| Auth failure | `auth_failed` | OLED "Auth error" | Check PSK; do not retry blindly |
| Audio gap | Sequence/sample-offset gap | Optional "audio glitch" | Insert silence; mark degraded; end if >500 ms |
| ASR timeout | Worker timeout | "Didn't catch that" | Retry once; keep session open |
| ASR crash | Worker exit | "Speech engine restarted" | Restart worker with backoff; CPU fallback |
| Low confidence | Parser/semantic/LLM confidence | "Did you mean…?" | Clarify |
| Semantic router unavailable | Model load/inference error | No direct message; log degraded | Parser + LLM fallback; do not execute a guess |
| No catalog results | Empty search | "I couldn't find that" | Ask to rephrase; no wrong play |
| Ambiguous results | Score/margin | OLED options | Clarify; expire after 30 s |
| Spotify auth expired | 401 | "Spotify needs re-login" | Refresh token; if refresh fails, ask user |
| Soloist offline | WS connect fail | "Spotify backend offline" | Reconnect; restart service if needed |
| Soloist build expired | Exit code 10 | "Spotify backend expired" | Update build; do not claim playback |
| Playback rejected | 4xx/5xx | "Spotify rejected that" | Report reason; no false success |
| Confirmation mismatch | State differs | "Sent, not confirmed" | Report accurately; retry only idempotent |
| Button while offline | No WS / send fails | OLED "PC offline" | Do not pretend to control playback; reconnect |
| TTS unavailable | Piper missing/engine error | OLED "TTS not available" | Report; do not claim the state changed |
| TTS state not confirmed | No `config.set` echo | OLED "Voice state unknown" | Retry once; do not claim the new state |
| GPU OOM | HIP error | "GPU busy; using CPU" | CPU Small; unload/reload |
| CPU overload | Timeout/load | "System busy; try again" | Skip LLM; parser-only (semantic router if cheap); keep session |
| Daemon crash | systemd | OLED "PC offline" | Restart; sessions lost; no false state |

### 16.2 Never claim success

- After play/pause/volume/seek, query the player state and compare.
- After next/previous, compare track URI or position before/after; if it cannot be confirmed, say "sent, not confirmed".
- After `play_pause_or_last`, confirm the resulting state; if idle and no last/default context exists, report "nothing to resume".
- After a queue add, query the queue if available; otherwise report "sent" without claiming it is queued.
- After a TTS enable/disable, wait for the device `config.set` echo before claiming the new state; on timeout, report "not confirmed".
- If the backend returns an error, surface it; never map an error to a success message.

### 16.3 Timeouts, retries, circuit breakers

- Every external call has a timeout (see §10.5).
- Retry only idempotent operations, at most once, with jitter.
- Do not auto-retry `next`/`previous`/`like`/`queue add`.
- Circuit breaker for Spotify Web API: open after 5 failures in 30 s; half-open after 60 s.
- Soloist WS: reconnect 1, 2, 4, … 30 s; health check every 30 s.
- ASR worker: restart max 3 times in 5 minutes; then degraded mode.

### 16.4 Bounds and validation

- Max frame 2 KB; max utterance 30 s; max session 5 min; max buffer 60 s.
- Validate JSON schema, field types, lengths, and enum values.
- Reject binary frames with bad magic/version/length; drop and log.
- Rate limit per device: 100 frames/s, 20 control messages/s.
- Max 8 devices; max 1 active session per device.
- No unbounded queues; use bounded channels and drop/close on overflow.

### 16.5 Threat model

| Threat | Mitigation |
|---|---|
| Eavesdropping on LAN | PSK/HMAC auth; optional TLS; audio is not confidential on plain WS (documented) |
| Device spoofing | Per-device PSK; allowlist; HMAC challenge-response |
| Replay | Server nonce + timestamp window + nonce cache |
| Malicious payload | Schema validation, size bounds, no shell, no dynamic code |
| Command injection | Speech is never executed as shell; only typed commands |
| SSRF/credential leak | ESP32 never talks to Spotify; daemon holds secrets |
| Soloist WS exposure | Bind `127.0.0.1`; firewall; no LAN exposure |
| DoS via audio flood | Bounds, rate limits, session limits, backpressure |
| Secret leakage in logs | Redact tokens/PSKs; transcripts only at debug |
| Flash backup leak | `0600`, gitignored; may contain Wi-Fi credentials |

### 16.6 Privacy

- Audio is not persisted by default.
- Debug audio capture is opt-in, stored under `~/.local/share/voice-music/debug/`, and auto-deleted after N days.
- Transcripts are logged at `debug` only; `info` logs intent and result, not full text.
- No cloud calls for ASR/intent; Spotify API calls are the only external network dependency (and Soloist's Spotify connection).

---

## 17. Testing and benchmarking

### 17.1 Test pyramid

- **Unit:** protocol codec, state machines, parser, semantic-router label mapping/no-slot guard/thresholds, resolver scoring, config validation.
- **Property:** arbitrary byte sequences, malformed JSON, sequence gaps, oversized frames, timestamp jumps.
- **Integration:** mock WS device, mock Soloist WS, mock Spotify HTTP (WireMock), mock ASR worker, mock semantic router, golden WAVs.
- **Hardware-in-the-loop:** real ESP32, real Wi-Fi, real OLED/buttons, real mic; BOOT 1/2/3-tap gestures, Vol+/− volume, hold-Vol+ TTS toggle, TTS disable/enable, OLED state.
- **Soak:** 24 h with periodic sessions, reconnects, and Spotify state changes.

### 17.2 Corpus

The user can provide 100+ recordings. Proposed protocol:

- 5 conditions:
  1. Quiet room, headphones.
  2. Music playing, headphones.
  3. Quiet room, speakers.
  4. Music playing, speakers.
  5. Background noise (fan/TV).
- 20+ utterances per condition, covering:
  - Play track/artist/album/playlist.
  - Queue/add.
  - Pause/resume/next/previous.
  - Volume up/down/set/mute/unmute.
  - TTS disable/enable variants (“disable your voice”, “you can talk again”, …).
  - Paraphrases for no-slot commands (transport, volume, TTS) for the semantic router.
  - Seek.
  - Shuffle/repeat.
  - Now playing.
  - Clarification answers.
  - English commands with Spanish, Japanese, Korean names.
- Distances: 0.5 m, 1.5 m, 3 m.
- Capture through the actual ESP32 + daemon raw dump (opt-in), not a phone, so the benchmark matches the pipeline.
- Metadata JSON per file:

```json
{
  "file": "2026-12-01/quiet_headphones_01.wav",
  "transcript": "play the rumbling by sim",
  "intent": "play_track",
  "title": "The Rumbling",
  "artist": "SiM",
  "album": null,
  "language": "en",
  "condition": "quiet_headphones",
  "distance_m": 0.5,
  "device": "esp32-s3-device-id",
  "notes": ""
}
```

- Keep a held-out set (20%) for final evaluation; do not tune on it.

### 17.3 Metrics

| Metric | Definition | Target |
|---|---|---|
| WER | Word error rate vs ground truth | Report, no hard target |
| Entity recall | Correct song/artist/album in transcript | ≥ 90% |
| Intent accuracy | Correct `Command` after parse | ≥ 95% |
| Semantic router accuracy | Correct no-slot command label | ≥ 95% |
| Semantic router wrong execution | Wrong command executed by the router | 0 on held-out |
| Semantic router latency | Inference p95 | ≤ 200 ms |
| LLM avoidance | Commands resolved without the LLM | Report; should increase |
| Resolver top-1 | Correct URI first when unambiguous | ≥ 90% |
| Clarification rate | Fraction of commands needing clarification | Report; should be low but not zero |
| End-to-end latency | End of speech → confirmed playback | p95 ≤ 4 s GPU, ≤ 8 s CPU |
| Wake FAR | False accepts/hour with music | ≤ 1/h headphones |
| Wake FRR | Missed wakes at 0.5–2 m | ≤ 5% |
| ASR RTF | Audio seconds / wall seconds | Report |
| VRAM/RSS | Peak and idle | Report; idle ≤ 300 MB |
| Session success | Completed without manual retry | ≥ 95% |

### 17.4 Benchmarks

- **ASR:** same corpus, models Small/Medium/Large-v3-turbo, backends HIP/Vulkan/CPU, warm/cold, 3 runs, median/p95.
- **Semantic router:** same no-slot corpus, compare parser-only / parser+router / parser+LLM; record accuracy, wrong execution, LLM calls, p95, RSS.
- **Resolver:** synthetic queries with known answers, including non-Latin names and ambiguous titles.
- **End-to-end:** scripted utterances through the real device; measure each stage.
- **Wake word:** 1 h sessions with music/noise; count false accepts; 100 prompted wakes; count misses.
- **Resources:** `rocm-smi`, `pidstat`, `free`, `nvidia`-equivalent not applicable; record per-process RSS/VRAM.
- **Network:** `tc netem` loss/jitter; Wi-Fi RSSI; reconnect time.
- **Soak:** 24 h, memory growth, session leaks, worker restarts.

### 17.5 Fault injection

- Kill Soloist mid-playback; verify error and recovery.
- Revoke/expire Spotify token; verify re-auth flow.
- Fill VRAM with a synthetic allocation; verify CPU fallback.
- Disconnect Wi-Fi; verify reconnect and no false success.
- Power-cycle the ESP32; verify clean session.
- Send malformed/oversized frames; verify rejection and no crash.
- Corrupt the model file; verify refusal, not silent fallback to a wrong model.
- Remove/corrupt the semantic-router model; verify parser + LLM fallback, not a wrong command.

### 17.6 Reproducibility

- Pin model hashes (ASR, LLM, semantic router), whisper.cpp commit, Soloist build version, ROCm version, and kernel.
- Record the exact command lines and environment variables.
- Store benchmark outputs under `tools/bench/results/<date>/`.
- Do not compare numbers across different machines without labeling them.

---

## 18. Phased implementation roadmap

### Phase 0 — Verification spikes (1–2 weeks)

Goal: resolve every [U] that the architecture depends on.

- Board: mic→speaker loopback, OLED/button test, Wi-Fi RSSI/latency, 24 h power/thermal.
- Soloist: install, API key, read WS reference, test URI/context play, queue, state, RSS/CPU, default-sink follow, Web API device visibility.
- Spotify Web API: create app, PKCE, test search/playlists/devices/transfer/rate limits.
- whisper.cpp: build HIP/Vulkan/CPU, run Small and Large-v3-turbo, measure accuracy/latency/VRAM.
- microWakeWord: train “Hey, real quick”, integrate TFLite Micro, measure FAR/FRR; keep a longer phrase as fallback.
- PipeWire: sink watcher/stream move.
- Wake-word trim: verify no clipping and no wake word in transcript.

Exit criteria: every critical [U] is resolved or has a chosen fallback; the Phase 1 design is frozen.

### Phase 1 — End-to-end MVP (2–3 weeks)

Goal: speak a command and hear the correct Spotify track.

- Firmware: wake word (stock or microWakeWord), streaming, pre-roll, VAD, WS, OLED status, BOOT multi-tap media gestures.
- Daemon: WS/auth, session/utterance FSM, ASR worker (Small), parser, Soloist adapter, Web API search + user playlists + device transfer, last-context persistence, media action handler, basic commands, confirmation.
- Commands: play track/artist/album/playlist, pause/resume, next/previous, volume (voice-only), now playing, move playback here.
- OLED: idle/listening/thinking/playing, title/artist/progress.
- Logging/metrics; systemd units; backup/restore procedure.

Exit criteria: 20 scripted commands and the three BOOT gestures succeed end-to-end; latency measured; no false success; reconnect works.

### Phase 2 — Accuracy and multilingual names (2–3 weeks)

Goal: arbitrary names, queue, clarification, optional voice replies, and semantic command routing.

- Large-v3-turbo escalation; prompt tuning; language-policy benchmark.
- Resolver scoring/ambiguity; clarification UI/voice selection.
- Queue add; playlist edge cases (collaborative, large libraries).
- Optional embedding intent router for no-slot command paraphrases (TTS/volume/transport); gate on wrong-execution rate, LLM avoidance, latency, and RSS.
- Piper TTS (optional, default on) with downlink audio, barge-in, and voice enable/disable (“disable your voice” / “you can talk again”).
- Corpus evaluation; tune thresholds.

Exit criteria: corpus targets met (entity recall, intent accuracy, resolver top-1); ambiguity never silently plays the wrong track; TTS disable/enable is recognized without clarification and never falsely confirmed; the semantic router either meets its wrong-execution/latency/RSS gate or stays disabled.

### Phase 3 — Robustness and operations (2 weeks)

Goal: it survives real life.

- Resource lifecycle: GPU probe, CPU fallback, unload, LLM fallback policy.
- Error handling: circuit breakers, timeouts, no false success, degraded modes.
- Security: PSK provisioning, allowlist, replay protection, optional TLS.
- 24 h soak; fault injection; memory bounds.
- systemd hardening; log redaction; health/metrics.

Exit criteria: 24 h soak passes; fault injection recovers; idle ≤ 300 MB; no unhandled crash.

### Phase 4 — Polish and optional features

- AEC for speakers; TTS voice/pronunciation improvements.
- Like/dislike, liked songs, podcasts, clear queue (if supported).
- OTA firmware updates; secure boot/flash encryption.
- EasyEffects routing option; UI animations; themes.
- Multi-device support (if desired).

### Risk register

| Risk | Likelihood | Impact | Mitigation |
|---|---|---|---|
| Soloist WS lacks URI playback | Medium | High | Web API playback fallback; librespot fallback |
| Web API access restricted | Medium | High | Verify early; fallback to public search/other catalog; keep Soloist for playback |
| microWakeWord integration harder than expected | Medium | Medium | Stock WakeNet/PTT fallback |
| “Hey, real quick” false accepts | Medium | Medium | Hard negatives; stricter threshold; retrain a longer phrase if FAR >1/h |
| Small model insufficient for names | High | Medium | Large-v3-turbo escalation; benchmark |
| GPU busy during gaming | High | Medium | CPU Small; refuse; never OOM |
| PipeWire stream move flaky | Medium | Low | Restart Soloist; brief gap |
| Soloist 90-day expiry forgotten | Medium | Medium | Timer + OLED/log warning |
| Echo with speakers | Medium | Medium | Headphones primary; PTT/AEC later |
| 2.4 GHz Wi-Fi congestion | Medium | Medium | Buffer, reconnect, measure; 5 GHz not available on S3 |

---

## 19. Decisions and open items

Resolved by the user on 2026-11-27:

| Decision | Resolution |
|---|---|
| Wake phrase | **“Hey, real quick”**, provisional; retrain a longer phrase if false accepts are too high |
| Wake-word route | microWakeWord for “Hey, real quick”; stock WakeNet/PTT fallback |
| Button mapping | BOOT: 1 tap = play/pause or last context; 2 taps = next; 3 taps = previous; long press = PTT. Vol+/− = volume; hold Vol+ ≈1.8 s = toggle TTS/unload model. |
| Volume | Voice-only: up/down/set/mute/unmute. No physical volume buttons. |
| TTS | Piper, default on; voice enable/disable (“disable your voice” / “you can talk again”); OLED-only fallback |
| Phone transfer | Voice “move playback here”: Soloist `activate` first, Web API transfer fallback; manual Connect also works |
| LLM residency | GPU preferred, CPU fallback, both on demand and unloaded when idle |
| Intent routing | Parser first; optional embedding router for no-slot command paraphrases (approved as a Phase 2 experiment); LLM fallback for slots and the long tail (ADR-009) |
| Warm ASR | Pre-quantized Large-v3-turbo q5_0 via warm whisper-server; Small CLI fallback; measured ~0.9 s album command, ~386 MB RSS, ~2.0 GB VRAM |

Still open / by phase:

| Item | Why it is open | Needed by |
|---|---|---|
| Soloist vs librespot | Capability and resource bake-off | Phase 0 |
| Soloist URI/context playback | WS reference/test | Phase 0 |
| Web API search access in 2026 | New app rules unverified | Phase 0 |
| ASR worker implementation | Rust `whisper-rs` vs C++ Unix-socket worker; warm `whisper-server` is the current interim path | Phase 0 |
| Warm Large resource budget | q5_0 measured at ~386 MB RSS / ~2.0 GB VRAM; still above the 300 MB Small idle target; decide accept, use Small warm, or unload on idle | Phase 0/2 |
| Multi-tap window | 350 ms is an estimate; tune single/double/triple detection on the real button | Phase 1 |
| Semantic router model/backend | MiniLM/E5-small ONNX vs a tiny char n-gram baseline; measure | Phase 2 |
| Semantic router thresholds/memory | Calibrate confidence/margin; choose resident-if-fits vs on-demand | Phase 2 |
| TTS phrase coverage | Common enable/disable variants plus LLM fallback; measure on the corpus | Phase 2 |
| TLS on LAN | Plain WS + HMAC vs WSS | Phase 3 |
| Acceptance criteria | §2.4 targets; no objection so far, revisit after measurements | Phase 0 |

---

## 20. References

Accessed 2026-11-27 unless noted.

- Spotify Soloist overview: <https://developer.spotify.com/documentation/soloist/concepts/overview>
- Spotify Soloist announcement: <https://developer.spotify.com/blog/2026-08-13-introducing-spotify-soloist>
- Spotify Soloist repository: <https://github.com/spotify/soloist>
- Spotifast: <https://github.com/crmne/spotifast>, <https://spotifast.rocks>
- XiaoZhi ESP32: <https://github.com/78/xiaozhi-esp32>
- XiaoZhi `bread-compact-wifi` config: <https://github.com/78/xiaozhi-esp32/blob/main/main/boards/bread-compact-wifi/config.h>
- Zephyr XH-S3E-AI board PR: <https://github.com/zephyrproject-rtos/zephyr/pull/111880>
- `jakeurs/live-speech-style-esp32` pin map: <https://github.com/jakeurs/live-speech-style-esp32>
- whisper.cpp: <https://github.com/ggml-org/whisper.cpp>
- microWakeWord: <https://github.com/kahrendt/microWakeWord>
- ESP-SR: <https://github.com/espressif/esp-sr>
- PipeWire: <https://pipewire.org>
- ROCm: <https://rocm.docs.amd.com>
- Spotify Web API: <https://developer.spotify.com/documentation/web-api>

---

## Appendix A — Protocol message schema (draft)

```json
{
  "v": 1,
  "type": "hello",
  "device_id": "esp32-s3-device-id",
  "fw_version": "0.1.0"
}
```

```json
{
  "v": 1,
  "type": "hello_ok",
  "session_id": "s-01",
  "audio": {"rate": 16000, "channels": 1, "format": "s16le", "frame_ms": 20},
  "limits": {"max_utterance_ms": 30000, "max_session_ms": 300000, "follow_up_ms": 20000}
}
```

```json
{
  "v": 1,
  "type": "feedback",
  "state": "playing",
  "track": {
    "title": "The Rumbling",
    "artist": "SiM",
    "album": "A",
    "duration_ms": 213000,
    "position_ms": 42000,
    "is_playing": true
  }
}
```

## Appendix B — Config and secrets checklist

- [ ] `config.toml` contains no secrets.
- [ ] Spotify refresh token in keyring or `0600` file.
- [ ] Soloist API key in a `0600` environment file, not git.
- [ ] Device PSK in NVS and daemon keyring/file `0600`.
- [ ] `backups/` gitignored, `0600`.
- [ ] Firewall restricts the daemon port to the LAN and the device IP.
- [ ] Soloist WS bound to `127.0.0.1`.
- [ ] Logs redact tokens/PSKs; transcripts only at debug.
