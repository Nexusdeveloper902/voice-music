# Phase 1 HIL results — 2026-11-30T01:58:37Z

**Result:** 19/23 checks passed.

## Voice commands

| # | Check | Command | Transcript | Feedback | Speech | ASR | Action | Total | Result |
|---:|---|---|---|---|---:|---:|---:|---:|---|
| 1 | Track by artist | Play Crimen by Gustavo Cerati | Playcrimen by Gustavo Cerati | playing | 3716 ms | 478 ms | 52 ms | 4246 ms | PASS |
| 2 | Track by artist | Play Zoom by Soda Stereo | Play Zoom by Soda Stereo. | playing | 4989 ms | 362 ms | 47 ms | 5398 ms | PASS |
| 3 | Main playlist | Play my main playlist | playmate main playlists | playing | 4976 ms | 355 ms | 55 ms | 5386 ms | PASS |
| 4 | Artist | Play some music by Soda Stereo |  |  | — ms | — ms | — ms | — ms | FAIL |
| 5 | Album | Play the album El regreso by Andrés Calamaro |  |  | — ms | — ms | — ms | — ms | FAIL |
| 6 | Transport | Next | Next. | sent | 5008 ms | 533 ms | 41 ms | 5582 ms | PASS |
| 7 | Transport | Previous | previous | sent | 4991 ms | 347 ms | 445 ms | 5783 ms | PASS |
| 8 | Transport | Pause | Pausa. | paused | 4993 ms | 351 ms | 43 ms | 5387 ms | PASS |
| 9 | Transport | Resume | Resume. | playing | 4976 ms | 351 ms | 42 ms | 5370 ms | PASS |
| 10 | Volume | Volume 30 | Volume 30 | playing | 3336 ms | 431 ms | 42 ms | 3809 ms | PASS |
| 11 | Volume | Volume up | volume up | playing | 4997 ms | 349 ms | 84 ms | 5429 ms | PASS |
| 12 | Volume | Volume down | volume down | playing | 4989 ms | 348 ms | 43 ms | 5381 ms | PASS |
| 13 | Volume | Mute | mute | playing | 3553 ms | 346 ms | 43 ms | 3942 ms | PASS |
| 14 | Volume | Unmute |  |  | — ms | — ms | — ms | — ms | FAIL |
| 15 | State | What's playing | What's playing? | playing | 3908 ms | 423 ms | 1 ms | 4331 ms | PASS |
| 16 | Queue | Add The Rumbling to the queue |  |  | — ms | — ms | — ms | — ms | FAIL |
| 17 | Seek | Skip ahead 30 seconds | Skip ahead 30 seconds. | buffering | 3925 ms | 423 ms | 43 ms | 4391 ms | PASS |
| 18 | Seek | Start over | Start over | buffering | 4948 ms | 446 ms | 42 ms | 5437 ms | PASS |
| 19 | Transfer | Move playback here | Move playback here. | playing | 4754 ms | 538 ms | 43 ms | 5334 ms | PASS |
| 20 | Track by artist | Play La Excepción by Gustavo Cerati | Play La Excepción by Gustavo Cerati | playing | 4346 ms | 362 ms | 422 ms | 5130 ms | PASS |

## BOOT gestures

| Check | Action | Feedback | Result |
|---|---|---|---|
| BOOT single | Tap BOOT once | paused | PASS |
| BOOT double | Tap BOOT twice | playing | PASS |
| BOOT triple | Tap BOOT three times | buffering | PASS |

## Network

- ICMP: loss=0%  rtt min/avg/max/mdev=3.958/5.468/9.630/1.425 ms

## Reconnect

- PASS — reconnected in 2.4s.

Notes:
- Speech = wake detection to VAD end (the user speaking). ASR = VAD end to parsed transcript. Action = transcript to feedback. Total = wake detection to feedback.
- A pass means the expected parsed command and a non-error feedback were observed; it does not prove the TV/audio was audible.
- Confirmation-requested rows accepted the first final feedback after the user answered yes.
