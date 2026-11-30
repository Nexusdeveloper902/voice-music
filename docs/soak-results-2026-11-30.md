# Soak results — 2026-11-30

This is an interim Phase 3 result: a 2-hour host-stack baseline plus a deliberate
host-outage/reconnect test. It is **not** a full-stack 24 h run, and the board-only
24 h run was still in progress when this was recorded.

## Setup

- Host: Arch Linux, Ryzen 5 5600G, 15.4 GiB RAM, AMD Radeon RX 9060 XT (15.9 GiB VRAM).
- Board: ESP32-S3 at `192.168.40.221`.
- Services: `voicemusicd`, `voice-music-asr`, `soloist`; `voice-music-tts` was
  intentionally disabled during the run.
- Command:

```bash
python3 tools/soak_check.py --hours 2 --interval 60 \
  --board-ip 192.168.40.221 \
  --output ~/voice-music-soak/host
```

- Samples: **119**; duration **1.99 h**.
- The run overlapped a deliberate WebSocket-supervisor test: the daemon was
  stopped for **130 s**, then restarted. The board was not rebooted; it
  reconnected **0.5 s** after the daemon returned (`boots` stayed at 2).
  Consequently the daemon PID changed during the run and this is not a clean
  no-restart uptime test.

## Results

| Service | Avg PSS | Max PSS | Avg CPU | Max CPU |
|---|---:|---:|---:|---:|
| daemon | 15.8 MiB | 15.9 MiB | 0.54% | 2.00% |
| asr | 340.3 MiB | 344.3 MiB | 1.82% | 40.00% |
| tts | — | — | — | — |
| soloist | 48.9 MiB | 49.0 MiB | 18.43% | 25.00% |

- **ASR health:** 7 checks, 0 failures (7/7 HTTP 2xx).
- **TTS health:** skipped; the service was intentionally off. No TTS memory/CPU
  figures are claimed.
- **Board ping:** average **5.42 ms**; the board stayed reachable while the host
  stack ran.
- **VRAM:** peak **4.84 GiB of 15.92 GiB** (~30%).
- **System memory:** available memory ranged **4.64–7.31 GiB**; swap peak
  **0.57 GiB**, 0.12 GiB at the end.
- **Load:** 1-minute load peaked at **3.27** during inference.
- **Journal totals:** 30 events, 4 device authentications, 1 warning, 1 session
  end. The warning was the expected `Connection reset by peer` when the daemon
  was deliberately stopped; the authentications include the test reconnects.
- **Memory trend:** daemon 15.8 MiB steady; ASR 344.3 → 338.7 MiB; Soloist
  49.0 → 48.7 MiB. No monotonic growth was observed in the 2-hour window.

## Interpretation

This is a **PASS for the 2-hour host baseline and reconnect behavior**:

- All periodic ASR probes succeeded.
- No service crashed or had to be restarted by the soak monitor.
- Memory and VRAM stayed within a stable range on this machine.
- The board recovered from a 130 s host outage without a board reboot.

It does **not** establish a 24-hour full-stack result. The host 24 h run would
require leaving the PC on for 24 h; the board-only 24 h soak is tracked separately
in the README and is the practical overnight gate here.

## Evidence

- Raw JSONL: `~/voice-music-soak/host/metrics.jsonl`
- Generated summary: `~/voice-music-soak/host/summary.md`
- The local evidence files are intentionally not committed; this report captures
  the measured values.
