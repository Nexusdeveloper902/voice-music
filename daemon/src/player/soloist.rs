use std::time::Duration;

use async_trait::async_trait;
use futures_util::{SinkExt, StreamExt};
use serde_json::{Value, json};
use tokio_tungstenite::{connect_async, tungstenite::Message};

use super::{Context, PlaybackState, PlaybackStatus, PlayerBackend, PlayerError, Track};

const WS_TIMEOUT: Duration = Duration::from_secs(5);

/// Minimal Soloist WebSocket client.
///
/// It opens one short-lived WS connection per operation. That keeps the client
/// stateless and easy to reason about; the controller can later replace it with
/// a persistent event-loop actor without changing the `PlayerBackend` trait.
#[derive(Debug, Clone)]
pub struct SoloistBackend {
    url: String,
}

impl SoloistBackend {
    pub fn new(url: impl Into<String>) -> Self {
        Self { url: url.into() }
    }

    pub fn url(&self) -> &str {
        &self.url
    }

    async fn open(
        &self,
    ) -> Result<
        tokio_tungstenite::WebSocketStream<
            tokio_tungstenite::MaybeTlsStream<tokio::net::TcpStream>,
        >,
        PlayerError,
    > {
        let (ws, _) = tokio::time::timeout(WS_TIMEOUT, connect_async(&self.url))
            .await
            .map_err(|_| PlayerError::Timeout)?
            .map_err(|err| PlayerError::Transport(err.to_string()))?;
        Ok(ws)
    }

    async fn send_command(&self, command: Value) -> Result<(), PlayerError> {
        let mut ws = self.open().await?;
        let text = command.to_string();
        ws.send(Message::Text(text.into()))
            .await
            .map_err(|err| PlayerError::Transport(err.to_string()))?;

        let deadline = tokio::time::Instant::now() + WS_TIMEOUT;
        loop {
            let remaining = deadline.saturating_duration_since(tokio::time::Instant::now());
            if remaining.is_zero() {
                return Err(PlayerError::Timeout);
            }
            let message = tokio::time::timeout(remaining, ws.next())
                .await
                .map_err(|_| PlayerError::Timeout)?
                .ok_or_else(|| PlayerError::Transport("Soloist closed the connection".to_owned()))?
                .map_err(|err| PlayerError::Transport(err.to_string()))?;

            match message {
                Message::Text(text) => {
                    let value: Value = serde_json::from_str(text.as_str())
                        .map_err(|err| PlayerError::Protocol(err.to_string()))?;
                    match value.get("type").and_then(Value::as_str) {
                        Some("command_result") => return Ok(()),
                        Some("error") => {
                            let message = value
                                .get("message")
                                .and_then(Value::as_str)
                                .unwrap_or("Soloist rejected the command");
                            return Err(PlayerError::Rejected(message.to_owned()));
                        }
                        Some("auth_state")
                            if value.get("logged_in").and_then(Value::as_bool) == Some(false) =>
                        {
                            return Err(PlayerError::NotLoggedIn);
                        }
                        Some("auth_state") => {}
                        _ => {}
                    }
                }
                Message::Ping(payload) => {
                    ws.send(Message::Pong(payload))
                        .await
                        .map_err(|err| PlayerError::Transport(err.to_string()))?;
                }
                Message::Pong(_) => {}
                Message::Close(_) => {
                    return Err(PlayerError::Transport(
                        "Soloist closed the connection".to_owned(),
                    ));
                }
                Message::Binary(_) | Message::Frame(_) => {}
            }
        }
    }

    /// Soloist relays Spotify's Web API errors. When no Connect device is
    /// active, every playback command fails with `NO_ACTIVE_DEVICE`; claim the
    /// session with `activate` and retry once.
    async fn send_command_activating(&self, command: Value) -> Result<(), PlayerError> {
        match self.send_command(command.clone()).await {
            Err(PlayerError::Rejected(message))
                if message.contains("NO_ACTIVE_DEVICE")
                    || message.to_ascii_lowercase().contains("no active device") =>
            {
                tracing::info!("no active Spotify device; activating Soloist and retrying");
                self.send_command(json!({"type": "command", "command": "activate"}))
                    .await?;
                self.send_command(command).await
            }
            result => result,
        }
    }

    async fn query_state(&self) -> Result<PlaybackState, PlayerError> {
        let mut ws = self.open().await?;
        let command = json!({"type": "command", "command": "get_state"});
        ws.send(Message::Text(command.to_string().into()))
            .await
            .map_err(|err| PlayerError::Transport(err.to_string()))?;

        let deadline = tokio::time::Instant::now() + WS_TIMEOUT;
        loop {
            let remaining = deadline.saturating_duration_since(tokio::time::Instant::now());
            if remaining.is_zero() {
                return Err(PlayerError::Timeout);
            }
            let message = tokio::time::timeout(remaining, ws.next())
                .await
                .map_err(|_| PlayerError::Timeout)?
                .ok_or_else(|| PlayerError::Transport("Soloist closed the connection".to_owned()))?
                .map_err(|err| PlayerError::Transport(err.to_string()))?;

            match message {
                Message::Text(text) => {
                    let value: Value = serde_json::from_str(text.as_str())
                        .map_err(|err| PlayerError::Protocol(err.to_string()))?;
                    match value.get("type").and_then(Value::as_str) {
                        Some("playback_state") => return Ok(parse_playback_state(&value)),
                        Some("auth_state")
                            if value.get("logged_in").and_then(Value::as_bool) == Some(false) =>
                        {
                            return Err(PlayerError::NotLoggedIn);
                        }
                        Some("auth_state") => {}
                        Some("error") => {
                            let message = value
                                .get("message")
                                .and_then(Value::as_str)
                                .unwrap_or("Soloist rejected get_state");
                            return Err(PlayerError::Rejected(message.to_owned()));
                        }
                        _ => {}
                    }
                }
                Message::Ping(payload) => {
                    ws.send(Message::Pong(payload))
                        .await
                        .map_err(|err| PlayerError::Transport(err.to_string()))?;
                }
                Message::Pong(_) => {}
                Message::Close(_) => {
                    return Err(PlayerError::Transport(
                        "Soloist closed the connection".to_owned(),
                    ));
                }
                Message::Binary(_) | Message::Frame(_) => {}
            }
        }
    }
}

#[async_trait]
impl PlayerBackend for SoloistBackend {
    async fn play_uri(&self, uri: &str) -> Result<(), PlayerError> {
        if !uri.starts_with("spotify:") {
            return Err(PlayerError::Unsupported(format!(
                "not a Spotify URI: {uri}"
            )));
        }
        self.send_command_activating(json!({"type": "command", "command": "play", "uri": uri}))
            .await
    }

    async fn add_to_queue(&self, uri: &str) -> Result<(), PlayerError> {
        if !uri.starts_with("spotify:track:") {
            return Err(PlayerError::Unsupported(format!(
                "queue expects a track URI: {uri}"
            )));
        }
        self.send_command_activating(
            json!({"type": "command", "command": "add_to_queue", "uri": uri}),
        )
        .await
    }

    async fn pause(&self) -> Result<(), PlayerError> {
        self.send_command_activating(json!({"type": "command", "command": "pause"}))
            .await
    }

    async fn resume(&self) -> Result<(), PlayerError> {
        self.send_command_activating(json!({"type": "command", "command": "play"}))
            .await
    }

    async fn next(&self) -> Result<(), PlayerError> {
        self.send_command_activating(json!({"type": "command", "command": "skip_next"}))
            .await
    }

    async fn previous(&self) -> Result<(), PlayerError> {
        self.send_command_activating(json!({"type": "command", "command": "skip_prev"}))
            .await
    }

    async fn set_volume(&self, volume: u8) -> Result<(), PlayerError> {
        let volume = volume.min(100);
        self.send_command_activating(
            json!({"type": "command", "command": "set_volume", "volume": volume}),
        )
        .await
    }

    async fn seek(&self, position_ms: u64) -> Result<(), PlayerError> {
        self.send_command_activating(
            json!({"type": "command", "command": "seek", "position_ms": position_ms}),
        )
        .await
    }

    async fn state(&self) -> Result<PlaybackState, PlayerError> {
        self.query_state().await
    }

    async fn activate(&self) -> Result<(), PlayerError> {
        self.send_command(json!({"type": "command", "command": "activate"}))
            .await
    }
}

fn parse_playback_state(value: &Value) -> PlaybackState {
    PlaybackState {
        status: value
            .get("status")
            .and_then(Value::as_str)
            .map(PlaybackStatus::from)
            .unwrap_or(PlaybackStatus::Idle),
        item: value.get("item").and_then(parse_track),
        context: value.get("context").and_then(parse_context),
        position_ms: value
            .get("position")
            .and_then(|position| position.get("position_ms"))
            .and_then(Value::as_u64)
            .unwrap_or(0),
        volume: value
            .get("volume")
            .and_then(Value::as_u64)
            .unwrap_or(0)
            .min(100) as u8,
        is_active: value
            .get("is_active")
            .and_then(Value::as_bool)
            .unwrap_or(false),
        shuffle: value
            .get("options")
            .and_then(|options| options.get("shuffle"))
            .and_then(Value::as_bool)
            .unwrap_or(false),
        repeat: value
            .get("options")
            .and_then(|options| options.get("repeat"))
            .and_then(Value::as_str)
            .unwrap_or("off")
            .to_owned(),
    }
}

fn parse_track(value: &Value) -> Option<Track> {
    let uri = value.get("uri").and_then(Value::as_str)?.to_owned();
    let decorations = value.get("decorations");
    let name = decorations
        .and_then(|d| d.get("identity"))
        .and_then(|identity| identity.get("name"))
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_owned();
    let artists = decorations
        .and_then(|d| d.get("creators"))
        .and_then(Value::as_array)
        .map(|creators| {
            creators
                .iter()
                .filter_map(|creator| {
                    creator
                        .get("entity")
                        .and_then(|entity| entity.get("decorations"))
                        .and_then(|d| d.get("identity"))
                        .and_then(|identity| identity.get("name"))
                        .and_then(Value::as_str)
                        .or_else(|| creator.get("name").and_then(Value::as_str))
                })
                .map(str::to_owned)
                .collect()
        })
        .unwrap_or_default();
    let album = decorations
        .and_then(|d| d.get("parent"))
        .and_then(|parent| parent.get("entity"))
        .and_then(|entity| entity.get("decorations"))
        .and_then(|d| d.get("identity"))
        .and_then(|identity| identity.get("name"))
        .and_then(Value::as_str)
        .map(str::to_owned);
    let duration_ms = decorations
        .and_then(|d| d.get("playback"))
        .and_then(|playback| playback.get("duration_ms"))
        .and_then(Value::as_u64);

    Some(Track {
        uri,
        name,
        artists,
        album,
        duration_ms,
    })
}

fn parse_context(value: &Value) -> Option<Context> {
    let uri = value.get("uri").and_then(Value::as_str)?.to_owned();
    Some(Context {
        uri,
        entity_type: value
            .get("entity_type")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_owned(),
        name: value
            .get("decorations")
            .and_then(|d| d.get("identity"))
            .and_then(|identity| identity.get("name"))
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_owned(),
    })
}

#[cfg(test)]
mod tests {
    use std::sync::{
        Arc, Mutex,
        atomic::{AtomicBool, AtomicUsize, Ordering},
    };

    use tokio::net::TcpListener;
    use tokio_tungstenite::accept_async;

    use super::*;

    #[tokio::test]
    async fn reads_state_and_sends_play_pause() {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let state = Arc::new(Mutex::new(json!({
            "type": "playback_state",
            "status": "paused",
            "item": {
                "uri": "spotify:track:one",
                "entity_type": "track",
                "decorations": {
                    "identity": {"name": "One"},
                    "creators": [{"entity": {"decorations": {"identity": {"name": "Artist"}}}}],
                    "playback": {"duration_ms": 1000}
                }
            },
            "position": {"position_ms": 10, "speed": 0.0},
            "volume": 40,
            "is_active": true,
            "options": {"shuffle": false, "repeat": "off"}
        })));
        let played = Arc::new(AtomicBool::new(false));

        let server_state = Arc::clone(&state);
        let server_played = Arc::clone(&played);
        tokio::spawn(async move {
            loop {
                let (stream, _) = listener.accept().await.unwrap();
                let state = Arc::clone(&server_state);
                let played = Arc::clone(&server_played);
                tokio::spawn(async move {
                    let Ok(mut ws) = accept_async(stream).await else {
                        return;
                    };
                    let _ = ws
                        .send(Message::Text(
                            json!({"type": "auth_state", "logged_in": true, "is_active": true, "device_name": "test"})
                                .to_string()
                                .into(),
                        ))
                        .await;
                    while let Some(Ok(message)) = ws.next().await {
                        let Message::Text(text) = message else {
                            continue;
                        };
                        let Ok(value) = serde_json::from_str::<Value>(text.as_str()) else {
                            continue;
                        };
                        match value.get("command").and_then(Value::as_str) {
                            Some("get_state") => {
                                let snapshot = {
                                    let state = state.lock().unwrap();
                                    state.clone()
                                };
                                let _ = ws.send(Message::Text(snapshot.to_string().into())).await;
                            }
                            Some("play") if value.get("uri").is_none() => {
                                played.store(true, Ordering::SeqCst);
                                let _ = ws
                                    .send(Message::Text(
                                        json!({"type": "command_result", "command": "play"})
                                            .to_string()
                                            .into(),
                                    ))
                                    .await;
                            }
                            Some("play") => {
                                played.store(true, Ordering::SeqCst);
                                {
                                    let mut snapshot = state.lock().unwrap();
                                    snapshot["status"] = json!("playing");
                                    snapshot["item"]["uri"] = json!("spotify:track:two");
                                }
                                let _ = ws
                                    .send(Message::Text(
                                        json!({"type": "command_result", "command": "play"})
                                            .to_string()
                                            .into(),
                                    ))
                                    .await;
                            }
                            Some("pause") => {
                                {
                                    let mut snapshot = state.lock().unwrap();
                                    snapshot["status"] = json!("paused");
                                }
                                let _ = ws
                                    .send(Message::Text(
                                        json!({"type": "command_result", "command": "pause"})
                                            .to_string()
                                            .into(),
                                    ))
                                    .await;
                            }
                            _ => {}
                        }
                    }
                });
            }
        });

        let backend = SoloistBackend::new(format!("ws://{addr}"));
        let initial = backend.state().await.unwrap();
        assert_eq!(initial.status, PlaybackStatus::Paused);
        assert_eq!(initial.volume, 40);
        assert_eq!(initial.item.unwrap().name, "One");

        backend.play_uri("spotify:track:two").await.unwrap();
        assert!(played.load(Ordering::SeqCst));
        let after = backend.state().await.unwrap();
        assert_eq!(after.status, PlaybackStatus::Playing);
        assert_eq!(after.item.unwrap().uri, "spotify:track:two");

        backend.pause().await.unwrap();
        assert_eq!(
            backend.state().await.unwrap().status,
            PlaybackStatus::Paused
        );
    }

    #[tokio::test]
    async fn activates_and_retries_when_no_active_device() {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let activations = Arc::new(AtomicUsize::new(0));
        let plays = Arc::new(AtomicUsize::new(0));

        let server_activations = Arc::clone(&activations);
        let server_plays = Arc::clone(&plays);
        tokio::spawn(async move {
            loop {
                let (stream, _) = listener.accept().await.unwrap();
                let activations = Arc::clone(&server_activations);
                let plays = Arc::clone(&server_plays);
                tokio::spawn(async move {
                    let Ok(mut ws) = accept_async(stream).await else {
                        return;
                    };
                    while let Some(Ok(message)) = ws.next().await {
                        let Message::Text(text) = message else {
                            continue;
                        };
                        let Ok(value) = serde_json::from_str::<Value>(text.as_str()) else {
                            continue;
                        };
                        match value.get("command").and_then(Value::as_str) {
                            Some("activate") => {
                                activations.fetch_add(1, Ordering::SeqCst);
                                let _ = ws
                                    .send(Message::Text(
                                        json!({"type": "command_result", "command": "activate"})
                                            .to_string()
                                            .into(),
                                    ))
                                    .await;
                            }
                            Some("play") => {
                                let attempt = plays.fetch_add(1, Ordering::SeqCst) + 1;
                                let reply = if attempt == 1 {
                                    json!({
                                        "type": "error",
                                        "message": "404 Not Found: {\"error\":{\"status\":404,\"message\":\"Player command failed: No active device found\",\"reason\":\"NO_ACTIVE_DEVICE\"}}"
                                    })
                                } else {
                                    json!({"type": "command_result", "command": "play"})
                                };
                                let _ = ws.send(Message::Text(reply.to_string().into())).await;
                            }
                            _ => {}
                        }
                    }
                });
            }
        });

        let backend = SoloistBackend::new(format!("ws://{addr}"));
        backend.play_uri("spotify:track:two").await.unwrap();
        assert_eq!(activations.load(Ordering::SeqCst), 1);
        assert_eq!(plays.load(Ordering::SeqCst), 2);
    }
}
