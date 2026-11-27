# ADR-005: Follow the physical default sink, bypass EasyEffects

**Status:** Accepted

## Context

The desktop uses PipeWire with EasyEffects. Firefox is currently routed through the EasyEffects sink. The user wants Spotify playback to follow the PC's current physical default output, not a fixed virtual sink, and does not want Spotify processed by EasyEffects by default.

## Decision

Configure Soloist to output to the current PipeWire default sink and bypass EasyEffects. Run a `SinkWatcher` that observes default-sink changes and moves Soloist's stream to the new sink. If the move fails, restart Soloist and report the brief gap.

## Consequences

- Playback follows headphones/speakers as the user changes the system default.
- EasyEffects remains available for other apps; Spotify is unaffected unless the user opts in later.
- Moving a live stream may be flaky; the watcher needs a tested fallback.
- A future `route_through_easyeffects` config option can change this without redesign.

## Alternatives

- **Fixed sink:** predictable but ignores the user's default-output preference.
- **Always through EasyEffects:** enables EQ but violates the stated default and adds a dependency.
