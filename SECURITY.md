# Security

## Trust model

`voice-music` is designed for a **trusted home LAN**. The daemon-to-board link
uses a preshared-key HMAC handshake with replay protection, but the WebSocket
transport itself is **not TLS**. Do not expose port 8765 to the internet. If you
need remote access, put it behind a VPN or a TLS reverse proxy.

The Soloist WebSocket has no authentication of its own and should bind to
`127.0.0.1` (the provided script does). Do not bind it to a public interface.

## Secrets

These must never be committed or shared:

- `firmware/main/secrets.h` (device PSK, Wi-Fi credentials, daemon URL)
- `~/.config/voice-music/psk` or `VOICEMUSIC_PSK`
- `~/.config/voice-music/spotify_client_id`
- `~/.local/share/voice-music/spotify_tokens.json`
- the stock flash backup (`backups/`), which can contain Wi-Fi credentials
- captured audio and private wake-word corpora

The GitHub repository intentionally ships only
`firmware/main/secrets.example.h` and `daemon/config.example.toml`. If you believe
a secret was committed, rotate it and rewrite history before publishing.

## Spotify and privacy

- Audio is processed locally by `whisper.cpp`; it is not sent to a cloud speech
  API.
- Spotify playback metadata and catalog queries go to Spotify through the Web
  API and Soloist, as required to control playback.
- Raw utterances can be dumped to `/tmp/opencode` for debugging when
  `VOICEMUSIC_DUMP_AUDIO` is set. Disable that in normal use and delete the
  files.
- Debug logs can contain transcripts and device IDs. Review them before posting
  an issue.

## Reporting a vulnerability

Please use GitHub’s **private vulnerability reporting** for this repository
(Security → Report a vulnerability) rather than a public issue. Include the
affected version/commit, a minimal reproduction, and whether the issue requires
LAN access. There is no guaranteed response time for this hobby project.
