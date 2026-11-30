# Architecture Decision Records

Short records of the decisions that shape the system. The full rationale is in [`../spec.md`](../spec.md); this directory is the index and the durable "why".

| ID | Title | Status |
|---|---|---|
| [001](001-soloist-primary.md) | Soloist as primary playback backend | Provisional — Phase 0 gate |
| [002](002-esp-idf-firmware.md) | ESP-IDF C firmware, not a XiaoZhi fork | Accepted |
| [003](003-asr-worker.md) | Separate ASR worker process | Accepted |
| [004](004-parser-first-intent.md) | Parser-first intent with LLM fallback | Accepted — extended by 009 |
| [005](005-default-sink.md) | Follow the physical default sink, bypass EasyEffects | Accepted |
| [006](006-custom-wake-word.md) | microWakeWord for the phrase "Hey, real quick" | Accepted — false-accept tuning |
| [007](007-piper-tts.md) | Optional Piper TTS with voice enable/disable | Superseded by 010 |
| [008](008-boot-media-controls.md) | BOOT multi-tap media controls and voice-only volume | Amended by 010 |
| [009](009-embedding-intent-router.md) | Optional embedding intent router for no-slot commands | Provisional — Phase 2 gate |
| [010](010-qwen-tts-offload-toggle.md) | Qwen3-TTS, model offload, and hardware voice toggle | Accepted |

Format: Context → Decision → Consequences → Alternatives. Statuses: Proposed, Accepted, Provisional, Superseded.
