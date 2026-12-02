#!/usr/bin/env python3
"""Automated service fault-injection check for voice-music.

This does not ask the user to speak. It restarts the host services that can be
recovered without interrupting Spotify playback (ASR, daemon, MPRIS bridge),
then verifies that they come back and that the board and MPRIS player are still
healthy. Soloist is intentionally not restarted: that would stop the music.
"""

from __future__ import annotations

import argparse
import json
import shutil
import subprocess
import sys
import time
from datetime import datetime, timezone
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
from soak_check import asr_health, make_test_wav, ping_board, port_open  # noqa: E402

BOARD_IP = "192.168.40.221"
ASR_URL = "http://127.0.0.1:8080/inference"
DAEMON_PORT = 8765
SOLOIST_PORT = 9091


def systemctl(*args: str) -> str:
    result = subprocess.run(
        ["systemctl", "--user", *args],
        capture_output=True,
        text=True,
        timeout=20,
    )
    return (result.stdout + result.stderr).strip()


def active(unit: str) -> bool:
    return systemctl("is-active", unit) == "active"


def mpris_snapshot() -> dict:
    if shutil.which("playerctl") is None:
        return {"ok": False, "error": "playerctl not installed"}
    try:
        players = subprocess.run(
            ["playerctl", "-l"], capture_output=True, text=True, timeout=5
        ).stdout.splitlines()
        status = subprocess.run(
            ["playerctl", "status"], capture_output=True, text=True, timeout=5
        ).stdout.strip()
        metadata = subprocess.run(
            ["playerctl", "metadata", "--format", "{{title}} — {{artist}}"],
            capture_output=True,
            text=True,
            timeout=5,
        ).stdout.strip()
        return {
            "ok": "voicemusic" in players,
            "players": players,
            "status": status,
            "metadata": metadata,
        }
    except (OSError, subprocess.SubprocessError) as exc:
        return {"ok": False, "error": str(exc)}


def soloist_snapshot() -> dict:
    return {
        "ws_open": port_open(SOLOIST_PORT),
        "active": active("soloist.service"),
    }


def snapshot(wav: Path) -> dict:
    return {
        "asr_active": active("voice-music-asr.service"),
        "asr": asr_health(wav, ASR_URL) if port_open(8080) else {"ok": False},
        "daemon_active": active("voicemusicd.service"),
        "daemon_port": port_open(DAEMON_PORT),
        "mpris_active": active("voice-music-mpris.service"),
        "mpris": mpris_snapshot(),
        "soloist": soloist_snapshot(),
        "board": ping_board(BOARD_IP),
        "tts_active": active("voice-music-tts.service"),
        "tts_state": (
            Path.home() / ".local/state/voice-music/tts_enabled"
        ).read_text().strip()
        if (Path.home() / ".local/state/voice-music/tts_enabled").exists()
        else "unknown",
    }


def wait_for(predicate, timeout: float, interval: float = 0.5) -> bool:
    deadline = time.monotonic() + timeout
    while time.monotonic() < deadline:
        if predicate():
            return True
        time.sleep(interval)
    return False


def restart_asr(wav: Path) -> dict:
    systemctl("restart", "voice-music-asr.service")
    ready = wait_for(lambda: port_open(8080), 90)
    health = asr_health(wav, ASR_URL) if ready else {"ok": False}
    return {
        "unit": "voice-music-asr",
        "restarted": True,
        "port_ready": ready,
        "health": health,
    }


def restart_daemon() -> dict:
    systemctl("restart", "voicemusicd.service")
    ready = wait_for(lambda: port_open(DAEMON_PORT), 20)
    # Give the device supervisor time to reconnect and authenticate.
    board_ok = wait_for(lambda: ping_board(BOARD_IP).get("ok") is True, 15, 1.0)
    time.sleep(2)
    return {
        "unit": "voicemusicd",
        "restarted": True,
        "port_ready": ready,
        "board_ping": board_ok,
    }


def restart_mpris() -> dict:
    systemctl("restart", "voice-music-mpris.service")
    ready = wait_for(lambda: mpris_snapshot().get("ok") is True, 20)
    return {
        "unit": "voice-music-mpris",
        "restarted": True,
        "player_ready": ready,
        "mpris": mpris_snapshot(),
    }


def render(before: dict, after: dict, faults: list[dict], started: str) -> str:
    lines = [
        "# Automated fault-injection check",
        "",
        f"- Started: {started}",
        f"- Host: {datetime.now(timezone.utc).isoformat(timespec='seconds')}",
        f"- Board: `{BOARD_IP}`",
        "",
        "Soloist was not restarted because that would interrupt music playback.",
        "TTS was not restarted because it is intentionally disabled.",
        "",
        "## Before",
        "",
        "```json",
        json.dumps(before, indent=2),
        "```",
        "",
        "## Faults",
        "",
    ]
    for fault in faults:
        lines += ["```json", json.dumps(fault, indent=2), "```", ""]
    lines += [
        "## After",
        "",
        "```json",
        json.dumps(after, indent=2),
        "```",
        "",
        "## Verdict",
        "",
    ]
    checks = {
        "ASR restarted and answered": before["asr"].get("ok")
        and any(f["unit"] == "voice-music-asr" and f.get("health", {}).get("ok") for f in faults),
        "Daemon restarted and is listening": after["daemon_active"] and after["daemon_port"],
        "Board reachable after daemon restart": after["board"].get("ok") is True,
        "MPRIS bridge restarted and player visible": before["mpris"].get("ok")
        and after["mpris"].get("ok") is True,
        "Soloist remained up (not restarted)": after["soloist"]["active"]
        and after["soloist"]["ws_open"],
        "TTS remained disabled": after["tts_active"] is False,
    }
    for label, ok in checks.items():
        lines.append(f"- [{'x' if ok else ' '}] {label}")
    lines.append("")
    return "\n".join(lines)


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--output", type=Path, default=Path("docs/fault-injection-2026-12-02.md"))
    args = parser.parse_args()

    output = args.output
    wav = Path("/tmp/opencode/fault-silence.wav")
    make_test_wav(wav)
    started = datetime.now(timezone.utc).isoformat(timespec="seconds")
    before = snapshot(wav)
    faults: list[dict] = []

    # Low-impact faults first.
    faults.append(restart_asr(wav))
    faults.append(restart_mpris())
    faults.append(restart_daemon())
    after = snapshot(wav)

    text = render(before, after, faults, started)
    output.parent.mkdir(parents=True, exist_ok=True)
    output.write_text(text, encoding="utf-8")
    print(text)
    return 0 if all(
        verdict
        for verdict in (
            after["asr"].get("ok"),
            after["daemon_active"] and after["daemon_port"],
            after["board"].get("ok") is True,
            after["mpris"].get("ok") is True,
            after["soloist"]["active"] and after["soloist"]["ws_open"],
            after["tts_active"] is False,
        )
    ) else 1


if __name__ == "__main__":
    raise SystemExit(main())
