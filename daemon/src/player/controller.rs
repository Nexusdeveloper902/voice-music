use std::{
    fs,
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
    time::Duration,
};

use serde::{Deserialize, Serialize};
use thiserror::Error;
use tracing::{debug, warn};

use super::{PlaybackState, PlaybackStatus, PlayerBackend, PlayerError};

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct LastContext {
    pub uri: String,
    pub entity_type: String,
    pub name: String,
    pub timestamp: i64,
}

#[derive(Debug, Error)]
pub enum ControllerError {
    #[error(transparent)]
    Player(#[from] PlayerError),
    #[error("nothing to resume")]
    NothingToResume,
    #[error("player state is unavailable")]
    StateUnavailable,
    #[error("player state was not confirmed")]
    Unconfirmed,
    #[error("failed to access last-context state: {0}")]
    StateStore(String),
}

pub struct PlaybackController {
    backend: Arc<dyn PlayerBackend>,

    last_context_path: Option<PathBuf>,
    last_context: Mutex<Option<LastContext>>,
    default_playlist_uri: String,
    unmute_default_percent: u8,
    last_volume: Mutex<Option<u8>>,
}

impl std::fmt::Debug for PlaybackController {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("PlaybackController")
            .field("last_context_path", &self.last_context_path)
            .field("default_playlist_uri", &self.default_playlist_uri)
            .field("unmute_default_percent", &self.unmute_default_percent)
            .finish_non_exhaustive()
    }
}

impl PlaybackController {
    pub fn new(
        backend: Arc<dyn PlayerBackend>,
        last_context_path: Option<PathBuf>,
        default_playlist_uri: String,
        unmute_default_percent: u8,
    ) -> Result<Self, ControllerError> {
        let last_context = load_last_context(last_context_path.as_deref())?;
        Ok(Self {
            backend,
            last_context_path,
            last_context: Mutex::new(last_context),
            default_playlist_uri,
            unmute_default_percent,
            last_volume: Mutex::new(None),
        })
    }

    pub fn backend(&self) -> &Arc<dyn PlayerBackend> {
        &self.backend
    }

    pub fn last_context(&self) -> Option<LastContext> {
        self.last_context
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .clone()
    }

    pub fn record_context(
        &self,
        uri: impl Into<String>,
        entity_type: impl Into<String>,
        name: impl Into<String>,
    ) -> Result<(), ControllerError> {
        let context = LastContext {
            uri: uri.into(),
            entity_type: entity_type.into(),
            name: name.into(),
            timestamp: crate::auth::now_unix(),
        };
        {
            let mut guard = self
                .last_context
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            *guard = Some(context.clone());
        }
        persist_last_context(self.last_context_path.as_deref(), &context)
    }

    /// One BOOT tap: pause, resume the current item, or resume the last context.
    pub async fn play_pause_or_last(&self) -> Result<(), ControllerError> {
        let state = self.state().await?;
        match state.status {
            PlaybackStatus::Playing | PlaybackStatus::Buffering => {
                self.backend.pause().await?;
                self.wait_for_status(|state| state.status == PlaybackStatus::Paused)
                    .await
            }
            PlaybackStatus::Paused | PlaybackStatus::Idle => {
                if state.item.as_ref().is_some_and(|item| !item.uri.is_empty()) {
                    self.backend.resume().await?;
                    self.wait_for_status(|state| {
                        matches!(
                            state.status,
                            PlaybackStatus::Playing | PlaybackStatus::Buffering
                        )
                    })
                    .await
                } else {
                    self.play_last_or_default().await
                }
            }
            PlaybackStatus::Unknown(_) => Err(ControllerError::StateUnavailable),
        }
    }

    pub async fn pause(&self) -> Result<(), ControllerError> {
        self.backend.pause().await?;
        self.wait_for_status(|state| state.status == PlaybackStatus::Paused)
            .await
    }

    pub async fn resume(&self) -> Result<(), ControllerError> {
        self.backend.resume().await?;
        self.wait_for_status(|state| {
            matches!(
                state.status,
                PlaybackStatus::Playing | PlaybackStatus::Buffering
            )
        })
        .await
    }

    pub async fn next(&self) -> Result<(), ControllerError> {
        self.backend.next().await?;
        Ok(())
    }

    pub async fn previous(&self) -> Result<(), ControllerError> {
        // Spotify treats "previous" as restart-current-track when the current
        // position is past the first few seconds. Send a second previous in
        // that case so the command always goes to the previous track.
        const RESTART_THRESHOLD_MS: u64 = 3_000;
        const SECOND_SKIP_DELAY: Duration = Duration::from_millis(350);
        let position_ms = self
            .backend
            .state()
            .await
            .map(|state| state.position_ms)
            .unwrap_or(0);
        self.backend.previous().await?;
        if position_ms > RESTART_THRESHOLD_MS {
            tokio::time::sleep(SECOND_SKIP_DELAY).await;
            self.backend.previous().await?;
        }
        Ok(())
    }

    pub async fn seek(&self, position_ms: u64) -> Result<(), ControllerError> {
        self.backend.seek(position_ms).await?;
        self.wait_for_position(position_ms).await
    }

    pub async fn activate(&self) -> Result<(), ControllerError> {
        self.backend.activate().await?;
        self.wait_for_active().await
    }

    pub async fn play_uri(&self, uri: &str) -> Result<(), ControllerError> {
        self.backend.play_uri(uri).await?;
        self.wait_for_status(|state| {
            matches!(
                state.status,
                PlaybackStatus::Playing | PlaybackStatus::Buffering
            )
        })
        .await
    }

    pub async fn queue_track(&self, uri: &str) -> Result<(), ControllerError> {
        self.backend.add_to_queue(uri).await?;
        Ok(())
    }

    pub async fn set_volume(&self, percent: u8) -> Result<(), ControllerError> {
        let percent = percent.min(100);
        self.backend.set_volume(percent).await?;
        self.wait_for_volume(percent).await
    }

    pub async fn adjust_volume(&self, delta: i16) -> Result<(), ControllerError> {
        let state = self.state().await?;
        let next = (i16::from(state.volume) + delta).clamp(0, 100) as u8;
        self.set_volume(next).await
    }

    pub async fn mute(&self) -> Result<(), ControllerError> {
        let state = self.state().await?;
        *self
            .last_volume
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner()) = Some(state.volume);
        self.set_volume(0).await
    }

    pub async fn unmute(&self) -> Result<(), ControllerError> {
        let volume = self
            .last_volume
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .filter(|volume| *volume > 0)
            .unwrap_or(self.unmute_default_percent);
        self.set_volume(volume).await
    }

    pub async fn state(&self) -> Result<PlaybackState, ControllerError> {
        self.backend.state().await.map_err(|err| match err {
            PlayerError::Transport(_) | PlayerError::Timeout => ControllerError::StateUnavailable,
            other => ControllerError::Player(other),
        })
    }

    async fn play_last_or_default(&self) -> Result<(), ControllerError> {
        let last = self.last_context();
        if let Some(context) = last {
            match self.play_uri(&context.uri).await {
                Ok(()) => return Ok(()),
                Err(err)
                    if !self.default_playlist_uri.is_empty()
                        && self.default_playlist_uri != context.uri =>
                {
                    warn!(uri = %context.uri, error = %err, "last context failed; trying default playlist");
                    if self.play_uri(&self.default_playlist_uri).await.is_ok() {
                        return Ok(());
                    }
                    return Err(err);
                }
                Err(err) => return Err(err),
            }
        }

        if !self.default_playlist_uri.is_empty() {
            return self.play_uri(&self.default_playlist_uri).await;
        }
        Err(ControllerError::NothingToResume)
    }

    async fn wait_for_status(
        &self,
        predicate: impl Fn(&PlaybackState) -> bool,
    ) -> Result<(), ControllerError> {
        for attempt in 0..10 {
            let state = self.state().await?;
            if predicate(&state) {
                return Ok(());
            }
            debug!(attempt, status = ?state.status, "waiting for player state");
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
        Err(ControllerError::Unconfirmed)
    }

    async fn wait_for_volume(&self, expected: u8) -> Result<(), ControllerError> {
        for attempt in 0..10 {
            let state = self.state().await?;
            if state.volume == expected {
                return Ok(());
            }
            debug!(
                attempt,
                volume = state.volume,
                expected,
                "waiting for volume"
            );
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
        Err(ControllerError::Unconfirmed)
    }

    async fn wait_for_position(&self, expected: u64) -> Result<(), ControllerError> {
        for attempt in 0..10 {
            let state = self.state().await?;
            if state.position_ms.abs_diff(expected) <= 1_000 {
                return Ok(());
            }
            debug!(
                attempt,
                position = state.position_ms,
                expected,
                "waiting for position"
            );
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
        Err(ControllerError::Unconfirmed)
    }

    async fn wait_for_active(&self) -> Result<(), ControllerError> {
        for attempt in 0..20 {
            let state = self.state().await?;
            if state.is_active {
                return Ok(());
            }
            debug!(attempt, "waiting for active device");
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
        Err(ControllerError::Unconfirmed)
    }
}

fn load_last_context(path: Option<&Path>) -> Result<Option<LastContext>, ControllerError> {
    let Some(path) = path else {
        return Ok(None);
    };
    match fs::read_to_string(path) {
        Ok(raw) => serde_json::from_str(&raw)
            .map(Some)
            .map_err(|err| ControllerError::StateStore(format!("{}: {err}", path.display()))),
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(err) => Err(ControllerError::StateStore(format!(
            "{}: {err}",
            path.display()
        ))),
    }
}

fn persist_last_context(path: Option<&Path>, context: &LastContext) -> Result<(), ControllerError> {
    let Some(path) = path else {
        return Ok(());
    };
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)
            .map_err(|err| ControllerError::StateStore(format!("{}: {err}", parent.display())))?;
    }
    let tmp = path.with_extension(format!("tmp-{}", std::process::id()));
    let raw = serde_json::to_vec_pretty(context)
        .map_err(|err| ControllerError::StateStore(format!("serialize: {err}")))?;
    fs::write(&tmp, raw)
        .map_err(|err| ControllerError::StateStore(format!("{}: {err}", tmp.display())))?;
    fs::rename(&tmp, path)
        .map_err(|err| ControllerError::StateStore(format!("{}: {err}", path.display())))?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::player::{MockBackend, PlayerBackend, Track};

    fn controller(backend: Arc<MockBackend>, path: Option<PathBuf>) -> PlaybackController {
        PlaybackController::new(backend, path, "spotify:playlist:default".to_owned(), 30).unwrap()
    }

    #[tokio::test]
    async fn pauses_when_playing() {
        let backend = Arc::new(MockBackend::new());
        backend.play_uri("spotify:track:one").await.unwrap();
        let controller = controller(Arc::clone(&backend), None);
        controller.play_pause_or_last().await.unwrap();
        assert_eq!(
            backend.state().await.unwrap().status,
            PlaybackStatus::Paused
        );
    }

    #[tokio::test]
    async fn resumes_when_paused() {
        let backend = Arc::new(MockBackend::new());
        backend.play_uri("spotify:track:one").await.unwrap();
        backend.pause().await.unwrap();
        let controller = controller(Arc::clone(&backend), None);
        controller.play_pause_or_last().await.unwrap();
        assert_eq!(
            backend.state().await.unwrap().status,
            PlaybackStatus::Playing
        );
    }

    #[tokio::test]
    async fn plays_last_context_when_idle() {
        let backend = Arc::new(MockBackend::new());
        let path = std::env::temp_dir().join(format!(
            "voicemusic-last-{}.json",
            uuid::Uuid::new_v4().simple()
        ));
        let controller = controller(Arc::clone(&backend), Some(path.clone()));
        controller
            .record_context("spotify:playlist:coding", "playlist", "Coding")
            .unwrap();
        controller.play_pause_or_last().await.unwrap();
        let state = backend.state().await.unwrap();
        assert_eq!(state.item.unwrap().uri, "spotify:playlist:coding");
        let _ = std::fs::remove_file(path);
    }

    #[tokio::test]
    async fn nothing_to_resume_without_context() {
        let backend = Arc::new(MockBackend::new());
        let controller = PlaybackController::new(backend, None, String::new(), 30).unwrap();
        assert!(matches!(
            controller.play_pause_or_last().await,
            Err(ControllerError::NothingToResume)
        ));
    }

    #[tokio::test]
    async fn mute_and_unmute_restore_volume() {
        let backend = Arc::new(MockBackend::new());
        backend.set_volume(42).await.unwrap();
        let controller = controller(Arc::clone(&backend), None);
        controller.mute().await.unwrap();
        assert_eq!(backend.state().await.unwrap().volume, 0);
        controller.unmute().await.unwrap();
        assert_eq!(backend.state().await.unwrap().volume, 42);
    }

    #[tokio::test]
    async fn next_delegates() {
        let backend = Arc::new(MockBackend::new());
        let controller = controller(Arc::clone(&backend), None);
        controller.next().await.unwrap();
        assert_eq!(backend.calls(), vec!["next"]);
    }

    #[tokio::test]
    async fn previous_skips_twice_when_past_the_restart_threshold() {
        let backend = Arc::new(MockBackend::new());
        backend.seek(5_000).await.unwrap();
        let controller = controller(Arc::clone(&backend), None);
        controller.previous().await.unwrap();
        assert_eq!(backend.calls(), vec!["seek:5000", "previous", "previous"]);
    }

    #[tokio::test]
    async fn previous_skips_once_near_the_start() {
        let backend = Arc::new(MockBackend::new());
        backend.seek(1_000).await.unwrap();
        let controller = controller(Arc::clone(&backend), None);
        controller.previous().await.unwrap();
        assert_eq!(backend.calls(), vec!["seek:1000", "previous"]);
    }

    #[tokio::test]
    async fn persists_and_loads_last_context() {
        let path = std::env::temp_dir().join(format!(
            "voicemusic-last-{}.json",
            uuid::Uuid::new_v4().simple()
        ));
        {
            let backend = Arc::new(MockBackend::new());
            let controller =
                PlaybackController::new(backend, Some(path.clone()), String::new(), 30).unwrap();
            controller
                .record_context("spotify:album:one", "album", "One")
                .unwrap();
        }
        let backend = Arc::new(MockBackend::new());
        let loaded =
            PlaybackController::new(backend, Some(path.clone()), String::new(), 30).unwrap();
        let context = loaded.last_context().unwrap();
        assert_eq!(context.uri, "spotify:album:one");
        let _ = std::fs::remove_file(path);
    }

    #[tokio::test]
    async fn track_state_is_available() {
        let backend = Arc::new(MockBackend::new());
        backend.play_uri("spotify:track:one").await.unwrap();
        let state = backend.state().await.unwrap();
        assert_eq!(
            state.item,
            Some(Track {
                uri: "spotify:track:one".to_owned(),
                ..Track::default()
            })
        );
    }
}
