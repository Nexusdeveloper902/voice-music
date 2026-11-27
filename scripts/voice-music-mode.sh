#!/usr/bin/env bash
# Switch voice-music between a warm ASR server and on-demand ASR.
#
#   voice-music-mode.sh normal     # warm whisper-server, daemon uses HTTP
#   voice-music-mode.sh ondemand   # no warm server; whisper-cli per request
#
# Both modes are idempotent. The script serializes concurrent invocations and
# verifies the daemon/listener before starting anything.
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
CONFIG="${VOICEMUSIC_CONFIG:-$HOME/.config/voice-music/config.toml}"
STATE_DIR="${XDG_STATE_HOME:-$HOME/.local/state}/voice-music"
MODE_FILE="$STATE_DIR/mode"
DAEMON_PID="$STATE_DIR/daemon.pid"
SERVER_PID="$STATE_DIR/asr-server.pid"
LOCK_FILE="$STATE_DIR/mode.lock"
LOG_FILE="$STATE_DIR/mode.log"
DAEMON_BIN="$ROOT/daemon/target/debug/voicemusicd"
MODEL="${VOICEMUSIC_ASR_MODEL:-$HOME/src/whisper.cpp/models/ggml-large-v3-turbo-q5_0.bin}"
SERVER_SCRIPT="$ROOT/scripts/run-asr-server.sh"
PORT_DAEMON="${VOICEMUSIC_DAEMON_PORT:-8765}"
PORT_ASR="${ASR_PORT:-8080}"

mkdir -p "$STATE_DIR"
exec 9>"$LOCK_FILE"
flock 9

log() {
    printf '%s %s\n' "$(date +'%Y-%m-%d %H:%M:%S')" "$*" | tee -a "$LOG_FILE" >&2
}

notify() {
    if command -v notify-send >/dev/null 2>&1 && [[ -n "${DISPLAY:-}${WAYLAND_DISPLAY:-}" ]]; then
        notify-send -a "Voice Music" "$1" "$2" >/dev/null 2>&1 || true
    fi
}

port_listening() {
    ss -ltn 2>/dev/null | awk '{print $4}' | grep -qE "[:.]$1$"
}

pid_alive() {
    [[ -n "${1:-}" ]] && kill -0 "$1" 2>/dev/null
}

daemon_healthy() {
    pgrep -x voicemusicd >/dev/null 2>&1 && port_listening "$PORT_DAEMON"
}

server_healthy() {
    port_listening "$PORT_ASR"
}

stop_daemon() {
    local pids=()
    mapfile -t pids < <(pgrep -x voicemusicd || true)
    if [[ -f "$DAEMON_PID" ]]; then
        local pid
        pid="$(cat "$DAEMON_PID" 2>/dev/null || true)"
        if pid_alive "$pid"; then
            pids+=("$pid")
        fi
    fi
    if [[ ${#pids[@]} -eq 0 ]]; then
        rm -f "$DAEMON_PID"
        return 0
    fi
    log "stopping daemon: ${pids[*]}"
    kill "${pids[@]}" 2>/dev/null || true
    for _ in $(seq 1 50); do
        local any=0
        for pid in "${pids[@]}"; do
            pid_alive "$pid" && any=1
        done
        [[ $any -eq 0 ]] && break
        sleep 0.1
    done
    for pid in "${pids[@]}"; do
        pid_alive "$pid" && kill -9 "$pid" 2>/dev/null || true
    done
    rm -f "$DAEMON_PID"
}

stop_asr_server() {
    local pids=()
    if [[ -f "$SERVER_PID" ]]; then
        local pid
        pid="$(cat "$SERVER_PID" 2>/dev/null || true)"
        if pid_alive "$pid"; then
            pids+=("$pid")
        fi
    fi
    mapfile -t found < <(pgrep -f "whisper-server.*--port ${PORT_ASR}" || true)
    pids+=("${found[@]}")
    if [[ ${#pids[@]} -eq 0 ]]; then
        rm -f "$SERVER_PID"
        return 0
    fi
    log "stopping warm ASR server: ${pids[*]}"
    kill "${pids[@]}" 2>/dev/null || true
    for _ in $(seq 1 100); do
        local any=0
        for pid in "${pids[@]}"; do
            pid_alive "$pid" && any=1
        done
        [[ $any -eq 0 ]] && break
        sleep 0.1
    done
    for pid in "${pids[@]}"; do
        pid_alive "$pid" && kill -9 "$pid" 2>/dev/null || true
    done
    rm -f "$SERVER_PID"
}

start_daemon() {
    local mode="$1"
    local cargo_bin="${CARGO:-$HOME/.cargo/bin/cargo}"
    if [[ ! -x "$cargo_bin" ]]; then
        cargo_bin="cargo"
    fi
    log "building daemon"
    if ! "$cargo_bin" build --quiet --manifest-path "$ROOT/daemon/Cargo.toml" >>"$LOG_FILE" 2>&1; then
        log "daemon build failed"
        return 1
    fi
    log "starting daemon in $mode mode"
    VOICEMUSIC_ASR_MODE="$mode" \
    VOICEMUSIC_ASR_MODEL="$MODEL" \
        nohup "$DAEMON_BIN" --config "$CONFIG" >>"$LOG_FILE" 2>&1 9>&- &
    echo $! >"$DAEMON_PID"
    for _ in $(seq 1 75); do
        if daemon_healthy; then
            return 0
        fi
        sleep 0.2
    done
    log "daemon did not start listening on $PORT_DAEMON"
    return 1
}

start_asr_server() {
    if server_healthy; then
        return 0
    fi
    if [[ ! -x "$SERVER_SCRIPT" ]]; then
        log "missing $SERVER_SCRIPT"
        return 1
    fi
    log "starting warm ASR server"
    ASR_MODEL="$MODEL" ASR_PORT="$PORT_ASR" \
        nohup "$SERVER_SCRIPT" >>"$LOG_FILE" 2>&1 9>&- &
    echo $! >"$SERVER_PID"
    for _ in $(seq 1 300); do
        if server_healthy; then
            return 0
        fi
        sleep 0.2
    done
    log "warm ASR server did not start listening on $PORT_ASR"
    return 1
}

desired="${1:-}"
case "$desired" in
    normal|warm) desired=normal ;;
    ondemand|offload) desired=ondemand ;;
    *)
        log "usage: $0 normal|ondemand"
        notify "Voice Music" "Usage: $0 normal|ondemand"
        exit 2
        ;;
esac

current="$(cat "$MODE_FILE" 2>/dev/null || true)"

if [[ "$desired" == "ondemand" ]]; then
    if [[ "$current" == "ondemand" ]] && daemon_healthy && ! server_healthy; then
        log "already in on-demand mode; nothing to do"
        exit 0
    fi
    stop_daemon || true
    stop_asr_server || true
    if start_daemon ondemand; then
        echo ondemand >"$MODE_FILE"
        log "on-demand mode active: no warm model; each request runs whisper-cli and exits"
        notify "Voice Music" "Models offloaded; loaded only per request"
        exit 0
    fi
    notify "Voice Music" "Failed to enter on-demand mode; see $LOG_FILE"
    exit 1
fi

if [[ "$current" == "normal" ]] && daemon_healthy && server_healthy; then
    log "already in normal mode; nothing to do"
    exit 0
fi

# Stop the daemon before changing its ASR engine.
stop_daemon || true
if ! start_asr_server; then
    notify "Voice Music" "Failed to start warm ASR server; see $LOG_FILE"
    exit 1
fi
if start_daemon warm; then
    echo normal >"$MODE_FILE"
    log "normal mode active: warm ASR server on 127.0.0.1:$PORT_ASR"
    notify "Voice Music" "Normal mode active; warm model loaded"
    exit 0
fi
notify "Voice Music" "Failed to start daemon; see $LOG_FILE"
exit 1
