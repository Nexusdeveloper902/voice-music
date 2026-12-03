use serde::{Deserialize, Serialize};

pub mod parser;

pub use parser::{ParseResult, Parser};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TrackQuery {
    pub title: String,
    pub artist: Option<String>,
    pub album: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RepeatMode {
    Track,
    Album,
    Off,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "intent", rename_all = "snake_case")]
pub enum Command {
    PlayTrack {
        query: TrackQuery,
    },
    PlayArtist {
        query: String,
    },
    PlayAlbum {
        query: String,
    },
    PlayPlaylist {
        query: String,
        personal: bool,
    },
    PlayLikedSongs,
    QueueTrack {
        query: TrackQuery,
    },
    Pause,
    Stop,
    Sleep,
    Wake,
    Resume,
    Next,
    Previous,
    SetVolume {
        percent: u8,
    },
    AdjustVolume {
        delta: i16,
    },
    Mute,
    Unmute,
    SetTts {
        enabled: bool,
    },
    Seek {
        position_ms: u64,
    },
    SeekRelative {
        delta_ms: i64,
    },
    Shuffle {
        on: bool,
    },
    Repeat {
        mode: RepeatMode,
    },
    Like,
    Dislike,
    NowPlaying,
    ClearQueue,
    TransferHere,
    Clarify {
        question: String,
        options: Vec<String>,
    },
    Unknown {
        text: String,
    },
}
