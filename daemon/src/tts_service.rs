//! On-device TTS on/off: stop the model server so its RAM/VRAM is released,
//! and remember the choice across daemon restarts.

use std::{fs, time::Duration};

use anyhow::{Context, Result, bail};
use tokio::{
    net::TcpStream,
    process::Command,
    time::{Instant, sleep},
};
use tracing::{info, warn};

use crate::{config::expand_home, state::AppState};

/// Persist the runtime choice. The config's `tts.enabled` remains the master
/// switch for whether a TTS engine is constructed at all.
pub fn persist(state: &AppState, enabled: bool) {
    let path = expand_home(&state.config.tts.state_file);
    if path.as_os_str().is_empty() {
        return;
    }
    if let Some(parent) = path.parent() {
        if let Err(err) = fs::create_dir_all(parent) {
            warn!(path = %path.display(), error = %err, "could not create TTS state directory");
            return;
        }
    }
    let value = if enabled { "true\n" } else { "false\n" };
    if let Err(err) = fs::write(&path, value) {
        warn!(path = %path.display(), error = %err, "could not persist TTS state");
    }
}

/// Load the last on-device choice, if any.
pub fn load_persisted(path: &str) -> Option<bool> {
    let path = expand_home(path);
    let raw = fs::read_to_string(path).ok()?;
    match raw.trim() {
        "true" => Some(true),
        "false" => Some(false),
        _ => None,
    }
}

/// Apply the state to the systemd user service. Returns whether the TTS HTTP
/// endpoint is reachable (relevant when enabling).
pub async fn apply(state: &AppState, enabled: bool) -> bool {
    persist(state, enabled);

    let service = state.config.tts.service.trim();
    if service.is_empty() {
        return enabled;
    }

    // `--no-block` keeps a slow stop/start from stalling the device's command
    // response. When enabling we poll the endpoint below instead.
    let action = if enabled { "enable" } else { "disable" };
    let args = ["--no-block", action, "--now", service];
    if let Err(err) = systemctl(&args).await {
        warn!(service, error = %err, "could not update TTS service");
        return false;
    }

    if !enabled {
        info!(service, "TTS disabled; model server stopped");
        return false;
    }

    if !state.config.tts.engine.eq_ignore_ascii_case("qwen") {
        return true;
    }
    let ready = wait_ready(&state.config.tts.url, Duration::from_secs(5)).await;
    if ready {
        info!(service, "TTS enabled; model server ready");
    } else {
        warn!(service, "TTS enabled; model server still loading");
    }
    ready
}

/// Keep the model server consistent with the persisted choice at startup.
pub async fn sync_at_startup(state: &AppState) {
    let enabled = state.tts_enabled();
    let _ = apply(state, enabled).await;
}

async fn systemctl(args: &[&str]) -> Result<()> {
    let output = Command::new("systemctl")
        .arg("--user")
        .args(args)
        .output()
        .await
        .context("failed to run systemctl --user")?;
    if !output.status.success() {
        bail!(
            "systemctl --user {}: {}",
            args.join(" "),
            String::from_utf8_lossy(&output.stderr).trim()
        );
    }
    Ok(())
}

async fn wait_ready(url: &str, max: Duration) -> bool {
    let Ok(url) = reqwest::Url::parse(url) else {
        return true;
    };
    let Some(host) = url.host_str() else {
        return true;
    };
    let port = url.port_or_known_default().unwrap_or(8870);
    let deadline = Instant::now() + max;
    loop {
        if TcpStream::connect((host, port)).await.is_ok() {
            return true;
        }
        if Instant::now() >= deadline {
            return false;
        }
        sleep(Duration::from_millis(100)).await;
    }
}
