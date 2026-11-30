# Phase 1 HIL results — 2026-11-30T15:33:42Z

**Result:** 23/23 checks passed.

## Voice commands

| # | Check | Command | Transcript | Feedback | Speech | ASR | Action | Total | Result |
|---:|---|---|---|---|---:|---:|---:|---:|---|
| 1 | Track by artist | Play Crimen by Gustavo Cerati | Play Crimen by Gustavo Cerati | playing | 5099 ms | 485 ms | 47 ms | 5631 ms | PASS |
| 2 | Track by artist | Play Zoom by Soda Stereo | Play Zoom by Sora Stereo. | playing | 3957 ms | 436 ms | 49 ms | 4442 ms | PASS |
| 3 | Main playlist | Play my main playlist | Play my main playlist. | playing | 4996 ms | 348 ms | 43 ms | 5387 ms | PASS |
| 4 | Artist | Play some music by Soda Stereo | Play some music by Soda Stereo | playing | 4331 ms | 354 ms | 45 ms | 4730 ms | PASS |
| 5 | Album | Play the album El regreso by Andrés Calamaro | Play the Album El Regreso by Andrés Calamaro | playing | 4344 ms | 360 ms | 43 ms | 4746 ms | PASS |
| 6 | Transport | Next | Next | sent | 5001 ms | 344 ms | 42 ms | 5386 ms | PASS |
| 7 | Transport | Previous | Previous | sent | 4992 ms | 344 ms | 442 ms | 5777 ms | PASS |
| 8 | Transport | Pause | Pausa. | paused | 3264 ms | 342 ms | 43 ms | 3650 ms | PASS |
| 9 | Transport | Resume | Resume | playing | 3852 ms | 339 ms | 43 ms | 4233 ms | PASS |
| 10 | Volume | Volume 30 | volume 30 | playing | 4989 ms | 341 ms | 83 ms | 5413 ms | PASS |
| 11 | Volume | Volume up | Volume up | playing | 4997 ms | 365 ms | 43 ms | 5405 ms | PASS |
| 12 | Volume | Volume down | volume down | playing | 4977 ms | 426 ms | 44 ms | 5447 ms | PASS |
| 13 | Volume | Mute | mute | playing | 4984 ms | 420 ms | 43 ms | 5447 ms | PASS |
| 14 | Volume | Unmute | on mute | playing | 3834 ms | 340 ms | 43 ms | 4217 ms | PASS |
| 15 | State | What's playing | What's playing? | playing | 4510 ms | 345 ms | 1 ms | 4856 ms | PASS |
| 16 | Queue | Add The Rumbling to the queue | Add the rumbling to the queue. | queued | 4841 ms | 432 ms | 606 ms | 5879 ms | PASS |
| 17 | Seek | Skip ahead 30 seconds | Skip ahead 30 seconds. | buffering | 4992 ms | 348 ms | 43 ms | 5384 ms | PASS |
| 18 | Seek | Start over | Start over. | buffering | 4979 ms | 367 ms | 44 ms | 5389 ms | PASS |
| 19 | Transfer | Move playback here | Move playback here. | playing | 4977 ms | 349 ms | 43 ms | 5369 ms | PASS |
| 20 | Track by artist | Play La Excepción by Gustavo Cerati | Play La Excepción by Gustavo Cerati | playing | 4992 ms | 358 ms | 450 ms | 5800 ms | PASS |

## BOOT gestures

| Check | Action | Feedback | Result |
|---|---|---|---|
| BOOT single | Tap BOOT once | paused | PASS |
| BOOT double | Tap BOOT twice | playing | PASS |
| BOOT triple | Tap BOOT three times | paused | PASS |

## Network

- ICMP: loss=0%  rtt min/avg/max/mdev=3.689/6.242/11.764/2.559 ms

## Reconnect

- PASS — reconnected in 2.7s.

Notes:
- Speech = wake detection to VAD end (the user speaking). ASR = VAD end to parsed transcript. Action = transcript to feedback. Total = wake detection to feedback.
- A pass means the expected parsed command and a non-error feedback were observed; it does not prove the TV/audio was audible.
- Confirmation-requested rows accepted the first final feedback after the user answered yes.
