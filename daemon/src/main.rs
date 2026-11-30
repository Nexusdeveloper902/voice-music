use std::{
    env,
    path::{Path, PathBuf},
};

use anyhow::{Context, Result};
use clap::Parser;
use tracing_subscriber::EnvFilter;
use voicemusicd::{config::Config, state::AppState, ws};

#[derive(Debug, Parser)]
#[command(
    name = "voicemusicd",
    version,
    about = "Local voice-controlled Spotify daemon"
)]
struct Cli {
    /// Path to config.toml
    #[arg(short, long, default_value = "~/.config/voice-music/config.toml")]
    config: PathBuf,

    /// Validate config and exit
    #[arg(long)]
    check: bool,

    /// Override daemon.bind (useful for local tests)
    #[arg(long)]
    bind: Option<String>,

    /// Development only: accept any device ID
    #[arg(long)]
    allow_any_device: bool,
}

#[tokio::main]
async fn main() -> Result<()> {
    let cli = Cli::parse();
    let path = expand_tilde(&cli.config);

    let mut config = Config::load_unvalidated(&path)
        .with_context(|| format!("could not load {}", path.display()))?;
    if let Some(bind) = cli.bind {
        config.daemon.bind = bind;
    }
    if cli.allow_any_device {
        config.daemon.allow_any_device = true;
    }
    config.validate()?;

    init_tracing(&config.daemon.log_level);
    if cli.allow_any_device {
        tracing::warn!("allow_any_device is enabled; do not use this on an untrusted network");
    }

    if cli.check {
        println!("config ok: {}", path.display());
        return Ok(());
    }

    let psk = config.load_psk()?;
    let state = AppState::new(config, psk)?;
    let startup_state = std::sync::Arc::clone(&state);
    tokio::spawn(async move {
        voicemusicd::tts_service::sync_at_startup(&startup_state).await;
    });
    ws::serve(state).await
}

fn init_tracing(level: &str) {
    let filter = EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new(level));
    tracing_subscriber::fmt()
        .with_env_filter(filter)
        .with_target(false)
        .with_ansi(false)
        .init();
}

fn expand_tilde(path: &Path) -> PathBuf {
    let Some(text) = path.to_str() else {
        return path.to_path_buf();
    };
    if let Some(rest) = text.strip_prefix("~/") {
        if let Some(home) = env::var_os("HOME") {
            return PathBuf::from(home).join(rest);
        }
    }
    path.to_path_buf()
}
