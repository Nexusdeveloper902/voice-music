# ADR-010: Qwen3-TTS server, model offload, and hardware voice toggle

**Status:** Accepted — supersedes ADR-007

## Context

The Piper-only design in ADR-007 was replaced after testing: Qwen3-TTS 0.6B
custom voice handles Spanish and English in one sentence with better prosody and
does not require a separate language-specific voice. It runs as a local
ROCm/HIP server on port 8870.

The device also needed a way to turn voice off without a laptop or voice command,
and turning it off should actually release the model’s RAM/VRAM instead of only
muting replies.

## Decision

- Use an OpenAI-compatible **Qwen3-TTS** server as the primary TTS engine.
- Keep **Piper** as an optional fallback when the Qwen server is unavailable.
- Add a **long-press Vol+** gesture (≈1.8 s) that toggles voice.
- Disabling voice:
  - persists the choice in `~/.local/state/voice-music/tts_enabled`;
  - updates the device with `config.set {tts_enabled:false}`;
  - runs `systemctl --user disable --now <tts.service>` so the model server
    exits and frees its RAM/VRAM.
- Enabling voice re-enables and starts the service; the daemon reports readiness
  and the device plays a rising chime.
- TTS on/off is also available by voice (“turn off your voice” / “turn your
  voice back on”), using the same service lifecycle.
- Voice on/off gets local **rising/falling chimes** generated on the ESP32, so
  the confirmation works when the TTS model is unloaded and never needs a network
  round trip.
- The daemon owns the runtime state and sends it to the board on reconnect; the
  firmware no longer re-asserts a stale power-on default.
- Disabling TTS does not stop ASR, so “turn on your voice” still works.

## Consequences

- Protocol gains `media: toggle_tts`, `config.set` is daemon-authoritative, and
  the daemon needs permission to manage the user systemd unit.
- TTS is heavier than Piper: roughly 1.0 GiB host RAM and 2.2 GiB VRAM when warm.
- Reloading after a full cache eviction can take tens of seconds; the daemon
  reports “Voice on” immediately and starts the service in the background.
- A short wake-word guard follows the chimes so the speaker cannot trigger the
  microphone and so the user’s immediate next phrase is not mistaken for a wake
  command.
- Piper remains a fallback rather than the default.

## Alternatives

- **Piper only:** lower resource use, but weaker multilingual prosody.
- **Mute replies without unloading:** simpler, but does not recover GPU memory.
- **Dedicated hardware mute switch:** more wiring and a new GPIO; the existing
  Vol+ button is sufficient.
- **Unload ASR too:** saves memory but makes the first command much slower and
  prevents voice re-enable.
