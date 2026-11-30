> Baseline run. q01/q02 had no transcript (wake/ASR miss), not parser failures; rerun with `--failed`.

# Phase 2 corpus results — 2026-11-30T17:21:33Z

**Result:** 48/50 commands passed.

## By language

| Language | Passed | Total |
|---|---:|---:|
| asr | 1 | 1 |
| en | 34 | 36 |
| es | 11 | 11 |
| mixed | 2 | 2 |

## By category

| Category | Passed | Total |
|---|---:|---:|
| album | 1 | 1 |
| artist | 3 | 3 |
| asr | 4 | 4 |
| library | 3 | 3 |
| mixed | 2 | 2 |
| playlist | 3 | 3 |
| queue | 0 | 2 |
| seek | 3 | 3 |
| spanish | 9 | 9 |
| state | 1 | 1 |
| track | 9 | 9 |
| transfer | 1 | 1 |
| transport | 4 | 4 |
| volume | 5 | 5 |

## Failures

| ID | Prompt | Transcript | Parsed command | Feedback | Reason |
|---|---|---|---|---|---|
| q01 | Add The Rumbling to the queue |  |  |  | no matching transcript/intent |
| q02 | Queue up Zoom |  |  |  | no matching transcript/intent |

## All commands

| ID | Lang | Category | Prompt | Transcript | Parsed | Feedback | Speech | ASR | Action | Result |
|---|---|---|---|---|---|---|---:|---:|---:|---|
| t01 | en | track | Play Crimen by Gustavo Cerati | Play Crimen by Gustavo Cerati | PlayTrack { query: TrackQuery { title: "Crimen", artist: Some("Gustavo Cerati"), album: None } } | Crimen — Gustavo Cerati | 4285 ms | 433 ms | 48 ms | PASS |
| t02 | en | track | Play Zoom by Soda Stereo | Play Zoom by Sol Asterio. | PlayTrack { query: TrackQuery { title: "Zoom", artist: Some("Sol Asterio"), album: None } } | Zoom — Soda Stereo | 4961 ms | 408 ms | 808 ms | PASS |
| t03 | en | track | Play La Excepción by Gustavo Cerati | Play la excepción by Gustavo Cerati. | PlayTrack { query: TrackQuery { title: "la excepción", artist: Some("Gustavo Cerati"), album: None } } | La Excepción — Gustavo Cerati | 3688 ms | 437 ms | 395 ms | PASS |
| t04 | en | track | Play The Rumbling by SiM | Play the rumbling by scene. | PlayTrack { query: TrackQuery { title: "the rumbling", artist: Some("scene"), album: None } } | The Rumbling — SiM | 4388 ms | 430 ms | 498 ms | PASS |
| t05 | en | track | Play Signos by Soda Stereo | Play Signos by Sol Asterio | PlayTrack { query: TrackQuery { title: "Signos", artist: Some("Sol Asterio"), album: None } } | Signos - Remasterizada 2007 — Soda Stereo | 3892 ms | 434 ms | 467 ms | PASS |
| t06 | en | track | Play De Música Ligera by Soda Stereo | Play de música ligera by Soda Stereo | PlayTrack { query: TrackQuery { title: "de música ligera", artist: Some("Soda Stereo"), album: None } } | De Música Ligera — Soda Stereo | 3172 ms | 354 ms | 49 ms | PASS |
| t07 | en | track | Play Persiana Americana by Soda Stereo | Play Persian Americana by Soda Stereo | PlayTrack { query: TrackQuery { title: "Persian Americana", artist: Some("Soda Stereo"), album: None } } | Persiana Americana — Soda Stereo | 4857 ms | 354 ms | 49 ms | PASS |
| t08 | en | track | Play Trátame Suavemente by Soda Stereo | Play y trátame suavemente by Soda Stereo. | PlayTrack { query: TrackQuery { title: "y trátame suavemente", artist: Some("Soda Stereo"), album: None } } | Trátame Suavemente — Soda Stereo | 3854 ms | 362 ms | 535 ms | PASS |
| t09 | en | track | Play Disco Eterno by Soda Stereo | Play disco eterno vai solo a sedio. | PlayTrack { query: TrackQuery { title: "disco eterno vai solo a sedio", artist: None, album: None } } | Disco Eterno - Remasterizado 2007 — Soda Stereo | 4977 ms | 355 ms | 102 ms | PASS |
| a01 | en | album | Play the album El regreso by Andrés Calamaro | Play the album El Regreso | PlayAlbum { query: "El Regreso" } | El regreso — Andrés Calamaro | 4395 ms | 347 ms | 42 ms | PASS |
| a02 | en | artist | Play some music by Soda Stereo | Play some music by Soda Stereo | PlayArtist { query: "Soda Stereo" } | Soda Stereo | 4987 ms | 434 ms | 45 ms | PASS |
| a03 | en | artist | Play some music by Gustavo Cerati | Play some music by Gustavo Serati. | PlayArtist { query: "Gustavo Serati" } | Gustavo Cerati | — ms | — ms | 45 ms | PASS |
| a04 | en | artist | Play some music by Andrés Calamaro | Play some music by Andrés Calamaro | PlayArtist { query: "Andrés Calamaro" } | Andrés Calamaro | 3803 ms | 424 ms | 46 ms | PASS |
| p01 | en | playlist | Play my main playlist | Play my main playlist | PlayPlaylist { query: "Musica", personal: true } | Musica | 4023 ms | 425 ms | 43 ms | PASS |
| p02 | en | playlist | Play the playlist Musica | Play the playlist musica. | PlayPlaylist { query: "musica", personal: true } | Musica | — ms | — ms | 43 ms | PASS |
| c01 | en | transport | Next | Next. | Next | Sent to Spotify | — ms | — ms | — ms | PASS |
| c02 | en | transport | Previous | previous | Previous | Sent to Spotify | 3652 ms | 338 ms | 449 ms | PASS |
| c03 | en | transport | Pause | Pausa. | Pause | Devuélveme a mi chica — Hombres G | — ms | — ms | 43 ms | PASS |
| c04 | en | transport | Resume | Resume | Resume | Devuélveme a mi chica — Hombres G | 5003 ms | 340 ms | 42 ms | PASS |
| v01 | en | volume | Volume 30 | volume 30 | SetVolume { percent: 30 } | Devuélveme a mi chica — Hombres G | 4176 ms | 419 ms | 42 ms | PASS |
| v02 | en | volume | Volume up | volume up | AdjustVolume { delta: 10 } | Devuélveme a mi chica — Hombres G | 4033 ms | 449 ms | 43 ms | PASS |
| v03 | en | volume | Volume down | volume down | AdjustVolume { delta: -10 } | Devuélveme a mi chica — Hombres G | 4996 ms | 539 ms | 43 ms | PASS |
| v04 | en | volume | Mute | Mute. | Mute | Devuélveme a mi chica — Hombres G | 5007 ms | 542 ms | 85 ms | PASS |
| v05 | en | volume | Unmute | unmute | Unmute | Devuélveme a mi chica — Hombres G | 4984 ms | 340 ms | 42 ms | PASS |
| s01 | en | state | What's playing? | What's playing? | NowPlaying | American Idiot — Green Day | 4118 ms | 345 ms | 1 ms | PASS |
| q01 | en | queue | Add The Rumbling to the queue |  |  |  | — ms | — ms | — ms | FAIL |
| q02 | en | queue | Queue up Zoom |  |  |  | — ms | — ms | — ms | FAIL |
| seek01 | en | seek | Skip ahead 30 seconds | skip ahead 30 seconds | SeekRelative { delta_ms: 30000 } | American Idiot — Green Day | 4326 ms | 344 ms | 124 ms | PASS |
| seek02 | en | seek | Go back 15 seconds | Go back 15 seconds. | SeekRelative { delta_ms: -15000 } | American Idiot — Green Day | 4989 ms | 347 ms | 124 ms | PASS |
| seek03 | en | seek | Start over | Start over. | Seek { position_ms: 0 } | American Idiot — Green Day | 4985 ms | 412 ms | 43 ms | PASS |
| tr01 | en | transfer | Move playback here | Move playback here. | TransferHere | American Idiot — Green Day | 4995 ms | 409 ms | 83 ms | PASS |
| lib01 | en | library | Play my liked songs | Play my liked songs | PlayLikedSongs | Fiesta De Locos — Calle 13 | 4990 ms | 346 ms | 521 ms | PASS |
| lib02 | en | library | I like this song | I like this song | Like | Liked Fiesta De Locos — Calle 13 | 4990 ms | 346 ms | 111 ms | PASS |
| lib03 | en | library | I don't like this song | I don't like this song. | Dislike | Removed Fiesta De Locos from Liked Songs | 3882 ms | 351 ms | 142 ms | PASS |
| es01 | es | spanish | Pon Crimen de Gustavo Cerati | Pon crimen de Gustavo Cerati. | PlayTrack { query: TrackQuery { title: "crimen de Gustavo Cerati", artist: None, album: None } } | Crimen — Gustavo Cerati | 4675 ms | 354 ms | 469 ms | PASS |
| es02 | es | spanish | Reproduce Zoom de Soda Stereo | Reproduce Zoom de Soda Stereo. | PlayTrack { query: TrackQuery { title: "Zoom de Soda Stereo", artist: None, album: None } } | Soda Stereo | — ms | — ms | 579 ms | PASS |
| es03 | es | spanish | Pausa | Pausa. | Pause | Zona de Promesas — Soda Stereo | 4993 ms | 422 ms | 43 ms | PASS |
| es04 | es | spanish | Siguiente | Siguiente. | Next | Sent to Spotify | 4001 ms | 355 ms | 42 ms | PASS |
| es05 | es | spanish | Anterior | anterior | Previous | Sent to Spotify | 4977 ms | 418 ms | 445 ms | PASS |
| es06 | es | spanish | Sube el volumen | Sube el volumen. | AdjustVolume { delta: 10 } | Zona de Promesas — Soda Stereo | — ms | — ms | 42 ms | PASS |
| es07 | es | spanish | Baja el volumen | baja el volumen | AdjustVolume { delta: -10 } | Zona de Promesas — Soda Stereo | 3504 ms | 345 ms | 43 ms | PASS |
| es08 | es | spanish | Qué está sonando | ¿Qué está sonando? | NowPlaying | Zona de Promesas — Soda Stereo | 4990 ms | 350 ms | 1 ms | PASS |
| es09 | es | spanish | Agrega The Rumbling a la cola | Agrega the rumbling a la cola. | QueueTrack { query: TrackQuery { title: "the rumbling", artist: None, album: None } } | The Rumbling — SiM | 3862 ms | 356 ms | 502 ms | PASS |
| mix01 | mixed | mixed | Play Crimen de Gustavo Cerati | Playcrimen de Gustavo Cerati | PlayTrack { query: TrackQuery { title: "crimen de Gustavo Cerati", artist: None, album: None } } | Crimen — Gustavo Cerati | 3488 ms | 354 ms | 144 ms | PASS |
| mix02 | mixed | mixed | Pon Zoom by Soda Stereo | Pon zoom by sovastereo. | PlayTrack { query: TrackQuery { title: "zoom", artist: Some("sovastereo"), album: None } } | Zoom - Remasterizado 2007 — Soda Stereo | 4990 ms | 357 ms | 47 ms | PASS |
| asr01 | en | asr | Play the album El Regreso by Andres Calamaro | Play the album El Regreso by Andrés Calamaro | PlayAlbum { query: "El Regreso" } | El regreso — Andrés Calamaro | — ms | — ms | 43 ms | PASS |
| asr02 | asr | asr | Play some music by Soda Studio | Play some music by Soda Studio | PlayArtist { query: "Soda Studio" } | Soda Stereo | 4586 ms | 352 ms | 45 ms | PASS |
| asr03 | es | asr | Play Trátame Suavemente | Play trátame suavemente | PlayTrack { query: TrackQuery { title: "trátame suavemente", artist: None, album: None } } | Trátame Suavemente - Remasterizado 2007 — Soda Stereo | 2858 ms | 429 ms | 101 ms | PASS |
| misc01 | en | playlist | Play my playlist Musica | Play my playlist musica | PlayPlaylist { query: "musica", personal: true } | Musica | 4646 ms | 426 ms | 43 ms | PASS |
| asr04 | es | asr | Play La Excepcion by Gustavo Cerati | Play la excepción by Gustavo Zerati | PlayTrack { query: TrackQuery { title: "la excepción", artist: Some("Gustavo Zerati"), album: None } } | La Excepción — Gustavo Cerati | 3172 ms | 357 ms | 442 ms | PASS |

Notes:
- Speech = wake detection to VAD end; ASR = VAD end to parsed transcript; Action = parsed to feedback.
- Entity checks accept the resolved feedback, not only the raw ASR query (e.g. “Soda Studio” → “Soda Stereo”).
- A confirmation row passes after the user says yes and the final feedback is non-error.
