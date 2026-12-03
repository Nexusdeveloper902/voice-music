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

        // "play it from the beginning" must not be read as a track by an
        // artist called "the beginning".
        if p.restart.is_match(text) {
            return result(Command::Seek { position_ms: 0 }, 0.94);
        }

        // "my main playlist", "mi playlist principal", "the 14 hour playlist"
        // all mean the user's Music playlist. Check before generic track/artist
        // parsing so "play my music" does not become a track called "my music".
        if is_main_playlist_request(text) {
            return result(
                Command::PlayPlaylist {
                    query: "Musica".to_owned(),
                    personal: true,
                },
                0.86,
            );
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
            return play_track_or_artist(
                caps[1].trim().to_owned(),
                Some(caps[2].trim().to_owned()),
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
        if let Some(caps) = p.best_of.captures(text) {
            return result(
                Command::PlayArtist {
                    query: caps[1].trim().to_owned(),
                },
                0.90,
            );
        }
        if let Some(caps) = p.generic_by.captures(text) {
            return result(
                Command::PlayArtist {
                    query: caps[1].trim().to_owned(),
                },
                0.90,
            );
        }
        if let Some(caps) = p.play_some_entity.captures(text) {
            return play_track_or_artist(
                caps[1].trim().to_owned(),
                caps.get(2).map(|m| m.as_str().trim().to_owned()),
                0.88,
            );
        }
        if let Some(caps) = p.play_by.captures(text) {
            return play_track_or_artist(
                caps[1].trim().to_owned(),
                Some(caps[2].trim().to_owned()),
                0.90,
            );
        }
        if let Some(caps) = p.some_entity.captures(text) {
            return play_track_or_artist(caps[1].trim().to_owned(), None, 0.55);
        }
        if let Some(caps) = p.play_song.captures(text) {
            return play_track_or_artist(caps[1].trim().to_owned(), None, 0.82);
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
        if let Some(caps) = p.play_playlist_named.captures(text) {
            let query = caps[1].trim();
            if !query.is_empty() {
                return result(
                    Command::PlayPlaylist {
                        query: query.to_owned(),
                        personal: true,
                    },
                    0.88,
                );
            }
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

        if p.sleep.is_match(text) {
            return result(Command::Sleep, 0.99);
        }
        if p.wake.is_match(text) {
            return result(Command::Wake, 0.99);
        }
        if p.stop.is_match(text) {
            return result(Command::Stop, 0.99);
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
        if p.volume_adjust.is_match(text) {
            let down =
                lower.contains("down") || lower.contains("quieter") || lower.contains("decrease");
            let delta = if down { -10 } else { 10 };
            return result(Command::AdjustVolume { delta }, 0.94);
        }
        if p.mute.is_match(text) {
            return result(Command::Mute, 0.97);
        }
        if p.unmute.is_match(text) {
            return result(Command::Unmute, 0.97);
        }

        if p.shuffle.is_match(text) {
            let on = !(lower.contains("off") || lower.contains("disable"));
            return result(Command::Shuffle { on }, 0.92);
        }
        if p.repeat.is_match(text) {
            let mode = if lower.contains("off") {
                RepeatMode::Off
            } else if lower.contains("album") {
                RepeatMode::Album
            } else {
                RepeatMode::Track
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
            return play_track_or_artist(caps[1].trim().to_owned(), None, 0.65);
        }

        result(
            Command::Unknown {
                text: text.to_owned(),
            },
            0.0,
        )
    }
}

/// A filler noun carries no title: "play something by X" means X's catalog.
fn is_generic_entity(title: &str) -> bool {
    let mut text = title.trim().to_ascii_lowercase();
    loop {
        let next = ["some ", "a ", "an ", "the ", "any ", "more ", "una ", "un "]
            .iter()
            .find_map(|prefix| text.strip_prefix(prefix).map(str::to_owned));
        match next {
            Some(stripped) => text = stripped,
            None => break,
        }
    }
    let text = text
        .strip_suffix(" else")
        .unwrap_or(text.as_str())
        .trim_end_matches('s');
    matches!(
        text,
        "something"
            | "anything"
            | "music"
            | "song"
            | "track"
            | "tune"
            | "stuff"
            | "whatever"
            | "algo"
            | "música"
            | "musica"
            | "cualquier cosa"
            | "canción"
            | "cancion"
    )
}

/// "algo de X" / "una canción de X" is an artist request; "Sobredosis de TV"
/// is a title, so only a generic prefix triggers the split.
fn generic_de_artist(title: &str) -> Option<&str> {
    let lower = title.to_ascii_lowercase();
    let (index, _) = lower.match_indices(" de ").last()?;
    let before = title[..index].trim();
    let after = title[index + 4..].trim();
    if after.is_empty() || !is_generic_entity(before) {
        return None;
    }
    Some(after)
}

fn play_track_or_artist(title: String, artist: Option<String>, confidence: f32) -> ParseResult {
    if let Some(artist) = generic_de_artist(&title) {
        return result(
            Command::PlayArtist {
                query: artist.to_owned(),
            },
            confidence,
        );
    }
    if is_generic_entity(&title) {
        return match artist {
            Some(artist) => result(Command::PlayArtist { query: artist }, confidence),
            None => result(
                Command::Clarify {
                    question: "What would you like to play?".to_owned(),
                    options: Vec::new(),
                },
                0.45,
            ),
        };
    }
    result(
        Command::PlayTrack {
            query: TrackQuery {
                title,
                artist,
                album: None,
            },
        },
        confidence,
    )
}

fn result(command: Command, confidence: f32) -> ParseResult {
    ParseResult {
        command,
        confidence,
    }
}

fn clean(input: &str) -> String {
    let mut text = input
        .replace('’', "'")
        .replace('‘', "'")
        .replace('“', "\"")
        .replace('”', "\"")
        .trim()
        .trim_start_matches(['¿', '¡'])
        .trim_end_matches(['.', '!', '?', ';'])
        .trim()
        .to_owned();
    // Whisper sometimes wraps an otherwise valid command in quotes.
    text = text
        .trim_matches(|c| matches!(c, '"' | '\'' | '`'))
        .trim()
        .to_owned();

    // Whisper can emit a false start before the command ("Play... Play some
    // Cerati"). Flatten ellipses and collapse repeated leading "play" tokens.
    text = text.replace("...", " ").replace('…', " ");
    text = text.split_whitespace().collect::<Vec<_>>().join(" ");
    loop {
        let lower = text.to_ascii_lowercase();
        let Some(rest) = lower.strip_prefix("play") else {
            break;
        };
        let junk = rest.trim_start_matches(|ch: char| {
            ch.is_whitespace() || matches!(ch, '.' | ',' | '!' | '?' | ';' | '-')
        });
        if !junk.starts_with("play") {
            break;
        }
        text = text[text.len() - junk.len()..].to_owned();
    }

    // Drop conversational fillers ("okay,", "so", "um") before the command.
    const FILLERS: [&str; 8] = ["okay", "ok", "alright", "hey", "so", "um", "uh", "well"];
    loop {
        let lower = text.to_ascii_lowercase();
        let mut stripped = false;
        for filler in FILLERS {
            if lower == filler {
                text.clear();
                stripped = true;
                break;
            }
            if let Some(rest) = lower.strip_prefix(filler) {
                if rest.is_empty() || rest.starts_with(|ch: char| !ch.is_alphanumeric()) {
                    let original = &text[filler.len()..];
                    text = original
                        .trim_start_matches(|ch: char| !ch.is_alphanumeric())
                        .to_owned();
                    stripped = true;
                    break;
                }
            }
        }
        if !stripped {
            break;
        }
    }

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
            "i wanna ",
            "i'd like to ",
            "i would like to ",
            "let me ",
            "let's ",
            "lets ",
            "maybe ",
            "how about ",
            "what about ",
            "assistant ",
            "kindly ",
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

    // Turn request phrasings into the imperative the patterns understand.
    for (from, to) in [
        ("listen to ", "play "),
        ("hear ", "play "),
        ("play me ", "play "),
        ("throw on ", "put on "),
        ("spin ", "play "),
        ("play us ", "play "),
        ("i'm in the mood for ", "play "),
        ("i am in the mood for ", "play "),
        ("i'd love to hear ", "play "),
    ] {
        let lower = text.to_ascii_lowercase();
        if lower.starts_with(from) {
            let original = text[from.len()..].to_owned();
            text = format!("{to}{original}");
        }
    }

    // Whisper occasionally merges "play some" into one token ("playzom").
    // Normalise it before the play patterns run.
    let lower = text.to_ascii_lowercase();
    for bad in [
        "playzom", "playzome", "playsom", "playsum", "playzoom", "playsam", "play som", "play sum",
    ] {
        if let Some(rest) = lower.strip_prefix(bad) {
            if rest.is_empty() || rest.starts_with(|c: char| !c.is_alphanumeric()) {
                let original = &text[bad.len()..];
                text = format!("play some{original}");
                break;
            }
        }
    }

    // Whisper sometimes glues the verb to the first word ("playcrimen",
    // "playsoda"). Split it unless the token is a real "play..." word.
    let lower = text.to_ascii_lowercase();
    if let Some(rest) = lower.strip_prefix("play") {
        const KEEP: [&str; 9] = [
            "list", "lists", "ing", "ed", "er", "ers", "back", "off", "on",
        ];
        let glued = rest.starts_with(|c: char| c.is_alphabetic())
            && !KEEP.iter().any(|prefix| rest.starts_with(prefix));
        if glued {
            text = format!("play {}", &text[4..]);
        }
    }

    loop {
        let lower = text.to_ascii_lowercase();
        let suffix = [
            " please",
            " for me",
            " for us",
            " por favor",
            " porfavor",
            " porfa",
            " gracias",
            " thank you",
            " thanks",
        ]
        .into_iter()
        .find(|suffix| lower.ends_with(suffix));
        let Some(suffix) = suffix else {
            break;
        };
        text = text[..text.len() - suffix.len()].trim().to_owned();
    }

    // Drop device/app qualifiers and "right now" when a real command precedes
    // them. Keep "play on the PC" intact; it is a transfer command.
    loop {
        let lower = text.to_ascii_lowercase();
        let suffix = [
            " on spotify",
            " on the speaker",
            " on the speakers",
            " on the stereo",
            " on the pc",
            " on the computer",
            " right now",
        ]
        .into_iter()
        .find(|suffix| lower.ends_with(suffix));
        let Some(suffix) = suffix else {
            break;
        };
        let candidate = text[..text.len() - suffix.len()].trim();
        if candidate.is_empty()
            || candidate.eq_ignore_ascii_case("play")
            || candidate.eq_ignore_ascii_case("put on")
        {
            break;
        }
        text = candidate.to_owned();
    }
    let text = spanish_to_english(&text);
    text.trim_end_matches([',', '.', '!', '?', ';'])
        .trim()
        .to_owned()
}

/// Map common Spanish commands onto the English patterns. Entity text is
/// preserved; only command words and links are translated.
fn spanish_to_english(text: &str) -> String {
    let lower = text.to_ascii_lowercase();
    let exact = [
        ("pausa", "pause"),
        ("pauso", "pause"),
        ("paus", "pause"),
        ("pausar", "pause"),
        ("pausate", "pause"),
        ("pauso la canción", "pause"),
        ("pauso la cancion", "pause"),
        ("puedes pausar", "pause"),
        ("parar", "stop"),
        ("para", "stop"),
        ("detener", "stop"),
        ("puedes parar", "stop"),
        ("puedes detener", "stop"),
        ("puedes parar la música", "stop"),
        ("puedes parar la musica", "stop"),
        ("puedes detener la música", "stop"),
        ("puedes detener la musica", "stop"),
        ("puedes parar la canción", "stop"),
        ("puedes parar la cancion", "stop"),
        ("puedes detener la canción", "stop"),
        ("puedes detener la cancion", "stop"),
        ("puedes despegar la música", "stop"),
        ("puedes despegar la musica", "stop"),
        ("puedes cerrar la música", "stop"),
        ("puedes cerrar la musica", "stop"),
        ("puedes apagar la música", "stop"),
        ("puedes apagar la musica", "stop"),
        ("puedes cortar la música", "stop"),
        ("puedes cortar la musica", "stop"),
        ("puedes terminar la música", "stop"),
        ("puedes terminar la musica", "stop"),
        ("despegar la música", "stop"),
        ("despegar la musica", "stop"),
        ("cerrar la música", "stop"),
        ("cerrar la musica", "stop"),
        ("cierra la música", "stop"),
        ("cierra la musica", "stop"),
        ("parar la música", "stop"),
        ("parar la musica", "stop"),
        ("parar la canción", "stop"),
        ("parar la cancion", "stop"),
        ("quita la música", "stop"),
        ("quita la musica", "stop"),
        ("para la música", "stop"),
        ("para la musica", "stop"),
        ("apaga la música", "stop"),
        ("apaga la musica", "stop"),
        ("detén la música", "stop"),
        ("deten la musica", "stop"),
        ("detener la música", "stop"),
        ("detener la musica", "stop"),
        ("corta la música", "stop"),
        ("corta la musica", "stop"),
        ("termina la música", "stop"),
        ("termina la musica", "stop"),
        ("pausa la música", "pause"),
        ("pausa la musica", "pause"),
        ("pausa esa canción", "pause"),
        ("pausa esa cancion", "pause"),
        ("pausa esta canción", "pause"),
        ("pausa esta cancion", "pause"),
        ("detente", "pause"),
        ("jugar", "resume"),
        ("juega", "resume"),
        ("reanuda", "resume"),
        ("reanuda la canción", "resume"),
        ("reanuda la cancion", "resume"),
        ("continúa", "resume"),
        ("continua", "resume"),
        ("continúa la canción", "resume"),
        ("continua la cancion", "resume"),
        ("sigue", "resume"),
        ("sigue la canción", "resume"),
        ("sigue la cancion", "resume"),
        ("dale", "resume"),
        ("siguiente", "next"),
        ("próxima", "next"),
        ("proxima", "next"),
        ("siguiente canción", "next"),
        ("próxima canción", "next"),
        ("proxima cancion", "next"),
        ("siguiente cancion", "next"),
        ("pasa la canción", "next"),
        ("pasa la cancion", "next"),
        ("salta esa canción", "next"),
        ("salta esa cancion", "next"),
        ("salta esta canción", "next"),
        ("salta esta cancion", "next"),
        ("pasa esa canción", "next"),
        ("pasa esa cancion", "next"),
        ("pasa esta canción", "next"),
        ("pasa esta cancion", "next"),
        ("anterior", "previous"),
        ("atrás", "previous"),
        ("atras", "previous"),
        ("canción previa", "previous"),
        ("cancion previa", "previous"),
        ("canción anterior", "previous"),
        ("cancion anterior", "previous"),
        ("regresa", "previous"),
        ("silencia", "mute"),
        ("silenciar", "mute"),
        ("quita el sonido", "mute"),
        ("activa el sonido", "unmute"),
        ("un mute", "unmute"),
        ("sube el volumen", "volume up"),
        ("sube la música", "volume up"),
        ("sube la musica", "volume up"),
        ("más alto", "volume up"),
        ("mas alto", "volume up"),
        ("baja el volumen", "volume down"),
        ("baja la música", "volume down"),
        ("baja la musica", "volume down"),
        ("más bajo", "volume down"),
        ("mas bajo", "volume down"),
        ("qué está sonando", "what's playing"),
        ("que esta sonando", "what's playing"),
        ("qué canción es esta", "what's playing"),
        ("que cancion es esta", "what's playing"),
        ("qué es esta canción", "what's playing"),
        ("que es esta cancion", "what's playing"),
        ("quién canta esto", "what's playing"),
        ("quien canta esto", "what's playing"),
        ("desde el principio", "from the beginning"),
        ("reinicia", "restart"),
        ("reiniciar", "restart"),
        ("aleatorio", "shuffle"),
        ("repite", "repeat"),
        ("repetir", "repeat"),
        ("me gusta", "like this"),
        ("no me gusta", "dislike this"),
        ("limpia la cola", "clear the queue"),
        ("vacía la cola", "clear the queue"),
        ("vacia la cola", "clear the queue"),
        ("pásalo aquí", "move playback here"),
        ("pasalo aqui", "move playback here"),
        ("pásala aquí", "move playback here"),
        ("pasala aqui", "move playback here"),
        ("muévelo aquí", "move playback here"),
        ("muevelo aqui", "move playback here"),
        ("apaga tu voz", "disable your voice"),
        ("desactiva tu voz", "disable your voice"),
        ("enciende tu voz", "enable your voice"),
        ("activa tu voz", "enable your voice"),
    ];
    for (spanish, english) in exact {
        if lower == spanish {
            return english.to_owned();
        }
    }
    let prefixes = [
        ("puedo jugar ", "play "),
        ("puedo tocar ", "play "),
        ("puedo poner ", "play "),
        ("puedo reproducir ", "play "),
        ("puedo escuchar ", "play "),
        ("puedo oír ", "play "),
        ("puedo oir ", "play "),
        ("podrías poner ", "play "),
        ("podrias poner ", "play "),
        ("podrías tocar ", "play "),
        ("podrias tocar ", "play "),
        ("puedes jugar ", "play "),
        ("quiero jugar ", "play "),
        ("jugar ", "play "),
        ("juega ", "play "),
        ("puedes reproducir ", "play "),
        ("puedes tocar ", "play "),
        ("puedes poner ", "play "),
        ("me puedes poner ", "play "),
        ("me puedes tocar ", "play "),
        ("quiero que pongas ", "play "),
        ("me pones a ", "play "),
        ("me pones ", "play "),
        ("toca ", "play "),
        ("tocar ", "play "),
        ("ponme a ", "play "),
        ("ponme ", "play "),
        ("pon a ", "play "),
        ("pon ", "play "),
        ("reproduce ", "play "),
        ("quiero escuchar ", "play "),
        ("quiero oír ", "play "),
        ("quiero oir ", "play "),
        ("escucha ", "play "),
        ("escuchar ", "play "),
    ];
    // Spanish queue adds need both the verb and the trailing "a la cola".
    for (prefix, english) in [("agrega ", "add "), ("añade ", "add "), ("anade ", "add ")] {
        if lower.starts_with(prefix) {
            let rest = &text[prefix.len()..];
            let rest = rest
                .replace(" a la cola", " to the queue")
                .replace(" al queue", " to the queue")
                .replace(" a la lista", " to the playlist");
            return spanish_to_english(&format!("{english}{rest}"));
        }
    }

    for (spanish, english) in prefixes {
        if lower.starts_with(spanish) {
            let translated = format!("{english}{}", &text[spanish.len()..]);
            return spanish_to_english(&translated);
        }
    }
    text.to_owned()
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
    generic_by: Regex,
    best_of: Regex,
    play_by: Regex,
    play_artist: Regex,
    play_playlist: Regex,
    play_playlist_named: Regex,
    play_liked: Regex,
    queue_add_to: Regex,
    queue_bare: Regex,
    queue_next: Regex,
    pause: Regex,
    stop: Regex,
    sleep: Regex,
    wake: Regex,
    resume: Regex,
    next: Regex,
    previous: Regex,
    restart: Regex,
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
                r"^(?:(?:(?i:disable|turn off|mute|silence|stop) (?:(?i:your|the) )?(?:(?i:voice|tts|speaking|talking)))|(?:(?i:turn|switch) (?:(?i:your|the) )?(?:(?i:voice|tts)) (?i:off))|(?i:mute yourself)|(?i:be quiet)|(?i:don'?t (?:talk|speak))|(?i:stop talking)|(?i:shut up)|(?i:voice off))$",
            ),
            tts_on: r(
                r"^(?:(?:(?i:enable|re-?enable|turn on|unmute|restore) (?:(?i:your|the) )?(?:(?i:voice|tts|speaking|talking)))|(?:(?i:turn|switch) (?:(?i:your|the) )?(?:(?i:voice|tts)) (?i:on))|(?:(?i:turn) (?:(?i:your|the) )?(?:(?i:voice|tts)) (?i:back) (?i:on))|(?i:unmute yourself)|(?i:you can talk again)|(?i:start talking)|(?i:speak again)|(?i:voice on))$",
            ),
            play_album_by: r(
                r"^(?i:play )?(?:(?i:the|el) )?(?:(?i:album)|(?i:álbum)) (.+?) (?:(?i:by)|(?i:from)) (.+)$",
            ),
            play_album: r(r"^(?i:play )?(?:(?i:the|el) )?(?:(?i:album)|(?i:álbum)) (.+)$"),
            play_song_by: r(
                r"^(?i:play )?(?:(?i:the|la) )?(?:(?i:track)|(?i:song)|(?i:canción)|(?i:cancion)) (.+?) (?:(?i:by)|(?i:from)) (.+)$",
            ),
            play_song: r(
                r"^(?i:play )?(?:(?i:the|la) )?(?:(?i:track)|(?i:song)|(?i:canción)|(?i:cancion)) (.+)$",
            ),
            play_some_entity: r(
                r"^(?:(?i:play)|(?i:put on)) (?i:some) (.+?)(?: (?:(?i:by)|(?i:from)) (.+))?$",
            ),
            some_entity: r(r"^(?i:some) (.+)$"),
            generic_by: r(
                r"^(?:(?i:something)|(?i:anything)|(?:(?i:some) )?(?:(?i:music)|(?i:songs?)|(?i:tracks?)|(?i:tunes?)|(?i:stuff))) (?:(?i:by)|(?i:from)) (.+)$",
            ),
            best_of: r(
                r"^(?:(?i:play)|(?i:put on)) (?:(?i:the) )?(?:(?i:best of)|(?i:greatest hits of)|(?i:best from)) (.+)$",
            ),
            play_by: r(r"^(?:(?i:play)|(?i:put on)) (.+?) (?:(?i:by)|(?i:from)) (.+)$"),
            play_artist: r(
                r"^(?:(?:(?i:play)|(?i:put on)) )?(?:(?i:some) )?(?i:music) (?:(?i:from)|(?i:by)) (.+)$",
            ),
            play_playlist: r(
                r"^(?i:play )?(?:(?i:my|the|mi|la) )?(?:(?i:playlist)|(?i:lista)) (.+)$",
            ),
            play_playlist_named: r(
                r"^(?i:play )?(?:(?i:my|mi) )?(.+?) (?:(?i:playlist)|(?i:lista))$",
            ),
            play_liked: r(
                r"^(?i:play )?(?:(?i:my|the) )?(?:(?i:liked) (?i:songs|music)|(?i:favorites?)|(?i:favourites?)|(?:(?i:saved) (?i:songs))|(?i:library))$",
            ),
            queue_add_to: r(
                r"^(?:(?i:add)|(?i:put)) (.+?) (?:(?i:to)|(?i:in)) (?:(?i:the) )?(?:(?i:queue)|(?i:playlist)|(?i:cue)|(?i:cube))$",
            ),
            queue_bare: r(r"^(?:(?i:queue up)|(?i:queue)) (.+)$"),
            queue_next: r(r"^(?i:play) (.+?) (?i:next)$"),
            pause: r(
                r"^(?i:pause)(?: (?:(?:(?i:the|this|that)) )?(?:(?i:music)|(?i:playback)|(?i:song)|(?i:track)|(?i:audio)|(?i:one)|(?i:it)))?$",
            ),
            stop: r(
                r"^(?:(?i:stop)(?: (?:(?:(?i:the|this|that)) )?(?:(?i:music)|(?i:playback)|(?i:song)|(?i:track)|(?i:audio)|(?i:one)|(?i:it)|(?i:playing)))?|(?:(?i:turn) (?:(?i:the) )?(?i:music) (?i:off))|(?:(?i:turn) (?:(?i:off) )?(?i:the) (?i:music))|(?:(?i:cut|kill|end) (?:(?i:the) )?(?i:music))|(?:(?i:shut) (?:(?i:the) )?(?i:music) (?i:off)))$",
            ),
            sleep: r(
                r"^(?:(?i:go) (?i:to) (?i:sleep)|(?i:sleep)|(?i:sleep mode)|(?i:good ?night)|(?i:goodnight)|(?i:night)|(?:(?i:turn) (?i:off) (?:(?i:the) )?(?:(?i:screen|display)))|(?:(?i:screen|display) (?i:off))|(?i:duerme)|(?i:a dormir)|(?i:buenas noches)|(?:(?i:apaga) (?:(?i:la) )?(?i:pantalla)))$",
            ),
            wake: r(
                r"^(?:(?i:wake)(?: (?i:up))?|(?i:good ?morning)|(?i:morning)|(?:(?i:turn) (?i:on) (?:(?i:the) )?(?:(?i:screen|display)))|(?:(?i:screen|display) (?i:on))|(?i:despierta)|(?i:despiértate)|(?i:buenos dias)|(?i:buenos días)|(?:(?i:enciende) (?:(?i:la) )?(?i:pantalla)))$",
            ),
            resume: r(
                r"^(?:(?:(?i:resume)|(?i:continue)|(?i:unpause))(?: (?:(?i:the) )?(?:(?i:song)|(?i:music)|(?i:playback)|(?i:track)|(?i:it)))?|(?i:play)|(?:(?i:start) (?:(?i:playing)|(?:(?i:the) )?(?i:music)))|(?:(?i:play) (?:(?i:it)|(?i:that)) (?i:again))|(?i:replay)|(?:(?i:keep) (?:(?i:playing)|(?i:music)))|(?:(?i:carry) (?i:on))|(?:(?i:go) (?i:on)))$",
            ),
            next: r(
                r"^(?:(?:(?i:next)|(?i:skip))(?: (?:(?i:this|that)|(?:(?i:this|that) (?i:song))|(?:(?i:this|that) (?i:track))|(?:(?i:this|that) (?i:one))|(?:(?i:the) )?(?i:song)|(?:(?i:the) )?(?i:track)|(?i:one)|(?i:it)))?|(?:(?i:play) (?:(?i:another)|(?:(?i:the) )?(?i:next)) (?:(?i:song)|(?i:track)|(?i:one)))|(?:(?i:play) (?i:something) (?i:else))|(?:(?i:skip) (?i:ahead))|(?:(?i:i'?m|i am) (?i:going) (?i:to) (?:(?i:go) (?i:to) )?(?:(?i:the) )?(?i:next) (?i:one)))$",
            ),
            previous: r(
                r"^(?:(?:(?i:previous)|(?i:last))(?: (?:(?i:song)|(?i:track)|(?i:one)))?|(?:(?i:go) (?i:back)(?: (?i:one))?)|(?:(?i:go) (?i:to) (?i:the) (?i:previous)(?: (?:(?i:song)|(?i:track)))?))$",
            ),
            restart: r(
                r"^(?:(?i:restart)(?: (?:(?i:the) )?(?:(?i:song)|(?i:track)|(?i:playback)|(?i:music)))?|(?:(?i:start) (?i:over))|(?:(?i:from) (?i:the) (?i:beginning))|(?:(?i:play) (?:(?i:it)|(?i:that)|(?:(?i:the) (?i:song))) (?i:from) (?i:the) (?i:beginning))|(?i:beginning))$",
            ),
            seek_time: r(
                r"^(?:(?:(?i:seek)|(?i:jump)|(?i:go)|(?i:start)|(?i:begin)) (?:(?:(?i:to)|(?i:at)) )?|(?i:from) )(\d{1,3}):([0-5]\d)$",
            ),
            seek_back: r(
                r"^(?:(?:(?i:go)|(?i:skip)) (?i:back)|(?i:rewind)|(?i:back)) (\d{1,3}) (?:(?i:seconds?)|(?i:secs?))$",
            ),
            seek_forward: r(
                r"^(?:(?:(?i:go)|(?i:skip)) (?:(?i:forward)|(?i:ahead))|(?i:forward)|(?i:ahead)) (\d{1,3}) (?:(?i:seconds?)|(?i:secs?))$",
            ),
            volume_set: r(
                r"^(?:(?:(?i:set)|(?i:turn)|(?i:change)) (?:(?i:the) )?(?:(?i:volume)|(?i:volumen)|(?i:vol)\.?) (?:(?:(?i:to)|(?i:at)) )?|(?:(?i:volume)|(?i:volumen)|(?i:vol)\.?) (?:(?:(?i:to)|(?i:at)) )?)(\d{1,3})(?: (?i:percent))?$",
            ),
            volume_adjust: r(
                r"^(?:(?:turn (?:it|the volume|the sound) |volume |sound )(up|down)|(?:a (?:little|bit) )?(louder|quieter)|(?:increase|decrease) (?:the )?(?:volume|sound)|make it (?:louder|quieter))(?: a (?:little|bit))?$",
            ),
            mute: r(
                r"^(?:(?i:mute)|(?i:silence))(?: (?:(?i:the) )?(?:(?i:music)|(?i:sound)|(?i:audio)|(?i:it)))?$",
            ),
            unmute: r(
                r"^(?:(?i:unmute)|(?:(?i:un)|(?i:on))[ -]?(?i:mute)|(?:(?i:turn) (?:(?i:the) )?(?i:sound) (?i:back) (?i:on))|(?:(?i:sound) (?i:on)))(?: (?:(?i:the) )?(?:(?i:music)|(?i:sound)|(?i:audio)|(?i:it)))?$",
            ),
            shuffle: r(
                r"^(?:(?i:shuffle)(?: (?:(?i:on)|(?i:off)))?|(?:(?i:turn) (?:(?i:on)|(?i:off)) (?i:shuffle))|(?:(?i:enable)|(?i:disable)) (?i:shuffle)|(?:(?i:shuffle) (?:(?i:the) )?(?:(?i:music)|(?i:queue))))$",
            ),
            repeat: r(
                r"^(?:(?i:repeat)|(?i:loop))(?: (?:(?:(?i:this) )|(?:(?i:the) ))?(?:(?i:song)|(?i:track)|(?i:album)|(?i:one)|(?i:off)|(?i:on)))?$",
            ),
            like: r(
                r"^(?:(?:(?i:i) )?(?:(?i:like)|(?i:love)) (?:(?i:this)|(?:(?i:this) (?i:song))|(?:(?i:this) (?i:track))|(?i:it))|(?:(?i:add) (?:(?i:this)|(?i:it)) (?i:to) (?:(?i:my) )?(?i:favorites?)))$",
            ),
            dislike: r(
                r"^(?:(?:(?i:i) )?(?:(?i:don'?t)|(?i:do not)) (?i:like) (?:(?i:this)|(?:(?i:this) (?i:song))|(?:(?i:this) (?i:track))|(?i:it))|(?:(?i:dislike)|(?i:hate)) (?:(?i:this)|(?:(?i:this) (?i:song))|(?:(?i:this) (?i:track))|(?i:it)))$",
            ),
            now_playing: r(
                r"^(?:(?:what(?:'s|s| is) (?:(?:playing)|(?:this)|(?:this song)|(?:the song)))|(?:what song (?:is (?:playing|this|it)|is it))|(?:now playing)|(?:who sings this))$",
            ),
            clear_queue: r(r"^(?:(?i:clear)|(?i:empty)) (?:(?i:the) )?(?i:queue)$"),
            transfer: r(
                r"^(?:(?:(?i:move)|(?i:bring)|(?i:transfer)) (?:(?:(?i:the|my) )?(?:(?i:playback)|(?i:play)|(?i:music)|(?i:sound)) )?(?:(?i:back) )?(?i:here)|(?:(?i:play) (?:(?:(?i:on) (?:(?i:the) )?(?i:pc))|(?i:here)|(?:(?i:on) (?i:this) (?:(?i:speaker)|(?i:device))))))$",
            ),
            play_some: r(r"^(?i:play) (?:(?i:some) )?(?i:music)$|^(?i:play) (?i:something)$"),
            play_generic: r(r"^(?:(?i:play)|(?i:put on)) (.+)$"),
        }
    }
}

fn normalize_alias(text: &str) -> String {
    let folded: String = text
        .to_lowercase()
        .chars()
        .map(|c| match c {
            'á' | 'à' | 'ä' | 'â' => 'a',
            'é' | 'è' | 'ë' | 'ê' => 'e',
            'í' | 'ì' | 'ï' | 'î' => 'i',
            'ó' | 'ò' | 'ö' | 'ô' => 'o',
            'ú' | 'ù' | 'ü' | 'û' => 'u',
            'ñ' => 'n',
            c if c.is_alphanumeric() || c.is_whitespace() => c,
            _ => ' ',
        })
        .collect();
    folded.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// The user's main playlist is literally named "Musica"; these are the ways
/// they naturally refer to it in English and Spanish.
fn is_main_playlist_request(text: &str) -> bool {
    let t = normalize_alias(text);
    let has_list = t.contains("playlist") || t.contains("lista") || t.ends_with(" list");
    let is_main = [
        "main",
        "principal",
        "14 hour",
        "14h",
        "long",
        "large",
        "big",
        "favorit",
        "my playlists",
        "mis playlists",
    ]
    .iter()
    .any(|word| t.contains(word));
    if has_list && is_main {
        return true;
    }
    matches!(
        t.as_str(),
        "play my music"
            | "my music"
            | "play mi musica"
            | "mi musica"
            | "reproduce mi musica"
            | "pon mi musica"
            | "toca mi musica"
            | "play my playlist"
            | "my playlist"
            | "play mi playlist"
            | "mi playlist"
            | "play my list"
            | "my list"
            | "play mi lista"
            | "mi lista"
            | "la de musica"
            | "play la de musica"
            | "the music playlist"
            | "play the music playlist"
            | "my music playlist"
            | "play my music playlist"
            | "la playlist de musica"
            | "play la playlist de musica"
            | "mi playlist de musica"
            | "play mi playlist de musica"
            | "play my playlist de musica"
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn command(input: &str) -> Command {
        Parser::parse(input).command
    }

    #[test]
    fn parses_false_start_and_ellipsis() {
        assert_eq!(
            command("Play... Play some Cerati, please."),
            Command::PlayTrack {
                query: TrackQuery {
                    title: "Cerati".to_owned(),
                    artist: None,
                    album: None,
                }
            }
        );
    }

    #[test]
    fn parses_ellipsis_before_some() {
        assert_eq!(
            command("Play… some Soda Stereo"),
            Command::PlayTrack {
                query: TrackQuery {
                    title: "Soda Stereo".to_owned(),
                    artist: None,
                    album: None,
                }
            }
        );
    }

    #[test]
    fn generic_requests_play_the_artist() {
        for input in [
            "play something by Soda Stereo",
            "play anything by Soda Stereo",
            "play some songs by Soda Stereo",
            "play a song by Soda Stereo",
            "play some tracks from Soda Stereo",
            "play something from Soda Stereo",
            "play music by Soda Stereo",
            "play some music from Soda Stereo",
            "can you play something by Soda Stereo",
            "okay, play something by Soda Stereo",
            "i want to hear something by Soda Stereo",
            "listen to something by Soda Stereo",
            "play me something by Soda Stereo",
            "put on something by Soda Stereo",
            "how about something by Soda Stereo",
            "how about music by Soda Stereo",
            "play the best of Soda Stereo",
            "play the greatest hits of Soda Stereo",
        ] {
            assert_eq!(
                command(input),
                Command::PlayArtist {
                    query: "Soda Stereo".to_owned()
                },
                "input: {input}"
            );
        }
    }

    #[test]
    fn put_on_some_artist_is_a_track_query() {
        // "put on some X" keeps X as the query; the catalog's known-artist
        // vocabulary decides whether X is an artist.
        assert_eq!(
            command("put on some Soda Stereo"),
            Command::PlayTrack {
                query: TrackQuery {
                    title: "Soda Stereo".to_owned(),
                    artist: None,
                    album: None,
                }
            }
        );
    }

    #[test]
    fn filler_prefix_does_not_swallow_transport_commands() {
        assert_eq!(command("how about next"), Command::Next);
    }

    #[test]
    fn bare_generic_by_is_an_artist() {
        assert_eq!(
            command("something by Soda Stereo"),
            Command::PlayArtist {
                query: "Soda Stereo".to_owned()
            }
        );
    }

    #[test]
    fn generic_requests_without_artist_ask_for_clarification() {
        for input in [
            "play something",
            "play anything",
            "play some music",
            "play music",
            "play a song",
            "put on something",
        ] {
            assert!(
                matches!(command(input), Command::Clarify { .. }),
                "input: {input} -> {:?}",
                command(input)
            );
        }
    }

    #[test]
    fn specific_titles_stay_tracks() {
        for (input, title, artist) in [
            ("play Without Me by Eminem", "Without Me", Some("Eminem")),
            (
                "play the song Without Me by Eminem",
                "Without Me",
                Some("Eminem"),
            ),
            (
                "play Somebody by Soda Stereo",
                "Somebody",
                Some("Soda Stereo"),
            ),
            (
                "play Something Just Like This by The Chainsmokers",
                "Something Just Like This",
                Some("The Chainsmokers"),
            ),
        ] {
            assert_eq!(
                command(input),
                Command::PlayTrack {
                    query: TrackQuery {
                        title: title.to_owned(),
                        artist: artist.map(str::to_owned),
                        album: None,
                    }
                },
                "input: {input}"
            );
        }
    }

    #[test]
    fn strips_conversational_fillers() {
        for input in [
            "okay, play some Cerati",
            "alright play some Cerati",
            "um, play some Cerati",
            "hey play some Cerati",
            "well play some Cerati",
            "maybe play some Cerati",
        ] {
            assert_eq!(
                command(input),
                Command::PlayTrack {
                    query: TrackQuery {
                        title: "Cerati".to_owned(),
                        artist: None,
                        album: None,
                    }
                },
                "input: {input}"
            );
        }
    }

    #[test]
    fn parses_transport_synonyms() {
        for input in ["pause the music", "pause that song", "pause this track"] {
            assert_eq!(command(input), Command::Pause, "input: {input}");
        }
        for input in [
            "stop",
            "stop the music",
            "stop music",
            "stop playback",
            "stop playing",
            "stop that song",
            "stop this track",
            "stop it",
            "turn off the music",
            "turn the music off",
            "cut the music",
            "kill the music",
            "end the music",
            "shut the music off",
            "para la música",
            "apaga la música",
            "detén la música",
            "termina la música",
            "¿Puedes parar la música por favor?",
            "puedes detener la música",
            "puedes parar la canción",
            "puedes despegar la música",
            "puedes cerrar la música",
            "cierra la música",
            "parar la música",
            "detener",
            "\"Turn off the music\"",
            "'stop'",
        ] {
            assert_eq!(command(input), Command::Stop, "input: {input}");
        }
        for input in [
            "unpause",
            "resume the song",
            "resume the music",
            "continue the song",
            "start playing",
            "start the music",
            "play it again",
            "play that again",
            "replay",
            "carry on",
            "go on",
        ] {
            assert_eq!(command(input), Command::Resume, "input: {input}");
        }
        for input in [
            "play another song",
            "play another track",
            "play the next song",
            "play the next track",
            "play something else",
            "skip this one",
            "skip that song",
            "skip that track",
            "skip that one",
            "skip the song",
            "skip it",
            "next one",
        ] {
            assert_eq!(command(input), Command::Next, "input: {input}");
        }
        for input in [
            "previous one",
            "last song",
            "go to the previous song",
            "go back one",
        ] {
            assert_eq!(command(input), Command::Previous, "input: {input}");
        }
    }

    #[test]
    fn parses_sleep_and_wake() {
        for input in [
            "go to sleep",
            "sleep",
            "sleep mode",
            "good night",
            "goodnight",
            "turn off the screen",
            "screen off",
            "display off",
            "duerme",
            "a dormir",
            "buenas noches",
            "apaga la pantalla",
        ] {
            assert_eq!(command(input), Command::Sleep, "input: {input}");
        }
        for input in [
            "wake",
            "wake up",
            "good morning",
            "turn on the screen",
            "screen on",
            "display on",
            "despierta",
            "despiértate",
            "buenos días",
            "enciende la pantalla",
        ] {
            assert_eq!(command(input), Command::Wake, "input: {input}");
        }
    }

    #[test]
    fn parses_seek_synonyms() {
        for input in [
            "restart",
            "restart the song",
            "start over",
            "from the beginning",
            "play it from the beginning",
        ] {
            assert_eq!(
                command(input),
                Command::Seek { position_ms: 0 },
                "input: {input}"
            );
        }
        for input in ["go to 1:30", "start at 1:30", "seek 1:30", "from 1:30"] {
            assert_eq!(
                command(input),
                Command::Seek {
                    position_ms: 90_000
                },
                "input: {input}"
            );
        }
        for input in ["rewind 10 seconds", "skip back 10 seconds", "back 10 secs"] {
            assert_eq!(
                command(input),
                Command::SeekRelative { delta_ms: -10_000 },
                "input: {input}"
            );
        }
        for input in ["skip ahead 30 seconds", "forward 30 seconds"] {
            assert_eq!(
                command(input),
                Command::SeekRelative { delta_ms: 30_000 },
                "input: {input}"
            );
        }
    }

    #[test]
    fn parses_volume_synonyms() {
        for input in [
            "turn it up",
            "turn the volume up",
            "turn the sound up",
            "volume up",
            "sound up",
            "louder",
            "a bit louder",
            "increase the volume",
            "make it louder",
        ] {
            assert_eq!(
                command(input),
                Command::AdjustVolume { delta: 10 },
                "input: {input}"
            );
        }
        for input in [
            "turn it down",
            "volume down",
            "quieter",
            "a little quieter",
            "decrease the volume",
            "make it quieter",
        ] {
            assert_eq!(
                command(input),
                Command::AdjustVolume { delta: -10 },
                "input: {input}"
            );
        }
        assert_eq!(command("volume at 50"), Command::SetVolume { percent: 50 });
    }

    #[test]
    fn parses_mute_shuffle_and_repeat_synonyms() {
        assert_eq!(command("mute the music"), Command::Mute);
        assert_eq!(command("silence the sound"), Command::Mute);
        assert_eq!(command("turn the sound back on"), Command::Unmute);
        assert_eq!(command("sound on"), Command::Unmute);
        assert_eq!(command("turn on shuffle"), Command::Shuffle { on: true });
        assert_eq!(command("disable shuffle"), Command::Shuffle { on: false });
        assert_eq!(
            command("repeat this song"),
            Command::Repeat {
                mode: RepeatMode::Track
            }
        );
        assert_eq!(
            command("loop the album"),
            Command::Repeat {
                mode: RepeatMode::Album
            }
        );
        assert_eq!(
            command("repeat off"),
            Command::Repeat {
                mode: RepeatMode::Off
            }
        );
    }

    #[test]
    fn parses_hil_asr_variants() {
        assert_eq!(command("On mute"), Command::Unmute);
        assert_eq!(
            command("Add the rumbling to the cube"),
            Command::QueueTrack {
                query: TrackQuery {
                    title: "the rumbling".to_owned(),
                    artist: None,
                    album: None,
                }
            }
        );
        assert_eq!(
            command("Play some music by Soda Studio"),
            Command::PlayArtist {
                query: "Soda Studio".to_owned()
            }
        );
    }

    #[test]
    fn parses_spanish_queue_add() {
        assert_eq!(
            command("Agrega The Rumbling a la cola"),
            Command::QueueTrack {
                query: TrackQuery {
                    title: "The Rumbling".to_owned(),
                    artist: None,
                    album: None,
                }
            }
        );
    }

    #[test]
    fn parses_state_queue_and_feedback_synonyms() {
        for input in [
            "what's this song",
            "whats this",
            "what song is it",
            "who sings this",
        ] {
            assert_eq!(command(input), Command::NowPlaying, "input: {input}");
        }
        for input in [
            "queue up Without Me",
            "add Without Me to queue",
            "put Without Me in the queue",
            "add Without Me to the cue",
        ] {
            assert_eq!(
                command(input),
                Command::QueueTrack {
                    query: TrackQuery {
                        title: "Without Me".to_owned(),
                        artist: None,
                        album: None,
                    }
                },
                "input: {input}"
            );
        }
        assert_eq!(command("empty the queue"), Command::ClearQueue);
        assert_eq!(command("i love this song"), Command::Like);
        assert_eq!(command("i don't like this"), Command::Dislike);
        assert_eq!(command("hate this track"), Command::Dislike);
        assert_eq!(command("bring the music here"), Command::TransferHere);
        assert_eq!(command("play here"), Command::TransferHere);
    }

    #[test]
    fn parses_main_playlist_aliases() {
        for input in [
            "play my main playlist",
            "can you play my main playlist",
            "play my main playlists",
            "play my playlist",
            "play my playlists",
            "play my music",
            "play my music playlist",
            "play the music playlist",
            "play the 14 hour playlist",
            "play my 14 hour playlist",
            "play my big playlist",
            "play my long playlist",
            "my main playlist",
            "mis playlists",
            "pon mi playlist principal",
            "reproduce mi música",
            "pon mi música",
            "la playlist de música",
            "play mi lista principal",
        ] {
            assert_eq!(
                command(input),
                Command::PlayPlaylist {
                    query: "Musica".to_owned(),
                    personal: true,
                },
                "input: {input}"
            );
        }
    }

    #[test]
    fn main_playlist_alias_does_not_hijack_named_playlists() {
        assert_eq!(
            command("play the playlist Coding"),
            Command::PlayPlaylist {
                query: "Coding".to_owned(),
                personal: true,
            }
        );
        assert_eq!(
            command("play my Coding playlist"),
            Command::PlayPlaylist {
                query: "Coding".to_owned(),
                personal: true,
            }
        );
        assert_eq!(
            command("play my playlist Music"),
            Command::PlayPlaylist {
                query: "Music".to_owned(),
                personal: true,
            }
        );
        assert_eq!(
            command("play the playlist Music"),
            Command::PlayPlaylist {
                query: "Music".to_owned(),
                personal: true,
            }
        );
        assert_eq!(
            command("play the music playlist"),
            Command::PlayPlaylist {
                query: "Musica".to_owned(),
                personal: true,
            }
        );
        assert!(!matches!(
            command("play music"),
            Command::PlayPlaylist { .. }
        ));
    }

    #[test]
    fn normalizes_play_some_merge() {
        for (input, title) in [
            ("Playzom Attack 77", "Attack 77"),
            ("playzome Soda Stereo", "Soda Stereo"),
            ("playsom Gustavo Cerati", "Gustavo Cerati"),
            ("play som Maná", "Maná"),
        ] {
            assert_eq!(
                command(input),
                Command::PlayTrack {
                    query: TrackQuery {
                        title: title.to_owned(),
                        artist: None,
                        album: None,
                    }
                },
                "input: {input}"
            );
        }
    }

    #[test]
    fn splits_play_glued_to_entity() {
        for (input, title) in [
            ("playcrimen", "crimen"),
            ("PlayCrimen", "Crimen"),
            ("playSoda Stereo", "Soda Stereo"),
        ] {
            assert_eq!(
                command(input),
                Command::PlayTrack {
                    query: TrackQuery {
                        title: title.to_owned(),
                        artist: None,
                        album: None,
                    }
                },
                "input: {input}"
            );
        }
        // Real "play..." words must stay intact.
        assert!(matches!(
            command("playlist Musica"),
            Command::PlayPlaylist { .. }
        ));
        assert!(matches!(
            command("playing music"),
            Command::Unknown { .. } | Command::PlayTrack { .. }
        ));
    }

    #[test]
    fn parses_playlist_and_library_synonyms() {
        for input in ["play the playlist Coding", "play my Coding playlist"] {
            assert_eq!(
                command(input),
                Command::PlayPlaylist {
                    query: "Coding".to_owned(),
                    personal: true,
                },
                "input: {input}"
            );
        }
        for input in [
            "play favorites",
            "play my favorites",
            "play my saved songs",
            "play my library",
        ] {
            assert_eq!(command(input), Command::PlayLikedSongs, "input: {input}");
        }
    }

    #[test]
    fn cleans_device_qualifiers_and_curly_quotes() {
        for input in [
            "play Soda Stereo on Spotify",
            "play Soda Stereo right now",
            "play us Soda Stereo",
            "i'm in the mood for Soda Stereo",
        ] {
            assert_eq!(
                command(input),
                Command::PlayTrack {
                    query: TrackQuery {
                        title: "Soda Stereo".to_owned(),
                        artist: None,
                        album: None,
                    }
                },
                "input: {input}"
            );
        }
        assert_eq!(command("play on the pc"), Command::TransferHere);
        assert_eq!(command("what’s this song"), Command::NowPlaying);
    }

    #[test]
    fn parses_spanish_commands() {
        for input in ["pausa", "pausate", "detente"] {
            assert_eq!(command(input), Command::Pause, "input: {input}");
        }
        for input in ["reanuda", "continua", "continúa", "sigue"] {
            assert_eq!(command(input), Command::Resume, "input: {input}");
        }
        assert_eq!(command("siguiente"), Command::Next);
        assert_eq!(command("siguiente canción"), Command::Next);
        assert_eq!(command("anterior"), Command::Previous);
        assert_eq!(command("canción anterior"), Command::Previous);
        assert_eq!(
            command("sube el volumen"),
            Command::AdjustVolume { delta: 10 }
        );
        assert_eq!(command("más alto"), Command::AdjustVolume { delta: 10 });
        assert_eq!(
            command("baja el volumen"),
            Command::AdjustVolume { delta: -10 }
        );
        assert_eq!(command("más bajo"), Command::AdjustVolume { delta: -10 });
        assert_eq!(command("qué está sonando"), Command::NowPlaying);
        assert_eq!(
            command("desde el principio"),
            Command::Seek { position_ms: 0 }
        );
        assert_eq!(command("silencia"), Command::Mute);
        assert_eq!(command("me gusta"), Command::Like);
        assert_eq!(command("no me gusta"), Command::Dislike);
        assert_eq!(command("limpia la cola"), Command::ClearQueue);
        assert_eq!(command("apaga tu voz"), Command::SetTts { enabled: false });
        assert_eq!(
            command("enciende tu voz"),
            Command::SetTts { enabled: true }
        );
    }

    #[test]
    fn parses_spanish_play_requests() {
        for input in [
            "ponme crimen",
            "pon crimen",
            "reproduce crimen",
            "quiero escuchar crimen",
            "ponme la canción crimen",
        ] {
            assert_eq!(
                command(input),
                Command::PlayTrack {
                    query: TrackQuery {
                        title: "crimen".to_owned(),
                        artist: None,
                        album: None,
                    }
                },
                "input: {input}"
            );
        }
        // "de" stays part of the title here; the catalog splits it only when
        // the suffix is a known artist.
        assert_eq!(
            command("reproduce crimen de cerati"),
            Command::PlayTrack {
                query: TrackQuery {
                    title: "crimen de cerati".to_owned(),
                    artist: None,
                    album: None,
                }
            }
        );
        for input in [
            "ponme algo de Soda Stereo",
            "ponme una canción de Soda Stereo",
        ] {
            assert_eq!(
                command(input),
                Command::PlayArtist {
                    query: "Soda Stereo".to_owned()
                },
                "input: {input}"
            );
        }
    }

    #[test]
    fn parses_usage_log_variants() {
        assert_eq!(command("pauso"), Command::Pause);
        assert_eq!(command("paus"), Command::Pause);
        assert_eq!(command("reanuda la canción"), Command::Resume);
        assert_eq!(command("un mute"), Command::Unmute);
        assert_eq!(command("move my play back here"), Command::TransferHere);
        assert_eq!(command("pásalo aquí"), Command::TransferHere);
        assert_eq!(command("vol. 80"), Command::SetVolume { percent: 80 });
        assert_eq!(command("volumen 80"), Command::SetVolume { percent: 80 });
        assert_eq!(command("I'm going to go to the next one"), Command::Next);
        for input in ["puedo tocar fantasma", "puedo jugar fantasma"] {
            assert_eq!(
                command(input),
                Command::PlayTrack {
                    query: TrackQuery {
                        title: "fantasma".to_owned(),
                        artist: None,
                        album: None,
                    }
                },
                "input: {input}"
            );
        }
    }

    #[test]
    fn parses_spanish_translations() {
        for input in [
            "¿Puedes tocar fantasma, por favor?",
            "me pones fantasma",
            "puedes poner fantasma",
            "toca fantasma",
            "quiero escuchar fantasma",
            "jugar fantasma",
            "juega fantasma",
            "¿Puedes jugar fantasma?",
            "quiero jugar fantasma",
        ] {
            assert_eq!(
                command(input),
                Command::PlayTrack {
                    query: TrackQuery {
                        title: "fantasma".to_owned(),
                        artist: None,
                        album: None,
                    }
                },
                "input: {input}"
            );
        }
        assert_eq!(command("puedes pausar"), Command::Pause);
        assert_eq!(command("próxima"), Command::Next);
        assert_eq!(command("atrás"), Command::Previous);
    }

    #[test]
    fn keeps_titles_with_de_together() {
        assert_eq!(
            command("play sobre dosis de tv"),
            Command::PlayTrack {
                query: TrackQuery {
                    title: "sobre dosis de tv".to_owned(),
                    artist: None,
                    album: None,
                }
            }
        );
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
        // Corpus q01/q02 regression cases.
        assert_eq!(
            command("Add The Rumbling to the queue"),
            Command::QueueTrack {
                query: TrackQuery {
                    title: "The Rumbling".to_owned(),
                    artist: None,
                    album: None,
                }
            }
        );
        assert_eq!(
            command("Queue up Zoom"),
            Command::QueueTrack {
                query: TrackQuery {
                    title: "Zoom".to_owned(),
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
        assert_eq!(command("stop"), Command::Stop);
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
        assert_eq!(command("Un Mute"), Command::Unmute);
        assert_eq!(command("On mute"), Command::Unmute);
        assert_eq!(command("un-mute"), Command::Unmute);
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
        for input in [
            "Turn your voice on",
            "turn the voice on",
            "switch your voice on",
            "turn your tts on",
        ] {
            assert_eq!(
                command(input),
                Command::SetTts { enabled: true },
                "input: {input}"
            );
        }
        for input in [
            "Turn your voice off",
            "turn the voice off",
            "switch your voice off",
            "turn your tts off",
        ] {
            assert_eq!(
                command(input),
                Command::SetTts { enabled: false },
                "input: {input}"
            );
        }
        assert_eq!(command("stop talking"), Command::SetTts { enabled: false });
        assert_eq!(command("stop"), Command::Stop);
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
