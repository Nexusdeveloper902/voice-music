# Board-only soak — 2026-11-30 to 2026-12-01

**Result: PASS** — the board ran for **24 h 13 m 42 s** without a reboot or crash.

## Setup

- Board: XH-S3E-AI V1.0, ESP32-S3-N16R8, at `192.168.40.221`
- Firmware: post-WS-supervisor build, flashed **2026-11-30 14:28 local**
- Host: daemon and services were allowed to stop and restart during the run; the
  board was left powered and did not need the host to stay online
- TTS: disabled; no TTS load was part of this test

## Final counters

Reported by the board in `device diag` at **2026-12-01 14:41:51 local**:

| Counter | Value |
|---|---:|
| `boots` | **2** (unchanged since flash) |
| `wifi_connects` | **2** |
| `ws_connects` | **12** |
| `wake_detections` | **9** |
| `min_free_heap` | **47,636 B** |
| `max_uptime_s` | **87,222 s = 24 h 13 m 42 s** |
| `reset_reason` | **11** |

Raw line:

```text
device diag diag={"soak":"{\"boots\":2,\"wifi_connects\":2,\"ws_connects\":12,\"wake_detections\":9,\"min_free_heap\":47636,\"max_uptime_s\":87222,\"reset_reason\":11}"}
```

## Interpretation

- **No board reboot.** The boot count stayed at 2 from the flash through the
  entire run, and the maximum uptime exceeded 24 h.
- **Wi-Fi stable.** Two Wi-Fi connects over the run; no repeated rejoin churn.
- **WebSocket recovery worked.** Twelve authenticated connections reflect host
  daemon restarts and PC availability changes, not board resets. The firmware
  supervisor recreated the client when needed.
- **Heap stable.** The minimum free heap was 47,636 B. It dropped early from the
  post-flash value, then stayed flat from about 2026-11-30 21:54 onward. There is
  no evidence of a continuing heap leak in this window.
- **Wake detections: 9.** These are not a clean false-accept measurement:
  - 6 occurred during the known live command tests around 2026-11-30 14:38–14:39.
  - 2 occurred during the “Fue” tests around 2026-12-01 14:02.
  - 1 occurred at 2026-12-01 12:15 and produced the transcript
    `Ay no, nunca les pitan nada`, an unknown command that looks like a
    background-speech false accept.
  - No further wake detections appeared after the 14:21 snapshot.
  
  That is roughly **one likely false accept in 24 h**, which is inside the
  ≤1/hour design target, but this was not a controlled FAR test with music
  playing. Do not treat it as a finished FAR result.

## What this does and does not prove

**Proves:**

- The board survives >24 h powered without a reset or crash.
- Wi-Fi remains associated across host absence.
- The WebSocket supervisor recovers after host/daemon availability changes.
- The heap reaches a stable floor after the first connection/TLS setup.
- The power/thermal path is stable enough for an always-on desk terminal.

**Does not prove:**

- Full-stack 24 h uptime. The host daemon and services were restarted during the
  run; the host-stack soak is tracked separately.
- A clean wake-word FAR. The run included deliberate tests and only one apparent
  background false accept; a controlled music/noise measurement is still needed.
- Audio, TTS, or Spotify reliability over 24 h; those were not exercised by this
  board-only test.

## Cleanup

The soak is complete. The board can be unplugged; counters are stored in NVS and
the final values are captured above.
