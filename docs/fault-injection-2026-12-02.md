# Automated fault-injection check

- Started: 2026-12-02T23:16:47+00:00
- Host: 2026-12-02T23:17:01+00:00
- Board: `192.168.40.221`

Soloist was not restarted because that would interrupt music playback.
TTS was not restarted because it is intentionally disabled.

## Before

```json
{
  "asr_active": true,
  "asr": {
    "ok": true,
    "http": "200",
    "ms": 755
  },
  "daemon_active": true,
  "daemon_port": true,
  "mpris_active": true,
  "mpris": {
    "ok": true,
    "players": [
      "voicemusic"
    ],
    "status": "Playing",
    "metadata": "Te Para 3 - MTV Unplugged \u2014 Soda Stereo"
  },
  "soloist": {
    "ws_open": true,
    "active": true
  },
  "board": {
    "ok": true,
    "loss_pct": 0.0,
    "avg_ms": 7.448,
    "mdev_ms": 1.782
  },
  "tts_active": false,
  "tts_state": "false"
}
```

## Faults

```json
{
  "unit": "voice-music-asr",
  "restarted": true,
  "port_ready": true,
  "health": {
    "ok": true,
    "http": "200",
    "ms": 453
  }
}
```

```json
{
  "unit": "voice-music-mpris",
  "restarted": true,
  "player_ready": true,
  "mpris": {
    "ok": true,
    "players": [
      "voicemusic"
    ],
    "status": "Playing",
    "metadata": "Te Para 3 - MTV Unplugged \u2014 Soda Stereo"
  }
}
```

```json
{
  "unit": "voicemusicd",
  "restarted": true,
  "port_ready": true,
  "board_ping": true
}
```

## After

```json
{
  "asr_active": true,
  "asr": {
    "ok": true,
    "http": "200",
    "ms": 334
  },
  "daemon_active": true,
  "daemon_port": true,
  "mpris_active": true,
  "mpris": {
    "ok": true,
    "players": [
      "voicemusic"
    ],
    "status": "Playing",
    "metadata": "Te Para 3 - MTV Unplugged \u2014 Soda Stereo"
  },
  "soloist": {
    "ws_open": true,
    "active": true
  },
  "board": {
    "ok": true,
    "loss_pct": 0.0,
    "avg_ms": 5.594,
    "mdev_ms": 1.943
  },
  "tts_active": false,
  "tts_state": "false"
}
```

## Verdict

- [x] ASR restarted and answered
- [x] Daemon restarted and is listening
- [x] Board reachable after daemon restart
- [x] MPRIS bridge restarted and player visible
- [x] Soloist remained up (not restarted)
- [x] TTS remained disabled

The board WebSocket authenticated **2.2 s** after the daemon restart
(`voicemusicd listening` 23:16:54.711, `device authenticated` 23:16:56.900 UTC).
