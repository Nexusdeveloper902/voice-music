use std::sync::LazyLock;

use regex::{Regex, RegexBuilder};

use super::{Command, RepeatMode, TrackQuery};

#[derive(Debug, Clone, PartialEq)]
pub struct ParseResult {
    pub command: Command,
    pub confidence: f32,
}

pub struct Parser;

impl Parser {
    pub fn parse(input: &str) -> ParseResult {
        let cleaned = clean(input);
        let text = cleaned.as_str();
        let lower = text.to_ascii_lowercase();
        let p = &*PATTERNS;

        // TTS control must be checked before generic "stop" and "mute".
        if p.tts_off.is_match(text) {
            return result(Command::SetTts { enabled: false }, 0.98);
        }
        if p.tts_on.is_match(text) {
            return result(Command::SetTts { enabled: true }, 0.98);
        }

        // Playback with entities. Specific forms come before the generic play.
        if let Some(caps) = p.play_album_by.captures(text) {
            return result(
                Command::PlayAlbum {
                    query: caps[1].trim().to_owned(),
                },
                0.92,
            );
        }
        if let Some(caps) = p.play_album.captures(text) {
            return result(
                Command::PlayAlbum {
                    query: caps[1].trim().to_owned(),
                },
                0.90,
            );
        }
        if let Some(caps) = p.play_song_by.captures(text) {
            return result(
                Command::PlayTrack {
                    query: TrackQuery {
                        title: caps[1].trim().to_owned(),
                        artist: Some(caps[2].trim().to_owned()),
                        album: None,
                    },
                },
                0.95,
            );
        }
        if let Some(caps) = p.play_artist.captures(text) {
            return result(
                Command::PlayArtist {
                    query: caps[1].trim().to_owned(),
                },
                0.90,
            );
        }
        if let Some(caps) = p.play_some_entity.captures(text) {
            let title = caps[1].trim().to_owned();
            if title.eq_ignore_ascii_case("music") {
                return result(
                    Command::Clarify {
                        question: "What would you like to play?".to_owned(),
                        options: Vec::new(),
                    },
                    0.45,
                );
            }
            return result(
                Command::PlayTrack {
                    query: TrackQuery {
                        title,
                        artist: caps.get(2).map(|m| m.as_str().trim().to_owned()),
                        album: None,
                    },
                },
                0.88,
            );
        }
        if let Some(caps) = p.play_by.captures(text) {
            return result(
                Command::PlayTrack {
                    query: TrackQuery {
                        title: caps[1].trim().to_owned(),
                        artist: Some(caps[2].trim().to_owned()),
                        album: None,
                    },
                },
                0.90,
            );
        }
        if let Some(caps) = p.some_entity.captures(text) {
            let title = caps[1].trim().to_owned();
            if title.eq_ignore_ascii_case("music") {
                return result(
                    Command::Clarify {
                        question: "What would you like to play?".to_owned(),
                        options: Vec::new(),
                    },
                    0.45,
                );
            }
            return result(
                Command::PlayTrack {
                    query: TrackQuery {
                        title,
                        artist: None,
                        album: None,
                    },
                },
                0.55,
            );
        }
        if let Some(caps) = p.play_song.captures(text) {
            return result(
                Command::PlayTrack {
                    query: TrackQuery {
                        title: caps[1].trim().to_owned(),
                        artist: None,
                        album: None,
                    },
                },
                0.82,
            );
        }
        if let Some(caps) = p.play_playlist.captures(text) {
            return result(
                Command::PlayPlaylist {
                    query: caps[1].trim().to_owned(),
                    personal: true,
                },
                0.90,
            );
        }
        if p.play_liked.is_match(text) {
            return result(Command::PlayLikedSongs, 0.95);
        }
        if let Some(caps) = p.queue_add_to.captures(text) {
            return result(
                Command::QueueTrack {
                    query: TrackQuery {
                        title: caps[1].trim().to_owned(),
                        artist: None,
                        album: None,
                    },
                },
                0.92,
            );
        }
        if let Some(caps) = p.queue_bare.captures(text) {
            return result(
                Command::QueueTrack {
                    query: TrackQuery {
                        title: caps[1].trim().to_owned(),
                        artist: None,
                        album: None,
                    },
                },
                0.88,
            );
        }
        if let Some(caps) = p.queue_next.captures(text) {
            return result(
                Command::QueueTrack {
                    query: TrackQuery {
                        title: caps[1].trim().to_owned(),
                        artist: None,
                        album: None,
                    },
                },
                0.90,
            );
        }

        // Seek patterns must precede the bare "go back" transport command.
        if let Some(caps) = p.seek_time.captures(text) {
            let minutes: u64 = caps[1].parse().unwrap_or(0);
            let seconds: u64 = caps[2].parse().unwrap_or(0);
            return result(
                Command::Seek {
                    position_ms: (minutes * 60 + seconds) * 1_000,
                },
                0.92,
            );
        }
        if let Some(caps) = p.seek_back.captures(text) {
            let seconds: i64 = caps[1].parse().unwrap_or(0);
            return result(
                Command::SeekRelative {
                    delta_ms: -(seconds * 1_000),
                },
                0.92,
            );
        }
        if let Some(caps) = p.seek_forward.captures(text) {
            let seconds: i64 = caps[1].parse().unwrap_or(0);
            return result(
                Command::SeekRelative {
                    delta_ms: seconds * 1_000,
                },
                0.92,
            );
        }

        if p.pause.is_match(text) {
            return result(Command::Pause, 0.99);
        }
        if p.resume.is_match(text) {
            return result(Command::Resume, 0.99);
        }
        if p.next.is_match(text) {
            return result(Command::Next, 0.99);
        }
        if p.previous.is_match(text) {
            return result(Command::Previous, 0.99);
        }

        if let Some(caps) = p.volume_set.captures(text) {
            let percent = caps[1].parse::<u8>().unwrap_or(0).min(100);
            return result(Command::SetVolume { percent }, 0.96);
        }
        if let Some(caps) = p.volume_adjust.captures(text) {
            let direction = caps
                .get(1)
                .or_else(|| caps.get(2))
                .map(|m| m.as_str())
                .unwrap_or_else(|| if lower == "louder" { "up" } else { "down" });
            let delta = if direction == "up" { 10 } else { -10 };
            return result(Command::AdjustVolume { delta }, 0.94);
        }
        if p.mute.is_match(text) {
            return result(Command::Mute, 0.97);
        }
        if p.unmute.is_match(text) {
            return result(Command::Unmute, 0.97);
        }

        if let Some(caps) = p.shuffle.captures(text) {
            let on = caps
                .get(1)
                .map(|m| !m.as_str().eq_ignore_ascii_case("off"))
                .unwrap_or(true);
            return result(Command::Shuffle { on }, 0.92);
        }
        if let Some(caps) = p.repeat.captures(text) {
            let mode = match caps.get(1).map(|m| m.as_str().to_ascii_lowercase()) {
                Some(mode) if mode == "album" => RepeatMode::Album,
                Some(mode) if mode == "off" => RepeatMode::Off,
                _ => RepeatMode::Track,
            };
            return result(Command::Repeat { mode }, 0.92);
        }

        if p.like.is_match(text) {
            return result(Command::Like, 0.95);
        }
        if p.dislike.is_match(text) {
            return result(Command::Dislike, 0.95);
        }
        if p.now_playing.is_match(text) {
            return result(Command::NowPlaying, 0.96);
        }
        if p.clear_queue.is_match(text) {
            return result(Command::ClearQueue, 0.92);
        }
        if p.transfer.is_match(text) {
            return result(Command::TransferHere, 0.92);
        }

        if p.play_some.is_match(text) {
            return result(
                Command::Clarify {
                    question: "What would you like to play?".to_owned(),
                    options: Vec::new(),
                },
                0.45,
            );
        }
        if let Some(caps) = p.play_generic.captures(text) {
            return result(
                Command::PlayTrack {
                    query: TrackQuery {
                        title: caps[1].trim().to_owned(),
                        artist: None,
                        album: None,
                    },
                },
                0.65,
            );
        }

        result(
            Command::Unknown {
                text: text.to_owned(),
            },
            0.0,
        )
    }
}

fn result(command: Command, confidence: f32) -> ParseResult {
    ParseResult {
        command,
        confidence,
    }
}

fn clean(input: &str) -> String {
    let mut text = input
        .trim()
        .trim_end_matches(['.', '!', '?', ';'])
        .trim()
        .to_owned();

    // Whisper sometimes annotates non-speech at the end ("*Sounds of music*").
    // These annotations are not part of a track/artist query.
    while let Some(start) = text.find('*') {
        let Some(rel_end) = text[start + 1..].find('*') else {
            break;
        };
        text.replace_range(start..start + 1 + rel_end + 1, "");
        text = text
            .trim()
            .trim_end_matches(['.', '!', '?', ';'])
            .trim()
            .to_owned();
    }

    loop {
        let lower = text.to_ascii_lowercase();
        let prefix = [
            "hey real quick, ",
            "hey real quick. ",
            "hey real quick! ",
            "hey real quick: ",
            "hey real quick ",
            "hey, real quick, ",
            "hey, real quick. ",
            "hey, real quick! ",
            "hey, real quick: ",
            "hey, real quick ",
            "here real quick, ",
            "here real quick. ",
            "here real quick ",
            "real quick, ",
            "real quick. ",
            "real quick ",
            "quick ",
            "please ",
            "can you ",
            "could you ",
            "would you ",
            "i want to ",
        ]
        .into_iter()
        .find(|prefix| lower.starts_with(prefix));
        let Some(prefix) = prefix else {
            break;
        };
        text = text[prefix.len()..]
            .trim()
            .trim_end_matches(['.', '!', '?', ';'])
            .trim()
            .to_owned();
    }

    loop {
        let lower = text.to_ascii_lowercase();
        let suffix = [" please", " for me", " for us"]
            .into_iter()
            .find(|suffix| lower.ends_with(suffix));
        let Some(suffix) = suffix else {
            break;
        };
        text = text[..text.len() - suffix.len()].trim().to_owned();
    }
    text
}

struct Patterns {
    tts_off: Regex,
    tts_on: Regex,
    play_album_by: Regex,
    play_album: Regex,
    play_song_by: Regex,
    play_song: Regex,
    play_some_entity: Regex,
    some_entity: Regex,
    play_by: Regex,
    play_artist: Regex,
    play_playlist: Regex,
    play_liked: Regex,
    queue_add_to: Regex,
    queue_bare: Regex,
    queue_next: Regex,
    pause: Regex,
    resume: Regex,
    next: Regex,
    previous: Regex,
    seek_time: Regex,
    seek_back: Regex,
    seek_forward: Regex,
    volume_set: Regex,
    volume_adjust: Regex,
    mute: Regex,
    unmute: Regex,
    shuffle: Regex,
    repeat: Regex,
    like: Regex,
    dislike: Regex,
    now_playing: Regex,
    clear_queue: Regex,
    transfer: Regex,
    play_some: Regex,
    play_generic: Regex,
}

static PATTERNS: LazyLock<Patterns> = LazyLock::new(Patterns::new);

impl Patterns {
    fn new() -> Self {
        let r = |pattern: &str| {
            RegexBuilder::new(pattern)
                .case_insensitive(true)
                .build()
                .expect("valid built-in regex")
        };
        Self {
            tts_off: r(
                r"^(?:disable|turn off|mute|silence|stop) (?:your |the )?(?:voice|tts|speaking|talking)$|^(?:mute yourself|be quiet|don'?t (?:talk|speak)|stop talking|shut up|voice off)$",
            ),
            tts_on: r(
                r"^(?:enable|re-?enable|turn on|unmute|restore) (?:your |the )?(?:voice|tts|speaking|talking)$|^(?:turn (?:your |the )?(?:voice|tts) back on|unmute yourself|you can talk again|start talking|speak again|voice on)$",
            ),
            play_album_by: r(r"^(?i:play )?(?i:the )?(?i:album) (.+?) (?i:by) (.+)$"),
            play_album: r(r"^(?i:play )?(?i:the )?(?i:album) (.+)$"),
            play_song_by: r(r"^(?i:play )?(?i:the )?(?:(?i:track)|(?i:song)) (.+?) (?i:by) (.+)$"),
            play_song: r(r"^(?i:play )?(?i:the )?(?:(?i:track)|(?i:song)) (.+)$"),
            play_some_entity: r(
                r"^(?i:play) (?i:some) (.+?)(?: (?i:by) (.+))?$",
            ),
            some_entity: r(r"^(?i:some) (.+)$"),
            play_by: r(r"^(?:(?i:play)|(?i:put on)) (.+?) (?i:by) (.+)$"),
            play_artist: r(
                r"^(?:(?:(?i:play)|(?i:put on)) )?(?:(?i:some) )?(?i:music) (?:(?i:from)|(?i:by)) (.+)$",
            ),
            play_playlist: r(r"^(?i:play )?(?:(?i:my) )?(?i:playlist) (.+)$"),
            play_liked: r(r"^(?i:play) (?:(?i:my) )?(?i:liked) (?i:songs)$"),
            queue_add_to: r(r"^(?i:add) (.+?) (?i:to the) (?:(?i:queue)|(?i:playlist))$"),
            queue_bare: r(r"^(?i:queue) (.+)$"),
            queue_next: r(r"^(?i:play) (.+?) (?i:next)$"),
            pause: r(r"^(?:(?i:pause)|(?i:stop))$"),
            resume: r(r"^(?:(?i:resume)|(?i:continue)|(?i:play))$"),
            next: r(
                r"^(?:(?i:next)(?: (?i:song|track))?|(?i:skip)(?: (?i:this|this song|song|track))?)$",
            ),
            previous: r(r"^(?:(?i:previous)(?: (?i:song|track))?|(?i:go back))$"),
            seek_time: r(r"^(?:(?i:seek)|(?i:jump)) (?i:to) (\d{1,3}):([0-5]\d)$"),
            seek_back: r(r"^(?i:go back) (\d{1,3}) (?i:seconds?)$"),
            seek_forward: r(r"^(?i:go forward) (\d{1,3}) (?i:seconds?)$"),
            volume_set: r(
                r"^(?:(?:(?i:set)|(?i:turn)) (?:(?i:the) )?(?i:volume) (?:(?i:to) )?|(?i:volume) )(\d{1,3})(?: (?i:percent))?$",
            ),
            volume_adjust: r(
                r"^(?:(?i:turn) (?:(?i:it)|(?i:the volume)) ((?i:up)|(?i:down))|(?i:volume) ((?i:up)|(?i:down))|(?i:louder)|(?i:quieter))(?: (?i:a) (?:(?i:little)|(?i:bit)))?$",
            ),
            mute: r(r"^(?i:mute)$"),
            unmute: r(r"^(?i:unmute)$"),
            shuffle: r(r"^(?i:shuffle)(?: ((?i:on|off)))?$"),
            repeat: r(r"^(?i:repeat)(?: ((?i:track|song|album|off)))?$"),
            like: r(r"^(?i:like) (?:(?i:this)|(?i:this song)|(?i:this track))$"),
            dislike: r(r"^(?i:dislike) (?:(?i:this)|(?i:this song)|(?i:this track))$"),
            now_playing: r(
                r"^(?:(?:what(?:'s| is) playing)(?: right now)?|what song is playing(?: right now)?|what song is this|now playing)$",
            ),
            clear_queue: r(r"^(?i:clear) (?:(?i:the) )?(?i:queue)$"),
            transfer: r(
                r"^(?:(?i:move|bring|transfer) (?:(?i:the )?(?i:playback|play) )?(?i:back )?(?i:here)|(?i:play) (?i:on) (?:(?i:the) )?(?i:pc))$",
            ),
            play_some: r(r"^(?i:play) (?:(?i:some) )?(?i:music)$|^(?i:play) (?i:something)$"),
            play_generic: r(r"^(?:(?i:play)|(?i:put on)) (.+)$"),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn command(input: &str) -> Command {
        Parser::parse(input).command
    }

    #[test]
    fn parses_track_by_artist() {
        assert_eq!(
            command("Play The Rumbling by SiM"),
            Command::PlayTrack {
                query: TrackQuery {
                    title: "The Rumbling".to_owned(),
                    artist: Some("SiM".to_owned()),
                    album: None,
                }
            }
        );
    }

    #[test]
    fn parses_artist_music_by() {
        assert_eq!(
            command("Can you play some music by Soda Stereo?"),
            Command::PlayArtist {
                query: "Soda Stereo".to_owned()
            }
        );
    }

    #[test]
    fn parses_artist_music() {
        assert_eq!(
            command("Put on some music from Juanes"),
            Command::PlayArtist {
                query: "Juanes".to_owned()
            }
        );
    }

    #[test]
    fn parses_play_some_entity() {
        assert_eq!(
            command("Can you play some Gustavo Cerati for me?"),
            Command::PlayTrack {
                query: TrackQuery {
                    title: "Gustavo Cerati".to_owned(),
                    artist: None,
                    album: None,
                }
            }
        );
        assert_eq!(
            command("Can you play some Without Me by Eminem?"),
            Command::PlayTrack {
                query: TrackQuery {
                    title: "Without Me".to_owned(),
                    artist: Some("Eminem".to_owned()),
                    album: None,
                }
            }
        );
    }

    #[test]
    fn parses_bare_some_entity() {
        assert_eq!(
            command("Can you please some Gustavo Serati please?"),
            Command::PlayTrack {
                query: TrackQuery {
                    title: "Gustavo Serati".to_owned(),
                    artist: None,
                    album: None,
                }
            }
        );
    }

    #[test]
    fn parses_album() {
        assert_eq!(
            command("Play the album Random Access Memories"),
            Command::PlayAlbum {
                query: "Random Access Memories".to_owned()
            }
        );
    }

    #[test]
    fn parses_queue_add() {
        assert_eq!(
            command("Add La Camisa Negra to the queue"),
            Command::QueueTrack {
                query: TrackQuery {
                    title: "La Camisa Negra".to_owned(),
                    artist: None,
                    album: None,
                }
            }
        );
    }

    #[test]
    fn parses_transport() {
        assert_eq!(command("Skip this song"), Command::Next);
        assert_eq!(command("previous"), Command::Previous);
        assert_eq!(command("stop"), Command::Pause);
        assert_eq!(command("play"), Command::Resume);
    }

    #[test]
    fn parses_volume() {
        assert_eq!(
            command("Turn the volume down a little"),
            Command::AdjustVolume { delta: -10 }
        );
        assert_eq!(
            command("set volume to 40"),
            Command::SetVolume { percent: 40 }
        );
        assert_eq!(command("Mute"), Command::Mute);
        assert_eq!(command("Unmute"), Command::Unmute);
    }

    #[test]
    fn parses_tts_control_without_stealing_stop() {
        assert_eq!(
            command("Disable your voice"),
            Command::SetTts { enabled: false }
        );
        assert_eq!(
            command("Turn your voice back on"),
            Command::SetTts { enabled: true }
        );
        assert_eq!(command("stop talking"), Command::SetTts { enabled: false });
        assert_eq!(command("stop"), Command::Pause);
        assert_eq!(command("mute yourself"), Command::SetTts { enabled: false });
        assert_eq!(command("mute"), Command::Mute);
    }

    #[test]
    fn parses_state_and_queue_commands() {
        assert_eq!(
            command("What song is playing right now?"),
            Command::NowPlaying
        );
        assert_eq!(command("clear the queue"), Command::ClearQueue);
        assert_eq!(command("Move playback here"), Command::TransferHere);
        assert_eq!(command("Move play back here"), Command::TransferHere);
        assert_eq!(command("Bring playback here"), Command::TransferHere);
    }

    #[test]
    fn parses_playlist_and_liked_songs() {
        assert_eq!(
            command("Play my playlist Coding"),
            Command::PlayPlaylist {
                query: "Coding".to_owned(),
                personal: true
            }
        );
        assert_eq!(command("play my liked songs"), Command::PlayLikedSongs);
    }

    #[test]
    fn parses_seek() {
        assert_eq!(
            command("seek to 1:30"),
            Command::Seek {
                position_ms: 90_000
            }
        );
        assert_eq!(
            command("go back 10 seconds"),
            Command::SeekRelative { delta_ms: -10_000 }
        );
        assert_eq!(command("go back"), Command::Previous);
    }

    #[test]
    fn parses_shuffle_repeat_and_like() {
        assert_eq!(command("shuffle off"), Command::Shuffle { on: false });
        assert_eq!(
            command("repeat album"),
            Command::Repeat {
                mode: RepeatMode::Album
            }
        );
        assert_eq!(command("like this"), Command::Like);
    }

    #[test]
    fn strips_wake_word_and_filler() {
        assert_eq!(
            command("Hey, real quick, please play The Rumbling by SiM"),
            Command::PlayTrack {
                query: TrackQuery {
                    title: "The Rumbling".to_owned(),
                    artist: Some("SiM".to_owned()),
                    album: None,
                }
            }
        );
    }

    #[test]
    fn strips_misheard_wake_word_and_filler() {
        assert_eq!(
            command("quick can you play without me"),
            Command::PlayTrack {
                query: TrackQuery {
                    title: "without me".to_owned(),
                    artist: None,
                    album: None,
                }
            }
        );
        assert_eq!(
            command("Here real quick, can you play without me?"),
            Command::PlayTrack {
                query: TrackQuery {
                    title: "without me".to_owned(),
                    artist: None,
                    album: None,
                }
            }
        );
    }

    #[test]
    fn strips_wake_word_with_period() {
        assert_eq!(command("Hey, real quick. Pause."), Command::Pause);
    }

    #[test]
    fn bare_music_request_asks_for_clarification() {
        assert!(matches!(
            command("play some music"),
            Command::Clarify { .. }
        ));
    }

    #[test]
    fn unknown_text_stays_unknown() {
        assert!(matches!(command("do the thing"), Command::Unknown { .. }));
    }
}
