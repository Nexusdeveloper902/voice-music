# Firmware

ESP-IDF C11 firmware for the XH-S3E-AI / ESP32-S3-N16R8 terminal.

Current scope:

- SSD1306 128×64 OLED on I2C GPIO 41/42, 5×7 text rendering.
- NS4168 I2S speaker path on GPIO 7/15/16; amplifier enable GPIO17 is held low and the boot chime is disabled until TTS exists.
- I2S microphone on GPIO 4/5/6, 16 kHz, 20 ms frames, per-frame DC removal.
- BOOT (0), Vol+ (40), Vol− (39) as active-low inputs with debounce.
- Wi-Fi station connect from the stock `wifi` NVS namespace, or
  `WIFI_SSID`/`WIFI_PASS` from `secrets.h`.
- WebSocket client to the daemon with PSK/HMAC-SHA256 challenge auth.
- Hold BOOT ≥350 ms for push-to-talk; quick tap(s) for media control.
- OLED status and daemon feedback text.

Not yet included: wake word, firmware VAD/pre-roll trimming, TTS downlink
audio, barge-in, OTA, and the 24 h soak.

## Build

```bash
cp main/secrets.example.h main/secrets.h
# Set DEVICE_PSK from ~/.config/voice-music/psk and DAEMON_WS_URI.
chmod 600 main/secrets.h
. ~/esp/esp-idf/export.sh
idf.py build
idf.py -p /dev/ttyACM0 flash monitor
```

`main/secrets.h` is git-ignored. Do not erase NVS on the first flash: the
stock firmware's `wifi`/`ssid` and `wifi`/`password` entries are used for
provisioning. If those are unavailable, define `WIFI_SSID` and `WIFI_PASS`
in `secrets.h`.

The managed dependency `espressif/esp_websocket_client` 1.8.0 is pinned in
`dependencies.lock`; `idf.py build` fetches it into `managed_components/`
(git-ignored).

## Controls

- Hold BOOT ≥350 ms, speak, release: one utterance.
- Single quick BOOT tap: play/pause or resume the last context.
- Two quick taps: next.
- Three quick taps: previous.
- Vol+/Vol− are intentionally unbound; volume is voice-only.

The first 350 ms of a hold are used to distinguish a tap from push-to-talk, so
start speaking just after the OLED shows `LISTENING`.

## Expected output

- OLED shows `WIFI` → `CONNECT` → `READY` when the daemon handshake succeeds.
- No speaker output at boot: TX is disabled and GPIO17 (amp enable) is low.
- Serial logs `wifi: connecting to SSID ...`, `wifi: got IPv4 ...`,
  `ws: auth sent ...`, and `voice: utterance ... started/ended`.
- `mic dc=... ac_rms=...` logs continue about once per second.
- If the OLED fails, audio and buttons still run; check the I2C error.
- If Wi-Fi fails, check the NVS credentials and 2.4 GHz coverage.

The stock 16 MB image is backed up at
`../backups/xh-s3e-ai-stock-2026-11-27.bin`; restore only if needed.
