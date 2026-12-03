# Verification Ledger

**Project:** Local voice-controlled Spotify system
**Date:** 2026-11-27
**Purpose:** Separate verified facts from assumptions and unknowns. Every architectural claim in `spec.md` should point here.

Legend:

- **[V]** Verified on this machine or from a primary source during this investigation.
- **[S]** Supported by a maintained project/source, but not tested on this hardware.
- **[A]** Assumption; plausible but unproven.
- **[U]** Unknown or unverified; a Phase 0 task must resolve it before the design depends on it.

---

## Phase 1 exit gate (2026-11-30)

| Criterion | Result | Evidence |
|---|---|---|
| 20 voice commands end-to-end | **23/23 passed** | [`hil-results-2026-11-30.md`](hil-results-2026-11-30.md) |
| BOOT single/double/triple gestures | **PASS** | Same report |
| Wake → ASR → action latency | Speech 3.3–5.1 s (user speaking), ASR 0.34–0.49 s, action 1–606 ms | Same report |
| Wi-Fi latency/jitter/loss | 0% loss; RTT avg 6.2 ms, mdev 2.6 ms | Same report |
| Reconnect after daemon restart | **PASS in 2.7 s** | Same report |

Known follow-up: the 24 h soak and fault-injection suite are Phase 3, not part of this gate.

### Phase 2 corpus (2026-11-30)

- **48/50 first pass; 50/50 after retry.** All languages/categories passed except
  two queue commands whose first attempts were wake/ASR misses (`q01`, `q02`).
  Both passed on retry; exact queue phrases have parser regression tests.
  Reports: [`corpus-results-2026-11-30.md`](corpus-results-2026-11-30.md) and
  [`corpus-rerun-2026-11-30.md`](corpus-rerun-2026-11-30.md).

### Phase 3 host soak baseline (2026-11-30)

- **1.99 h, 119 samples, PASS for the baseline.** ASR 7/7 probes; TTS skipped
  (disabled); board ping 5.42 ms average; daemon/ASR/Soloist PSS stable; VRAM
  peak 4.84 of 15.92 GiB.
- The run included a deliberate **130 s daemon outage** to verify the firmware
  WebSocket supervisor. The board reconnected in **0.5 s** without a reboot
  (`boots` stayed 2). This is therefore a reconnect test, not a clean 24 h
  uptime result.
- Full 24 h full-stack soak still requires the PC to remain on; the board-only
  24 h soak is tracked separately. Report:
  [`soak-results-2026-11-30.md`](soak-results-2026-11-30.md).

### Phase 3 board-only soak (2026-12-01)

- **PASS: 24 h 13 m 42 s** uptime with the board powered and the host allowed to
  go away. Boot count stayed **2** (unchanged since flash); no board reset.
- Wi-Fi connects **2**; WebSocket authenticated connects **12** from deliberate
  host/daemon restarts; minimum free heap **47,636 B**, flat after the early
  connection/TLS drop.
- Wake detections **9** over the run: 8 were known test/user commands and 1 was
  a likely background-speech false accept. This is a useful sample, not a
  controlled FAR measurement.
- Report: [`board-soak-2026-12-01.md`](board-soak-2026-12-01.md).

### Desktop media integration (2026-12-02)

- The `voice-music-mpris` service exposes Soloist as
  `org.mpris.MediaPlayer2.voicemusic`.
- `playerctl -l` lists `voicemusic`; `playerctl status` reports `Playing`, and
  `playerctl metadata` returns the title, artist, album, duration, and position.
- Quickshell's MPRIS media widget and `qs -c ii ipc call mpris playPause` control
  the same playback. `next` and `previous` were live-tested through MPRIS.
- The Quickshell bar uses its existing MPRIS module; no shell patch is required.

### Automated fault injection (2026-12-02)

- Restarted ASR, MPRIS bridge, and daemon; all recovered. ASR answered HTTP 200
  after 453 ms. The MPRIS player was visible and still `Playing` after its
  restart. The daemon was listening and the board authenticated 2.2 s after its
  restart.
- Soloist was deliberately not restarted (it would stop music); it stayed active
  with its WebSocket open. TTS stayed disabled.
- Report: [`fault-injection-2026-12-02.md`](fault-injection-2026-12-02.md).

### OLED personality and media UI (2026-12-03)

- Firmware builds and flashes; the board reconnects after the reset and remains
  stable. All old title/body debug screens are gone:
  - idle: soft-cornered square eyes that look around and blink, with a tiny
    12-hour local clock at the top
  - playback: title, artist, progress, and a small play/pause marker beside the
    bar; long titles and artists scroll continuously with a short fixed gap,
    then loop seamlessly
  - listening: mic-driven dBFS meter with a single `Listening` label; the
    bars rise with speech and decay when silent
  - thinking: animated dots with a single `Thinking` label
  - confirm/clarify: question mark plus wrapped prompt; no status header
  - voice: speaker icon plus `Voice on/off`
  - connecting/offline/error: dedicated animated-dots, broken-link, and
    exclamation screens with wrapped messages
  - boot: square eyes plus `VOICE MUSIC`
- Voice on/off screens auto-return after 2.5 s, short informational
  acknowledgements after 1.5 s, and errors after 4 s, so a missing follow-up
  message cannot strand the display. A confirmed play command keeps its text
  screen until the media snapshot arrives instead of flashing the idle face.
- The daemon sends an initial `media_state` immediately after authentication so
  the standby clock is populated before the first two-second poll, then sends
  snapshots after playback feedback and every two seconds. The device
  interpolates progress locally. The snapshot includes the daemon's local
  12-hour clock so the board does not need a timezone database.
- Verified at the firmware-build level and by a clean flash/reconnect. Physical
  visual confirmation is left to the user; no voice test was required.

### Stop-to-standby command (2026-12-03)

- Parser recognizes `stop`, `stop the music`, `stop music`, `stop playback`,
  `stop playing`, `stop that song`, `stop it`, `turn off the music`,
  `turn the music off`, `cut/kill/end the music`, `shut the music off`, and
  Spanish variants such as `para la música`, `apaga la música`,
  `detén la música`, and `termina la música`. Surrounding quote marks are
  stripped first, so ASR output such as `"Turn off the music"` parses.
- If Whisper `auto` returns a short transcript the parser cannot understand,
  the daemon retries the same audio with `en` and `es` and accepts a retry only
  if it parses to a real command.
- The daemon pauses Spotify and sets a standby flag; periodic `media_state`
  snapshots become `idle` with no track, so the OLED returns to its eyes/clock.
  Starting playback again clears the flag.
- Parser tests pass (106 library tests); daemon and firmware build. Live voice
  confirmation is left to the user.

### Wake-word recall tuning (2026-12-03)

- The user reported missed wakes with no case and no music playing. The
  probability cutoff was lowered from 245/255 (0.96) to 235/255 (0.92) as a
  recall-first step. The 300 ms pre-roll speech gate and five-frame window are
  unchanged.
- This is a deliberate trade: expect more potential false accepts. If false
  wakes become the dominant problem, raise the cutoff again or retrain with the
  saved real pre-rolls.

### Sleep and wake display commands (2026-12-03)

- `Sleep` variants include `go to sleep`, `sleep`, `good night`, `screen off`,
  `display off`, `duerme`, `a dormir`, `buenas noches`, and
  `apaga la pantalla`.
- `Wake` variants include `wake up`, `good morning`, `screen on`, `display on`,
  `despierta`, `despiértate`, `buenos días`, and `enciende la pantalla`.
- Sleep closes the eyes with floating `z`s for 1.5 s, then sends the SSD1306
  display-off command. Wake sends display-on first, opens the eyes over 1.2 s,
  then returns to the media or clock screen.
- The asleep flag is persisted in NVS (`voice`/`asleep`). It survives daemon
  outages and board reboots; app startup reads it before drawing the boot
  screen and leaves the panel off.
- While the display is asleep, media/status updates are stored but not drawn;
  the wake command is handled before that gate. Wake requires the daemon to be
  reachable because the command arrives through the voice pipeline.

---

## 1. Desktop environment

| Claim | Status | Evidence |
|---|---|---|
| OS is Arch Linux, kernel `7.3.5-arch1-1` | [V] | `uname -a`, `/etc/os-release` |
| CPU is Ryzen 5 5600G, 6 cores / 12 threads | [V] | `lscpu` |
| RAM is 15 GiB total; 8.2 GiB used, 7.2 GiB available at inspection | [V] | `free -h` |
| GPU is AMD Radeon RX 9060 XT (Navi 44), `gfx1200`, 16 GB VRAM | [V] | `lspci`, `rocminfo`, `rocm-smi` |
| Kernel driver is `amdgpu`; `/dev/kfd` and `/dev/dri/renderD128` exist; user is in `render` and `video` | [V] | `lspci -nnk`, `ls -l /dev/dri /dev/kfd`, `id` |
| ROCm/HIP installed version is **10.1**, not 6.4 | [V] | `pacman -Q` (`hip-runtime-amd 10.1`, `rocm-core 10.1`), `rocminfo` |
| `llama.cpp` is built with HIP and sees the GPU | [V] | `ldd llama-cli` → `libggml-hip`, `libhipblas`, `librocblas`; `llama-cli --list-devices` → `ROCm0`, 16,304 MiB total, 16,206 MiB free |
| Vulkan runtime is present via Mesa/RADV | [V] | `mesa 26.3.1`, `vulkan-radeon`, `vulkan-icd-loader`; `vulkaninfo` is not installed |
| Audio server is PipeWire 1.6.11 with WirePlumber and EasyEffects | [V] | `pactl info`, `wpctl status`, systemd user units |
| TCP 9090 is occupied (Cockpit web console); Soloist uses 9091 locally | [V] | `ss -ltnp`, `/run/cockpit`; config default is 9091 |
| Default sink is the Ryzen analog stereo; HDMI sink is the LS32AG55x monitor | [V] | `wpctl status`, `aplay -l` |
| Firefox is routed through the EasyEffects sink | [V] | `wpctl status` stream graph |
| Rust 1.95.0 and Cargo 1.95.0 are installed | [V] | `rustc --version`, `cargo --version` |
| Python 3.14.10, CMake 4.5.1, ffmpeg 9.1, Opus 1.6.1 are installed | [V] | `pacman -Q`, `--version` |
| `onnxruntime-rocm` and `python-pytorch-rocm` are installed | [V] | `pacman -Q` |
| A Rust ONNX embedding runtime/binding is not installed or verified | [U] | No `ort`/`fastembed` choice or build test yet; Phase 2 spike |
| No Spotify client, no `playerctl` player, no librespot is installed/running | [V] | `pgrep`, `playerctl -l` |
| `whisper.cpp` is built with HIP at `~/src/whisper.cpp/build-hip` | [V] | CMake `GGML_HIP=ON`; `whisper-cli` loads `ROCm0` |
| Small model smoke test: 11 s JFK audio transcribed in ~0.86 s | [V] | `whisper-cli -m models/ggml-small.bin -f samples/jfk.wav -t 4` |
| Large-v3-turbo smoke test: 11 s JFK audio, ~3.33 s inference + ~2.2 s load | [V] | `whisper-cli -m models/ggml-large-v3-turbo.bin ...`; not a corpus result |
| `ggml-small.bin` and `ggml-large-v3-turbo.bin` are downloaded | [V] | `~/src/whisper.cpp/models/` |
| Spotify Soloist 1.4.0.23 x86_64 is installed at `~/apps/soloist/soloist` | [V] | `soloist --version` |
| Soloist WS runs on `127.0.0.1:9091`; API key stored with `setup-api-key` | [V] | `soloist ctl status`; no key in `ps` |
| Soloist mDNS advertises the LAN address, not a Docker bridge address | [V] | `avahi-browse -rt _spotify-connect._tcp` with `scripts/run-soloist.sh` |
| Soloist has no CLI option to select the mDNS interface | [V] | Official CLI docs; upstream issue; local `getifaddrs` shim used |
| Live daemon handshake/ping/session end work against the running daemon | [V] | Python WS client with the provisioned PSK |
| `media next` returns `spotify_not_logged_in` until Soloist is logged in | [V] | Live daemon test; no false playback claim |
| Synthetic speech “disable your voice” runs through live ASR → parser → `config.set` | [V] | `flite` WAV sent with `tools/ws_send_wav.py`; response `tts_enabled:false` |
| TTS off is idempotent and survives a new WS session | [V] | second disable returned “already off”; enable returned `tts_enabled:true` |
| ESP-IDF v5.5.6 is installed at `~/esp/esp-idf` | [V] | `install.sh esp32s3`; build/flash of the bring-up app |
| Bring-up firmware builds and flashes to `/dev/ttyACM0` | [V] | `idf.py build`; app 0x43cd0 bytes; 16 MB flash detected |
| Bring-up initializes SSD1306, buttons, I2S mic/speaker, 8 MB PSRAM | [V] | Serial log: `SSD1306 initialized`, `buttons initialized`, `I2S mic and speaker initialized`, PSRAM test OK |
| Mic produces live samples with ~1.5–2.5k AC RMS in the quiet room | [V] | Repeated `mic dc=... ac_rms=...` logs; speech check pending |
| Boot beep is audible and OLED pattern is visible | [V] | User confirmed the VM mark and beep on 2026-11-27 (earlier bring-up image) |
| Current transport image holds the amp muted at boot | [V] | `audio_amp_shutdown()` drives GPIO17 low and I2S TX stays disabled; boot chime removed. Audible-silence confirmation pending |
| Existing AI assets: `llama.cpp` build, 27B ternary Bonsai GGUF, OpenWhispr Whisper base (142 MB) and Gemma-4-E2B GGUF | [V] | `~/llama.cpp/build/bin`, `~/models/bonsai2.5-27b`, `~/.cache/openwhispr` |
| Project directory `~/Documents/voice-music` exists and was empty before this work | [V] | `ls -la` |

### 1.1 Consequence

The desktop is not the "ROCm 6.4" machine described in the brief. The installed ROCm 10.1 stack supports `gfx1200`, and the HIP path is already proven for `llama.cpp`. This de-risks a HIP build of `whisper.cpp`, but does **not** prove `whisper.cpp` HIP works; that remains a Phase 0 build/test item.

---

## 2. ESP32-S3 board

The board is physically connected over USB Serial/JTAG at `/dev/ttyACM0`.

| Claim | Status | Evidence |
|---|---|---|
| Chip is ESP32-S3 (QFN56), revision v0.2 | [V] | `esptool chip-id` |
| CPU: dual core + LP core, 240 MHz | [V] | `esptool chip-id` |
| Embedded PSRAM: **8 MB** (AP_3v3) | [V] | `esptool chip-id` |
| Flash: **16 MB**, quad, 3.3 V | [V] | `esptool flash-id` |
| Crystal: 40 MHz; USB mode: USB-Serial/JTAG | [V] | `esptool chip-id` |
| MAC: `84:c7:bb:59:84:0c` | [V] | `esptool read-mac` |
| Board model is XH-S3E-AI V1.0 (ESP32-S3-N16R8) | [S] | User statement; board silkscreen/community sources; chip configuration matches N16R8 |
| Full 16 MB flash backup exists | [V] | `backups/xh-s3e-ai-stock-2026-11-27.bin`, 16,777,216 bytes, SHA-256 `9347ce3b368eefd022524f8344206068d9cd620eb08f3f5dae71bc155321f15d`, mode `0600` |
| Stock partition table (backup): NVS 16 KB, otadata 8 KB, phy_init 4 KB, ota_0 4 MB, ota_1 4 MB, assets 8 MB | [V] | Parsed from the backup; current bring-up table is NVS/otadata/phy/factory 4 MB/storage 1 MB |
| Current firmware is our `voice_music` bring-up | [V] | Flashed 2026-11-27; serial log `voice-music bring-up` |
| Stock firmware (backup) was XiaoZhi `bread-compact-wifi` | [V] | Backup strings: `bread-compact-wifi`, `./main/boards/bread-compact-wifi/compact_wifi_board.cc` |
| Stock firmware used an SSD1306 OLED driver | [V] | Backup strings: `esp_lcd_new_panel_ssd1306`, `SSD1306 driver installed` |
| Stock firmware wake-word assets contain `wn9_alexa` only | [V] | `strings` of the backup assets partition |
| Stock firmware connected to `wss://api.tenclass.net/xiaozhi/v1/` | [V] | Backup strings |
| The microphone produces live samples in the bring-up firmware | [V] | `mic dc/ac_rms/min/max` logs; ~1.5–2.5k AC RMS quiet |
| Firmware Wi-Fi/WebSocket transport builds cleanly | [V] | ESP-IDF v5.5.6; `espressif/esp_websocket_client` 1.8.0; app image 0xedb90 bytes |
| Stock NVS retains `wifi`/`ssid` and `wifi`/`password` | [V] | Backup NVS strings; firmware reads the namespace read-only |
| Firmware NVS credential read and Wi-Fi join on hardware | [V] | Flashed 2026-11-27; serial shows a WPA3-SAE H2E join with RSSI -46 |
| Firmware WebSocket challenge/auth handshake on hardware | [V] | Serial `auth sent` → `authenticated; session=...`; daemon TCP established |
| Hold-BOOT PCM streaming to daemon and ASR end-to-end on hardware | [V] | Board utterance “play The Rumbling by SiM” resolved and played; 59,200 samples captured |
| PTT reset with 4 KB mic stack | [V] | Observed once while holding BOOT; moved TX frame off-stack and raised mic task to 8 KB; repeat PTT succeeded |
| Board transcript for “play some music by Soda Stereo” | [V] | “Can you play some music by Soda Stereo?”; exact ASR, parser misclassified it as a track |
| Artist-music parser regression | [V] | `play some music by X` now returns `PlayArtist`; 49 daemon tests pass |
| OLED 5×7 status/feedback text on hardware | [U] | `ui ready` logged after SSD1306 init; visual confirmation and track text pending |

### 2.1 Pin map

Verified from the firmware's own board config (`main/boards/bread-compact-wifi/config.h`, fetched 2026-11-27) and corroborated by the Zephyr board-support PR and the `jakeurs/live-speech-style-esp32` repository:

| Function | GPIO | Status |
|---|---|---|
| I2S mic WS (LRCLK) | 4 | [V] config; [S] working firmware |
| I2S mic SCK (BCLK) | 5 | [V] config; [S] working firmware |
| I2S mic DIN | 6 | [V] config; [S] working firmware |
| I2S speaker DOUT | 7 | [V] config |
| I2S speaker BCLK | 15 | [V] config |
| I2S speaker LRCK | 16 | [V] config |
| WS2812 LED | 48 | [V] config |
| BOOT button | 0 | [V] config |
| Vol+ (unbound, v0.3+) | 40 | [V] config; physical presence [S] |
| Vol− (unbound, v0.3+) | 39 | [V] config; physical presence [S] |
| Touch button (may be unpopulated) | 47 | [V] config; physical presence [U] |
| OLED SDA | 41 | [V] config |
| OLED SCL | 42 | [V] config |
| OLED size | 128×64 SSD1306 | [V] config/user; mirror X/Y true |
| Audio input sample rate | 16 kHz | [V] config |
| Audio output sample rate | 24 kHz | [V] config |

The GitHub issue claiming the mic pins are unknown is contradicted by the working firmware's board config, the Zephyr PR ("all verified on hardware"), and the `jakeurs` firmware. Treat the issue as a different board revision or a faulty unit. A loopback test on this specific board is still a Phase 0 task.

### 2.2 What is still unverified on the board

| Item | Status | How to verify |
|---|---|---|
| Physical speaker population and quality | [U] | Play a tone through the NS4168 amp; listen |
| OLED controller is SSD1306 (not SH1106) | [S] | Current firmware uses SSD1306 driver successfully; confirm with display test |
| Touch button GPIO47 populated | [U] | Test capacitance/button; likely absent |
| Microphone acoustic quality, noise floor, gain | [U] | Record silence/speech; measure RMS/SNR |
| Wi-Fi RSSI/latency in the intended room | [U] | RSSI -46 observed at join; sustained ping/jitter/packet-loss test pending |
| Wake word performance of a custom model | [U] | Train and measure FAR/FRR on the device |
| Power/thermal behavior when always on | [U] | 24 h soak with USB power |

---

## 3. Third-party capabilities

| Claim | Status | Evidence |
|---|---|---|
| Spotify Soloist is an official Spotify headless Connect client | [V] | `developer.spotify.com/documentation/soloist`, Spotify for Developers blog 2026-08-13, `github.com/spotify/soloist` |
| Soloist runs on Linux x86_64, uses PipeWire (PulseAudio fallback) | [V] | Soloist docs |
| Soloist exposes a local WebSocket API for play/pause/seek/volume/shuffle/repeat/add-to-queue, `activate`/`deactivate`, playback events, and queue metadata up to 80 tracks | [V] | Soloist WS reference, fetched 2026-11-27 |
| Soloist requires a Spotify for Developers account and an API key; the account creating the key must have Premium | [V] | Soloist docs |
| Soloist builds expire 90 days after build date; expired builds exit with code 10 | [V] | Soloist docs |
| Soloist's WebSocket API has no built-in authentication, authorization, TLS, Origin validation, or exposure policy | [V] | Soloist docs |
| Soloist WS `play` accepts an optional playable URI (track, album, playlist, or episode) | [V] | Official reference; live `play` of a playlist context worked |
| Soloist WS `activate` can make the local device the active Connect device | [V] | Live `ctl deactivate` then daemon `TransferHere` returned active |
| Soloist logs in and becomes the active Connect device | [V] | `soloist ctl status`: logged in yes, active yes |
| Daemon BOOT media play/pause and next/previous drive Soloist | [V] | Live WS media actions; state confirmed after each |
| Soloist WS `add_to_queue` works | [V] | Live add; `queue` shows the track |
| Voice “move playback here” activates Soloist | [V] | flite → ASR “Move play back here” → parser → `TransferHere` → active |
| Soloist idle RSS ~53 MB, CPU ~0.2% | [V] | `ps` after login |
| Warm whisper-server keeps Large-v3-turbo q5_0 loaded and transcribes over HTTP | [V] | `whisper-server` on 127.0.0.1:8080; live requests |
| Pre-quantized q5_0 downloaded from `ggerganov/whisper.cpp` | [V] | 548 MB; SHA-256 `394221709cd5ad1f40c46e6031ca61bce88931e6e088c188294c6d5a55ffa7e2` |
| q5_0 preserves the tested transcripts | [V] | “Play the album El Regresso”, “Play the rumbling by sim”; same as f16 |
| “Play the album El regreso” selects Andrés Calamaro’s saved album, not “El Regresso” by Brother Bruno | [V] | Saved-library preference in the resolver; live playback |
| Warm q5_0 inference latency | [V] | ~0.19–0.28 s per 1.6–2.1 s clip; 0.35 s for the 11 s JFK clip; ~0.9 s end-to-end album command |
| Warm q5_0 resource use | [V] | ~386–411 MB RSS, ~2.0 GB total VRAM; f16 was ~374 MB / ~2.9 GB |
| Soloist follows the PipeWire default sink automatically when it changes | [U] | Must test; likely needs a stream move/restart |
| Spotifast is a real Rust/egui Spotify client, v0.17.2, MIT, 100–250 MB, local playback via librespot or Soloist, `playerctl --player=spotifast` | [V] | `github.com/crmne/spotifast`, `spotifast.rocks` |
| Spotifast is a GUI app, not a headless daemon | [V] | Project docs |
| librespot-based clients are unofficial and can break on Spotify protocol/DRM changes | [S] | Reports of "Spotify refused the audio key" and PlayPlay DRM rollout; not independently tested |
| `whisper.cpp` supports HIP and Vulkan backends | [S] | Upstream docs/build options; must build and test on `gfx1200` |
| `llama.cpp` HIP works on `gfx1200` | [V] | `llama-cli --list-devices` |
| `microWakeWord` is an open-source per-phrase wake-word engine that can run on ESP32-S3 | [S] | Project docs/Home Assistant usage; must integrate and measure |
| Picovoice Porcupine can generate custom keyword models from text | [S] | Vendor docs; ESP32-S3 support and licensing [U] |
| ESP-SR WakeNet supports fixed stock phrases and paid custom WakeNet models | [S] | Espressif ESP-SR docs; exact stock model set depends on version |
| Spotify Web API `/v1/search` is usable by a newly created Developer app with user OAuth in 2026 | [V] | Live PKCE token; track/album/artist/playlist search returned 200 |
| Spotify Web API supports personal playlist access with `playlist-read-private` | [V] | `/me/playlists` returned the user’s private playlists |
| Spotify Web API can control playback on the Soloist device | [V] | `PUT /me/player/play` with a device ID/context returned 204 and played |
| PKCE refresh-token flow works and stores rotated tokens with mode 0600 | [V] | Forced `expires_at=0`; next request refreshed and persisted |
| Spotify Web API can clear the queue | [U] | Likely not supported; verify before promising the command |
| Voice “play The Rumbling by SiM” resolves and plays the correct Spotify track | [V] | flite → ASR → parser → search → Soloist; feedback “The Rumbling — SiM” |
| Voice “play some music by Soda Stereo” starts an artist context | [V] | Web API artist context; played Soda Stereo |
| Voice “add The Rumbling to the queue” queues the resolved track | [V] | Queue showed The Rumbling |
| Voice “play my playlist Rock” selects Rock🎸 | [V] | Exact/normalized playlist match |

---

## 4. Assumptions

- The user has Spotify Premium and can create a Spotify for Developers app/key. (User statement: Premium.)
- The PC is normally on and logged in when voice control is used; it is wired to the same LAN as the ESP32's 2.4 GHz Wi-Fi.
- The user mostly uses headphones, so acoustic echo from PC speakers is not the primary MVP case.
- The user can record 100+ utterances with the real board in the real room.
- The user chose “Hey, real quick” and accepts the one-time custom wake-word training step. The phrase is provisional; it is three syllables but still a common conversational phrase, so false accepts may force a longer phrase.
- The desktop's 16 GB RAM is shared with games/browser; GPU VRAM cannot be assumed free.
- The board's 8 MB PSRAM and 16 MB flash are sufficient for the firmware, wake-word model, UI assets, and OTA slots. (Likely; verify image size.)
- Spotify Soloist's 90-day build expiry is acceptable if handled by a predictable update check.
- A small CPU sentence-embedding model can classify no-slot command paraphrases within the idle/latency budget; unverified, Phase 2 experiment.

---

## 5. Open verification tasks (Phase 0)

1. Build `whisper.cpp` with HIP (`gfx1200`), Vulkan, and CPU; run Small and Large-v3-turbo on the same audio; record RTF, VRAM, load time, WER/CER.
2. Install Soloist, generate an API key, read the full WS reference, and test: URI playback, context playback, queue add, pause/seek/volume, state events, device visibility, RSS/CPU.
3. Test whether Soloist follows a PipeWire default-sink change; implement a `pactl`/`pw-link` stream move if not.
4. Create a Spotify Developer app, complete PKCE, and test `/v1/search`, `/me/playlists`, `/me/player/devices`, `/me/player` transfer, and rate limits.
5. Train a microWakeWord model for “Hey, real quick” (with hard negatives); integrate TFLite Micro on the S3; measure FAR/FRR and CPU/RAM. If FAR >1/h, retrain a longer phrase.
6. Hold BOOT to verify real-device PCM streaming → ASR → playback end-to-end, confirm the OLED text visually, then run a mic→speaker loopback and confirm BOOT 1/2/3-tap detection (Vol+/− unbound). Wi-Fi join and PSK/HMAC auth are verified.
7. Measure the board's Wi-Fi latency/jitter/packet loss at the intended location.
8. Measure idle and session RSS/VRAM for the daemon, ASR worker, Soloist, LLM fallback, and the semantic router when enabled.
9. Verify that the wake-word tail can be trimmed without clipping the command; tune on the corpus.
10. Collect real user recordings for Spanish/Japanese/Korean names; synthetic `flite` already shows Small can mishear “El regreso” while Large-v3-turbo gets “El Regresso”.
11. Measure BOOT single/double/triple-tap false classifications and tune the 350 ms window on the real button.

### 5.1 Phase 2 experiment (not a Phase 0 gate)

- Evaluate the optional semantic intent router (ADR-009): verify a Rust ONNX CPU path and quantized model, build no-slot exemplars and hard negatives, and a held-out set; compare parser-only vs parser+router vs parser+LLM; measure wrong executions, LLM avoidance, p95 latency, and RSS.

---

## 6. Backup handling

`backups/xh-s3e-ai-stock-2026-11-27.bin` is a full 16 MB flash image of the working XiaoZhi firmware. It may contain Wi-Fi credentials, device tokens, and other secrets in NVS. It is mode `0600` and must not be committed to git or shared. Add `backups/` to `.gitignore`.

Restore command (only if needed):

```bash
esptool --port /dev/ttyACM0 --baud 921600 write-flash 0 backups/xh-s3e-ai-stock-2026-11-27.bin
```

Do not restore while the daemon or a serial monitor is using the port.

---

## 7. User decisions (not verification)

These are choices, not measured facts. They are recorded here so the spec and the ledger do not drift.

| Decision | Value | Date |
|---|---|---|
| Wake phrase | “Hey, real quick” (provisional; three syllables) | 2026-11-27 |
| Button mapping | BOOT 1 tap = play/pause or last context; 2 taps = next; 3 taps = previous; long press = PTT | 2026-11-27 |
| Volume | Voice-only: up/down/set/mute/unmute; Vol+/− unbound | 2026-11-27 |
| Phone transfer | Voice “move playback here”: Soloist `activate` first, Web API transfer fallback; manual Connect also works | 2026-11-27 |
| TTS | Piper, default on; voice enable/disable (“disable your voice” / “you can talk again”); OLED fallback | 2026-11-27 |
| LLM residency | GPU preferred, CPU fallback, both on demand and unloaded when idle | 2026-11-27 |
| Intent routing | Parser first; optional embedding router for no-slot command paraphrases; LLM keeps entity/slot extraction; Phase 2 gate (ADR-009) | 2026-11-27 |
