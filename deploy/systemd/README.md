# systemd user units

Adjust `%h/voice-music` if you cloned the repository somewhere else, and build
the daemon with `cargo build --release` first.

```bash
mkdir -p ~/.config/systemd/user
cp deploy/systemd/*.service ~/.config/systemd/user/
systemctl --user daemon-reload
systemctl --user enable --now voice-music-asr voice-music-tts soloist \
  voice-music-mpris voicemusicd
```

Notes:

- `voice-music-tts` is intentionally stopped/started by the daemon when voice is
  toggled. Keep it enabled if you want it available at login; the persisted
  `~/.local/state/voice-music/tts_enabled` state is applied at daemon startup.
- `voice-music-mpris` requires `python-dbus-fast` and `python-websockets`; it
  exposes Soloist as the MPRIS player `voicemusic` for the desktop bar,
  `playerctl`, and media keys.
- The scripts read `WHISPER_BIN`, `ASR_MODEL`, `QWEN_TTS_DIR`, `SOLOIST_BIN`, etc.
  Set them in the unit's `Environment=` if your paths differ.
- The daemon listens on `0.0.0.0:8765` by default; use a trusted LAN only.
