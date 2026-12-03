# Wire Protocol — Quick Reference

This is a condensed reference for the protocol defined in [`spec.md`](spec.md) §9. The spec is authoritative; this file is for implementation.

## Transport

- WebSocket over the local LAN.
- JSON text frames for control; binary frames for audio.
- Optional TLS (`wss://`) with a pinned certificate; baseline is plain WS + PSK/HMAC on a trusted LAN.
- Audio: 16 kHz, mono, signed 16-bit little-endian, 20 ms frames (320 samples, 640 bytes).

## Handshake

```text
ESP32 → PC: hello     {device_id, fw_version, proto_version}
PC → ESP32: challenge {server_nonce, server_time}
ESP32 → PC: auth      {client_nonce, timestamp, hmac}
PC → ESP32: hello_ok  {session_id, audio, limits, server_time}
```

`hmac = HMAC-SHA256(PSK, device_id || server_nonce || client_nonce || timestamp)`.

The server rejects timestamps outside ±30 s and reuses of `(device_id, server_nonce)`. The PSK is never sent over the wire. The device is allowlisted by `device_id`.

## Messages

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
| `media` | device → PC | BOOT/Vol gesture: `play_pause_or_last`, `next`, `previous`, `volume_up`, `volume_down`, `toggle_tts` |
| `audio` | device → PC | Binary PCM frame (type 1) |
| `tts.start` | PC → device | TTS reply begins: id, sample rate, format, text |
| `tts.end` | PC → device | TTS reply ends |
| `tts.done` | device → PC | TTS playback finished/stopped: id, reason |
| `config.set` | both | Persisted device config, e.g. `tts_enabled` |
| `ack` | PC → device | Optional diagnostic ack |
| `feedback` | PC → device | UI state, text, error |
| `media_state` | PC → device | Now-playing title/artist/album, position, duration, volume, playback state |
| `ping` / `pong` | both | Liveness |
| `session.end` | both | Session closed, reason |
| `error` | PC → device | Code, message, retryable |

Unknown control fields are ignored; unknown message types are rejected with `error`.

After `hello_ok`, the device sends `config.set {tts_enabled}` with its persisted preference; the daemon mirrors it. The device is the source of truth for its persisted state. For a voice command, the daemon sends `config.set {tts_enabled}` to the device; the device applies it, persists it, and echoes it back. The daemon does not claim the new state until the echo, or reports “not confirmed” on timeout. `tts.done.reason` is `completed`, `barge_in`, `disabled`, or `error`.

`media` payload: `{action:"play_pause_or_last"|"next"|"previous", source:"boot"}`. The daemon answers with `feedback` after execution/confirmation. `play_pause_or_last` pauses if playing, resumes a paused current item, or plays the persisted last context when idle.

`media_state` is sent after playback feedback and every two seconds while a
device session is open. It is a UI snapshot, not a command:

```json
{
  "type": "media_state",
  "clock": "9:41 PM",
  "status": "playing",
  "title": "Crimen",
  "artist": "Gustavo Cerati",
  "album": "Ahí vamos",
  "duration_ms": 213000,
  "position_ms": 42000,
  "volume": 56,
  "is_playing": true,
  "is_active": true,
  "has_track": true
}
```

`clock` is the daemon's local 12-hour time with AM/PM; the device uses it for the
standby clock and does not need a timezone database. The device estimates
progress between snapshots and redraws the media screen. `has_track:false`
returns the idle eyes. Missing `album`/`duration_ms` fields are allowed.

## Binary audio frame

Little-endian, 16-byte header:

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

20 ms frame = 640 bytes payload; 656 bytes total. Max payload 1,280 bytes (40 ms). Sequence starts at 0 per session. Gaps are detected from sequence and sample offset.

TTS frames use type 2, 24 kHz mono s16le, 20 ms = 480 samples = 960 bytes; max payload 1,920 bytes (40 ms). Sequence starts at 0 per TTS reply; sample offset is from TTS start. The device buffers 200–500 ms, plays through I2S, and sends `tts.done` when the buffer drains or on barge-in.

On a TTS disable or barge-in, the daemon stops sending type-2 frames and sends `tts.end`; the device flushes its TTS buffer and reports `tts.done` with `disabled` or `barge_in`. This prevents buffered speech from continuing after “disable your voice”.

## Bounds

| Item | Limit |
|---|---|
| Max frame | 2 KB |
| Max utterance | 30 s |
| Max session | 5 min |
| Max buffered audio per device | 60 s |
| Max TTS reply | 30 s |
| Max TTS text | 300 chars |
| Device TTS buffer | 500 ms |
| Max audio frame rate | 100/s |
| Max control message rate | 20/s |
| Max devices | 8 |
| Active sessions per device | 1 |

On an audio gap: insert silence, mark the utterance degraded, and end with an error if the gap exceeds 500 ms.

## Example flow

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
ESP32: (session stays open for follow-up)
ESP32: utterance.start {utterance_id:"u2"}  // "skip"
ESP32: session.end {reason:"timeout"}
```

Button flow:

```text
ESP32: media {action:"play_pause_or_last", source:"boot"}
PC:    feedback {state:"paused"}            // or state:"playing", track:{...}
ESP32: media {action:"next", source:"boot"}
PC:    feedback {state:"playing", track:{title:"...", ...}}
```
