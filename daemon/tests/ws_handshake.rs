use std::time::Duration;

use futures_util::{SinkExt, StreamExt};
use serde_json::{Value, json};
use tokio::net::TcpListener;
use tokio_tungstenite::{MaybeTlsStream, WebSocketStream, connect_async, tungstenite::Message};
use voicemusicd::{auth::compute_hmac, config::Config, state::AppState, ws::serve_on};

type Client = WebSocketStream<MaybeTlsStream<tokio::net::TcpStream>>;

async fn recv_json(ws: &mut Client) -> Value {
    loop {
        let message = tokio::time::timeout(Duration::from_secs(2), ws.next())
            .await
            .expect("timed out waiting for message")
            .expect("stream ended")
            .expect("websocket error");
        match message {
            Message::Text(text) => return serde_json::from_str(text.as_str()).expect("valid JSON"),
            Message::Ping(payload) => {
                ws.send(Message::Pong(payload)).await.expect("pong");
            }
            Message::Pong(_) => {}
            other => panic!("expected text message, got {other:?}"),
        }
    }
}

async fn send_json(ws: &mut Client, value: Value) {
    ws.send(Message::Text(value.to_string().into()))
        .await
        .expect("send");
}

#[tokio::test]
async fn handshake_and_control_flow() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();

    let mut config = Config::default();
    config.daemon.allow_any_device = false;
    config.daemon.device_allowlist = vec!["test-device".to_owned()];
    config.daemon.max_sessions = 1;
    config.spotify.soloist_ws = "ws://127.0.0.1:1".to_owned();
    config.validate().unwrap();

    let state = AppState::new(config, b"test-psk".to_vec()).unwrap();
    let server = tokio::spawn(async move {
        let _ = serve_on(listener, state).await;
    });

    let (mut ws, _) = connect_async(format!("ws://{addr}")).await.unwrap();

    send_json(
        &mut ws,
        json!({
            "v": 1,
            "type": "hello",
            "device_id": "test-device",
            "fw_version": "test",
            "proto_version": 1,
        }),
    )
    .await;

    let challenge = recv_json(&mut ws).await;
    assert_eq!(challenge["type"], "challenge");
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
        &mut ws,
        json!({
            "v": 1,
            "type": "auth",
            "client_nonce": "client-nonce",
            "timestamp": server_time,
            "hmac": hmac,
        }),
    )
    .await;

    let hello_ok = recv_json(&mut ws).await;
    assert_eq!(hello_ok["type"], "hello_ok");
    assert!(hello_ok["session_id"].as_str().is_some());
    assert_eq!(hello_ok["audio"]["sample_rate"], 16_000);

    // Daemon-authoritative runtime config arrives right after the handshake.
    let initial_config = recv_json(&mut ws).await;
    assert_eq!(initial_config["type"], "config.set");
    assert!(initial_config["tts_enabled"].is_boolean());

    // Immediate clock/media snapshot, then the first command.
    let initial_media = recv_json(&mut ws).await;
    assert_eq!(initial_media["type"], "media_state");
    assert!(initial_media["clock"].as_str().is_some());

    send_json(
        &mut ws,
        json!({"v": 1, "type": "config.set", "tts_enabled": false}),
    )
    .await;
    let ack = recv_json(&mut ws).await;
    assert_eq!(ack["type"], "ack");
    assert_eq!(ack["tts_enabled"], false);

    send_json(
        &mut ws,
        json!({"v": 1, "type": "session.start", "reason": "wake"}),
    )
    .await;
    let started = recv_json(&mut ws).await;
    assert_eq!(started["type"], "session.started");

    send_json(&mut ws, json!({"v": 1, "type": "ping"})).await;
    let pong = recv_json(&mut ws).await;
    assert_eq!(pong["type"], "pong");

    send_json(
        &mut ws,
        json!({"v": 1, "type": "media", "action": "next", "source": "boot"}),
    )
    .await;
    let media_feedback = recv_json(&mut ws).await;
    assert_eq!(media_feedback["type"], "feedback");
    assert_eq!(media_feedback["state"], "error");
    assert_eq!(media_feedback["code"], "player_unavailable");

    send_json(
        &mut ws,
        json!({"v": 1, "type": "session.end", "reason": "test"}),
    )
    .await;
    let ended = recv_json(&mut ws).await;
    assert_eq!(ended["type"], "session.end");

    server.abort();
}

#[tokio::test]
async fn rejects_bad_hmac() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();

    let mut config = Config::default();
    config.daemon.device_allowlist = vec!["test-device".to_owned()];
    config.daemon.max_sessions = 1;
    config.spotify.soloist_ws = "ws://127.0.0.1:1".to_owned();
    config.validate().unwrap();

    let state = AppState::new(config, b"test-psk".to_vec()).unwrap();
    let server = tokio::spawn(async move {
        let _ = serve_on(listener, state).await;
    });

    let (mut ws, _) = connect_async(format!("ws://{addr}")).await.unwrap();
    send_json(
        &mut ws,
        json!({
            "v": 1,
            "type": "hello",
            "device_id": "test-device",
            "fw_version": "test",
            "proto_version": 1,
        }),
    )
    .await;

    let challenge = recv_json(&mut ws).await;
    let server_time = challenge["server_time"].as_i64().unwrap();
    send_json(
        &mut ws,
        json!({
            "v": 1,
            "type": "auth",
            "client_nonce": "client-nonce",
            "timestamp": server_time,
            "hmac": "00",
        }),
    )
    .await;

    let error = recv_json(&mut ws).await;
    assert_eq!(error["type"], "error");
    assert_eq!(error["code"], "auth_failed");

    server.abort();
}
