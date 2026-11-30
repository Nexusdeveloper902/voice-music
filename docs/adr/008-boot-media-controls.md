# ADR-008: BOOT multi-tap media controls and volume

**Status:** Accepted — amended by [ADR-010](010-qwen-tts-offload-toggle.md):
Vol+/− now adjust volume and hold-Vol+ toggles voice.

## Context

The board has one BOOT button (GPIO 0) and two buttons labeled Vol+/Vol− (GPIO 40/39). The user wants:

- One tap on BOOT: pause/unpause; if nothing is playing, resume the last playlist.
- Two quick taps: next track.
- Three quick taps: previous track.
- Volume only by voice.

The user does not want physical volume buttons. TTS is now controlled by voice commands (ADR-007), so the previous double-tap-BOOT TTS toggle is gone. One button must therefore carry three media gestures, which requires a multi-tap recognizer and a short delay before a single-tap action can be emitted.

## Decision

Use BOOT as the only media-control button:

| Gesture | Action |
|---|---|
| 1 tap | Pause if playing; resume if paused with a current item; if idle, play the persisted last context (playlist/album/artist). |
| 2 quick taps | Next track. |
| 3 quick taps | Previous track. |
| Long press | Start/stop the voice session (PTT recovery; optional). |

- The firmware uses a 350 ms inter-tap window. A single tap is delayed up to 350 ms so it is not confused with a double/triple; double/triple fire after the gesture window.
- The firmware sends `media {action:"play_pause_or_last"|"next"|"previous", source:"boot"}` to the daemon and updates the OLED optimistically; the daemon confirms with `feedback`.
- The daemon persists the last successfully started playlist/album/artist context in `last_context.json`. `play_pause_or_last` uses it only when there is no current item; otherwise it pauses/resumes the current item.
- Vol+/− are unbound. Volume is voice-only: “volume up/down”, “volume 40”, “louder”, “quieter”, “mute”, “unmute”.
- If the daemon is disconnected, the buttons show an error; they do not pretend to control playback.

## Consequences

- Single-tap play/pause has up to 350 ms of latency. This is the unavoidable cost of distinguishing one, two, and three taps on one button.
- Accidental double/triple taps are possible; the OLED feedback and idempotent state confirmation make recovery easy.
- “Last playlist” is implemented as the last context, which also covers albums and artists. If the last context was a playlist, it resumes that playlist.
- No physical volume control; the Vol+/− buttons can be repurposed later without a protocol change if desired.
- TTS has no hardware kill switch; voice commands are the kill switch. If the wake word fails and TTS is speaking, the user can use long-press PTT or wait for the reply to finish.
- The protocol gains the `media` message.

## Alternatives

- **Volume buttons for next/previous:** closer to the stock firmware, but conflicts with the user's explicit BOOT gesture map and leaves no clear volume control.
- **Long-press for play/pause, short for next:** fewer gestures, but the user asked for tap-based control and a long press is already the PTT recovery path.
- **Touch button (GPIO 47):** may be unpopulated; not reliable.
- **Phone/Spotify app for transport:** always available, but defeats the point of the physical terminal.
