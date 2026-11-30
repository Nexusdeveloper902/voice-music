#!/usr/bin/env python3
"""Human-in-the-loop Phase 1 checks for voice-music.

The script watches `journalctl --user -u voicemusicd -f`, prompts each command,
and records wake → ASR → feedback latency from the daemon's own timestamps.

Run it from the repository root:

    python3 tools/hil_check.py --board-ip 192.0.2.10

Speak "Hey, real quick" before each voice prompt. If the daemon asks to confirm
a phonetic match, say "yes"; the harness treats that as a pass with a note.
BOOT taps are prompted separately. The reconnect check restarts the daemon.
"""

from __future__ import annotations

import argparse
import json
import os
import queue
import re
import subprocess
import sys
import threading
import time
from dataclasses import dataclass
from datetime import datetime, timezone
from pathlib import Path


@dataclass
class Step:
    label: str
    prompt: str
    expect: tuple[str, ...]
    feedback_state: str | None = None
    feedback_text: str | None = None
    kind: str = "voice"
    action: str | None = None


VOICE_STEPS: list[Step] = [
    Step("Track by artist", "Play Crimen by Gustavo Cerati", ("PlayTrack",), "playing", "Crimen"),
    Step("Track by artist", "Play Zoom by Soda Stereo", ("PlayTrack",), "playing", "Zoom"),
    Step("Main playlist", "Play my main playlist", ("PlayPlaylist",), "playing", "Musica"),
    Step("Artist", "Play some music by Soda Stereo", ("PlayArtist",), "playing", "Soda Stereo"),
    Step(
        "Album",
        "Play the album El regreso by Andrés Calamaro",
        ("PlayAlbum",),
        "playing",
        "El regreso",
    ),
    Step("Transport", "Next", ("Next",), "sent"),
    Step("Transport", "Previous", ("Previous",), "sent"),
    Step("Transport", "Pause", ("Pause",), "paused"),
    Step("Transport", "Resume", ("Resume",), "playing"),
    Step("Volume", "Volume 30", ("SetVolume", "30"), None),
    Step("Volume", "Volume up", ("AdjustVolume",), None),
    Step("Volume", "Volume down", ("AdjustVolume",), None),
    Step("Volume", "Mute", ("Mute",), None),
    Step("Volume", "Unmute", ("Unmute",), None),
    Step("State", "What's playing", ("NowPlaying",), None),
    Step("Queue", "Add The Rumbling to the queue", ("QueueTrack",), "queued", "The Rumbling"),
    Step("Seek", "Skip ahead 30 seconds", ("SeekRelative", "30000"), None),
    Step("Seek", "Start over", ("Seek", "0"), None),
    Step("Transfer", "Move playback here", ("TransferHere",), None),
    Step(
        "Track by artist",
        "Play La Excepción by Gustavo Cerati",
        ("PlayTrack",),
        "playing",
        "La Excepción",
    ),
]

BUTTON_STEPS: list[Step] = [
    Step("BOOT single", "Tap BOOT once", (), kind="boot", action="PlayPauseOrLast"),
    Step("BOOT double", "Tap BOOT twice", (), kind="boot", action="Next"),
    Step("BOOT triple", "Tap BOOT three times", (), kind="boot", action="Previous"),
]


@dataclass
class Event:
    us: int
    message: str


ANSI_RE = re.compile(r"\x1b\[[0-9;]*m")


class Journal:
    def __init__(self, unit: str):
        self.queue: queue.Queue[Event] = queue.Queue()
        self.proc = subprocess.Popen(
            [
                "journalctl",
                "--user",
                "-u",
                unit,
                "-f",
                "--output=json",
                "--since",
                "now",
            ],
            stdout=subprocess.PIPE,
            stderr=subprocess.DEVNULL,
            text=True,
            bufsize=1,
        )
        self.thread = threading.Thread(target=self._read, daemon=True)
        self.thread.start()

    def _read(self) -> None:
        assert self.proc.stdout is not None
        for line in self.proc.stdout:
            try:
                item = json.loads(line)
                message = item.get("MESSAGE", "")
                if isinstance(message, list):
                    message = "".join(chr(c) for c in message)
                message = ANSI_RE.sub("", str(message))
                us = int(item.get("__REALTIME_TIMESTAMP", "0"))
                if message:
                    self.queue.put(Event(us, message))
            except (ValueError, TypeError):
                continue

    def close(self) -> None:
        self.proc.terminate()
        try:
            self.proc.wait(timeout=2)
        except subprocess.TimeoutExpired:
            self.proc.kill()


def drain(journal: Journal, history: list[Event]) -> None:
    while True:
        try:
            history.append(journal.queue.get_nowait())
        except queue.Empty:
            return


def wait_for(
    journal: Journal,
    history: list[Event],
    predicate,
    timeout: float,
    include_history: bool = False,
    min_us: int = 0,
) -> Event | None:
    if include_history:
        for event in history:
            if event.us >= min_us and predicate(event.message):
                return event
    deadline = time.monotonic() + timeout
    while time.monotonic() < deadline:
        try:
            event = journal.queue.get(timeout=0.10)
        except queue.Empty:
            continue
        history.append(event)
        if predicate(event.message):
            return event
    return None


def field(message: str, name: str) -> str | None:
    match = re.search(rf"\b{re.escape(name)}=([^\s]+)", message)
    return match.group(1) if match else None


def feedback_state(message: str) -> str | None:
    return field(message, "state")


def transcript(message: str) -> str | None:
    match = re.search(r"transcript=(.*?) command=", message)
    return match.group(1) if match else None


def fmt_ms(us: int) -> str:
    return f"{us / 1000:.0f}"


def find_wake(history: list[Event], before_us: int) -> Event | None:
    for event in reversed(history):
        if event.us <= before_us and "utterance started" in event.message:
            return event
    return None


def run_voice_step(
    journal: Journal,
    step: Step,
    timeout: float,
    retries: int,
    backlog: list[Event],
) -> dict:
    for attempt in range(1, retries + 1):
        history: list[Event] = list(backlog)
        backlog.clear()
        drain(journal, history)
        print(f"\n  Say: “Hey, real quick — {step.prompt}”")
        print("  (If it asks to confirm a match, say “yes”.)", flush=True)

        parsed = wait_for(
            journal,
            history,
            lambda msg: "transcript parsed" in msg
            and "command=" in msg
            and all(part in msg for part in step.expect),
            timeout,
            include_history=True,
        )
        if parsed is None:
            print(f"  MISS (attempt {attempt}/{retries}): no matching transcript.")
            backlog.extend(history)
            continue

        wake = find_wake(history, parsed.us)
        wake_us = wake.us if wake else parsed.us
        utterance_end = next(
            (
                event
                for event in history
                if wake_us <= event.us <= parsed.us
                and "utterance ended" in event.message
            ),
            None,
        )
        speech_end_us = utterance_end.us if utterance_end else parsed.us

        feedback = wait_for(
            journal,
            history,
            lambda msg: "device feedback sent" in msg,
            min(timeout, 8),
            include_history=True,
            min_us=parsed.us,
        )
        if feedback is None:
            print("  FAIL: no feedback logged.")
            backlog.extend(history)
            continue

        state = feedback_state(feedback.message)
        confirmed = False
        if state == "confirm":
            # The daemon asks a yes/no question; the user says yes and the
            # final feedback is logged after the answer.
            question = re.search(r'text=Some\("(.*)"\)', feedback.message)
            if question:
                print(f"  Confirmation requested: {question.group(1)}")
            print("  Say: “yes”", flush=True)
            final = wait_for(
                journal,
                history,
                lambda msg: "device feedback sent" in msg
                and feedback_state(msg) not in (None, "confirm"),
                20,
                include_history=True,
                min_us=feedback.us,
            )
            if final is None:
                print("  FAIL: confirmation timed out.")
                backlog.extend(history)
                continue
            feedback = final
            state = feedback_state(feedback.message)
            confirmed = True

        detail = transcript(parsed.message) or "?"
        if state == "error":
            print(f"  FAIL: feedback error: {feedback.message}")
            continue
        if step.feedback_state and state != step.feedback_state:
            print(
                f"  FAIL: expected feedback {step.feedback_state}, got {state}; "
                f"transcript={detail}"
            )
            continue
        actual_text = ""
        text_match = re.search(r'text=Some\("(.*)"\)', feedback.message)
        if text_match:
            actual_text = text_match.group(1)
        if step.feedback_text and step.feedback_text.lower() not in actual_text.lower():
            print(
                f"  FAIL: expected feedback entity {step.feedback_text!r}, got {actual_text!r}; "
                f"transcript={detail}"
            )
            continue

        print(
            f"  PASS  transcript={detail!r}  state={state}"
            + (" (confirmed)" if confirmed else "")
        )
        # Keep events that arrived after this feedback for the next prompt.
        backlog.extend(event for event in history if event.us > feedback.us)
        return {
            "label": step.label,
            "prompt": step.prompt,
            "transcript": detail,
            "state": state or "",
            "confirmed": confirmed,
            "speech_ms": round((speech_end_us - wake_us) / 1000),
            "asr_ms": round((parsed.us - speech_end_us) / 1000),
            "action_ms": round((feedback.us - parsed.us) / 1000),
            "wake_to_feedback_ms": round((feedback.us - wake_us) / 1000),
            "result": "PASS",
        }

    return {
        "label": step.label,
        "prompt": step.prompt,
        "transcript": "",
        "state": "",
        "confirmed": False,
        "speech_ms": None,
        "asr_ms": None,
        "action_ms": None,
        "wake_to_feedback_ms": None,
        "result": "FAIL",
    }


def run_button_step(
    journal: Journal, step: Step, timeout: float, retries: int
) -> dict:
    for attempt in range(1, retries + 1):
        history: list[Event] = []
        drain(journal, history)
        print(f"\n  {step.prompt} now.", flush=True)
        action = wait_for(
            journal,
            history,
            lambda msg: "media action received" in msg
            and f"action={step.action}" in msg,
            timeout,
        )
        if action is None:
            print(f"  MISS (attempt {attempt}/{retries}): no {step.action} action.")
            continue
        feedback = wait_for(
            journal,
            history,
            lambda msg: "device feedback sent" in msg,
            min(timeout, 8),
            include_history=True,
        )
        if feedback is None:
            print("  FAIL: no feedback logged.")
            continue
        state = feedback_state(feedback.message)
        if state == "error":
            print(f"  FAIL: feedback error: {feedback.message}")
            continue
        print(f"  PASS  action={step.action}  state={state}")
        return {
            "label": step.label,
            "prompt": step.prompt,
            "transcript": "",
            "state": state or "",
            "confirmed": False,
            "speech_ms": None,
            "asr_ms": None,
            "action_ms": round((feedback.us - action.us) / 1000),
            "wake_to_feedback_ms": None,
            "result": "PASS",
        }
    return {
        "label": step.label,
        "prompt": step.prompt,
        "transcript": "",
        "state": "",
        "confirmed": False,
        "speech_ms": None,
        "asr_ms": None,
        "action_ms": None,
        "wake_to_feedback_ms": None,
        "result": "FAIL",
    }


def rssi_check(board_ip: str, iface: str) -> str:
    if not board_ip or not iface:
        return ""
    neigh = subprocess.run(
        ["ip", "neigh", "show", board_ip], capture_output=True, text=True
    ).stdout
    mac = re.search(r"lladdr ([0-9a-fA-F:]{17})", neigh)
    if not mac:
        return "RSSI: unknown (no ARP entry)"
    dump = subprocess.run(
        ["iw", "dev", iface, "station", "dump"], capture_output=True, text=True
    ).stdout
    for block in dump.split("Station "):
        if mac.group(1).lower() in block.lower():
            signal = re.search(r"signal:\s*(-?\d+) dBm", block)
            if signal:
                return f"RSSI: {signal.group(1)} dBm"
    return "RSSI: not found in station dump"


def ping_check(board_ip: str) -> str:
    if not board_ip:
        return "SKIP — pass `--board-ip` to measure ICMP latency/jitter/loss."
    result = subprocess.run(
        ["ping", "-c", "20", "-i", "0.2", "-W", "1", board_ip],
        capture_output=True,
        text=True,
    )
    output = result.stdout + result.stderr
    loss = re.search(r"(\d+(?:\.\d+)?)% packet loss", output)
    rtt = re.search(r"rtt min/avg/max/mdev = ([\d.]+)/([\d.]+)/([\d.]+)/([\d.]+) ms", output)
    if result.returncode != 0 or not loss or not rtt:
        return f"FAIL — ping {board_ip} did not complete.\n```\n{output.strip()}\n```"
    return (
        f"loss={loss.group(1)}%  "
        f"rtt min/avg/max/mdev={rtt.group(1)}/{rtt.group(2)}/{rtt.group(3)}/{rtt.group(4)} ms"
    )


def reconnect_check(journal: Journal, unit: str, timeout: float) -> str:
    history: list[Event] = []
    drain(journal, history)
    print("\n  Restarting the daemon and waiting for the board to reconnect...")
    result = subprocess.run(
        ["systemctl", "--user", "restart", unit], capture_output=True, text=True
    )
    if result.returncode != 0:
        return f"FAIL — could not restart {unit}: {result.stderr.strip()}"
    start = time.monotonic()
    auth = wait_for(
        journal, history, lambda msg: "device authenticated" in msg, timeout
    )
    if auth is None:
        return f"FAIL — no `device authenticated` within {timeout:.0f}s."
    return f"PASS — reconnected in {time.monotonic() - start:.1f}s."


def render(results: list[dict], buttons: list[dict], network: str, reconnect: str) -> str:
    now = datetime.now(timezone.utc).strftime("%Y-%m-%dT%H:%M:%SZ")
    passed = sum(1 for row in results + buttons if row["result"] == "PASS")
    total = len(results) + len(buttons)
    lines = [
        f"# Phase 1 HIL results — {now}",
        "",
        f"**Result:** {passed}/{total} checks passed.",
        "",
        "## Voice commands",
        "",
        "| # | Check | Command | Transcript | Feedback | Speech | ASR | Action | Total | Result |",
        "|---:|---|---|---|---|---:|---:|---:|---:|---|",
    ]
    for index, row in enumerate(results, 1):
        transcript_text = row["transcript"].replace("|", "\\|")
        lines.append(
            f"| {index} | {row['label']} | {row['prompt']} | {transcript_text} | "
            f"{row['state']} | {row['speech_ms'] or '—'} ms | "
            f"{row['asr_ms'] or '—'} ms | {row['action_ms'] or '—'} ms | "
            f"{row['wake_to_feedback_ms'] or '—'} ms | {row['result']} |"
        )
    lines += ["", "## BOOT gestures", "", "| Check | Action | Feedback | Result |", "|---|---|---|---|"]
    for row in buttons:
        lines.append(
            f"| {row['label']} | {row['prompt']} | {row['state']} | {row['result']} |"
        )
    lines += [
        "",
        "## Network",
        "",
        f"- ICMP: {network}",
        "",
        "## Reconnect",
        "",
        f"- {reconnect}",
        "",
        "Notes:",
        "- Speech = wake detection to VAD end (the user speaking). ASR = VAD end to parsed transcript. Action = transcript to feedback. Total = wake detection to feedback.",
        "- A pass means the expected parsed command and a non-error feedback were observed; it does not prove the TV/audio was audible.",
        "- Confirmation-requested rows accepted the first final feedback after the user answered yes.",
        "",
    ]
    return "\n".join(lines)


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--unit", default="voicemusicd")
    parser.add_argument("--timeout", type=float, default=14.0, help="per-command timeout")
    parser.add_argument("--retries", type=int, default=2, help="voice/button attempts")
    parser.add_argument("--board-ip", default=os.environ.get("VOICE_BOARD_IP", ""))
    parser.add_argument("--wlan-iface", default=os.environ.get("VOICE_WLAN_IFACE", ""))
    parser.add_argument("--output", type=Path, default=None)
    parser.add_argument("--skip-reconnect", action="store_true")
    parser.add_argument("--skip-buttons", action="store_true")
    args = parser.parse_args()

    journal = Journal(args.unit)
    results: list[dict] = []
    buttons: list[dict] = []
    backlog: list[Event] = []
    try:
        print("Phase 1 HIL checks")
        print("==================")
        print("Say “Hey, real quick” before each voice command.")
        print("Keep the board on the charger and the daemon running.\n")
        time.sleep(0.5)

        for index, step in enumerate(VOICE_STEPS, 1):
            print(f"\n[{index}/{len(VOICE_STEPS)}] {step.label}")
            results.append(run_voice_step(journal, step, args.timeout, args.retries, backlog))

        if not args.skip_buttons:
            for index, step in enumerate(BUTTON_STEPS, 1):
                print(f"\n[Button {index}/{len(BUTTON_STEPS)}] {step.label}")
                buttons.append(run_button_step(journal, step, args.timeout, args.retries))

        print("\nNetwork check")
        network = ping_check(args.board_ip)
        rssi = rssi_check(args.board_ip, args.wlan_iface)
        if rssi:
            network = f"{network}\n  {rssi}"
        print(f"  {network}")

        reconnect = "SKIP"
        if not args.skip_reconnect:
            reconnect = reconnect_check(journal, args.unit, 45.0)
            print(f"  {reconnect}")

        output = args.output
        if output is None:
            stamp = datetime.now().strftime("%Y%m%d-%H%M%S")
            output = Path(f"hil-results-{stamp}.md")
        output.write_text(
            render(results, buttons, network, reconnect), encoding="utf-8"
        )

        passed = sum(1 for row in results + buttons if row["result"] == "PASS")
        total = len(results) + len(buttons)
        print(f"\nResults: {passed}/{total} passed")
        print(f"Report: {output}")
        return 0 if passed == total else 1
    finally:
        journal.close()


if __name__ == "__main__":
    try:
        raise SystemExit(main())
    except KeyboardInterrupt:
        print("\nInterrupted.")
        raise SystemExit(130)
