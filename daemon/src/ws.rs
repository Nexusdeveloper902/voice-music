use std::{
    env,
    fs::{self, File},
    io::Write,
    net::SocketAddr,
    path::PathBuf,
    sync::{
        Arc,
        atomic::{AtomicU64, Ordering},
    },
    time::Duration,
};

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
    asr::{AsrError, Transcript},
    auth::{generate_nonce, now_unix, timestamp_fresh, verify_hmac},
    catalog::{CatalogError, TrackCandidate},
    error::ProtocolError,
    intent::{Command, Parser, TrackQuery},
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
    // The daemon owns the runtime TTS choice; send it so a reconnecting board
    // does not re-enable voice with its power-on default.
    send_json(
        ws,
        "config.set",
        json!({"tts_enabled": state.tts_enabled()}),
    )
    .await?;

    // Give the device a valid clock immediately, before the first two-second
    // media poll. The poll supplies real metadata if anything is playing.
    send_json(ws, "media_state", standby_media_state_json()).await?;

    let mut tracker = AudioTracker::default();
    let mut pending: Option<TrackCandidate> = None;
    let mut heartbeat = interval_at(
        Instant::now() + Duration::from_secs(5),
        Duration::from_secs(5),
    );
    heartbeat.set_missed_tick_behavior(MissedTickBehavior::Delay);
    let mut media_sync = interval_at(
        Instant::now() + Duration::from_secs(2),
        Duration::from_secs(2),
    );
    media_sync.set_missed_tick_behavior(MissedTickBehavior::Delay);

    loop {
        tokio::select! {
            _ = heartbeat.tick() => {
                ws.send(Message::Ping(Bytes::new())).await?;
            }
            _ = media_sync.tick() => {
                // Do not block the audio reader with a player query while the
                // board is streaming an utterance.
                if tracker.utterance_id.is_none() {
                    send_media_state(ws, state).await?;
                }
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
                            &mut pending,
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
    // is reaped. Give the old handler a short chance to close, then let the new
    // connection take over the device instead of rejecting it with
    // session_exists (which used to strand the ESP32 until a manual reset).
    let deadline = Instant::now() + Duration::from_secs(1);
    loop {
        match state.sessions.begin(device_id) {
            Ok(lease) => return Ok(lease),
            Err(err) if err.code == "session_exists" && Instant::now() < deadline => {
                tokio::time::sleep(Duration::from_millis(100)).await;
            }
            Err(err) if err.code == "session_exists" => {
                debug!(device_id, "taking over stale session lease");
                return state
                    .sessions
                    .begin_replacing(device_id)
                    .map_err(Into::into);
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

/// Strip streaming suffixes for a shorter spoken question.
fn display_title(name: &str) -> &str {
    let lower = name.to_ascii_lowercase();
    for marker in [
        " - remaster",
        " - live",
        " (live",
        " - en vivo",
        " - versión",
        " - version",
        " - deluxe",
        " - edit",
    ] {
        if let Some(index) = lower.find(marker) {
            return name[..index].trim();
        }
    }
    name
}

fn confirm_question(track: &TrackCandidate) -> String {
    let title = display_title(&track.name);
    match track.artists.first() {
        Some(artist) if !artist.is_empty() => format!("¿{title} de {artist}?"),
        _ => format!("¿{title}?"),
    }
}

/// Conversational acknowledgements: drop them silently instead of showing an
/// error.  "no"/"si"/"yes" are only reached here when no confirmation is pending.
fn is_ignorable_transcript(text: &str) -> bool {
    // A Japanese/Chinese/Korean hallucination on noise is not a command.
    let cjk = text
        .chars()
        .any(|c| matches!(c as u32, 0x3040..=0x30FF | 0x3400..=0x9FFF | 0xAC00..=0xD7AF));
    if cjk && !text.chars().any(|c| c.is_ascii_alphabetic()) {
        return true;
    }
    let normalized = text
        .to_lowercase()
        .chars()
        .map(|c| if c.is_alphanumeric() { c } else { ' ' })
        .collect::<String>()
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");
    if normalized.is_empty() {
        return true;
    }
    matches!(
        normalized.as_str(),
        "gracias"
            | "muchas gracias"
            | "mil gracias"
            | "muchisimas gracias"
            | "muchísimas gracias"
            | "gracias por todo"
            | "thank you"
            | "thanks"
            | "thank you very much"
            | "thx"
            | "ty"
            | "ok"
            | "okay"
            | "vale"
            | "listo"
            | "perfecto"
            | "bueno"
            | "bien"
            | "genial"
            | "cool"
            | "nice"
            | "great"
            | "awesome"
            | "de nada"
            | "no problem"
            | "no hay problema"
            | "por favor"
            | "please"
            | "ya"
            | "si"
            | "sí"
            | "yes"
            | "no"
            | "nope"
            | "oh"
            | "huh"
            | "y"
            | "what do you think"
            | "what do you think about that"
            | "dale"
    )
}

/// A bare artist request is short and has no announcement punctuation.  This
/// keeps the loose artist recovery from turning the device's own now-playing
/// TTS ("Crimen — Gustavo Cerati") into a new `PlayArtist` request.
fn looks_like_bare_artist(text: &str) -> bool {
    let trimmed = text.trim().trim_end_matches(['.', ',', '!', '?', ';']);
    if trimmed.is_empty() {
        return false;
    }
    let announcement = trimmed
        .chars()
        .any(|c| matches!(c, ':' | '—' | '–' | '¿' | '¡' | '*' | '?' | '!'));
    !announcement && trimmed.split_whitespace().count() <= 3
}

/// The 8 s follow-up window is deliberately limited to controls.  New songs
/// and artists require a fresh wake phrase, so a confirmation TTS such as
/// "Zoom — Soda Stereo" cannot re-trigger an artist context.
fn is_followup_control(command: &Command) -> bool {
    matches!(
        command,
        Command::Pause
            | Command::Stop
            | Command::Sleep
            | Command::Wake
            | Command::Resume
            | Command::Next
            | Command::Previous
            | Command::SetVolume { .. }
            | Command::AdjustVolume { .. }
            | Command::Mute
            | Command::Unmute
            | Command::Seek { .. }
            | Command::SeekRelative { .. }
            | Command::Shuffle { .. }
            | Command::Repeat { .. }
            | Command::NowPlaying
            | Command::ClearQueue
            | Command::TransferHere
            | Command::SetTts { .. }
            | Command::Like
            | Command::Dislike
    )
}

fn confirmation_answer(text: &str) -> Option<bool> {
    // Whisper can wrap a one-word answer in noise ("¿Estás listo? Sí."), so a
    // short answer counts if either the first or the last word is yes/no.
    let answer = text.to_ascii_lowercase();
    let words: Vec<&str> = answer
        .split(|ch: char| {
            ch.is_whitespace() || matches!(ch, ',' | '.' | '!' | '?' | ';' | ':' | '¿' | '¡')
        })
        .filter(|word| !word.is_empty())
        .collect();
    const YES: [&str; 23] = [
        "yes",
        "yeah",
        "yep",
        "yup",
        "sure",
        "ok",
        "okay",
        "correct",
        "si",
        "sí",
        "claro",
        "dale",
        "correcto",
        "vale",
        "exacto",
        "afirmativo",
        "supuesto",
        "obvio",
        "eso",
        "esa",
        "ese",
        "hágale",
        "hagale",
    ];
    const NO: [&str; 12] = [
        "no", "nope", "nah", "cancel", "cancelar", "negative", "stop", "not", "nel", "nop", "nada",
        "negativo",
    ];

    // Word splitting is fragile for short answers: Whisper often emits "y es"
    // for "yes" or "y e s" for a slow answer.  Compare the compact form too.
    let compact: String = words.concat();
    const YES_COMPACT: [&str; 16] = [
        "yes",
        "yeah",
        "yep",
        "yup",
        "sure",
        "ok",
        "okay",
        "correct",
        "si",
        "sí",
        "claro",
        "dale",
        "correcto",
        "vale",
        "exacto",
        "afirmativo",
    ];
    const NO_COMPACT: [&str; 6] = ["no", "nope", "nah", "nel", "nop", "negativo"];
    if YES_COMPACT.contains(&compact.as_str()) {
        return Some(true);
    }
    if NO_COMPACT.contains(&compact.as_str()) {
        return Some(false);
    }

    let first = words.first().copied().unwrap_or("");
    let last = words.last().copied().unwrap_or("");
    let short = words.len() <= 6;
    if YES.contains(&first) || (short && YES.contains(&last)) {
        return Some(true);
    }
    if NO.contains(&first) || (short && NO.contains(&last)) {
        return Some(false);
    }
    None
}

/// Turn a correction ("no, I mean Fantasma by Gustavo Cerati") into a command.
fn correction_text(text: &str) -> String {
    let mut rest = text.trim().to_owned();
    loop {
        let lower = rest.to_ascii_lowercase();
        let prefix = [
            "no,",
            "no ",
            "nope,",
            "nope ",
            "i mean ",
            "i meant ",
            "quiero decir ",
            "me refiero a ",
            "digo ",
        ]
        .into_iter()
        .find(|prefix| lower.starts_with(prefix));
        let Some(prefix) = prefix else {
            break;
        };
        rest = rest[prefix.len()..].trim().to_owned();
    }
    if rest.is_empty() {
        return rest;
    }
    let lower = rest.to_ascii_lowercase();
    // Do not turn a captured question or noise into a play request.
    if [
        "did you mean",
        "do you mean",
        "estas listo",
        "estás listo",
        "quisiste decir",
    ]
    .iter()
    .any(|phrase| lower.starts_with(phrase))
    {
        return String::new();
    }
    if [
        "play",
        "pon",
        "ponme",
        "reproduce",
        "put on",
        "quiero escuchar",
        "listen to",
        "hear",
    ]
    .iter()
    .any(|verb| lower.starts_with(verb))
    {
        return rest;
    }
    if lower.contains(" by ") || lower.contains(" de ") || lower.contains(" from ") {
        return format!("play {rest}");
    }
    String::new()
}

async fn transcribe_with_fallback(
    state: &Arc<AppState>,
    pcm: &[i16],
    sample_rate: u32,
) -> Result<Transcript, AsrError> {
    let first = state.asr.transcribe(pcm, sample_rate).await?;
    if first.language != "auto"
        || !matches!(Parser::parse(&first.text).command, Command::Unknown { .. })
        || first.text.split_whitespace().count() > 10
    {
        return Ok(first);
    }

    // Short commands are easy for Whisper's language detection to mislabel
    // (e.g. English "turn off the music" as Russian or Spanish). Retry the
    // same audio with the two languages this household actually uses, and
    // only accept a retry that the parser can execute.
    for language in ["en", "es"] {
        if let Ok(alt) = state
            .asr
            .transcribe_language(pcm, sample_rate, language)
            .await
        {
            if !matches!(Parser::parse(&alt.text).command, Command::Unknown { .. }) {
                debug!(
                    language = language,
                    transcript = %alt.text,
                    "ASR language fallback resolved an unknown transcript"
                );
                return Ok(alt);
            }
        }
    }
    Ok(first)
}

async fn handle_text(
    ws: &mut Ws,
    state: &Arc<AppState>,
    lease: &SessionLease,
    text: &str,
    tracker: &mut AudioTracker,
    pending: &mut Option<TrackCandidate>,
) -> Result<Dispatch> {
    let message = ControlMessage::parse(text)?;
    match message.kind.as_str() {
        "ping" => {
            send_json(ws, "pong", json!({})).await?;
        }
        "diag" => {
            let diag: Value = message.payload()?;
            info!(device_id = %lease.device_id(), diag = %diag, "device diag");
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
            let wake_preroll = tracker.take_wake_preroll();
            dump_utterance(&pcm, &end.utterance_id);
            if !wake_preroll.is_empty() {
                dump_utterance(&wake_preroll, &format!("{}-pre", end.utterance_id));
            }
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

            if end.reason == "no_speech" {
                // The firmware's VAD can miss a short answer ("yes"). Only
                // discard the capture when it really is silent.
                let rms = if pcm.is_empty() {
                    0.0
                } else {
                    (pcm.iter()
                        .map(|sample| (*sample as f64) * (*sample as f64))
                        .sum::<f64>()
                        / pcm.len() as f64)
                        .sqrt()
                };
                if rms < 250.0 {
                    if pending.take().is_some() {
                        let feedback = Feedback {
                            state: "cancelled".to_owned(),
                            text: Some("No answer".to_owned()),
                            code: None,
                            retryable: None,
                        };
                        send_feedback(ws, state, &feedback).await?;
                    }
                    return Ok(Dispatch::Continue);
                }
            }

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

            match transcribe_with_fallback(state, &pcm, state.config.audio.sample_rate).await {
                Ok(transcript) => {
                    // A pending yes/no answer for the last spoken question.
                    let mut parse_text = transcript.text.clone();
                    if let Some(track) = pending.take() {
                        let words = transcript.text.split_whitespace().count();
                        match confirmation_answer(&transcript.text) {
                            Some(true) => {
                                let feedback = match state.player.play_uri(&track.uri).await {
                                    Ok(()) => Feedback {
                                        state: "playing".to_owned(),
                                        text: Some(track_text(&track.name, &track.artists)),
                                        code: None,
                                        retryable: None,
                                    },
                                    Err(err) => controller_feedback(&err),
                                };
                                send_feedback(ws, state, &feedback).await?;
                                return Ok(Dispatch::Continue);
                            }
                            Some(false) if words <= 3 => {
                                let feedback = Feedback {
                                    state: "cancelled".to_owned(),
                                    text: Some("Cancelled".to_owned()),
                                    code: None,
                                    retryable: None,
                                };
                                send_feedback(ws, state, &feedback).await?;
                                return Ok(Dispatch::Continue);
                            }
                            _ => {
                                // A correction ("no, I mean Fantasma by Gustavo
                                // Cerati") is parsed as a new command instead
                                // of asking again.
                                debug!(
                                    transcript = %transcript.text,
                                    "confirmation answer was not a plain yes/no; treating as a new command"
                                );
                                parse_text = correction_text(&transcript.text);
                                if parse_text.is_empty() {
                                    let feedback = Feedback {
                                        state: "cancelled".to_owned(),
                                        text: Some("Cancelled".to_owned()),
                                        code: None,
                                        retryable: None,
                                    };
                                    send_feedback(ws, state, &feedback).await?;
                                    return Ok(Dispatch::Continue);
                                }
                            }
                        }
                    }

                    if is_ignorable_transcript(&parse_text) {
                        debug!(transcript = %parse_text, "ignoring conversational acknowledgement");
                        send_feedback(ws, state, &Feedback::state("silent")).await?;
                        return Ok(Dispatch::Continue);
                    }

                    let parsed = Parser::parse(&parse_text);
                    debug!(
                        device_id = %lease.device_id(),
                        transcript = %parse_text,
                        command = ?parsed.command,
                        confidence = parsed.confidence,
                        "transcript parsed"
                    );
                    // A garbled sentence that still contains an artist the
                    // household listens to ("Leisom Cerati") should play that
                    // artist instead of failing as an unknown command.
                    let command = if end.reason == "clarify"
                        && matches!(parsed.command, Command::Unknown { .. })
                    {
                        // The clarify follow-up is "What would you like to
                        // play?"; a bare title is the expected answer.
                        match state.catalog.recover_artist(&parse_text) {
                            Some(name) => {
                                debug!(artist = %name, "clarify answer resolved as artist");
                                Command::PlayArtist {
                                    query: name.to_owned(),
                                }
                            }
                            None => Command::PlayTrack {
                                query: TrackQuery {
                                    title: parse_text.clone(),
                                    artist: None,
                                    album: None,
                                },
                            },
                        }
                    } else if matches!(parsed.command, Command::Unknown { .. })
                        && looks_like_bare_artist(&parse_text)
                    {
                        match state.catalog.recover_artist(&parse_text) {
                            Some(name) => {
                                debug!(artist = %name, "recovered unknown command as artist request");
                                Command::PlayArtist {
                                    query: name.to_owned(),
                                }
                            }
                            None => parsed.command,
                        }
                    } else {
                        parsed.command
                    };
                    // The follow-up window is for transport/volume controls.
                    // Never let the device's own TTS ("… Soda Stereo") become a
                    // new play command.
                    if end.reason == "followup" && !is_followup_control(&command) {
                        debug!(
                            command = ?command,
                            "ignoring non-control command in follow-up window"
                        );
                        send_followup_end(ws, state).await?;
                        return Ok(Dispatch::Continue);
                    }
                    // A phonetic near-miss to a known artist's track is
                    // confirmed before playing ("Phantasma" -> "Fantasma").
                    if let Command::PlayTrack { query } = &command {
                        if query.artist.is_none() {
                            if let Some((track, score)) =
                                state.catalog.phonetic_candidate(&query.title).await
                            {
                                if score < 0.90 {
                                    debug!(
                                        heard = %query.title,
                                        resolved = %track.name,
                                        score,
                                        "confirming phonetic title"
                                    );
                                    let question = confirm_question(&track);
                                    *pending = Some(track);
                                    let feedback = Feedback {
                                        state: "confirm".to_owned(),
                                        text: Some(question),
                                        code: None,
                                        retryable: None,
                                    };
                                    send_feedback(ws, state, &feedback).await?;
                                    return Ok(Dispatch::Continue);
                                }
                            }
                        }
                    }
                    let wants_followup =
                        !matches!(&command, Command::SetTts { .. } | Command::Clarify { .. });
                    let volume_command = matches!(
                        &command,
                        Command::SetVolume { .. }
                            | Command::AdjustVolume { .. }
                            | Command::Mute
                            | Command::Unmute
                    );
                    let mute_command = matches!(&command, Command::Mute | Command::Unmute);
                    if volume_command {
                        // Apply volume changes to the real volume, not the
                        // ducked one; re-duck afterwards.
                        stop_followup(state).await;
                    }
                    let followup_ok = wants_followup;
                    let feedback = execute_command(ws, state, command).await?;
                    send_feedback(ws, state, &feedback).await?;
                    if followup_ok
                        && feedback.state != "error"
                        && state.config.audio.followup_enabled
                    {
                        start_followup(
                            ws,
                            state,
                            !mute_command && state.config.audio.followup_duck,
                        )
                        .await?;
                    } else {
                        send_followup_end(ws, state).await?;
                    }
                }
                Err(err) => {
                    warn!(device_id = %lease.device_id(), error = %err, "ASR failed");
                    {
                        let feedback = asr_feedback(&err);
                        send_feedback(ws, state, &feedback).await?;
                    }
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
            let volume_action = matches!(
                media.action,
                crate::protocol::MediaAction::VolumeUp | crate::protocol::MediaAction::VolumeDown
            );
            let action_result = match media.action {
                crate::protocol::MediaAction::ToggleTts => {
                    let enabled = !state.tts_enabled();
                    let feedback = set_tts(ws, state, enabled).await?;
                    send_feedback(ws, state, &feedback).await?;
                    return Ok(Dispatch::Continue);
                }
                crate::protocol::MediaAction::PlayPauseOrLast => {
                    state.player.play_pause_or_last().await
                }
                crate::protocol::MediaAction::Next => state.player.next().await,
                crate::protocol::MediaAction::Previous => state.player.previous().await,
                crate::protocol::MediaAction::VolumeUp => state.player.adjust_volume(5).await,
                crate::protocol::MediaAction::VolumeDown => state.player.adjust_volume(-5).await,
            };
            match action_result {
                Ok(()) => {
                    if !volume_action {
                        state.set_standby(false);
                    }
                    let feedback = if volume_action {
                        Feedback::state("volume")
                    } else {
                        match state.player.state().await {
                            Ok(playback) => playback_feedback(&playback),
                            Err(_) => Feedback::state("sent"),
                        }
                    };
                    send_feedback(ws, state, &feedback).await?;
                }
                Err(err) => {
                    let feedback = controller_feedback(&err);
                    send_feedback(ws, state, &feedback).await?;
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
        "followup.end" => {
            stop_followup(state).await;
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

async fn set_tts(ws: &mut Ws, state: &Arc<AppState>, enabled: bool) -> Result<Feedback> {
    if enabled && state.tts.is_none() {
        return Ok(Feedback::error(
            "tts_disabled_in_config",
            "TTS is disabled in config",
            false,
        ));
    }
    state.set_tts_enabled(enabled);
    // Persist before returning so the choice survives a crash; the service
    // stop/start happens in the background so the device chimes immediately.
    crate::tts_service::persist(state, enabled);
    send_json(ws, "config.set", json!({"tts_enabled": enabled})).await?;
    let apply_state = Arc::clone(state);
    tokio::spawn(async move {
        let _ = crate::tts_service::apply(&apply_state, enabled).await;
    });
    Ok(Feedback {
        state: "tts".to_owned(),
        text: Some(if enabled { "Voice on" } else { "Voice off" }.to_owned()),
        code: None,
        retryable: None,
    })
}

async fn set_current_track_saved(state: &Arc<AppState>, saved: bool) -> Result<Feedback> {
    let playback = match state.player.state().await {
        Ok(playback) => playback,
        Err(err) => return Ok(controller_feedback(&err)),
    };
    let Some(track) = playback.item else {
        return Ok(Feedback::error(
            "nothing_playing",
            "Nothing is playing",
            false,
        ));
    };
    match state.catalog.set_track_saved(&track.uri, saved).await {
        Ok(()) => Ok(Feedback {
            state: if saved { "liked" } else { "unliked" }.to_owned(),
            text: Some(if saved {
                format!("Liked {}", track_text(&track.name, &track.artists))
            } else {
                format!("Removed {} from Liked Songs", track.name)
            }),
            code: None,
            retryable: None,
        }),
        Err(err) => Ok(catalog_feedback(&err)),
    }
}

async fn execute_command(ws: &mut Ws, state: &Arc<AppState>, command: Command) -> Result<Feedback> {
    if matches!(
        &command,
        Command::Resume
            | Command::Next
            | Command::Previous
            | Command::PlayTrack { .. }
            | Command::PlayAlbum { .. }
            | Command::PlayPlaylist { .. }
            | Command::PlayArtist { .. }
            | Command::PlayLikedSongs
    ) {
        state.set_standby(false);
    }
    match command {
        Command::SetTts { enabled } => set_tts(ws, state, enabled).await,
        Command::Pause => Ok(finish_controller(state.player.pause().await, state).await),
        Command::Stop => match state.player.pause().await {
            Ok(()) => {
                state.set_standby(true);
                Ok(Feedback {
                    state: "stopped".to_owned(),
                    text: Some("Stopped".to_owned()),
                    code: None,
                    retryable: None,
                })
            }
            Err(err) => Ok(controller_feedback(&err)),
        },
        Command::Sleep => Ok(Feedback {
            state: "sleep".to_owned(),
            text: Some("Sleeping".to_owned()),
            code: None,
            retryable: None,
        }),
        Command::Wake => Ok(Feedback {
            state: "wake".to_owned(),
            text: Some("Awake".to_owned()),
            code: None,
            retryable: None,
        }),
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
            Ok(playback) => {
                let mut feedback = playback_feedback(&playback);
                feedback.state = "now_playing".to_owned();
                if feedback.text.is_none() {
                    feedback.text = Some("Nothing is playing".to_owned());
                }
                Ok(feedback)
            }
            Err(err) => Ok(controller_feedback(&err)),
        },
        Command::TransferHere => Ok(finish_controller(state.player.activate().await, state).await),
        Command::PlayTrack { query } => {
            // A strong local title match wins over an artist-name collision:
            // "disco eterno, va, hizo el estereo" must play Disco Eterno, not
            // the Soda Stereo artist context.
            if query.artist.is_none() {
                if let Some(track) = state.catalog.local_track(&query).await {
                    return match state.player.play_uri(&track.uri).await {
                        Ok(()) => Ok(Feedback {
                            state: "playing".to_owned(),
                            text: Some(track_text(&track.name, &track.artists)),
                            code: None,
                            retryable: None,
                        }),
                        Err(err) => Ok(controller_feedback(&err)),
                    };
                }
            }
            // "play some <known artist>" is an artist request, not a title
            // search. Resolve it before track search can return a track that
            // happens to be spelled like the misheard artist name.
            if query.artist.is_none() && state.catalog.known_artist(&query.title).is_some() {
                return match state.catalog.search_artist(&query.title).await {
                    Ok(artist) => match state.player.play_uri(&artist.uri).await {
                        Ok(()) => Ok(confirm_playback(state, artist.name).await),
                        Err(err) => Ok(controller_feedback(&err)),
                    },
                    Err(err) => Ok(catalog_feedback(&err)),
                };
            }
            match state.catalog.search_track(&query).await {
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
                        Ok(artist) => match state.player.play_uri(&artist.uri).await {
                            Ok(()) => Ok(confirm_playback(state, artist.name.clone()).await),
                            Err(err) => Ok(controller_feedback(&err)),
                        },
                        Err(err) => Ok(catalog_feedback(&err)),
                    }
                }
                Err(err) => Ok(catalog_feedback(&err)),
            }
        }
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
            Ok(artist) => match state.player.play_uri(&artist.uri).await {
                Ok(()) => Ok(confirm_playback(state, artist.name.clone()).await),
                Err(err) => Ok(controller_feedback(&err)),
            },
            Err(err) => Ok(catalog_feedback(&err)),
        },
        Command::QueueTrack { query } => {
            let track = if query.artist.is_none() {
                state.catalog.local_track(&query).await
            } else {
                None
            };
            let track = match track {
                Some(track) => Some(track),
                None => match state.catalog.search_track(&query).await {
                    Ok(track) => Some(track),
                    Err(CatalogError::NoResults) if query.artist.is_none() => {
                        // Queue requests do not have a yes/no confirmation path,
                        // so only accept a strong phonetic match.
                        match state.catalog.phonetic_candidate(&query.title).await {
                            Some((track, score)) if score >= 0.75 => {
                                debug!(
                                    heard = %query.title,
                                    resolved = %track.name,
                                    score,
                                    "queue phonetic correction"
                                );
                                Some(track)
                            }
                            _ => None,
                        }
                    }
                    Err(err) => return Ok(catalog_feedback(&err)),
                },
            };
            match track {
                Some(track) => match state.player.queue_track(&track.uri).await {
                    Ok(()) => Ok(Feedback {
                        state: "queued".to_owned(),
                        text: Some(track_text(&track.name, &track.artists)),
                        code: None,
                        retryable: None,
                    }),
                    Err(err) => Ok(controller_feedback(&err)),
                },
                None => Ok(catalog_feedback(&CatalogError::NoResults)),
            }
        }
        Command::PlayLikedSongs => {
            if let Err(err) = state.catalog.play_liked_songs().await {
                return Ok(catalog_feedback(&err));
            }
            // The Web API returns 204 before Connect reports the new state.
            tokio::time::sleep(Duration::from_millis(350)).await;
            match state.player.state().await {
                Ok(playback) => Ok(playback_feedback(&playback)),
                Err(_) => Ok(Feedback::state("sent")),
            }
        }
        Command::Like => set_current_track_saved(state, true).await,
        Command::Dislike => set_current_track_saved(state, false).await,
        Command::ClearQueue => Ok(Feedback::error(
            "unsupported",
            "Spotify does not expose a clear-queue command",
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
        CatalogError::Uncertain => {
            Feedback::error("uncertain", "Didn't catch that — say it again", true)
        }
        CatalogError::Http(message) if message.contains("429") => {
            warn!(error = %message, "Spotify rate limited");
            Feedback::error(
                "spotify_rate_limited",
                "Spotify is rate limited — try again later",
                true,
            )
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
        CatalogError::Unsupported(message) => {
            warn!(error = %message, "unsupported Spotify operation");
            Feedback::error("unsupported", message.clone(), false)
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
                let mut feedback = playback_feedback(&playback);
                if feedback.text.as_deref().is_none_or(str::is_empty) {
                    feedback.text = Some(fallback_text);
                }
                return feedback;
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

fn local_clock_12h() -> String {
    let timestamp = now_unix() as libc::time_t;
    let mut local: libc::tm = unsafe { std::mem::zeroed() };
    let converted = unsafe { libc::localtime_r(&timestamp, &mut local) };
    if converted.is_null() {
        return String::new();
    }
    let hour = local.tm_hour % 12;
    let hour = if hour == 0 { 12 } else { hour };
    let suffix = if local.tm_hour < 12 { "AM" } else { "PM" };
    format!("{hour}:{:02} {suffix}", local.tm_min)
}

fn media_state_json(state: &PlaybackState) -> Value {
    let track = state.item.as_ref();
    json!({
        "clock": local_clock_12h(),
        "status": state.status.as_str(),
        "title": track.map(|track| track.name.clone()),
        "artist": track.map(|track| track.artists.join(", ")),
        "album": track.and_then(|track| track.album.clone()),
        "duration_ms": track.and_then(|track| track.duration_ms),
        "position_ms": state.position_ms,
        "volume": state.volume,
        "is_playing": matches!(
            state.status,
            crate::player::PlaybackStatus::Playing
                | crate::player::PlaybackStatus::Buffering
        ),
        "is_active": state.is_active,
        "has_track": track.is_some(),
    })
}

fn standby_media_state_json() -> Value {
    json!({
        "clock": local_clock_12h(),
        "status": "idle",
        "title": null,
        "artist": null,
        "album": null,
        "duration_ms": null,
        "position_ms": 0,
        "volume": 0,
        "is_playing": false,
        "is_active": false,
        "has_track": false,
    })
}

async fn send_media_state(ws: &mut Ws, state: &Arc<AppState>) -> Result<()> {
    if let Ok(playback) = state.player.state().await {
        let playing = matches!(
            playback.status,
            crate::player::PlaybackStatus::Playing | crate::player::PlaybackStatus::Buffering
        );
        if state.standby() && !playing {
            send_json(ws, "media_state", standby_media_state_json()).await?;
        } else {
            if playing {
                state.set_standby(false);
            }
            send_json(ws, "media_state", media_state_json(&playback)).await?;
        }
    }
    Ok(())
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

fn utterance_dump_dir() -> PathBuf {
    if let Some(dir) = env::var_os("VOICEMUSIC_DUMP_DIR") {
        return PathBuf::from(dir);
    }
    let state_home = env::var_os("XDG_STATE_HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|| {
            PathBuf::from(env::var_os("HOME").unwrap_or_default()).join(".local/state")
        });
    state_home.join("voice-music").join("utterances")
}

fn dump_utterance(pcm: &[i16], id: &str) {
    if env::var_os("VOICEMUSIC_DUMP_AUDIO").is_none() {
        return;
    }
    let safe: String = id
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || *c == '-' || *c == '_')
        .collect();
    let dir = utterance_dump_dir();
    if let Err(err) = fs::create_dir_all(&dir) {
        warn!(dir = %dir.display(), error = %err, "failed to create audio dump directory");
        return;
    }
    let path = dir.join(format!("utterance-{safe}-{}.wav", now_unix()));
    let Ok(mut file) = File::create(&path) else {
        warn!(path = %path.display(), "failed to create audio debug dump");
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
    info!(path = %path.display(), samples = pcm.len(), "wrote audio debug dump");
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
    wake_preroll: Vec<i16>,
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
        self.wake_preroll.clear();
        self.pcm.clear();
    }

    fn take_wake_preroll(&mut self) -> Vec<i16> {
        std::mem::take(&mut self.wake_preroll)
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
                for chunk in payload[..skip * 2].chunks_exact(2) {
                    self.wake_preroll
                        .push(i16::from_le_bytes([chunk[0], chunk[1]]));
                }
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

static TTS_ID: AtomicU64 = AtomicU64::new(1);

const FOLLOWUP_MS: u64 = 8_000;
const FOLLOWUP_DUCK_VOLUME: u8 = 20;

/// Open an 8 s no-wake control window on the device.  While it is open the
/// music is ducked so the microphone hears the user, not the lyrics.
async fn start_followup(ws: &mut Ws, state: &Arc<AppState>, duck: bool) -> Result<()> {
    if duck {
        let mut guard = state.followup_duck.lock().await;
        if guard.is_none() {
            if let Ok(playback) = state.player.state().await {
                if playback.volume > FOLLOWUP_DUCK_VOLUME {
                    *guard = Some(playback.volume);
                    if let Err(err) = state.player.set_volume(FOLLOWUP_DUCK_VOLUME).await {
                        warn!(error = %err, "failed to duck for follow-up");
                    }
                }
            }
        }
    }
    send_json(
        ws,
        "followup.start",
        json!({"duration_ms": FOLLOWUP_MS, "duck": duck}),
    )
    .await
}

async fn stop_followup(state: &Arc<AppState>) {
    let restore = state.followup_duck.lock().await.take();
    if let Some(volume) = restore {
        if let Err(err) = state.player.set_volume(volume).await {
            warn!(error = %err, "failed to restore volume after follow-up");
        }
    }
}

async fn send_followup_end(ws: &mut Ws, state: &Arc<AppState>) -> Result<()> {
    stop_followup(state).await;
    send_json(ws, "followup.end", json!({})).await
}

/// Send a feedback message and, for spoken replies, the matching TTS audio.
async fn send_feedback(ws: &mut Ws, state: &Arc<AppState>, feedback: &Feedback) -> Result<()> {
    debug!(
        state = %feedback.state,
        text = ?feedback.text,
        "device feedback sent"
    );
    send_json(ws, "feedback", serde_json::to_value(feedback)?).await?;
    if matches!(
        feedback.state.as_str(),
        "playing" | "paused" | "now_playing" | "stopped" | "wake" | "volume"
    ) {
        send_media_state(ws, state).await?;
    }
    if feedback.state == "error" {
        info!(
            code = ?feedback.code,
            text = ?feedback.text,
            "device feedback error"
        );
    }
    let spoken = matches!(
        feedback.state.as_str(),
        "playing"
            | "now_playing"
            | "confirm"
            | "uncertain"
            | "not_found"
            | "clarify"
            | "liked"
            | "unliked"
    ) || matches!(
        feedback.code.as_deref(),
        Some("not_found") | Some("uncertain")
    );
    if spoken {
        if let Some(text) = feedback.text.as_deref() {
            speak(ws, state, text).await;
        }
    }
    Ok(())
}

async fn speak(ws: &mut Ws, state: &Arc<AppState>, text: &str) {
    if !state.tts_enabled() {
        return;
    }
    let Some(tts) = state.tts.as_ref() else {
        return;
    };
    info!(chars = text.chars().count(), text = %text, "TTS text");
    let pcm = match tts.synthesize(text).await {
        Ok(pcm) => pcm,
        Err(err) => {
            warn!(error = %err, "TTS synthesis failed");
            return;
        }
    };
    let id = format!("t{}", TTS_ID.fetch_add(1, Ordering::Relaxed));
    if let Err(err) = send_tts(ws, &id, text, &pcm, tts.sample_rate()).await {
        warn!(error = %err, "TTS send failed");
    }
}

async fn send_tts(ws: &mut Ws, id: &str, text: &str, pcm: &[i16], sample_rate: u32) -> Result<()> {
    send_json(
        ws,
        "tts.start",
        json!({
            "id": id,
            "sample_rate": sample_rate,
            "format": "s16le",
            "text": text,
        }),
    )
    .await?;
    // 20 ms at 24 kHz = 480 samples. Pacing keeps the device buffer shallow.
    for (sequence, chunk) in pcm.chunks(480).enumerate() {
        let payload = chunk.len() * 2;
        let mut frame = Vec::with_capacity(16 + payload);
        frame.extend_from_slice(&0x564Du16.to_le_bytes());
        frame.push(1);
        frame.push(2);
        frame.extend_from_slice(&0u16.to_le_bytes());
        frame.extend_from_slice(&(sequence as u32).to_le_bytes());
        frame.extend_from_slice(&((sequence * 480) as u32).to_le_bytes());
        frame.extend_from_slice(&(payload as u16).to_le_bytes());
        for sample in chunk {
            frame.extend_from_slice(&sample.to_le_bytes());
        }
        ws.send(Message::Binary(frame.into())).await?;
        // Send slightly ahead of real time so the device buffer stays fed.
        tokio::time::sleep(Duration::from_millis(18)).await;
    }
    send_json(ws, "tts.end", json!({"id": id})).await?;
    Ok(())
}

async fn send_json(ws: &mut Ws, kind: &str, payload: Value) -> Result<()> {
    let text = message_to_string(kind, payload)?;
    ws.send(Message::Text(text.into())).await?;
    Ok(())
}

async fn send_error(ws: &mut Ws, error: &ProtocolError) -> Result<()> {
    send_json(ws, "error", json!(ErrorPayload::from_protocol(error))).await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn recognizes_confirmation_answers() {
        for answer in [
            "yes",
            "yes please",
            "sí",
            "si",
            "dale",
            "claro",
            "ok",
            "y es",
            "Y es",
            "y e s",
            "ye s",
            "y es.",
            "sí, por favor",
        ] {
            assert_eq!(confirmation_answer(answer), Some(true), "answer: {answer}");
        }
        for answer in [
            "no",
            "no thanks",
            "nope",
            "cancel",
            "cancelar",
            "no, gracias",
        ] {
            assert_eq!(confirmation_answer(answer), Some(false), "answer: {answer}");
        }
        assert_eq!(confirmation_answer("play something else"), None);
        assert_eq!(
            confirmation_answer("No, I mean Fantasma by Gustavo Cerati"),
            Some(false)
        );
        assert_eq!(confirmation_answer("¿Estás listo? Sí."), Some(true));
        assert_eq!(confirmation_answer("yes, please"), Some(true));
    }

    #[test]
    fn turns_a_correction_into_a_play_command() {
        assert_eq!(
            correction_text("No, I mean Fantasma by Gustavo Cerati"),
            "play Fantasma by Gustavo Cerati"
        );
        assert_eq!(
            correction_text("no, quiero decir fantasma de gustavo cerati"),
            "play fantasma de gustavo cerati"
        );
        assert_eq!(
            correction_text("no, play something else"),
            "play something else"
        );
        assert_eq!(correction_text("¿Estás listo? Sí."), "");
    }

    #[test]
    fn only_short_bare_text_qualifies_for_artist_recovery() {
        assert!(looks_like_bare_artist("Gustavo Cerati"));
        assert!(looks_like_bare_artist("Cerati"));
        assert!(looks_like_bare_artist("Leisom Sedati."));
        assert!(!looks_like_bare_artist("CRIMEN: Gustavo Cerati. ¿Cómo?"));
        assert!(!looks_like_bare_artist("Zoom — Soda Stereo"));
        assert!(!looks_like_bare_artist(
            "Zoom Remasterizado 2007 Soda Stereo"
        ));
    }

    #[test]
    fn media_state_carries_track_and_progress() {
        let playback = PlaybackState {
            status: crate::player::PlaybackStatus::Playing,
            item: Some(crate::player::Track {
                uri: "spotify:track:1".to_owned(),
                name: "Crimen".to_owned(),
                artists: vec!["Gustavo Cerati".to_owned()],
                album: Some("Ahí vamos".to_owned()),
                duration_ms: Some(213_000),
            }),
            context: None,
            position_ms: 42_000,
            volume: 56,
            is_active: true,
            shuffle: false,
            repeat: "off".to_owned(),
        };
        let value = media_state_json(&playback);
        assert_eq!(value["status"], "playing");
        assert_eq!(value["title"], "Crimen");
        assert_eq!(value["artist"], "Gustavo Cerati");
        assert_eq!(value["album"], "Ahí vamos");
        assert_eq!(value["duration_ms"], 213_000);
        assert_eq!(value["position_ms"], 42_000);
        assert_eq!(value["volume"], 56);
        assert_eq!(value["is_playing"], true);
        assert_eq!(value["has_track"], true);
    }

    #[test]
    fn builds_a_confirmation_question() {
        let track = TrackCandidate {
            name: "Fantasma".to_owned(),
            uri: "spotify:track:1".to_owned(),
            artists: vec!["Gustavo Cerati".to_owned()],
            album: None,
        };
        assert_eq!(confirm_question(&track), "¿Fantasma de Gustavo Cerati?");
    }
}
