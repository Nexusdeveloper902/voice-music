# ADR-007: Optional Piper TTS with voice enable/disable

**Status:** Superseded by [ADR-010](010-qwen-tts-offload-toggle.md). The Piper
fallback remains, but Qwen3-TTS is now the primary engine and the hardware
toggle/offload behavior is in ADR-010.

## Context

Voice feedback is useful for clarification ("Did you mean the first one or the second one?") and for confirming actions when the user is not looking at the OLED. The user wants Piper TTS but wants it easy to deactivate. Cloud TTS is excluded by the local-only requirement; on-device TTS is too heavy for the S3 and would compete with the wake word. The user also wants TTS control by voice, not by a dedicated button gesture.

## Decision

Synthesize speech on the PC with **Piper**, stream 24 kHz mono s16le PCM to the ESP32 as downlink WebSocket audio, and play it through the existing I2S amplifier. TTS is **on by default**. It is enabled/disabled by voice: "disable your voice", "turn off your voice", "stop talking", "be quiet", "mute yourself", "voice off"; and re-enabled with "enable your voice", "turn your voice back on", "you can talk again", "voice on", "unmute yourself". The parser handles common variants; the optional semantic intent router (ADR-009) handles no-slot paraphrases; the LLM fallback handles unusual wording. A `SetTts { enabled }` command updates the daemon, which sends `config.set {tts_enabled}` to the device; the device applies it, persists it in NVS, and echoes it. A new wake word, button press, or detected speech stops TTS immediately (barge-in). The OLED remains the primary, always-available feedback channel.

## Consequences

- The protocol gains `tts.start`, `tts.end`, `tts.done`, `config.set`, and binary audio type 2.
- Piper runs on the CPU and is loaded on demand; no GPU requirement.
- Resampling from Piper's native rate to 24 kHz is required.
- There is no hardware TTS toggle; double-tap BOOT is now "next track". The voice commands are the kill switch.
- TTS can be disabled while TTS is speaking: barge-in stops the current reply, then the command is processed.
- The enable/disable commands are recognized whether TTS is on or off; ASR/parser is never disabled.
- Disabling TTS disables spoken replies only; chimes, the LED, and the OLED remain available.
- With speakers, TTS can be picked up by the microphone; barge-in and AEC are degraded modes. Headphones remain the primary use case.
- TTS is not a hard MVP dependency; it lands in Phase 2 with the OLED-only fallback intact.

## Alternatives

- **No TTS:** simplest, but clarification is visual-only.
- **Cloud TTS:** excluded by the local-only requirement.
- **On-device TTS:** too heavy and competes with wake-word/audio tasks.
- **Pre-recorded prompts:** low flexibility; cannot speak track names.
