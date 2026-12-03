use std::{sync::Arc, time::Duration};

use bytes::Bytes;
use futures_util::{SinkExt, StreamExt};
use serde_json::{Value, json};
use tokio::net::{TcpListener, TcpStream};
use tokio_tungstenite::{MaybeTlsStream, WebSocketStream, connect_async, tungstenite::Message};
use voicemusicd::{
    asr::MockAsr,
    auth::compute_hmac,
    config::Config,
    player::{MockBackend, PlaybackController, PlaybackStatus, PlayerBackend},
    protocol::{AudioFrame, AudioFrameType},
    state::AppState,
    ws::serve_on,
};

type Client = WebSocketStream<MaybeTlsStream<TcpStream>>;

async fn recv_json(ws: &mut Client) -> Value {
    loop {
        let message = tokio::time::timeout(Duration::from_secs(2), ws.next())
            .await
            .expect("timed out")
            .expect("stream ended")
            .expect("websocket error");
        match message {
            Message::Text(text) => return serde_json::from_str(text.as_str()).unwrap(),
            Message::Ping(payload) => {
                ws.send(Message::Pong(payload)).await.unwrap();
            }
            Message::Pong(_) => {}
            other => panic!("expected text, got {other:?}"),
        }
    }
}

async fn send_json(ws: &mut Client, value: Value) {
    ws.send(Message::Text(value.to_string().into()))
        .await
        .unwrap();
}

async fn handshake(ws: &mut Client) {
    send_json(
        ws,
        json!({
            "v": 1,
            "type": "hello",
            "device_id": "test-device",
            "fw_version": "test",
            "proto_version": 1,
        }),
    )
    .await;
    let challenge = recv_json(ws).await;
    let server_nonce = challenge["server_nonce"].as_str().unwrap().to_owned();
    let server_time = challenge["server_time"].as_i64().unwrap();
    let hmac = hex::encode(compute_hmac(
        b"test-psk",
        "test-device",
        &server_nonce,
        "client-nonce",
        server_time,
    ));
    send_json(
        ws,
        json!({
            "v": 1,
            "type": "auth",
            "client_nonce": "client-nonce",
            "timestamp": server_time,
            "hmac": hmac,
        }),
    )
    .await;
    let hello_ok = recv_json(ws).await;
    assert_eq!(hello_ok["type"], "hello_ok");
    // The daemon sends its authoritative runtime TTS state immediately after
    // authentication.
    let config = recv_json(ws).await;
    assert_eq!(config["type"], "config.set");
    // The initial media_state carries the daemon-local clock before the first
    // two-second poll.
    let media = recv_json(ws).await;
    assert_eq!(media["type"], "media_state");
    assert!(media["clock"].as_str().is_some());
}

#[tokio::test]
async fn utterance_pause_runs_through_parser_and_player() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();

    let mut config = Config::default();
    config.daemon.device_allowlist = vec!["test-device".to_owned()];
    config.daemon.max_sessions = 1;
    config.validate().unwrap();

    let backend = Arc::new(MockBackend::new());
    backend.play_uri("spotify:track:one").await.unwrap();
    let backend_dyn: Arc<dyn PlayerBackend> = backend.clone();
    let controller =
        Arc::new(PlaybackController::new(backend_dyn, None, String::new(), 30).unwrap());
    let asr = Arc::new(MockAsr::new("pause"));
    let state = AppState::new_with_parts(config, b"test-psk".to_vec(), asr, controller);

    let server = tokio::spawn(async move {
        let _ = serve_on(listener, state).await;
    });

    let (mut ws, _) = connect_async(format!("ws://{addr}")).await.unwrap();
    handshake(&mut ws).await;

    send_json(
        &mut ws,
        json!({"v": 1, "type": "utterance.start", "utterance_id": "u1", "pre_roll_ms": 0, "wake_offset_ms": 0}),
    )
    .await;
    let frame = AudioFrame {
        version: 1,
        frame_type: AudioFrameType::Mic,
        flags: 0,
        sequence: 0,
        sample_offset: 0,
        payload: vec![0u8; 640],
    };
    ws.send(Message::Binary(Bytes::from(frame.encode().unwrap())))
        .await
        .unwrap();
    send_json(
        &mut ws,
        json!({"v": 1, "type": "utterance.end", "utterance_id": "u1", "reason": "vad_silence", "sample_offset": 320}),
    )
    .await;

    let feedback = recv_json(&mut ws).await;
    assert_eq!(feedback["type"], "feedback");
    assert_eq!(feedback["state"], "paused");
    assert_eq!(
        backend.state().await.unwrap().status,
        PlaybackStatus::Paused
    );

    server.abort();
}
