# ADR-009: Optional embedding intent router for no-slot commands

**Status:** Provisional — Phase 2 benchmark gate

## Context

The parser-first design (ADR-004) is fast, deterministic, and good at extracting entities. The LLM fallback handles unusual phrasing but adds latency, memory, and a small hallucination risk. Many useful commands have **no entity slots**: pause/resume, next/previous, volume, mute, TTS on/off, now playing, clear queue, transfer here, shuffle/repeat. The user specifically wants TTS enable/disable to accept quite different wording (“disable your voice” / “you can talk again”), not just a fixed phrase list.

A sentence-embedding model can classify those command intents locally and cheaply. It cannot reliably extract a song title, artist, album, or timestamp, and it must not pretend to. The 100+ recording corpus can evaluate the router but is not enough to train a robust classifier from scratch.

## Decision

Add an **optional semantic intent router** between the parser and the LLM. It runs only when the parser returns `Unknown` or low confidence and never overrides a high-confidence parser result. It classifies only command labels in a safe no-slot set:

- transport: pause, resume, next, previous
- volume: up/down (default ±10), mute, unmute
- TTS: off/on
- state: now playing
- queue: clear queue
- playback routing: transfer here
- shuffle on/off; repeat track/album/off

It never emits `PlayTrack`, `PlayArtist`, `PlayAlbum`, `PlayPlaylist`, `QueueTrack`, `Seek`, `SeekRelative`, `SetVolume { percent }`, or `Like`/`Dislike`; those need entity/time/number slots, or are ambiguous statements (“I like this song”), and go to the parser or LLM. Clarification answers are also excluded because they depend on pending options.

The router uses a small quantized sentence-embedding model on CPU (MiniLM/E5-small class, ONNX; model/backend to be measured), starting with kNN over curated exemplars. It returns a closed enum plus confidence; a code mapping produces the `Command`. Confidence and margin must both clear thresholds, and a no-slot guard rejects likely entity spans (`by`, quoted/title-like text, clock times/numbers, unknown content words). Low confidence, a slot-bearing label, or a guard failure routes to the LLM/clarification. Commands are English; foreign entity names are entity text, not router input. Configuration lives in `[intent.semantic]`; `enabled=false` until the Phase 2 gate passes.

## Consequences

- Can reduce LLM calls and latency for common control paraphrases, especially TTS and volume.
- Adds a model/runtime dependency and memory. It must stay within the idle RSS target or be loaded on demand and unloaded after idle; measure both.
- Needs labeled exemplars, threshold/margin calibration, hard negatives, and held-out evaluation.
- Adds a third intent path to test and log; the parser remains the precision anchor.
- A wrong execution is worse than asking or using the LLM. The adoption gate is zero wrong executions on the held-out no-slot set, plus a material reduction in LLM calls/latency.
- Missing/load/inference failure falls back to parser + LLM; no user-visible failure unless both fail.
- CPU only; no GPU/VRAM, so it does not compete with ASR or the LLM.
- Does not solve catalog resolution or entity extraction; those remain unchanged.

## Alternatives

- **Parser + LLM only:** simpler, fewer dependencies; may be sufficient if the LLM is fast enough.
- **Tiny char n-gram classifier:** cheaper and smaller, less semantic; benchmark as a baseline.
- **Trained joint intent+slot model (BERT NER):** more capable, but much more data and complexity; not justified now.
- **LLM-only:** simplest semantically, but slower, less predictable, and resource-hungry.
- **kNN over embeddings (chosen first):** no training and easy to update; needs class balance and threshold calibration.
