# ADR-003: Separate ASR worker process

**Status:** Accepted

## Context

`whisper.cpp` runs native C/C++ inference. A segfault would kill the daemon and lose session state. The model must also be unloaded to release VRAM/RAM when idle. An in-process Rust binding is simpler but couples the daemon's lifetime to native inference.

## Decision

Run ASR in a separate `voicemusic-asr` child process, communicating over a Unix socket with length-prefixed JSON control messages and raw PCM. The daemon starts it on demand, sends one utterance at a time, and kills it to unload. The supervisor restarts it with backoff after a crash.

## Consequences

- One more process and a small IPC protocol.
- Crash isolation: an ASR crash does not take down the UI/session manager.
- Clean VRAM release by process exit.
- The worker can be swapped between whisper.cpp HIP/Vulkan/CPU builds without changing the daemon.
- The daemon must handle worker startup latency, timeouts, and restart limits.

## Alternatives

- **In-process `whisper-rs`:** fewer moving parts, but a native crash kills the daemon and unloading is less predictable.
- **`whisper-server` HTTP:** ready-made, but less control over model lifecycle and an unnecessary HTTP layer on loopback.
