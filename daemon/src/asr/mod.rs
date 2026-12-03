use std::{path::Path, sync::Mutex, time::Duration};

use async_trait::async_trait;
use reqwest::multipart::{Form, Part};
use serde_json::Value;
use thiserror::Error;
use tokio::{fs, process::Command};
use tracing::debug;
use uuid::Uuid;

use crate::config::{AsrConfig, expand_home};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Transcript {
    pub text: String,
    pub language: String,
}

#[derive(Debug, Clone, Error)]
pub enum AsrError {
    #[error("ASR is not configured: {0}")]
    Unavailable(String),
    #[error("ASR process failed: {0}")]
    Process(String),
    #[error("ASR timed out")]
    Timeout,
    #[error("ASR returned an empty transcript")]
    Empty,
    #[error("ASR I/O error: {0}")]
    Io(String),
}

#[async_trait]
pub trait AsrEngine: Send + Sync {
    async fn transcribe(&self, pcm: &[i16], sample_rate: u32) -> Result<Transcript, AsrError>;

    /// Optional language override used when the automatic language choice
    /// produces a transcript the intent parser cannot understand.
    async fn transcribe_language(
        &self,
        pcm: &[i16],
        sample_rate: u32,
        _language: &str,
    ) -> Result<Transcript, AsrError> {
        self.transcribe(pcm, sample_rate).await
    }
}

#[derive(Debug, Clone)]
pub struct WhisperCliAsr {
    command: String,
    model: String,
    threads: u32,
    language: String,
    prompt: String,
    use_gpu: bool,
    timeout: Duration,
}

impl WhisperCliAsr {
    pub fn from_config(config: &AsrConfig) -> Self {
        let command = if config.command.is_empty() {
            "whisper-cli".to_owned()
        } else if config.command.contains("~/") {
            expand_home(&config.command).to_string_lossy().into_owned()
        } else {
            config.command.clone()
        };
        let model = std::env::var("VOICEMUSIC_ASR_MODEL")
            .ok()
            .filter(|value| !value.is_empty())
            .or_else(|| {
                if config.model_path.is_empty() {
                    None
                } else {
                    Some(
                        expand_home(&config.model_path)
                            .to_string_lossy()
                            .into_owned(),
                    )
                }
            })
            .unwrap_or_default();
        Self {
            command,
            model,
            threads: config.threads.max(1),
            language: if config.language.is_empty() {
                "en".to_owned()
            } else {
                config.language.clone()
            },
            prompt: config.prompt.clone(),
            use_gpu: config.use_gpu,
            timeout: Duration::from_millis(config.timeout_ms.max(1_000)),
        }
    }

    pub fn new(
        command: impl Into<String>,
        model: impl Into<String>,
        threads: u32,
        language: impl Into<String>,
        use_gpu: bool,
    ) -> Self {
        Self {
            command: command.into(),
            model: model.into(),
            threads: threads.max(1),
            language: language.into(),
            prompt: String::new(),
            use_gpu,
            timeout: Duration::from_secs(60),
        }
    }

    fn check_ready(&self) -> Result<(), AsrError> {
        if self.model.is_empty() {
            return Err(AsrError::Unavailable(
                "asr.model_path is not configured".to_owned(),
            ));
        }
        if !Path::new(&self.model).is_file() {
            return Err(AsrError::Unavailable(format!(
                "model file not found: {}",
                self.model
            )));
        }
        Ok(())
    }
}

#[async_trait]
impl AsrEngine for WhisperCliAsr {
    async fn transcribe(&self, pcm: &[i16], sample_rate: u32) -> Result<Transcript, AsrError> {
        if pcm.is_empty() {
            return Err(AsrError::Empty);
        }
        self.check_ready()?;

        let base = std::env::temp_dir().join(format!("voicemusic-asr-{}", Uuid::new_v4().simple()));
        let wav_path = base.with_extension("wav");
        let out_path = base.clone();
        let text_path = base.with_extension("txt");

        let wav = wav_bytes(pcm, sample_rate)
            .map_err(|err| AsrError::Io(format!("WAV encode: {err}")))?;
        fs::write(&wav_path, wav)
            .await
            .map_err(|err| AsrError::Io(format!("{}: {err}", wav_path.display())))?;

        let mut command = Command::new(&self.command);
        command
            .arg("-m")
            .arg(&self.model)
            .arg("-f")
            .arg(&wav_path)
            .arg("-l")
            .arg(&self.language)
            .arg("-t")
            .arg(self.threads.to_string())
            .arg("-otxt")
            .arg("-of")
            .arg(&out_path)
            .arg("-np")
            .arg("-nt");
        if !self.prompt.is_empty() {
            command.arg("--prompt").arg(&self.prompt);
        }
        if !self.use_gpu {
            command.arg("-ng");
        }

        let output = match tokio::time::timeout(self.timeout, command.output()).await {
            Err(_) => {
                let _ = fs::remove_file(&wav_path).await;
                return Err(AsrError::Timeout);
            }
            Ok(Err(err)) => {
                let _ = fs::remove_file(&wav_path).await;
                return Err(AsrError::Process(err.to_string()));
            }
            Ok(Ok(output)) => output,
        };

        if !output.status.success() {
            let stderr = String::from_utf8_lossy(&output.stderr);
            let _ = fs::remove_file(&wav_path).await;
            return Err(AsrError::Process(format!(
                "{}: {}",
                output.status,
                stderr.trim()
            )));
        }

        let text = match fs::read_to_string(&text_path).await {
            Ok(text) => text,
            Err(err) => {
                let _ = fs::remove_file(&wav_path).await;
                return Err(AsrError::Io(format!("{}: {err}", text_path.display())));
            }
        };
        let _ = fs::remove_file(&wav_path).await;
        let _ = fs::remove_file(&text_path).await;

        let text = text.trim().to_owned();
        if text.is_empty() {
            return Err(AsrError::Empty);
        }
        debug!(chars = text.len(), "ASR transcript ready");
        Ok(Transcript {
            text,
            language: self.language.clone(),
        })
    }
}

fn wav_bytes(samples: &[i16], sample_rate: u32) -> Result<Vec<u8>, String> {
    let data_len = samples
        .len()
        .checked_mul(2)
        .ok_or_else(|| "sample count overflow".to_owned())?;
    let data_len = u32::try_from(data_len).map_err(|_| "WAV data too large".to_owned())?;
    let riff_len = 36u32
        .checked_add(data_len)
        .ok_or_else(|| "WAV size overflow".to_owned())?;
    let byte_rate = sample_rate
        .checked_mul(2)
        .ok_or_else(|| "sample rate overflow".to_owned())?;

    let mut out = Vec::with_capacity(44 + data_len as usize);
    out.extend_from_slice(b"RIFF");
    out.extend_from_slice(&riff_len.to_le_bytes());
    out.extend_from_slice(b"WAVE");
    out.extend_from_slice(b"fmt ");
    out.extend_from_slice(&16u32.to_le_bytes());
    out.extend_from_slice(&1u16.to_le_bytes()); // PCM
    out.extend_from_slice(&1u16.to_le_bytes()); // mono
    out.extend_from_slice(&sample_rate.to_le_bytes());
    out.extend_from_slice(&byte_rate.to_le_bytes());
    out.extend_from_slice(&2u16.to_le_bytes()); // block align
    out.extend_from_slice(&16u16.to_le_bytes()); // bits per sample
    out.extend_from_slice(b"data");
    out.extend_from_slice(&data_len.to_le_bytes());
    for sample in samples {
        out.extend_from_slice(&sample.to_le_bytes());
    }
    Ok(out)
}

#[derive(Debug, Clone)]
pub struct WhisperServerAsr {
    url: String,
    language: String,
    prompt: String,
    timeout: Duration,
}

impl WhisperServerAsr {
    pub fn from_config(config: &AsrConfig) -> Self {
        Self {
            url: config.server_url.clone(),
            language: if config.language.is_empty() {
                "en".to_owned()
            } else {
                config.language.clone()
            },
            prompt: config.prompt.clone(),
            timeout: Duration::from_millis(config.timeout_ms.max(1_000)),
        }
    }

    pub fn new(url: impl Into<String>, language: impl Into<String>) -> Self {
        Self {
            url: url.into(),
            language: language.into(),
            prompt: String::new(),
            timeout: Duration::from_secs(60),
        }
    }
}

#[async_trait]
impl AsrEngine for WhisperServerAsr {
    async fn transcribe(&self, pcm: &[i16], sample_rate: u32) -> Result<Transcript, AsrError> {
        self.transcribe_with(pcm, sample_rate, &self.language).await
    }

    async fn transcribe_language(
        &self,
        pcm: &[i16],
        sample_rate: u32,
        language: &str,
    ) -> Result<Transcript, AsrError> {
        self.transcribe_with(pcm, sample_rate, language).await
    }
}

impl WhisperServerAsr {
    async fn transcribe_with(
        &self,
        pcm: &[i16],
        sample_rate: u32,
        language: &str,
    ) -> Result<Transcript, AsrError> {
        if pcm.is_empty() {
            return Err(AsrError::Empty);
        }
        if self.url.is_empty() {
            return Err(AsrError::Unavailable(
                "asr.server_url is not configured".to_owned(),
            ));
        }
        let wav = wav_bytes(pcm, sample_rate)
            .map_err(|err| AsrError::Io(format!("WAV encode: {err}")))?;
        let part = Part::bytes(wav)
            .file_name("utterance.wav")
            .mime_str("audio/wav")
            .map_err(|err| AsrError::Process(err.to_string()))?;
        let mut form = Form::new()
            .part("file", part)
            .text("response_format", "json")
            .text("temperature", "0.0")
            .text("language", language.to_owned());
        if !self.prompt.is_empty() {
            form = form.text("prompt", self.prompt.clone());
        }

        let response = reqwest::Client::new()
            .post(&self.url)
            .multipart(form)
            .timeout(self.timeout)
            .send()
            .await
            .map_err(|err| {
                if err.is_timeout() {
                    AsrError::Timeout
                } else {
                    AsrError::Process(err.to_string())
                }
            })?;
        let status = response.status();
        let body = response
            .text()
            .await
            .map_err(|err| AsrError::Process(err.to_string()))?;
        if !status.is_success() {
            return Err(AsrError::Process(format!("{status}: {body}")));
        }
        let value: Value = serde_json::from_str(&body)
            .map_err(|err| AsrError::Io(format!("invalid server JSON: {err}")))?;
        let text = value
            .get("text")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|text| !text.is_empty())
            .ok_or(AsrError::Empty)?;
        debug!(chars = text.len(), "warm ASR transcript ready");
        Ok(Transcript {
            text: text.to_owned(),
            language: language.to_owned(),
        })
    }
}

#[derive(Debug, Default)]
pub struct MockAsr {
    transcript: Mutex<String>,
    calls: Mutex<Vec<usize>>,
}

impl MockAsr {
    pub fn new(transcript: impl Into<String>) -> Self {
        Self {
            transcript: Mutex::new(transcript.into()),
            calls: Mutex::new(Vec::new()),
        }
    }

    pub fn calls(&self) -> Vec<usize> {
        self.calls
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .clone()
    }
}

#[async_trait]
impl AsrEngine for MockAsr {
    async fn transcribe(&self, pcm: &[i16], _sample_rate: u32) -> Result<Transcript, AsrError> {
        self.calls
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .push(pcm.len());
        Ok(Transcript {
            text: self
                .transcript
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner())
                .clone(),
            language: "en".to_owned(),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wav_header_is_valid() {
        let bytes = wav_bytes(&[0, 1, -1], 16_000).unwrap();
        assert_eq!(&bytes[0..4], b"RIFF");
        assert_eq!(&bytes[8..12], b"WAVE");
        assert_eq!(u32::from_le_bytes(bytes[40..44].try_into().unwrap()), 6);
        assert_eq!(bytes.len(), 50);
    }

    #[tokio::test]
    async fn mock_asr_returns_transcript() {
        let asr = MockAsr::new("play the rumbling by sim");
        let transcript = asr.transcribe(&[0, 0], 16_000).await.unwrap();
        assert_eq!(transcript.text, "play the rumbling by sim");
        assert_eq!(asr.calls(), vec![2]);
    }

    #[tokio::test]
    async fn missing_model_is_unavailable() {
        let asr = WhisperCliAsr::new("whisper-cli", "", 4, "en", true);
        assert!(matches!(
            asr.transcribe(&[0], 16_000).await,
            Err(AsrError::Unavailable(_))
        ));
    }
}
