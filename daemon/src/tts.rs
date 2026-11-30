use std::{
    collections::hash_map::DefaultHasher,
    hash::{Hash, Hasher},
    path::{Path, PathBuf},
    process::Stdio,
    time::Duration,
};

use async_trait::async_trait;
use serde_json::{Value, json};
use thiserror::Error;
use tokio::{io::AsyncWriteExt, process::Command, time::timeout};
use tracing::debug;

use crate::config::{TtsConfig, expand_home};

#[derive(Debug, Error)]
pub enum TtsError {
    #[error("Piper is not available: {0}")]
    Unavailable(String),
    #[error("Piper failed: {0}")]
    Process(String),
    #[error("Piper timed out")]
    Timeout,
    #[error("Piper produced no audio")]
    Empty,
    #[error("TTS request failed: {0}")]
    Http(String),
    #[error("TTS response was not audio: {0}")]
    Format(String),
}

#[async_trait]
pub trait TtsEngine: Send + Sync {
    async fn synthesize(&self, text: &str) -> Result<Vec<i16>, TtsError>;
    fn sample_rate(&self) -> u32;
}

/// Local Piper text-to-speech. Produces 24 kHz mono s16le PCM, the rate the
/// protocol and the ESP32 speaker path expect.
#[derive(Debug)]
pub struct PiperTts {
    command: String,
    model: String,
    native_rate: u32,
    sample_rate: u32,
    max_chars: usize,
    timeout: Duration,
}

impl PiperTts {
    pub fn from_config(config: &TtsConfig) -> Self {
        let voice = if config.piper_voice.is_empty() {
            config.voice.clone()
        } else {
            config.piper_voice.clone()
        };
        let model = if config.model.is_empty() {
            format!("~/.local/share/piper/{voice}.onnx")
        } else {
            config.model.clone()
        };
        let model = expand_home(&model).display().to_string();
        let native_rate = std::fs::read_to_string(format!("{model}.json"))
            .ok()
            .and_then(|raw| serde_json::from_str::<Value>(&raw).ok())
            .and_then(|value| value.pointer("/audio/sample_rate").and_then(Value::as_u64))
            .map(|rate| rate as u32)
            .unwrap_or(22_050);
        Self {
            command: expand_home(&config.command).display().to_string(),
            model,
            native_rate,
            sample_rate: config.sample_rate,
            max_chars: config.max_chars.max(1),
            timeout: Duration::from_secs(20),
        }
    }

    pub fn sample_rate(&self) -> u32 {
        self.sample_rate
    }

    pub async fn synthesize(&self, text: &str) -> Result<Vec<i16>, TtsError> {
        let text: String = text.chars().take(self.max_chars).collect();
        if text.trim().is_empty() {
            return Err(TtsError::Empty);
        }
        let mut child = Command::new(&self.command)
            .arg("--model")
            .arg(&self.model)
            .arg("--output_file")
            .arg("-")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .map_err(|err| TtsError::Unavailable(err.to_string()))?;
        if let Some(mut stdin) = child.stdin.take() {
            stdin
                .write_all(text.as_bytes())
                .await
                .map_err(|err| TtsError::Process(err.to_string()))?;
        }
        let output = timeout(self.timeout, child.wait_with_output())
            .await
            .map_err(|_| TtsError::Timeout)?
            .map_err(|err| TtsError::Process(err.to_string()))?;
        if !output.status.success() {
            return Err(TtsError::Process(format!("piper exited {}", output.status)));
        }
        let pcm: Vec<i16> = output
            .stdout
            .chunks_exact(2)
            .map(|bytes| i16::from_le_bytes([bytes[0], bytes[1]]))
            .collect();
        if pcm.is_empty() {
            return Err(TtsError::Empty);
        }
        debug!(
            chars = text.chars().count(),
            native_rate = self.native_rate,
            samples = pcm.len(),
            "TTS synthesized (piper)"
        );
        Ok(resample(&pcm, self.native_rate, self.sample_rate))
    }
}

fn detect_tts_language(text: &str, configured: &str) -> String {
    if !configured.eq_ignore_ascii_case("auto") {
        return configured.to_owned();
    }
    let lower = text.to_lowercase();
    if lower
        .chars()
        .any(|c| matches!(c, 'á' | 'é' | 'í' | 'ó' | 'ú' | 'ñ' | 'ü' | '¿' | '¡'))
    {
        return "spanish".to_owned();
    }
    // CJK: leave it to the model rather than forcing a Latin language.
    if lower
        .chars()
        .any(|c| matches!(c as u32, 0x3040..=0x30FF | 0x3400..=0x9FFF | 0xAC00..=0xD7AF))
    {
        return "auto".to_owned();
    }
    let words: Vec<&str> = lower
        .split(|c: char| !c.is_alphanumeric())
        .filter(|word| !word.is_empty())
        .collect();
    let spanish = [
        "el",
        "la",
        "los",
        "las",
        "de",
        "del",
        "que",
        "por",
        "para",
        "con",
        "una",
        "un",
        "y",
        "en",
        "mi",
        "tu",
        "su",
        "musica",
        "cancion",
        "volumen",
        "gracias",
        "reproduciendo",
        "reproducir",
        "pausa",
        "siguiente",
        "anterior",
        "playlist",
        "lista",
    ];
    let english = [
        "the", "a", "an", "and", "to", "of", "in", "is", "it", "this", "that", "what", "would",
        "you", "like", "play", "song", "track", "spotify", "request", "failed", "next", "previous",
        "pause", "resume", "volume", "artist", "album",
    ];
    let es = words.iter().filter(|w| spanish.contains(w)).count();
    let en = words.iter().filter(|w| english.contains(w)).count();
    if es > en {
        "spanish".to_owned()
    } else if en > es {
        "english".to_owned()
    } else {
        // Proper names with no language cue ("Soda Stereo", "Disco Eterno")
        // are Spanish here; auto was occasionally choosing a CJK voice.
        "spanish".to_owned()
    }
}

/// Qwen3-TTS over the local OpenAI-compatible server. It handles Spanish and
/// English in the same sentence (code-switching), unlike single-voice engines.
#[derive(Debug)]
pub struct QwenTts {
    url: String,
    voice: String,
    language: String,
    sample_rate: u32,
    max_chars: usize,
    timeout: Duration,
    speed: f32,
    cache_dir: PathBuf,
    fallback: Option<PiperTts>,
}

impl QwenTts {
    pub fn from_config(config: &TtsConfig) -> Self {
        Self {
            url: config.url.clone(),
            voice: config.voice.clone(),
            language: config.language.clone(),
            sample_rate: config.sample_rate,
            max_chars: config.max_chars.max(1),
            timeout: Duration::from_secs(60),
            speed: config.speed.clamp(0.5, 2.0),
            cache_dir: expand_home(&config.cache_dir),
            fallback: config.fallback_piper.then(|| PiperTts::from_config(config)),
        }
    }

    fn language_for(&self, text: &str) -> String {
        detect_tts_language(text, &self.language)
    }

    async fn request(&self, text: &str) -> Result<Vec<i16>, TtsError> {
        let language = self.language_for(text);
        let response = reqwest::Client::new()
            .post(&self.url)
            .json(&json!({
                "input": text,
                "voice": self.voice,
                "language": language,
                "response_format": "wav",
                "speed": self.speed,
            }))
            .timeout(self.timeout)
            .send()
            .await
            .map_err(|err| TtsError::Http(err.to_string()))?;
        let status = response.status();
        let bytes = response
            .bytes()
            .await
            .map_err(|err| TtsError::Http(err.to_string()))?;
        if !status.is_success() {
            return Err(TtsError::Http(format!(
                "{status}: {}",
                String::from_utf8_lossy(&bytes)
                    .chars()
                    .take(200)
                    .collect::<String>()
            )));
        }
        let (pcm, rate) = wav_pcm(&bytes)?;
        if pcm.is_empty() {
            return Err(TtsError::Empty);
        }
        debug!(
            chars = text.chars().count(),
            rate,
            samples = pcm.len(),
            "TTS synthesized (qwen)"
        );
        Ok(resample(&pcm, rate, self.sample_rate))
    }
}

#[async_trait]
impl TtsEngine for PiperTts {
    async fn synthesize(&self, text: &str) -> Result<Vec<i16>, TtsError> {
        PiperTts::synthesize(self, text).await
    }

    fn sample_rate(&self) -> u32 {
        self.sample_rate
    }
}

#[async_trait]
impl TtsEngine for QwenTts {
    async fn synthesize(&self, text: &str) -> Result<Vec<i16>, TtsError> {
        let text: String = text.chars().take(self.max_chars).collect();
        let cache_key = self.cache_key(&text);
        if let Some(pcm) = read_cache(&self.cache_dir, &cache_key) {
            debug!(chars = text.chars().count(), "TTS cache hit");
            return Ok(pcm);
        }
        match self.request(&text).await {
            Ok(pcm) => {
                write_cache(&self.cache_dir, &cache_key, &pcm);
                Ok(pcm)
            }
            Err(err) => match self.fallback.as_ref() {
                Some(fallback) => {
                    debug!(error = %err, "Qwen TTS failed; falling back to Piper");
                    fallback.synthesize(&text).await
                }
                None => Err(err),
            },
        }
    }

    fn sample_rate(&self) -> u32 {
        self.sample_rate
    }
}

impl QwenTts {
    fn cache_key(&self, text: &str) -> String {
        let mut hasher = DefaultHasher::new();
        text.hash(&mut hasher);
        self.voice.hash(&mut hasher);
        self.language_for(text).hash(&mut hasher);
        self.speed.to_bits().hash(&mut hasher);
        self.sample_rate.hash(&mut hasher);
        format!("{:016x}", hasher.finish())
    }
}

fn read_cache(dir: &Path, key: &str) -> Option<Vec<i16>> {
    let path = dir.join(format!("{key}.s16"));
    let bytes = std::fs::read(path).ok()?;
    if bytes.len() < 2 {
        return None;
    }
    Some(
        bytes
            .chunks_exact(2)
            .map(|pair| i16::from_le_bytes([pair[0], pair[1]]))
            .collect(),
    )
}

fn write_cache(dir: &Path, key: &str, pcm: &[i16]) {
    if std::fs::create_dir_all(dir).is_err() {
        return;
    }
    let path = dir.join(format!("{key}.s16"));
    let bytes: Vec<u8> = pcm.iter().flat_map(|sample| sample.to_le_bytes()).collect();
    let tmp = dir.join(format!("{key}.tmp"));
    if std::fs::write(&tmp, bytes).is_ok() {
        let _ = std::fs::rename(tmp, path);
    }
    // Keep the cache bounded.
    if let Ok(entries) = std::fs::read_dir(dir) {
        let mut files: Vec<_> = entries
            .filter_map(|entry| entry.ok())
            .filter(|entry| entry.path().extension().is_some_and(|ext| ext == "s16"))
            .collect();
        if files.len() > 200 {
            files.sort_by_key(|entry| entry.metadata().ok().and_then(|meta| meta.modified().ok()));
            for entry in files.iter().take(files.len() - 200) {
                let _ = std::fs::remove_file(entry.path());
            }
        }
    }
}

/// Read s16le PCM from a RIFF/WAVE payload (mono, or stereo downmixed).
fn wav_pcm(bytes: &[u8]) -> Result<(Vec<i16>, u32), TtsError> {
    if bytes.len() < 12 || &bytes[0..4] != b"RIFF" || &bytes[8..12] != b"WAVE" {
        return Err(TtsError::Format("not a RIFF/WAVE payload".to_owned()));
    }
    let mut offset = 12;
    let mut sample_rate = 24_000u32;
    let mut channels = 1usize;
    while offset + 8 <= bytes.len() {
        let id = &bytes[offset..offset + 4];
        let size =
            u32::from_le_bytes(bytes[offset + 4..offset + 8].try_into().expect("4 bytes")) as usize;
        let data_start = offset + 8;
        if id == b"fmt " && size >= 16 && data_start + 16 <= bytes.len() {
            channels = u16::from_le_bytes([bytes[data_start + 2], bytes[data_start + 3]]) as usize;
            sample_rate = u32::from_le_bytes([
                bytes[data_start + 4],
                bytes[data_start + 5],
                bytes[data_start + 6],
                bytes[data_start + 7],
            ]);
        } else if id == b"data" {
            let end = (data_start + size).min(bytes.len());
            let raw = &bytes[data_start..end];
            let mut pcm: Vec<i16> = raw
                .chunks_exact(2)
                .map(|pair| i16::from_le_bytes([pair[0], pair[1]]))
                .collect();
            if channels > 1 {
                pcm = pcm.chunks(channels).map(|frame| frame[0]).collect();
            }
            return Ok((pcm, sample_rate));
        }
        offset = data_start + size + (size & 1);
    }
    Err(TtsError::Format("WAVE has no data chunk".to_owned()))
}

/// Linear resampling is enough for 22.05 kHz -> 24 kHz speech.
fn resample(input: &[i16], from: u32, to: u32) -> Vec<i16> {
    if from == to || input.is_empty() {
        return input.to_vec();
    }
    let step = from as f64 / to as f64;
    let out_len = ((input.len() as f64) * (to as f64) / (from as f64)).round() as usize;
    let mut out = Vec::with_capacity(out_len);
    for index in 0..out_len {
        let position = index as f64 * step;
        let left = position.floor() as usize;
        let frac = position - left as f64;
        let a = input[left.min(input.len() - 1)] as f64;
        let b = input[(left + 1).min(input.len() - 1)] as f64;
        out.push((a + (b - a) * frac).round().clamp(-32768.0, 32767.0) as i16);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resamples_to_the_target_length() {
        let input = vec![0i16; 2205];
        assert_eq!(resample(&input, 22_050, 24_000).len(), 2400);
        assert_eq!(resample(&input, 24_000, 24_000).len(), 2205);
    }

    #[test]
    fn reads_a_minimal_wave() {
        let mut wav = Vec::new();
        wav.extend_from_slice(b"RIFF");
        wav.extend_from_slice(&36u32.to_le_bytes());
        wav.extend_from_slice(b"WAVEfmt ");
        wav.extend_from_slice(&16u32.to_le_bytes());
        wav.extend_from_slice(&1u16.to_le_bytes());
        wav.extend_from_slice(&1u16.to_le_bytes());
        wav.extend_from_slice(&24_000u32.to_le_bytes());
        wav.extend_from_slice(&48_000u32.to_le_bytes());
        wav.extend_from_slice(&2u16.to_le_bytes());
        wav.extend_from_slice(&16u16.to_le_bytes());
        wav.extend_from_slice(b"data");
        wav.extend_from_slice(&4u32.to_le_bytes());
        wav.extend_from_slice(&[1, 0, 2, 0]);
        let (pcm, rate) = wav_pcm(&wav).unwrap();
        assert_eq!(rate, 24_000);
        assert_eq!(pcm, vec![1, 2]);
    }
}
