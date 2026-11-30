use std::{
    env, fs,
    net::SocketAddr,
    path::{Path, PathBuf},
};

use anyhow::{Context, Result, bail};
use serde::Deserialize;

/// Runtime configuration. Secrets are deliberately not part of this file.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct Config {
    pub daemon: DaemonConfig,
    pub audio: AudioConfig,
    pub asr: AsrConfig,
    pub intent: IntentConfig,
    pub tts: TtsConfig,
    pub controls: ControlsConfig,
    pub playback: PlaybackConfig,
    pub spotify: SpotifyConfig,
    pub player: PlayerConfig,
}

impl Config {
    pub fn load(path: impl AsRef<Path>) -> Result<Self> {
        let cfg = Self::load_unvalidated(path)?;
        cfg.validate()?;
        Ok(cfg)
    }

    pub fn load_unvalidated(path: impl AsRef<Path>) -> Result<Self> {
        let path = path.as_ref();
        let raw = fs::read_to_string(path)
            .with_context(|| format!("failed to read config {}", path.display()))?;
        Self::from_toml_str_unvalidated(&raw)
            .with_context(|| format!("failed to parse config {}", path.display()))
    }

    pub fn from_toml_str(raw: &str) -> Result<Self> {
        let cfg = Self::from_toml_str_unvalidated(raw)?;
        cfg.validate()?;
        Ok(cfg)
    }

    pub fn from_toml_str_unvalidated(raw: &str) -> Result<Self> {
        Ok(toml::from_str(raw)?)
    }

    pub fn validate(&self) -> Result<()> {
        let _: SocketAddr = self
            .daemon
            .bind
            .parse()
            .with_context(|| format!("invalid daemon.bind {:?}", self.daemon.bind))?;

        if self.daemon.max_sessions == 0 {
            bail!("daemon.max_sessions must be at least 1");
        }
        if !self.daemon.allow_any_device && self.daemon.device_allowlist.is_empty() {
            bail!(
                "daemon.device_allowlist is empty; set it, or explicitly enable daemon.allow_any_device"
            );
        }
        if self.audio.sample_rate != 16_000 {
            bail!("audio.sample_rate must be 16000 for the MVP protocol");
        }
        if self.audio.channels != 1 {
            bail!("audio.channels must be 1 for the MVP protocol");
        }
        if self.audio.frame_ms != 20 {
            bail!("audio.frame_ms must be 20 for the MVP protocol");
        }
        if self.audio.pre_roll_ms > 2_000 {
            bail!("audio.pre_roll_ms must be <= 2000");
        }
        if self.audio.max_utterance_ms == 0 || self.audio.max_utterance_ms > 30_000 {
            bail!("audio.max_utterance_ms must be 1..=30000");
        }
        if self.audio.max_buffer_ms < self.audio.max_utterance_ms {
            bail!("audio.max_buffer_ms must be >= audio.max_utterance_ms");
        }
        if self.tts.sample_rate != 24_000 {
            bail!("tts.sample_rate must be 24000 for the ESP32 amp path");
        }
        if self.controls.multi_tap_window_ms == 0 || self.controls.long_press_ms == 0 {
            bail!("controls tap/long-press windows must be > 0");
        }
        Ok(())
    }

    /// Load the pre-shared key from the environment or a protected file.
    pub fn load_psk(&self) -> Result<Vec<u8>> {
        if let Ok(value) = env::var(&self.daemon.psk_env) {
            if !value.is_empty() {
                return Ok(value.into_bytes());
            }
        }

        if let Some(path) = &self.daemon.psk_file {
            let path = expand_home(path);
            let value = fs::read_to_string(&path)
                .with_context(|| format!("failed to read PSK file {}", path.display()))?;
            let value = value.trim();
            if value.is_empty() {
                bail!("PSK file {} is empty", path.display());
            }
            return Ok(value.as_bytes().to_vec());
        }

        bail!(
            "no PSK configured: set {} or daemon.psk_file",
            self.daemon.psk_env
        )
    }
}

#[derive(Debug, Clone, Deserialize)]
#[serde(default)]
pub struct DaemonConfig {
    pub bind: String,
    pub device_allowlist: Vec<String>,
    pub allow_any_device: bool,
    pub max_sessions: usize,
    pub log_level: String,
    pub psk_env: String,
    pub psk_file: Option<String>,
}

impl Default for DaemonConfig {
    fn default() -> Self {
        Self {
            bind: "127.0.0.1:8765".to_owned(),
            device_allowlist: Vec::new(),
            allow_any_device: false,
            max_sessions: 1,
            log_level: "info".to_owned(),
            psk_env: "VOICEMUSIC_PSK".to_owned(),
            psk_file: None,
        }
    }
}

#[derive(Debug, Clone, Deserialize)]
#[serde(default)]
pub struct AudioConfig {
    pub sample_rate: u32,
    pub channels: u16,
    pub frame_ms: u32,
    pub pre_roll_ms: u32,
    pub vad_silence_ms: u32,
    pub max_utterance_ms: u32,
    pub session_idle_ms: u32,
    pub max_buffer_ms: u32,
    /// Open an 8 s no-wake control window after commands.  Disabled when the
    /// room has music/singing the microphone can mistake for commands.
    pub followup_enabled: bool,
    /// Lower music volume while the 8 s follow-up window listens. Disable for
    /// headphones (the microphone does not hear the headphones).
    pub followup_duck: bool,
}

impl Default for AudioConfig {
    fn default() -> Self {
        Self {
            sample_rate: 16_000,
            channels: 1,
            frame_ms: 20,
            pre_roll_ms: 500,
            vad_silence_ms: 700,
            max_utterance_ms: 30_000,
            session_idle_ms: 20_000,
            max_buffer_ms: 60_000,
            followup_enabled: false,
            followup_duck: true,
        }
    }
}

#[derive(Debug, Clone, Deserialize)]
#[serde(default)]
pub struct AsrConfig {
    pub worker: String,
    pub command: String,
    pub model_path: String,
    pub server_url: String,
    pub server_model_path: String,
    pub models_dir: String,
    pub warm_model: String,
    pub fallback_model: String,
    pub escalation_model: String,
    pub threads: u32,
    pub language: String,
    pub prompt: String,
    /// Household artists used to correct near-miss ASR spellings. Not sent
    /// to Whisper; a long prompt biases the decoder toward English.
    #[serde(default)]
    pub known_artists: Vec<String>,
    pub use_gpu: bool,
    pub timeout_ms: u64,
    pub idle_unload_ms: u64,
    pub gpu_min_free_mb: u64,
}

impl Default for AsrConfig {
    fn default() -> Self {
        Self {
            worker: "/usr/local/bin/voicemusic-asr".to_owned(),
            command: "whisper-cli".to_owned(),
            model_path: String::new(),
            server_url: String::new(),
            server_model_path: String::new(),
            models_dir: "~/.local/share/voice-music/models".to_owned(),
            warm_model: "small-q5_1".to_owned(),
            fallback_model: "small-q5_1".to_owned(),
            escalation_model: "large-v3-turbo-q5_0".to_owned(),
            threads: 4,
            language: "en".to_owned(),
            prompt: String::new(),
            known_artists: Vec::new(),
            use_gpu: true,
            timeout_ms: 60_000,
            idle_unload_ms: 300_000,
            gpu_min_free_mb: 2_500,
        }
    }
}

#[derive(Debug, Clone, Deserialize)]
#[serde(default)]
pub struct IntentConfig {
    pub llm_enabled: bool,
    pub llm_model: String,
    pub llm_gpu_preferred: bool,
    pub llm_on_demand: bool,
    pub llm_gpu_min_free_mb: u64,
    pub llm_cpu_fallback: bool,
    pub llm_idle_unload_ms: u64,
    pub llm_timeout_ms: u64,
    pub semantic: SemanticConfig,
}

impl Default for IntentConfig {
    fn default() -> Self {
        Self {
            llm_enabled: true,
            llm_model: "gemma-4-e2b-q4".to_owned(),
            llm_gpu_preferred: true,
            llm_on_demand: true,
            llm_gpu_min_free_mb: 2_000,
            llm_cpu_fallback: true,
            llm_idle_unload_ms: 120_000,
            llm_timeout_ms: 3_000,
            semantic: SemanticConfig::default(),
        }
    }
}

#[derive(Debug, Clone, Deserialize)]
#[serde(default)]
pub struct SemanticConfig {
    pub enabled: bool,
    pub model: String,
    pub backend: String,
    pub confidence_threshold: f32,
    pub margin_threshold: f32,
    pub load_policy: String,
    pub max_inference_ms: u64,
}

impl Default for SemanticConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            model: "all-MiniLM-L6-v2-int8".to_owned(),
            backend: "onnx-cpu".to_owned(),
            confidence_threshold: 0.80,
            margin_threshold: 0.08,
            load_policy: "resident-if-fits".to_owned(),
            max_inference_ms: 200,
        }
    }
}

#[derive(Debug, Clone, Deserialize)]
#[serde(default)]
pub struct TtsConfig {
    pub enabled: bool,
    /// "qwen" (code-switching server) or "piper".
    pub engine: String,
    /// Qwen3-TTS OpenAI-compatible endpoint.
    pub url: String,
    /// "auto" lets Qwen code-switch between Spanish and English.
    pub language: String,
    /// Piper executable, used as the fallback engine.
    pub command: String,
    /// Piper `.onnx` voice model. Empty derives it from `piper_voice`.
    pub model: String,
    /// Qwen speaker name ("serena", "vivian", ...).
    pub voice: String,
    /// systemd user unit stopped when voice is disabled (frees the model).
    pub service: String,
    /// Persisted runtime on/off state, so an on-device toggle survives restarts.
    pub state_file: String,
    /// Piper voice used when the Qwen server is unavailable.
    pub piper_voice: String,
    pub fallback_piper: bool,
    /// Cache directory for synthesized Qwen audio.
    pub cache_dir: String,
    /// Qwen speaking rate (>1 is faster).
    pub speed: f32,
    pub sample_rate: u32,
    pub max_chars: usize,
    pub barge_in: bool,
}

impl Default for TtsConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            engine: "qwen".to_owned(),
            url: "http://127.0.0.1:8870/v1/audio/speech".to_owned(),
            language: "auto".to_owned(),
            command: "~/.local/opt/piper/piper".to_owned(),
            model: String::new(),
            voice: "serena".to_owned(),
            service: "voice-music-tts.service".to_owned(),
            state_file: "~/.local/state/voice-music/tts_enabled".to_owned(),
            piper_voice: "es_MX-claude-high".to_owned(),
            fallback_piper: true,
            cache_dir: "~/.cache/voice-music/tts".to_owned(),
            speed: 1.1,
            sample_rate: 24_000,
            max_chars: 300,
            barge_in: true,
        }
    }
}

#[derive(Debug, Clone, Deserialize)]
#[serde(default)]
pub struct ControlsConfig {
    pub multi_tap_window_ms: u32,
    pub long_press_ms: u32,
    pub volume_buttons: String,
}

impl Default for ControlsConfig {
    fn default() -> Self {
        Self {
            multi_tap_window_ms: 350,
            long_press_ms: 600,
            volume_buttons: "disabled".to_owned(),
        }
    }
}

#[derive(Debug, Clone, Deserialize)]
#[serde(default)]
pub struct PlaybackConfig {
    pub last_context_file: String,
    pub default_playlist_uri: String,
    pub unmute_default_percent: u8,
}

impl Default for PlaybackConfig {
    fn default() -> Self {
        Self {
            last_context_file: "~/.local/state/voice-music/last_context.json".to_owned(),
            default_playlist_uri: String::new(),
            unmute_default_percent: 30,
        }
    }
}

#[derive(Debug, Clone, Deserialize)]
#[serde(default)]
pub struct SpotifyConfig {
    pub soloist_ws: String,
    pub client_id: String,
    pub redirect_uri: String,
    pub tokens_file: String,
    pub market: String,
    pub explicit: bool,
}

impl Default for SpotifyConfig {
    fn default() -> Self {
        Self {
            soloist_ws: "ws://127.0.0.1:9091".to_owned(),
            client_id: String::new(),
            redirect_uri: "http://127.0.0.1:8888/callback".to_owned(),
            tokens_file: "~/.local/share/voice-music/spotify_tokens.json".to_owned(),
            market: "US".to_owned(),
            explicit: false,
        }
    }
}

#[derive(Debug, Clone, Deserialize)]
#[serde(default)]
pub struct PlayerConfig {
    pub follow_default_sink: bool,
    pub bypass_easyeffects: bool,
}

impl Default for PlayerConfig {
    fn default() -> Self {
        Self {
            follow_default_sink: true,
            bypass_easyeffects: true,
        }
    }
}

pub fn expand_home(path: &str) -> PathBuf {
    if let Some(rest) = path.strip_prefix("~/") {
        if let Some(home) = env::var_os("HOME") {
            return PathBuf::from(home).join(rest);
        }
    }
    PathBuf::from(path)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_the_example_shape() {
        let cfg = Config::from_toml_str(
            r#"
[daemon]
bind = "127.0.0.1:8765"
device_allowlist = ["test-device"]
max_sessions = 1

[audio]
sample_rate = 16000
channels = 1
frame_ms = 20
pre_roll_ms = 500
vad_silence_ms = 700
max_utterance_ms = 30000
session_idle_ms = 20000
max_buffer_ms = 60000

[intent.semantic]
enabled = false
confidence_threshold = 0.80
margin_threshold = 0.08

[tts]
sample_rate = 24000
"#,
        )
        .unwrap();

        assert_eq!(cfg.audio.sample_rate, 16_000);
        assert_eq!(cfg.tts.sample_rate, 24_000);
        assert!(!cfg.intent.semantic.enabled);
        assert_eq!(cfg.daemon.device_allowlist.len(), 1);
    }

    #[test]
    fn rejects_an_empty_allowlist_without_explicit_opt_in() {
        let cfg = Config::default();
        assert!(cfg.validate().is_err());
    }

    #[test]
    fn accepts_allow_any_device() {
        let mut cfg = Config::default();
        cfg.daemon.allow_any_device = true;
        cfg.validate().unwrap();
    }

    #[test]
    fn expands_home() {
        let path = expand_home("~/x");
        assert!(path.ends_with("x"));
    }
}
