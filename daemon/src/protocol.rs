use serde::{Deserialize, Serialize, de::DeserializeOwned};
use serde_json::{Map, Value, json};

use crate::error::ProtocolError;

pub const PROTOCOL_VERSION: u8 = 1;
pub const AUDIO_MAGIC: u16 = 0x564D;
pub const AUDIO_HEADER_BYTES: usize = 16;
pub const MAX_FRAME_BYTES: usize = 2_048;
pub const MAX_AUDIO_PAYLOAD: usize = 1_280;
pub const MAX_TTS_PAYLOAD: usize = 1_920;
pub const MAX_CONTROL_BYTES: usize = 16 * 1024;
pub const MAX_TTS_TEXT_CHARS: usize = 300;

pub const MAX_UTTERANCE_MS: u32 = 30_000;
pub const MAX_SESSION_MS: u32 = 300_000;
pub const MAX_BUFFERED_MS: u32 = 60_000;
pub const MAX_TTS_MS: u32 = 30_000;
pub const DEVICE_TTS_BUFFER_MS: u32 = 500;

#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct ControlMessage {
    #[serde(default = "default_version")]
    pub v: u8,
    #[serde(rename = "type")]
    pub kind: String,
    #[serde(flatten)]
    pub data: Map<String, Value>,
}

const fn default_version() -> u8 {
    PROTOCOL_VERSION
}

impl ControlMessage {
    pub fn parse(text: &str) -> Result<Self, ProtocolError> {
        if text.len() > MAX_CONTROL_BYTES {
            return Err(ProtocolError::bad_message("control message too large"));
        }
        let message: Self = serde_json::from_str(text)
            .map_err(|err| ProtocolError::bad_message(format!("invalid JSON: {err}")))?;
        if message.v != PROTOCOL_VERSION {
            return Err(ProtocolError::protocol(format!(
                "unsupported protocol version {}",
                message.v
            )));
        }
        Ok(message)
    }

    pub fn payload<T: DeserializeOwned>(&self) -> Result<T, ProtocolError> {
        let value = Value::Object(self.data.clone());
        serde_json::from_value(value).map_err(|err| {
            ProtocolError::bad_message(format!("invalid {} payload: {err}", self.kind))
        })
    }
}

/// Build a control object with the required `v` and `type` fields.
pub fn message(kind: &str, payload: Value) -> Value {
    let mut map = match payload {
        Value::Object(map) => map,
        Value::Null => Map::new(),
        other => {
            let mut map = Map::new();
            map.insert("value".to_owned(), other);
            map
        }
    };
    map.insert("v".to_owned(), json!(PROTOCOL_VERSION));
    map.insert("type".to_owned(), json!(kind));
    Value::Object(map)
}

pub fn message_to_string(kind: &str, payload: Value) -> Result<String, ProtocolError> {
    serde_json::to_string(&message(kind, payload))
        .map_err(|err| ProtocolError::protocol(format!("failed to encode message: {err}")))
}

#[derive(Debug, Clone, Deserialize)]
pub struct Hello {
    pub device_id: String,
    pub fw_version: String,
    pub proto_version: u8,
}

#[derive(Debug, Clone, Serialize)]
pub struct Challenge {
    pub server_nonce: String,
    pub server_time: i64,
}

#[derive(Debug, Clone, Deserialize)]
pub struct Auth {
    pub client_nonce: String,
    pub timestamp: i64,
    pub hmac: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct AudioParams {
    pub sample_rate: u32,
    pub channels: u16,
    pub frame_ms: u32,
}

#[derive(Debug, Clone, Serialize)]
pub struct Limits {
    pub max_frame_bytes: usize,
    pub max_utterance_ms: u32,
    pub max_session_ms: u32,
    pub max_buffered_ms: u32,
    pub max_tts_ms: u32,
    pub max_tts_chars: usize,
    pub device_tts_buffer_ms: u32,
}

impl Default for Limits {
    fn default() -> Self {
        Self {
            max_frame_bytes: MAX_FRAME_BYTES,
            max_utterance_ms: MAX_UTTERANCE_MS,
            max_session_ms: MAX_SESSION_MS,
            max_buffered_ms: MAX_BUFFERED_MS,
            max_tts_ms: MAX_TTS_MS,
            max_tts_chars: MAX_TTS_TEXT_CHARS,
            device_tts_buffer_ms: DEVICE_TTS_BUFFER_MS,
        }
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct HelloOk {
    pub session_id: String,
    pub audio: AudioParams,
    pub limits: Limits,
    pub server_time: i64,
}

#[derive(Debug, Clone, Serialize)]
pub struct ErrorPayload {
    pub code: String,
    pub message: String,
    pub retryable: bool,
}

impl ErrorPayload {
    pub fn from_protocol(error: &ProtocolError) -> Self {
        Self {
            code: error.code.to_owned(),
            message: error.message.clone(),
            retryable: error.retryable,
        }
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct Feedback {
    pub state: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub text: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub code: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub retryable: Option<bool>,
}

impl Feedback {
    pub fn state(state: impl Into<String>) -> Self {
        Self {
            state: state.into(),
            text: None,
            code: None,
            retryable: None,
        }
    }

    pub fn error(code: impl Into<String>, text: impl Into<String>, retryable: bool) -> Self {
        Self {
            state: "error".to_owned(),
            text: Some(text.into()),
            code: Some(code.into()),
            retryable: Some(retryable),
        }
    }
}

#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct ConfigSet {
    pub tts_enabled: bool,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct SessionStart {
    pub reason: String,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct UtteranceStart {
    pub utterance_id: String,
    pub pre_roll_ms: u32,
    pub wake_offset_ms: u32,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct UtteranceEnd {
    pub utterance_id: String,
    pub reason: String,
    pub sample_offset: u64,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct TtsDone {
    pub id: String,
    pub reason: String,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct SessionEnd {
    pub reason: String,
}

#[derive(Debug, Clone, Copy, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum MediaAction {
    PlayPauseOrLast,
    Next,
    Previous,
    VolumeUp,
    VolumeDown,
    ToggleTts,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct Media {
    pub action: MediaAction,
    pub source: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
pub enum AudioFrameType {
    Mic = 1,
    Tts = 2,
}

impl TryFrom<u8> for AudioFrameType {
    type Error = ProtocolError;

    fn try_from(value: u8) -> Result<Self, Self::Error> {
        match value {
            1 => Ok(Self::Mic),
            2 => Ok(Self::Tts),
            other => Err(ProtocolError::bad_message(format!(
                "unknown audio frame type {other}"
            ))),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AudioFrame {
    pub version: u8,
    pub frame_type: AudioFrameType,
    pub flags: u16,
    pub sequence: u32,
    pub sample_offset: u32,
    pub payload: Vec<u8>,
}

impl AudioFrame {
    pub fn parse(bytes: &[u8]) -> Result<Self, ProtocolError> {
        if bytes.len() < AUDIO_HEADER_BYTES {
            return Err(ProtocolError::bad_message(
                "audio frame shorter than header",
            ));
        }
        if bytes.len() > MAX_FRAME_BYTES {
            return Err(ProtocolError::bad_message("audio frame too large"));
        }

        let magic = u16::from_le_bytes([bytes[0], bytes[1]]);
        if magic != AUDIO_MAGIC {
            return Err(ProtocolError::bad_message("bad audio frame magic"));
        }
        let version = bytes[2];
        if version != 1 {
            return Err(ProtocolError::protocol(format!(
                "unsupported audio frame version {version}"
            )));
        }
        let frame_type = AudioFrameType::try_from(bytes[3])?;
        let flags = u16::from_le_bytes([bytes[4], bytes[5]]);
        if flags & !0b11 != 0 {
            return Err(ProtocolError::bad_message("unknown audio frame flags"));
        }
        let sequence = u32::from_le_bytes([bytes[6], bytes[7], bytes[8], bytes[9]]);
        let sample_offset = u32::from_le_bytes([bytes[10], bytes[11], bytes[12], bytes[13]]);
        let payload_len = u16::from_le_bytes([bytes[14], bytes[15]]) as usize;

        if bytes.len() != AUDIO_HEADER_BYTES + payload_len {
            return Err(ProtocolError::bad_message("audio payload length mismatch"));
        }
        let max_payload = match frame_type {
            AudioFrameType::Mic => MAX_AUDIO_PAYLOAD,
            AudioFrameType::Tts => MAX_TTS_PAYLOAD,
        };
        if payload_len > max_payload {
            return Err(ProtocolError::bad_message("audio payload exceeds limit"));
        }
        if payload_len % 2 != 0 {
            return Err(ProtocolError::bad_message(
                "s16le audio payload must have an even length",
            ));
        }

        Ok(Self {
            version,
            frame_type,
            flags,
            sequence,
            sample_offset,
            payload: bytes[AUDIO_HEADER_BYTES..].to_vec(),
        })
    }

    pub fn encode(&self) -> Result<Vec<u8>, ProtocolError> {
        let max_payload = match self.frame_type {
            AudioFrameType::Mic => MAX_AUDIO_PAYLOAD,
            AudioFrameType::Tts => MAX_TTS_PAYLOAD,
        };
        if self.payload.len() > max_payload {
            return Err(ProtocolError::bad_message("audio payload exceeds limit"));
        }
        if self.payload.len() % 2 != 0 {
            return Err(ProtocolError::bad_message(
                "s16le audio payload must have an even length",
            ));
        }
        let payload_len = u16::try_from(self.payload.len())
            .map_err(|_| ProtocolError::bad_message("audio payload length overflows u16"))?;
        let mut out = Vec::with_capacity(AUDIO_HEADER_BYTES + self.payload.len());
        out.extend_from_slice(&AUDIO_MAGIC.to_le_bytes());
        out.push(self.version);
        out.push(self.frame_type as u8);
        out.extend_from_slice(&self.flags.to_le_bytes());
        out.extend_from_slice(&self.sequence.to_le_bytes());
        out.extend_from_slice(&self.sample_offset.to_le_bytes());
        out.extend_from_slice(&payload_len.to_le_bytes());
        out.extend_from_slice(&self.payload);
        Ok(out)
    }

    pub fn is_pre_roll(&self) -> bool {
        self.flags & 0b01 != 0
    }

    pub fn is_last(&self) -> bool {
        self.flags & 0b10 != 0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn audio_frame_roundtrip() {
        let frame = AudioFrame {
            version: 1,
            frame_type: AudioFrameType::Mic,
            flags: 0b11,
            sequence: 7,
            sample_offset: 320,
            payload: vec![0u8; 640],
        };
        let encoded = frame.encode().unwrap();
        let decoded = AudioFrame::parse(&encoded).unwrap();
        assert_eq!(decoded, frame);
        assert!(decoded.is_pre_roll());
        assert!(decoded.is_last());
    }

    #[test]
    fn rejects_bad_magic() {
        let frame = AudioFrame {
            version: 1,
            frame_type: AudioFrameType::Mic,
            flags: 0,
            sequence: 0,
            sample_offset: 0,
            payload: vec![0u8; 4],
        };
        let mut encoded = frame.encode().unwrap();
        encoded[0] = 0;
        assert!(AudioFrame::parse(&encoded).is_err());
    }

    #[test]
    fn rejects_odd_payload() {
        let frame = AudioFrame {
            version: 1,
            frame_type: AudioFrameType::Mic,
            flags: 0,
            sequence: 0,
            sample_offset: 0,
            payload: vec![0u8; 3],
        };
        assert!(frame.encode().is_err());
    }

    #[test]
    fn parses_control_message() {
        let text =
            r#"{"v":1,"type":"hello","device_id":"dev","fw_version":"0.1","proto_version":1}"#;
        let message = ControlMessage::parse(text).unwrap();
        let hello: Hello = message.payload().unwrap();
        assert_eq!(hello.device_id, "dev");
    }

    #[test]
    fn rejects_wrong_protocol_version() {
        let text = r#"{"v":2,"type":"hello"}"#;
        assert!(ControlMessage::parse(text).is_err());
    }

    #[test]
    fn builds_control_message() {
        let value = message("challenge", json!({"server_nonce":"x"}));
        assert_eq!(value["v"], 1);
        assert_eq!(value["type"], "challenge");
        assert_eq!(value["server_nonce"], "x");
    }
}
