# ADR-001: Soloist as primary playback backend

**Status:** Provisional — Phase 0 gate

## Context

The system needs a headless Spotify Connect client on Arch Linux that can play audio locally, expose playback state, and be maintained predictably. The user explicitly prioritized predictable updates over maximum control. The alternatives are Spotifast (GUI), spotifyd/librespot (unofficial, protocol/DRM risk), and the official Electron desktop client (heavy, not headless).

## Decision

Use **Spotify Soloist** as the primary playback backend, wrapped behind a `PlayerBackend` trait. Use the Spotify Web API for catalog search, personal playlists, device transfer, and any playback operation Soloist's WebSocket API does not expose. Keep spotifyd/librespot as a fallback, not the default.

## Consequences

- Official client; predictable maintenance; lossless-capable.
- Builds expire every 90 days (exit code 10); an update check and a clear error path are required.
- Soloist's WebSocket API has no auth/TLS; it must bind to `127.0.0.1`.
- Soloist's mDNS discovery has no interface selector; Docker/ZeroTier bridges can make it advertise an unreachable address. A local `getifaddrs` shim is used to expose only the LAN interface.
- An API key is required; the account creating it must have Premium.
- The official WS reference documents `play` with a playable URI/context and `activate`; Phase 0 must still verify them, along with queue behavior, state events, default-sink following, and idle/session resource use. The Web API `PUT /me/player/play` with the Soloist device ID remains the playback fallback.

## Alternatives

- **Spotifast:** native GUI, 100–250 MB, not a headless daemon; useful as a manual fallback.
- **spotifyd/librespot:** unofficial, no expiry, but unpredictable protocol/DRM breakage.
- **Official desktop app:** Electron, heavy, GUI-bound; last resort.
