use std::{env, fs::File, io::Write, net::SocketAddr, sync::Arc, time::Duration};

use anyhow::{Context, Result, bail};
use bytes::Bytes;
use futures_util::{SinkExt, StreamExt};
use serde_json::{Value, json};
use tokio::{
    net::{TcpListener, TcpStream},
    time::{Instant, MissedTickBehavior, interval_at},
};
use tokio_tungstenite::{WebSocketStream, accept_async, tungstenite::Message};
use tracing::{debug, info, warn};

use crate::{
    asr::AsrError,
    auth::{generate_nonce, now_unix, timestamp_fresh, verify_hmac},
    catalog::CatalogError,
    error::ProtocolError,
    intent::{Command, Parser},
    player::{ControllerError, PlaybackState, PlayerError},
    protocol::{
        AudioFrame, AudioFrameType, AudioParams, Auth, Challenge, ConfigSet, ControlMessage,
        ErrorPayload, Feedback, Hello, HelloOk, Limits, Media, SessionEnd, SessionStart, TtsDone,
        UtteranceEnd, UtteranceStart, message_to_string,
    },
    session::SessionLease,
    state::AppState,
};

type Ws = WebSocketStream<TcpStream>;

pub async fn serve(state: Arc<AppState>) -> Result<()> {
    let addr: SocketAddr = state
        .config
        .daemon
        .bind
        .parse()
        .context("invalid daemon.bind")?;
    let listener = TcpListener::bind(addr)
        .await
        .with_context(|| format!("failed to bind {addr}"))?;
    info!(%addr, "voicemusicd listening");
    serve_on(listener, state).await
}

pub async fn serve_on(listener: TcpListener, state: Arc<AppState>) -> Result<()> {
    loop {
        let (stream, peer) = listener.accept().await?;
        let state = Arc::clone(&state);
        tokio::spawn(async move {
            handle_connection(stream, peer, state).await;
        });
    }
}

async fn handle_connection(stream: TcpStream, peer: SocketAddr, state: Arc<AppState>) {
    let mut ws = match accept_async(stream).await {
        Ok(ws) => ws,
        Err(err) => {
            warn!(%peer, error = %err, "WebSocket handshake failed");
            return;
        }
    };

    if let Err(err) = run_session(&mut ws, &state).await {
        if let Some(protocol) = err.downcast_ref::<ProtocolError>() {
            debug!(%peer, code = protocol.code, "closing with protocol error");
            if let Err(send_err) = send_error(&mut ws, protocol).await {
                debug!(%peer, error = %send_err, "failed to send protocol error");
            }
        } else {
            warn!(%peer, error = %err, "connection failed");
        }
        let _ = ws.close(None).await;
    }
}

struct Handshake {
    hello: Hello,
    lease: SessionLease,
}

async fn run_session(ws: &mut Ws, state: &Arc<AppState>) -> Result<()> {
    let Handshake { hello, lease } = handshake(ws, state).await?;
    info!(
        device_id = %hello.device_id,
        session_id = %lease.session_id(),
        "device authenticated"
    );

    let mut tracker = AudioTracker::default();
    let mut heartbeat = interval_at(
        Instant::now() + Duration::from_secs(5),
        Duration::from_secs(5),
    );
    heartbeat.set_missed_tick_behavior(MissedTickBehavior::Delay);

    loop {
        tokio::select! {
            _ = heartbeat.tick() => {
                ws.send(Message::Ping(Bytes::new())).await?;
            }
            incoming = ws.next() => {
                match incoming {
                    None => break,
                    Some(Err(err)) => {
                        warn!(device_id = %hello.device_id, error = %err, "WebSocket read failed");
                        break;
                    }
                    Some(Ok(Message::Text(text))) => {
                        match handle_text(
                            ws,
                            state,
                            &lease,
                            text.as_str(),
                            &mut tracker,
                        ).await? {
                            Dispatch::Continue => {}
                            Dispatch::Close => break,
                        }
                    }
                    Some(Ok(Message::Binary(data))) => {
                        handle_audio(&data, &mut tracker)?;
                    }
                    Some(Ok(Message::Ping(payload))) => {
                        ws.send(Message::Pong(payload)).await?;
                    }
                    Some(Ok(Message::Pong(_))) => {}
                    Some(Ok(Message::Close(frame))) => {
                        info!(device_id = %hello.device_id, ?frame, "device closed connection");
                        break;
                    }
                    Some(Ok(Message::Frame(_))) => {}
                }
            }
        }
    }

    info!(
        device_id = %hello.device_id,
        session_id = %lease.session_id(),
        frames = tracker.frames,
        samples = tracker.samples,
        degraded = tracker.degraded,
        "session ended"
    );
    Ok(())
}

async fn handshake(ws: &mut Ws, state: &Arc<AppState>) -> Result<Handshake> {
    let first = recv_control(ws, Duration::from_secs(5)).await?;
    if first.kind != "hello" {
        return Err(ProtocolError::bad_message("expected hello").into());
    }
    let hello: Hello = first.payload()?;
    if hello.proto_version != crate::protocol::PROTOCOL_VERSION {
        return Err(ProtocolError::protocol(format!(
            "unsupported proto_version {}",
            hello.proto_version
        ))
        .into());
    }
    if !state.config.daemon.allow_any_device
        && !state
            .config
            .daemon
            .device_allowlist
            .iter()
            .any(|id| id == &hello.device_id)
    {
        return Err(ProtocolError::auth("device is not allowlisted").into());
    }

    let server_nonce = generate_nonce();
    let server_time = now_unix();
    send_json(
        ws,
        "challenge",
        serde_json::to_value(Challenge {
            server_nonce: server_nonce.clone(),
            server_time,
        })?,
    )
    .await?;

    let auth_message = recv_control(ws, Duration::from_secs(5)).await?;
    if auth_message.kind != "auth" {
        return Err(ProtocolError::bad_message("expected auth").into());
    }
    let auth: Auth = auth_message.payload()?;
    if auth.client_nonce.is_empty() || auth.client_nonce.len() > 128 {
        return Err(ProtocolError::auth("invalid client nonce").into());
    }
    if !timestamp_fresh(auth.timestamp, now_unix()) {
        return Err(ProtocolError::auth("timestamp outside the allowed window").into());
    }
    if !verify_hmac(
        state.psk(),
        &hello.device_id,
        &server_nonce,
        &auth.client_nonce,
        auth.timestamp,
        &auth.hmac,
    ) {
        return Err(ProtocolError::auth("HMAC verification failed").into());
    }
    if !state
        .replay
        .check_and_insert(&hello.device_id, &server_nonce, server_time)
    {
        return Err(ProtocolError::auth("replayed authentication").into());
    }

    let lease = acquire_lease(state, &hello.device_id).await?;
    let hello_ok = HelloOk {
        session_id: lease.session_id().to_owned(),
        audio: AudioParams {
            sample_rate: state.config.audio.sample_rate,
            channels: state.config.audio.channels,
            frame_ms: state.config.audio.frame_ms,
        },
        limits: Limits::default(),
        server_time: now_unix(),
    };
    send_json(ws, "hello_ok", serde_json::to_value(hello_ok)?).await?;

    Ok(Handshake { hello, lease })
}

async fn acquire_lease(state: &Arc<AppState>, device_id: &str) -> Result<SessionLease> {
    // A device that just rebooted can reconnect before the old TCP connection
    // is reaped. Wait briefly for that lease instead of failing the handshake.
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        match state.sessions.begin(device_id) {
            Ok(lease) => return Ok(lease),
            Err(err) if err.code == "session_exists" && Instant::now() < deadline => {
                debug!(device_id, "waiting for stale session lease to drop");
                tokio::time::sleep(Duration::from_millis(250)).await;
            }
            Err(err) => return Err(err.into()),
        }
    }
}

async fn recv_control(ws: &mut Ws, timeout: Duration) -> Result<ControlMessage> {
    let deadline = Instant::now() + timeout;
    loop {
        let remaining = deadline.saturating_duration_since(Instant::now());
        if remaining.is_zero() {
            return Err(ProtocolError::new("timeout", "control message timed out", true).into());
        }
        match tokio::time::timeout(remaining, ws.next()).await {
            Err(_) => {
                return Err(
                    ProtocolError::new("timeout", "control message timed out", true).into(),
                );
            }
            Ok(None) => bail!("connection closed while waiting for control message"),
            Ok(Some(Err(err))) => return Err(err.into()),
            Ok(Some(Ok(Message::Text(text)))) => {
                return Ok(ControlMessage::parse(text.as_str())?);
            }
            Ok(Some(Ok(Message::Ping(payload)))) => {
                ws.send(Message::Pong(payload)).await?;
            }
            Ok(Some(Ok(Message::Pong(_))) | Some(Ok(Message::Frame(_)))) => {}
            Ok(Some(Ok(Message::Binary(_)))) => {
                return Err(ProtocolError::bad_message("expected a control text frame").into());
            }
            Ok(Some(Ok(Message::Close(_)))) => bail!("connection closed while waiting for control"),
        }
    }
}

enum Dispatch {
    Continue,
    Close,
}

async fn handle_text(
    ws: &mut Ws,
    state: &Arc<AppState>,
    lease: &SessionLease,
    text: &str,
    tracker: &mut AudioTracker,
) -> Result<Dispatch> {
    let message = ControlMessage::parse(text)?;
    match message.kind.as_str() {
        "ping" => {
            send_json(ws, "pong", json!({})).await?;
        }
        "config.set" => {
            let config: ConfigSet = message.payload()?;
            state.set_tts_enabled(config.tts_enabled);
            info!(
                device_id = %lease.device_id(),
                tts_enabled = config.tts_enabled,
                "device config updated"
            );
            send_json(ws, "ack", json!({"tts_enabled": config.tts_enabled})).await?;
        }
        "session.start" => {
            let start: SessionStart = message.payload()?;
            send_json(
                ws,
                "session.started",
                json!({
                    "session_id": lease.session_id(),
                    "reason": start.reason,
                }),
            )
            .await?;
        }
        "utterance.start" => {
            let start: UtteranceStart = message.payload()?;
            if start.utterance_id.is_empty() {
                return Err(ProtocolError::bad_message("utterance_id is empty").into());
            }
            tracker.begin_utterance(start.utterance_id.clone(), start.wake_offset_ms);
            debug!(
                device_id = %lease.device_id(),
                utterance_id = %start.utterance_id,
                pre_roll_ms = start.pre_roll_ms,
                wake_offset_ms = start.wake_offset_ms,
                "utterance started"
            );
        }
        "utterance.end" => {
            let end: UtteranceEnd = message.payload()?;
            let pcm = tracker.take_pcm();
            dump_utterance(&pcm, &end.utterance_id);
            info!(
                device_id = %lease.device_id(),
                utterance_id = %end.utterance_id,
                reason = %end.reason,
                sample_offset = end.sample_offset,
                frames = tracker.frames,
                samples = pcm.len(),
                degraded = tracker.degraded,
                "utterance ended"
            );
            tracker.utterance_id = None;

            if pcm.is_empty() {
                send_json(
                    ws,
                    "feedback",
                    serde_json::to_value(Feedback::error(
                        "no_audio",
                        "No audio was received for this utterance",
                        false,
                    ))?,
                )
                .await?;
                return Ok(Dispatch::Continue);
            }

            match state
                .asr
                .transcribe(&pcm, state.config.audio.sample_rate)
                .await
            {
                Ok(transcript) => {
                    let parsed = Parser::parse(&transcript.text);
                    debug!(
                        device_id = %lease.device_id(),
                        transcript = %transcript.text,
                        command = ?parsed.command,
                        confidence = parsed.confidence,
                        "transcript parsed"
                    );
                    let feedback = execute_command(ws, state, parsed.command).await?;
                    send_json(ws, "feedback", serde_json::to_value(feedback)?).await?;
                }
                Err(err) => {
                    warn!(device_id = %lease.device_id(), error = %err, "ASR failed");
                    send_json(ws, "feedback", serde_json::to_value(asr_feedback(&err))?).await?;
                }
            }
        }
        "media" => {
            let media: Media = message.payload()?;
            info!(
                device_id = %lease.device_id(),
                action = ?media.action,
                source = %media.source,
                "media action received"
            );
            let action_result = match media.action {
                crate::protocol::MediaAction::PlayPauseOrLast => {
                    state.player.play_pause_or_last().await
                }
                crate::protocol::MediaAction::Next => state.player.next().await,
                crate::protocol::MediaAction::Previous => state.player.previous().await,
            };
            match action_result {
                Ok(()) => {
                    let feedback = match state.player.state().await {
                        Ok(playback) => playback_feedback(&playback),
                        Err(_) => Feedback::state("sent"),
                    };
                    send_json(ws, "feedback", serde_json::to_value(feedback)?).await?;
                }
                Err(err) => {
                    let feedback = controller_feedback(&err);
                    send_json(ws, "feedback", serde_json::to_value(feedback)?).await?;
                }
            }
        }
        "tts.done" => {
            let done: TtsDone = message.payload()?;
            info!(
                device_id = %lease.device_id(),
                id = %done.id,
                reason = %done.reason,
                "TTS playback finished"
            );
        }
        "session.end" => {
            let end: SessionEnd = message.payload()?;
            info!(
                device_id = %lease.device_id(),
                reason = %end.reason,
                "device requested session end"
            );
            send_json(ws, "session.end", json!({"reason": "daemon_ack"})).await?;
            return Ok(Dispatch::Close);
        }
        "hello" | "auth" => {
            send_json(
                ws,
                "error",
                json!(ErrorPayload::from_protocol(&ProtocolError::bad_message(
                    "message is only valid during the handshake"
                ))),
            )
            .await?;
        }
        other => {
            send_json(
                ws,
                "error",
                json!(ErrorPayload::from_protocol(&ProtocolError::new(
                    "unknown_message",
                    format!("unknown message type {other:?}"),
                    false,
                ))),
            )
            .await?;
        }
    }
    Ok(Dispatch::Continue)
}

async fn execute_command(ws: &mut Ws, state: &Arc<AppState>, command: Command) -> Result<Feedback> {
    match command {
        Command::SetTts { enabled } => {
            if state.tts_enabled() == enabled {
                return Ok(Feedback {
                    state: "tts".to_owned(),
                    text: Some(format!(
                        "Voice is already {}",
                        if enabled { "on" } else { "off" }
                    )),
                    code: None,
                    retryable: None,
                });
            }
            state.set_tts_enabled(enabled);
            send_json(ws, "config.set", json!({"tts_enabled": enabled})).await?;
            Ok(Feedback {
                state: "sent".to_owned(),
                text: Some(if enabled {
                    "Voice on requested".to_owned()
                } else {
                    "Voice off requested".to_owned()
                }),
                code: None,
                retryable: None,
            })
        }
        Command::Pause => Ok(finish_controller(state.player.pause().await, state).await),
        Command::Resume => Ok(finish_controller(state.player.resume().await, state).await),
        Command::Next => match state.player.next().await {
            Ok(()) => Ok(Feedback {
                state: "sent".to_owned(),
                text: Some("Sent to Spotify".to_owned()),
                code: None,
                retryable: None,
            }),
            Err(err) => Ok(controller_feedback(&err)),
        },
        Command::Previous => match state.player.previous().await {
            Ok(()) => Ok(Feedback {
                state: "sent".to_owned(),
                text: Some("Sent to Spotify".to_owned()),
                code: None,
                retryable: None,
            }),
            Err(err) => Ok(controller_feedback(&err)),
        },
        Command::SetVolume { percent } => {
            Ok(finish_controller(state.player.set_volume(percent).await, state).await)
        }
        Command::AdjustVolume { delta } => {
            Ok(finish_controller(state.player.adjust_volume(delta).await, state).await)
        }
        Command::Mute => Ok(finish_controller(state.player.mute().await, state).await),
        Command::Unmute => Ok(finish_controller(state.player.unmute().await, state).await),
        Command::Seek { position_ms } => {
            Ok(finish_controller(state.player.seek(position_ms).await, state).await)
        }
        Command::SeekRelative { delta_ms } => {
            let current = match state.player.state().await {
                Ok(state) => state,
                Err(err) => return Ok(controller_feedback(&err)),
            };
            let target = (current.position_ms as i64 + delta_ms).max(0) as u64;
            Ok(finish_controller(state.player.seek(target).await, state).await)
        }
        Command::NowPlaying => match state.player.state().await {
            Ok(playback) => Ok(playback_feedback(&playback)),
            Err(err) => Ok(controller_feedback(&err)),
        },
        Command::TransferHere => Ok(finish_controller(state.player.activate().await, state).await),
        Command::PlayTrack { query } => match state.catalog.search_track(&query).await {
            Ok(track) => match state.player.play_uri(&track.uri).await {
                Ok(()) => Ok(Feedback {
                    state: "playing".to_owned(),
                    text: Some(track_text(&track.name, &track.artists)),
                    code: None,
                    retryable: None,
                }),
                Err(err) => Ok(controller_feedback(&err)),
            },
            Err(CatalogError::NoResults) if query.artist.is_none() => {
                // "play some Gustavo Cerati" arrives as a track query. If no
                // track matches, treat the text as an artist context.
                match state.catalog.search_artist(&query.title).await {
                    Ok(artist) => match state.catalog.play_artist_context(&artist.uri).await {
                        Ok(()) => {
                            Ok(confirm_playback(state, artist.name.clone()).await)
                        }
                        Err(err) => Ok(catalog_feedback(&err)),
                    },
                    Err(err) => Ok(catalog_feedback(&err)),
                }
            }
            Err(err) => Ok(catalog_feedback(&err)),
        },
        Command::PlayAlbum { query } => match state.catalog.search_album(&query).await {
            Ok(album) => match state.player.play_uri(&album.uri).await {
                Ok(()) => {
                    if let Err(err) = state
                        .player
                        .record_context(&album.uri, "album", &album.name)
                    {
                        warn!(error = %err, "failed to persist album context");
                    }
                    Ok(Feedback {
                        state: "playing".to_owned(),
                        text: Some(track_text(&album.name, &album.artists)),
                        code: None,
                        retryable: None,
                    })
                }
                Err(err) => Ok(controller_feedback(&err)),
            },
            Err(err) => Ok(catalog_feedback(&err)),
        },
        Command::PlayPlaylist { query, personal } => {
            match state.catalog.search_playlist(&query, personal).await {
                Ok(playlist) => match state.player.play_uri(&playlist.uri).await {
                    Ok(()) => {
                        if let Err(err) =
                            state
                                .player
                                .record_context(&playlist.uri, "playlist", &playlist.name)
                        {
                            warn!(error = %err, "failed to persist playlist context");
                        }
                        Ok(Feedback {
                            state: "playing".to_owned(),
                            text: Some(playlist.name),
                            code: None,
                            retryable: None,
                        })
                    }
                    Err(err) => Ok(controller_feedback(&err)),
                },
                Err(err) => Ok(catalog_feedback(&err)),
            }
        }
        Command::PlayArtist { query } => match state.catalog.search_artist(&query).await {
            Ok(artist) => match state.catalog.play_artist_context(&artist.uri).await {
                Ok(()) => {
                    Ok(confirm_playback(state, artist.name.clone()).await)
                }
                Err(err) => Ok(catalog_feedback(&err)),
            },
            Err(err) => Ok(catalog_feedback(&err)),
        },
        Command::QueueTrack { query } => match state.catalog.search_track(&query).await {
            Ok(track) => match state.player.queue_track(&track.uri).await {
                Ok(()) => Ok(Feedback {
                    state: "queued".to_owned(),
                    text: Some(track_text(&track.name, &track.artists)),
                    code: None,
                    retryable: None,
                }),
                Err(err) => Ok(controller_feedback(&err)),
            },
            Err(err) => Ok(catalog_feedback(&err)),
        },
        Command::PlayLikedSongs => Ok(Feedback::error(
            "unsupported",
            "Liked Songs playback is not wired yet",
            false,
        )),
        Command::Like | Command::Dislike | Command::ClearQueue => Ok(Feedback::error(
            "unsupported",
            "That command is not implemented yet",
            false,
        )),
        Command::Shuffle { .. } | Command::Repeat { .. } => Ok(Feedback::error(
            "unsupported",
            "Shuffle and repeat are not wired yet",
            false,
        )),
        Command::Clarify { question, .. } => Ok(Feedback {
            state: "clarify".to_owned(),
            text: Some(question),
            code: None,
            retryable: None,
        }),
        Command::Unknown { text } => Ok(Feedback::error(
            "unknown_command",
            format!("I didn't understand: {text}"),
            true,
        )),
    }
}

async fn finish_controller(result: Result<(), ControllerError>, state: &Arc<AppState>) -> Feedback {
    match result {
        Ok(()) => match state.player.state().await {
            Ok(playback) => playback_feedback(&playback),
            Err(_) => Feedback::state("sent"),
        },
        Err(err) => controller_feedback(&err),
    }
}

fn track_text(name: &str, artists: &[String]) -> String {
    if artists.is_empty() {
        name.to_owned()
    } else {
        format!("{name} — {}", artists.join(", "))
    }
}

fn catalog_feedback(error: &CatalogError) -> Feedback {
    match error {
        CatalogError::NotAuthorized => Feedback::error(
            "spotify_not_authorized",
            "Spotify Web API is not authorized; run tools/spotify_auth.py",
            false,
        ),
        CatalogError::NoResults => {
            Feedback::error("not_found", "I couldn't find that on Spotify", true)
        }
        CatalogError::Http(message) => {
            warn!(error = %message, "Spotify request failed");
            Feedback::error("spotify_error", "Spotify request failed", true)
        }
        CatalogError::Parse(message) => {
            warn!(error = %message, "Spotify response parse failed");
            Feedback::error(
                "spotify_error",
                "Spotify returned an invalid response",
                true,
            )
        }
        CatalogError::Storage(message) => {
            warn!(error = %message, "Spotify token storage failed");
            Feedback::error("spotify_auth_error", "Spotify token storage failed", false)
        }
    }
}

fn asr_feedback(error: &AsrError) -> Feedback {
    match error {
        AsrError::Unavailable(message) => {
            Feedback::error("asr_unavailable", message.clone(), false)
        }
        AsrError::Process(message) => Feedback::error("asr_error", message.clone(), true),
        AsrError::Timeout => Feedback::error("asr_timeout", "ASR timed out", true),
        AsrError::Empty => Feedback::error("asr_empty", "Didn't catch that", true),
        AsrError::Io(message) => Feedback::error("asr_io", message.clone(), true),
    }
}

async fn confirm_playback(state: &Arc<AppState>, fallback_text: String) -> Feedback {
    for attempt in 0..4 {
        if let Ok(playback) = state.player.state().await {
            if playback.item.is_some() {
                return playback_feedback(&playback);
            }
            if attempt == 3 {
                return Feedback {
                    state: playback.status.as_str().to_owned(),
                    text: Some(fallback_text),
                    code: None,
                    retryable: None,
                };
            }
        }
        if attempt < 3 {
            tokio::time::sleep(Duration::from_millis(150)).await;
        }
    }
    Feedback {
        state: "sent".to_owned(),
        text: Some(fallback_text),
        code: None,
        retryable: None,
    }
}

fn playback_feedback(state: &PlaybackState) -> Feedback {
    let text = state.item.as_ref().map(|track| {
        if track.artists.is_empty() {
            track.name.clone()
        } else {
            format!("{} — {}", track.name, track.artists.join(", "))
        }
    });
    Feedback {
        state: state.status.as_str().to_owned(),
        text,
        code: None,
        retryable: None,
    }
}

fn controller_feedback(error: &ControllerError) -> Feedback {
    match error {
        ControllerError::NothingToResume => {
            Feedback::error("nothing_to_resume", "Nothing to resume", false)
        }
        ControllerError::StateUnavailable => {
            Feedback::error("player_unavailable", "Player state is unavailable", true)
        }
        ControllerError::Unconfirmed => {
            Feedback::error("unconfirmed", "Sent, not confirmed", false)
        }
        ControllerError::StateStore(message) => {
            Feedback::error("state_store_error", message.clone(), false)
        }
        ControllerError::Player(PlayerError::NotLoggedIn) => {
            Feedback::error("spotify_not_logged_in", "Spotify is not logged in", false)
        }
        ControllerError::Player(PlayerError::Rejected(message)) => {
            Feedback::error("player_rejected", message.clone(), false)
        }
        ControllerError::Player(PlayerError::Unsupported(message)) => {
            Feedback::error("unsupported", message.clone(), false)
        }
        ControllerError::Player(PlayerError::Transport(message)) => {
            Feedback::error("player_unavailable", message.clone(), true)
        }
        ControllerError::Player(PlayerError::Timeout) => {
            Feedback::error("player_timeout", "Player timed out", true)
        }
        ControllerError::Player(PlayerError::Protocol(message)) => {
            Feedback::error("player_protocol", message.clone(), true)
        }
    }
}

fn dump_utterance(pcm: &[i16], id: &str) {
    if env::var_os("VOICEMUSIC_DUMP_AUDIO").is_none() {
        return;
    }
    let safe: String = id
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || *c == '-' || *c == '_')
        .collect();
    let path = format!("/tmp/opencode/utterance-{safe}-{}.wav", now_unix());
    let Ok(mut file) = File::create(&path) else {
        warn!(path, "failed to create audio debug dump");
        return;
    };
    let data_len = (pcm.len() * 2) as u32;
    let mut header = Vec::with_capacity(44);
    header.extend_from_slice(b"RIFF");
    header.extend_from_slice(&(36 + data_len).to_le_bytes());
    header.extend_from_slice(b"WAVEfmt ");
    header.extend_from_slice(&16u32.to_le_bytes());
    header.extend_from_slice(&1u16.to_le_bytes());
    header.extend_from_slice(&1u16.to_le_bytes());
    header.extend_from_slice(&16000u32.to_le_bytes());
    header.extend_from_slice(&32000u32.to_le_bytes());
    header.extend_from_slice(&2u16.to_le_bytes());
    header.extend_from_slice(&16u16.to_le_bytes());
    header.extend_from_slice(b"data");
    header.extend_from_slice(&data_len.to_le_bytes());
    if file.write_all(&header).is_err() {
        return;
    }
    let bytes: Vec<u8> = pcm.iter().flat_map(|s| s.to_le_bytes()).collect();
    if file.write_all(&bytes).is_err() {
        return;
    }
    info!(path, samples = pcm.len(), "wrote audio debug dump");
}

fn handle_audio(data: &[u8], tracker: &mut AudioTracker) -> Result<()> {
    let frame = AudioFrame::parse(data)?;
    if frame.frame_type != AudioFrameType::Mic {
        return Err(ProtocolError::bad_message("daemon received TTS audio").into());
    }
    tracker.observe(&frame)
}

#[derive(Debug, Default)]
struct AudioTracker {
    expected_sequence: Option<u32>,
    last_sample_offset: Option<u32>,
    utterance_id: Option<String>,
    wake_offset_samples: usize,
    pcm: Vec<i16>,
    frames: u64,
    samples: u64,
    degraded: bool,
}

const MAX_UTTERANCE_SAMPLES: usize = 16_000 * 30;

impl AudioTracker {
    fn begin_utterance(&mut self, id: impl Into<String>, wake_offset_ms: u32) {
        self.utterance_id = Some(id.into());
        self.wake_offset_samples = wake_offset_ms as usize * 16;
        self.pcm.clear();
    }

    fn take_pcm(&mut self) -> Vec<i16> {
        std::mem::take(&mut self.pcm)
    }

    fn observe(&mut self, frame: &AudioFrame) -> Result<()> {
        if let Some(expected) = self.expected_sequence {
            if frame.sequence != expected {
                warn!(
                    expected,
                    actual = frame.sequence,
                    "audio sequence gap or reordering"
                );
            }
        }

        let frame_samples = (frame.payload.len() / 2) as u32;
        if let Some(last_offset) = self.last_sample_offset {
            let expected_offset = last_offset.saturating_add(frame_samples);
            if frame.sample_offset < last_offset {
                return Err(ProtocolError::bad_message("sample offset moved backwards").into());
            }
            let missing = frame.sample_offset.saturating_sub(expected_offset);
            if missing > 0 {
                warn!(missing_samples = missing, "audio sample gap");
                if u64::from(missing) > 8_000 {
                    self.degraded = true;
                }
            }
        }

        if self.utterance_id.is_some() && self.pcm.len() < MAX_UTTERANCE_SAMPLES {
            let mut payload = &frame.payload[..];
            if self.wake_offset_samples > 0 {
                let available = payload.len() / 2;
                let skip = self.wake_offset_samples.min(available);
                self.wake_offset_samples -= skip;
                payload = &payload[skip * 2..];
            }
            let samples = payload.len() / 2;
            let remaining = MAX_UTTERANCE_SAMPLES - self.pcm.len();
            let take = remaining.min(samples);
            for chunk in payload[..take * 2].chunks_exact(2) {
                self.pcm.push(i16::from_le_bytes([chunk[0], chunk[1]]));
            }
            if take < samples {
                self.degraded = true;
            }
        } else {
            self.degraded = true;
        }

        self.expected_sequence = Some(frame.sequence.wrapping_add(1));
        self.last_sample_offset = Some(frame.sample_offset.saturating_add(frame_samples));
        self.frames += 1;
        self.samples += u64::from(frame_samples);
        Ok(())
    }
}

async fn send_json(ws: &mut Ws, kind: &str, payload: Value) -> Result<()> {
    let text = message_to_string(kind, payload)?;
    ws.send(Message::Text(text.into())).await?;
    Ok(())
}

async fn send_error(ws: &mut Ws, error: &ProtocolError) -> Result<()> {
    send_json(ws, "error", json!(ErrorPayload::from_protocol(error))).await
}
