use thiserror::Error;

#[derive(Debug, Clone, Error)]
#[error("{code}: {message}")]
pub struct ProtocolError {
    pub code: &'static str,
    pub message: String,
    pub retryable: bool,
}

impl ProtocolError {
    pub fn new(code: &'static str, message: impl Into<String>, retryable: bool) -> Self {
        Self {
            code,
            message: message.into(),
            retryable,
        }
    }

    pub fn bad_message(message: impl Into<String>) -> Self {
        Self::new("bad_message", message, false)
    }

    pub fn auth(message: impl Into<String>) -> Self {
        Self::new("auth_failed", message, false)
    }

    pub fn protocol(message: impl Into<String>) -> Self {
        Self::new("protocol_error", message, false)
    }

    pub fn unsupported(message: impl Into<String>) -> Self {
        Self::new("unsupported", message, false)
    }
}
