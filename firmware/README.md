# Firmware bring-up

This is the first hardware bring-up, not the full voice terminal yet.

It verifies:

- SSD1306 128×64 OLED on I2C GPIO 41/42.
- NS4168 I2S speaker path on GPIO 7/15/16 with a short boot beep.
- I2S microphone on GPIO 4/5/6 with RMS logs.
- BOOT (0), Vol+ (40), and Vol− (39) as active-low inputs with debounce logs.
- NVS and PSRAM.

It does **not** yet include Wi-Fi, WebSocket, wake word, VAD, or session state.

## Build

```bash
. ~/esp/esp-idf/export.sh
cd firmware
idf.py set-target esp32s3
idf.py build
idf.py -p /dev/ttyACM0 flash monitor
```

The stock 16 MB image is backed up at `../backups/xh-s3e-ai-stock-2026-11-27.bin`; restore only if needed.

## Expected output

- OLED shows a border and a simple `VM` mark.
- A short 440 Hz beep plays once.
- Serial logs `mic dc=... ac_rms=... min=... max=...` approximately once per second. Quiet-room AC RMS is currently around 1.5–2.5k; speech should raise it.
- Pressing BOOT/Vol+/Vol− logs `pressed` and `released`.

If the OLED fails, the audio and buttons still run; check the serial log for the I2C error. If the mic RMS stays zero, check the I2S pin map and the mic supply before changing code.
