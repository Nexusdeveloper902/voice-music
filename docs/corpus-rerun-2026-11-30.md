# Phase 2 corpus results — 2026-11-30T17:24:33Z

**Result:** 2/2 commands passed.

## By language

| Language | Passed | Total |
|---|---:|---:|
| en | 2 | 2 |

## By category

| Category | Passed | Total |
|---|---:|---:|
| queue | 2 | 2 |

## Failures

None.

## All commands

| ID | Lang | Category | Prompt | Transcript | Parsed | Feedback | Speech | ASR | Action | Result |
|---|---|---|---|---|---|---|---:|---:|---:|---|
| q01 | en | queue | Add The Rumbling to the queue | Add the rumbling to the queue. | QueueTrack { query: TrackQuery { title: "the rumbling", artist: None, album: None } } | The Rumbling — SiM | 3855 ms | 429 ms | 160 ms | PASS |
| q02 | en | queue | Queue up Zoom | queue up zoom | QueueTrack { query: TrackQuery { title: "zoom", artist: None, album: None } } | Zoom - Remasterizado 2007 — Soda Stereo | 4992 ms | 347 ms | 97 ms | PASS |

Notes:
- Speech = wake detection to VAD end; ASR = VAD end to parsed transcript; Action = parsed to feedback.
- Entity checks accept the resolved feedback, not only the raw ASR query (e.g. “Soda Studio” → “Soda Stereo”).
- A confirmation row passes after the user says yes and the final feedback is non-error.
