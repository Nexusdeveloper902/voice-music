> Baseline run before the parser/HIL fixes in the following commit. Re-run `tools/hil_check.py` after updating.

# Phase 1 HIL results — 2026-11-30T01:48:10Z

**Result:** 19/23 checks passed.

## Voice commands

| # | Check | Command | Transcript | Feedback | Wake→ASR | ASR→feedback | Wake→feedback | Result |
|---:|---|---|---|---|---:|---:|---:|---|
| 1 | Track by artist | Play Crimen by Gustavo Cerati | Play Crimen by Gustavo Zerati | playing | 4242 ms | 51 ms | 4292 ms | PASS |
| 2 | Track by artist | Play Zoom by Soda Stereo | Play Zoom by Soda Stereo | playing | 4040 ms | 47 ms | 4087 ms | PASS |
| 3 | Main playlist | Play my main playlist | Play my main playlist. | playing | 5369 ms | 44 ms | 5413 ms | PASS |
| 4 | Artist | Play some music by Soda Stereo |  |  | — ms | — ms | — ms | FAIL |
| 5 | Album | Play the album El regreso by Andrés Calamaro |  |  | — ms | — ms | — ms | FAIL |
| 6 | Transport | Next | Next. | sent | 3595 ms | 41 ms | 3637 ms | PASS |
| 7 | Transport | Previous | previous | sent | 4161 ms | 41 ms | 4203 ms | PASS |
| 8 | Transport | Pause | Pause. | paused | — ms | 42 ms | 42 ms | PASS |
| 9 | Transport | Resume | Resume | playing | 4952 ms | 44 ms | 4996 ms | PASS |
| 10 | Volume | Volume 30 | volume 30 | playing | 5414 ms | 42 ms | 5456 ms | PASS |
| 11 | Volume | Volume up | Volume up | playing | 5416 ms | 44 ms | 5460 ms | PASS |
| 12 | Volume | Volume down | Volume down | playing | 4250 ms | 43 ms | 4293 ms | PASS |
| 13 | Volume | Mute | MUTE | playing | 4254 ms | 43 ms | 4297 ms | PASS |
| 14 | Volume | Unmute |  |  | — ms | — ms | — ms | FAIL |
| 15 | State | What's playing | What's playing? | playing | 3604 ms | 1 ms | 3605 ms | PASS |
| 16 | Queue | Add The Rumbling to the queue |  |  | — ms | — ms | — ms | FAIL |
| 17 | Seek | Skip ahead 30 seconds | skip ahead 30 seconds | buffering | 5342 ms | 43 ms | 5385 ms | PASS |
| 18 | Seek | Start over | Start over. | buffering | 4090 ms | 84 ms | 4174 ms | PASS |
| 19 | Transfer | Move playback here | Move playback here | playing | 4931 ms | 42 ms | 4973 ms | PASS |
| 20 | Track by artist | Play La Excepción by Gustavo Cerati | Play La Excepción by Gustavo Cerati | playing | 5426 ms | 436 ms | 5863 ms | PASS |

## BOOT gestures

| Check | Action | Feedback | Result |
|---|---|---|---|
| BOOT single | Tap BOOT once | paused | PASS |
| BOOT double | Tap BOOT twice | playing | PASS |
| BOOT triple | Tap BOOT three times | buffering | PASS |

## Network

- ICMP: loss=0%  rtt min/avg/max/mdev=3.968/6.796/28.415/5.452 ms

## Reconnect

- PASS — reconnected in 2.4s.

Notes:
- Latencies are from the daemon’s `utterance started` / `transcript parsed` / `device feedback sent` timestamps.
- A pass means the expected parsed command and a non-error feedback were observed; it does not prove the TV/audio was audible.
- Confirmation-requested rows accepted the first final feedback after the user answered yes.
