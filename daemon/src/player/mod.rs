use std::sync::Mutex;

use async_trait::async_trait;
use serde::{Deserialize, Serialize};
use thiserror::Error;

pub mod controller;
pub mod soloist;

pub use controller::{ControllerError, LastContext, PlaybackController};
pub use soloist::SoloistBackend;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PlaybackStatus {
    Idle,
    Playing,
    Paused,
    Buffering,
    Unknown(String),
}

impl PlaybackStatus {
    pub fn as_str(&self) -> &str {
        match self {
            Self::Idle => "idle",
            Self::Playing => "playing",
            Self::Paused => "paused",
            Self::Buffering => "buffering",
            Self::Unknown(value) => value,
        }
    }
}

impl From<&str> for PlaybackStatus {
    fn from(value: &str) -> Self {
        match value {
            "idle" => Self::Idle,
            "playing" => Self::Playing,
            "paused" => Self::Paused,
            "buffering" => Self::Buffering,
            other => Self::Unknown(other.to_owned()),
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Track {
    pub uri: String,
    pub name: String,
    pub artists: Vec<String>,
    pub album: Option<String>,
    pub duration_ms: Option<u64>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Context {
    pub uri: String,
    pub entity_type: String,
    pub name: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PlaybackState {
    pub status: PlaybackStatus,
    pub item: Option<Track>,
    pub context: Option<Context>,
    pub position_ms: u64,
    pub volume: u8,
    pub is_active: bool,
    pub shuffle: bool,
    pub repeat: String,
}

impl Default for PlaybackState {
    fn default() -> Self {
        Self {
            status: PlaybackStatus::Idle,
            item: None,
            context: None,
            position_ms: 0,
            volume: 0,
            is_active: false,
            shuffle: false,
            repeat: "off".to_owned(),
        }
    }
}

#[derive(Debug, Clone, Error)]
pub enum PlayerError {
    #[error("player transport error: {0}")]
    Transport(String),
    #[error("Spotify is not logged in")]
    NotLoggedIn,
    #[error("player rejected the command: {0}")]
    Rejected(String),
    #[error("unsupported operation: {0}")]
    Unsupported(String),
    #[error("player timed out")]
    Timeout,
    #[error("player protocol error: {0}")]
    Protocol(String),
}

#[async_trait]
pub trait PlayerBackend: Send + Sync {
    async fn play_uri(&self, uri: &str) -> Result<(), PlayerError>;
    async fn add_to_queue(&self, uri: &str) -> Result<(), PlayerError>;
    async fn pause(&self) -> Result<(), PlayerError>;
    async fn resume(&self) -> Result<(), PlayerError>;
    async fn next(&self) -> Result<(), PlayerError>;
    async fn previous(&self) -> Result<(), PlayerError>;
    async fn set_volume(&self, volume: u8) -> Result<(), PlayerError>;
    async fn seek(&self, position_ms: u64) -> Result<(), PlayerError>;
    async fn state(&self) -> Result<PlaybackState, PlayerError>;
    async fn activate(&self) -> Result<(), PlayerError>;
}

#[derive(Debug, Default)]
pub struct MockBackend {
    state: Mutex<PlaybackState>,
    calls: Mutex<Vec<String>>,
}

impl MockBackend {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn calls(&self) -> Vec<String> {
        self.calls
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .clone()
    }

    fn record(&self, call: impl Into<String>) {
        self.calls
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .push(call.into());
    }
}

#[async_trait]
impl PlayerBackend for MockBackend {
    async fn play_uri(&self, uri: &str) -> Result<(), PlayerError> {
        self.record(format!("play_uri:{uri}"));
        let mut state = self
            .state
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        state.status = PlaybackStatus::Playing;
        state.item = Some(Track {
            uri: uri.to_owned(),
            ..Track::default()
        });
        Ok(())
    }

    async fn add_to_queue(&self, uri: &str) -> Result<(), PlayerError> {
        self.record(format!("queue:{uri}"));
        Ok(())
    }

    async fn pause(&self) -> Result<(), PlayerError> {
        self.record("pause");
        self.state
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .status = PlaybackStatus::Paused;
        Ok(())
    }

    async fn resume(&self) -> Result<(), PlayerError> {
        self.record("resume");
        self.state
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .status = PlaybackStatus::Playing;
        Ok(())
    }

    async fn next(&self) -> Result<(), PlayerError> {
        self.record("next");
        Ok(())
    }

    async fn previous(&self) -> Result<(), PlayerError> {
        self.record("previous");
        Ok(())
    }

    async fn set_volume(&self, volume: u8) -> Result<(), PlayerError> {
        self.record(format!("set_volume:{volume}"));
        self.state
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .volume = volume.min(100);
        Ok(())
    }

    async fn seek(&self, position_ms: u64) -> Result<(), PlayerError> {
        self.record(format!("seek:{position_ms}"));
        self.state
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .position_ms = position_ms;
        Ok(())
    }

    async fn state(&self) -> Result<PlaybackState, PlayerError> {
        Ok(self
            .state
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .clone())
    }

    async fn activate(&self) -> Result<(), PlayerError> {
        self.record("activate");
        self.state
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .is_active = true;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn mock_tracks_state() {
        let backend = MockBackend::new();
        backend.play_uri("spotify:track:1").await.unwrap();
        let state = backend.state().await.unwrap();
        assert_eq!(state.status, PlaybackStatus::Playing);
        assert_eq!(state.item.unwrap().uri, "spotify:track:1");
        backend.pause().await.unwrap();
        assert_eq!(
            backend.state().await.unwrap().status,
            PlaybackStatus::Paused
        );
        assert_eq!(backend.calls(), vec!["play_uri:spotify:track:1", "pause"]);
    }
}
