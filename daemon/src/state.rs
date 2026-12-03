use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};

use anyhow::Result;

use crate::{
    asr::{AsrEngine, WhisperCliAsr, WhisperServerAsr},
    auth::ReplayCache,
    catalog::SpotifyCatalog,
    config::{Config, expand_home},
    player::{PlaybackController, SoloistBackend},
    session::SessionRegistry,
    tts::{PiperTts, QwenTts, TtsEngine},
};

pub struct AppState {
    pub config: Arc<Config>,
    psk: Arc<Vec<u8>>,
    pub replay: ReplayCache,
    pub sessions: Arc<SessionRegistry>,
    pub player: Arc<PlaybackController>,
    pub asr: Arc<dyn AsrEngine>,
    pub catalog: Arc<SpotifyCatalog>,
    pub tts: Option<Arc<dyn TtsEngine>>,
    pub tts_enabled: AtomicBool,
    /// True after "stop the music"; media snapshots stay on the standby screen
    /// until playback starts again.
    standby: AtomicBool,
    /// Volume before a follow-up window ducked the music (restored on end).
    pub followup_duck: tokio::sync::Mutex<Option<u8>>,
}

impl AppState {
    pub fn new(config: Config, psk: Vec<u8>) -> Result<Arc<Self>> {
        let mode = std::env::var("VOICEMUSIC_ASR_MODE").unwrap_or_default();
        let asr: Arc<dyn AsrEngine> = if mode == "ondemand" {
            tracing::info!("ASR mode: on-demand CLI (model unloaded after each request)");
            Arc::new(WhisperCliAsr::from_config(&config.asr))
        } else if config.asr.server_url.is_empty() {
            tracing::info!("ASR mode: CLI (no warm server configured)");
            Arc::new(WhisperCliAsr::from_config(&config.asr))
        } else {
            tracing::info!(url = %config.asr.server_url, "ASR mode: warm server");
            Arc::new(WhisperServerAsr::from_config(&config.asr))
        };
        Self::new_with_asr(config, psk, asr)
    }

    pub fn new_with_asr(
        config: Config,
        psk: Vec<u8>,
        asr: Arc<dyn AsrEngine>,
    ) -> Result<Arc<Self>> {
        let backend = Arc::new(SoloistBackend::new(config.spotify.soloist_ws.clone()));
        let last_context_path = if config.playback.last_context_file.is_empty() {
            None
        } else {
            Some(expand_home(&config.playback.last_context_file))
        };
        let player = Arc::new(PlaybackController::new(
            backend,
            last_context_path,
            config.playback.default_playlist_uri.clone(),
            config.playback.unmute_default_percent,
        )?);
        Ok(Self::new_with_parts(config, psk, asr, player))
    }

    pub fn new_with_parts(
        config: Config,
        psk: Vec<u8>,
        asr: Arc<dyn AsrEngine>,
        player: Arc<PlaybackController>,
    ) -> Arc<Self> {
        let sessions = Arc::new(SessionRegistry::new(config.daemon.max_sessions));
        let persisted_tts = if config.tts.enabled {
            crate::tts_service::load_persisted(&config.tts.state_file)
        } else {
            None
        };
        let tts_enabled = AtomicBool::new(persisted_tts.unwrap_or(config.tts.enabled));
        let tts: Option<Arc<dyn TtsEngine>> = if config.tts.enabled {
            Some(if config.tts.engine.eq_ignore_ascii_case("qwen") {
                Arc::new(QwenTts::from_config(&config.tts))
            } else {
                Arc::new(PiperTts::from_config(&config.tts))
            })
        } else {
            None
        };
        let catalog = Arc::new(SpotifyCatalog::new(
            &config.spotify,
            &config.asr.known_artists,
        ));
        if let Ok(handle) = tokio::runtime::Handle::try_current() {
            let catalog = Arc::clone(&catalog);
            handle.spawn(async move { catalog.preload_index().await });
            if config.tts.engine.eq_ignore_ascii_case("piper") {
                if let Some(tts) = tts.as_ref() {
                    let tts = Arc::clone(tts);
                    // Warm the Piper model so the first spoken reply is not slow.
                    handle.spawn(async move {
                        let _ = tts.synthesize("Ready").await;
                    });
                }
            }
        }
        Arc::new(Self {
            config: Arc::new(config),
            psk: Arc::new(psk),
            replay: ReplayCache::default(),
            sessions,
            player,
            asr,
            catalog,
            tts,
            tts_enabled,
            standby: AtomicBool::new(false),
            followup_duck: tokio::sync::Mutex::new(None),
        })
    }

    pub fn tts_enabled(&self) -> bool {
        self.tts_enabled.load(Ordering::Relaxed)
    }

    pub fn set_tts_enabled(&self, enabled: bool) {
        self.tts_enabled.store(enabled, Ordering::Relaxed);
    }

    pub fn standby(&self) -> bool {
        self.standby.load(Ordering::Relaxed)
    }

    pub fn set_standby(&self, standby: bool) {
        self.standby.store(standby, Ordering::Relaxed);
    }

    pub fn psk(&self) -> &[u8] {
        self.psk.as_slice()
    }
}
