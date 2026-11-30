#!/usr/bin/env python3
"""Long-running soak monitor for the voice-music stack.

Samples daemon/ASR/TTS/Soloist memory and CPU, GPU VRAM, system memory, board
ping, periodic ASR/TTS health checks, and daemon journal events. Writes JSONL
samples plus a Markdown summary.

    python3 tools/soak_check.py --hours 24 --interval 60 \
      --board-ip 192.0.2.10 --output ~/voice-music-soak/run-1

Fault injection is opt-in with `--faults` (restart daemon/ASR/Soloist/TTS at
4-hour intervals).
"""

from __future__ import annotations

import argparse
import json
import os
import re
import signal
import statistics
import struct
import subprocess
import sys
import time
import urllib.request
import wave
from datetime import datetime, timezone
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
from hil_check import Journal, drain  # noqa: E402

SERVICES = {
    "daemon": "voicemusicd",
    "asr": "voice-music-asr",
    "tts": "voice-music-tts",
    "soloist": "soloist",
}
PORTS = {"daemon": 8765, "asr": 8080, "tts": 8870, "soloist": 9091}


def now_iso() -> str:
    return datetime.now(timezone.utc).isoformat(timespec="seconds")


def systemctl(*args: str) -> str:
    try:
        return subprocess.run(
            ["systemctl", "--user", *args],
            capture_output=True,
            text=True,
            timeout=10,
        ).stdout.strip()
    except (OSError, subprocess.SubprocessError):
        return ""


def service_pid(name: str) -> int | None:
    value = systemctl("show", "-p", "MainPID", "--value", f"{name}.service")
    try:
        pid = int(value)
        return pid if pid > 0 else None
    except ValueError:
        return None


def proc_sample(pid: int | None, previous: dict[int, int]) -> dict:
    if not pid:
        return {"pid": 0, "pss_mib": None, "rss_mib": None, "cpu_pct": None}
    result = {"pid": pid, "pss_mib": None, "rss_mib": None, "cpu_pct": None}
    try:
        with open(f"/proc/{pid}/smaps_rollup") as handle:
            for line in handle:
                if line.startswith("Pss:"):
                    result["pss_mib"] = round(int(line.split()[1]) / 1024, 1)
                    break
        with open(f"/proc/{pid}/status") as handle:
            for line in handle:
                if line.startswith("VmRSS:"):
                    result["rss_mib"] = round(int(line.split()[1]) / 1024, 1)
                    break
        with open(f"/proc/{pid}/stat") as handle:
            fields = handle.read().split()
        ticks = int(fields[13]) + int(fields[14])
        if pid in previous:
            hz = os.sysconf("SC_CLK_TCK")
            # CPU is normalized to one core; sample interval is derived by caller.
            result["_ticks"] = ticks
            result["cpu_pct"] = round((ticks - previous[pid]) / hz * 100, 2)
        else:
            result["_ticks"] = ticks
            result["cpu_pct"] = 0.0
    except (OSError, IndexError, ValueError):
        pass
    return result


def vram_used_gib() -> float | None:
    try:
        out = subprocess.run(
            ["rocm-smi", "--showmeminfo", "vram"],
            capture_output=True,
            text=True,
            timeout=10,
        ).stdout
        for line in out.splitlines():
            if "VRAM Total Used Memory (B)" in line:
                return round(int(line.split(":")[-1].strip()) / 1024**3, 2)
    except (OSError, subprocess.SubprocessError, ValueError):
        pass
    return None


def gpu_temp() -> int | None:
    try:
        out = subprocess.run(
            ["rocm-smi", "--showtemp"], capture_output=True, text=True, timeout=10
        ).stdout
        values = [int(x) for x in re.findall(r"(\d+)(?:\.\d+)?c", out, re.I)]
        return max(values) if values else None
    except (OSError, subprocess.SubprocessError, ValueError):
        return None


def memory_sample() -> dict:
    result = {}
    try:
        with open("/proc/meminfo") as handle:
            for line in handle:
                key, value = line.split(":", 1)
                if key in ("MemTotal", "MemAvailable", "SwapTotal", "SwapFree"):
                    result[key] = int(value.split()[0]) / 1024**2
        result["mem_available_gib"] = round(result.get("MemAvailable", 0), 2)
        result["swap_used_gib"] = round(
            result.get("SwapTotal", 0) - result.get("SwapFree", 0), 2
        )
        result["load1"] = round(os.getloadavg()[0], 2)
    except OSError:
        pass
    return result


def port_open(port: int) -> bool:
    import socket

    try:
        with socket.create_connection(("127.0.0.1", port), timeout=0.5):
            return True
    except OSError:
        return False


def ping_board(ip: str) -> dict:
    if not ip:
        return {"ok": None}
    try:
        result = subprocess.run(
            ["ping", "-c", "3", "-W", "1", ip],
            capture_output=True,
            text=True,
            timeout=10,
        )
        output = result.stdout + result.stderr
        loss = re.search(r"(\d+(?:\.\d+)?)% packet loss", output)
        rtt = re.search(r"rtt min/avg/max/mdev = [\d.]+/([\d.]+)/[\d.]+/([\d.]+)", output)
        return {
            "ok": result.returncode == 0,
            "loss_pct": float(loss.group(1)) if loss else None,
            "avg_ms": float(rtt.group(1)) if rtt else None,
            "mdev_ms": float(rtt.group(2)) if rtt else None,
        }
    except (OSError, subprocess.SubprocessError):
        return {"ok": False}


def make_test_wav(path: Path) -> None:
    path.parent.mkdir(parents=True, exist_ok=True)
    if path.exists():
        return
    samples = 16_000
    with wave.open(str(path), "wb") as wav:
        wav.setnchannels(1)
        wav.setsampwidth(2)
        wav.setframerate(16_000)
        wav.writeframes(b"".join(struct.pack("<h", 0) for _ in range(samples)))


def asr_health(wav: Path, url: str) -> dict:
    if not port_open(8080):
        return {"ok": False, "error": "port 8080 closed"}
    started = time.monotonic()
    try:
        result = subprocess.run(
            [
                "curl",
                "-sS",
                "-o",
                "/dev/null",
                "-w",
                "%{http_code}",
                "--max-time",
                "60",
                "-F",
                f"file=@{wav}",
                url,
            ],
            capture_output=True,
            text=True,
            timeout=70,
        )
        elapsed = round((time.monotonic() - started) * 1000)
        code = result.stdout.strip()
        return {
            "ok": result.returncode == 0 and code.startswith("2"),
            "http": code,
            "ms": elapsed,
        }
    except (OSError, subprocess.SubprocessError) as exc:
        return {"ok": False, "error": str(exc)}


def tts_config() -> dict:
    path = Path.home() / ".config/voice-music/config.toml"
    try:
        import tomllib

        with path.open("rb") as handle:
            config = tomllib.load(handle)
        return config.get("tts", {})
    except (OSError, ValueError):
        return {}


def tts_health(config: dict) -> dict:
    if not service_pid("voice-music-tts"):
        return {"ok": None, "skipped": "tts inactive"}
    url = config.get("url", "http://127.0.0.1:8870/v1/audio/speech")
    payload = json.dumps(
        {
            "input": "Soak test.",
            "voice": config.get("voice", "vivian"),
            "language": config.get("language", "auto"),
            "response_format": "wav",
            "speed": 1.0,
        }
    ).encode()
    started = time.monotonic()
    try:
        request = urllib.request.Request(
            url, data=payload, headers={"Content-Type": "application/json"}
        )
        with urllib.request.urlopen(request, timeout=90) as response:
            response.read(1024)
            status = response.status
        return {"ok": 200 <= status < 300, "http": status, "ms": round((time.monotonic() - started) * 1000)}
    except Exception as exc:  # noqa: BLE001 - health probe should never crash soak
        return {"ok": False, "error": str(exc)[:200]}


def summary(rows: list[dict], output: Path, started: datetime, errors: list[str]) -> str:
    if not rows:
        return "# Soak results\n\nNo samples collected.\n"
    lines = [
        "# Voice-music soak summary",
        "",
        f"- Started: {started.isoformat(timespec='seconds')}",
        f"- Samples: {len(rows)}",
        f"- Duration: {(rows[-1]['elapsed_s'] - rows[0]['elapsed_s']) / 3600:.2f} h",
        f"- Output: `{output}`",
        "",
        "## Services",
        "",
        "| Service | Avg PSS | Max PSS | Avg CPU | Max CPU |",
        "|---|---:|---:|---:|---:|",
    ]
    for key in SERVICES:
        pss = [r["services"][key]["pss_mib"] for r in rows if r["services"][key]["pss_mib"]]
        cpu = [r["services"][key]["cpu_pct"] for r in rows if r["services"][key]["cpu_pct"] is not None]
        lines.append(
            f"| {key} | {statistics.mean(pss):.1f} MiB | {max(pss):.1f} MiB | "
            f"{statistics.mean(cpu):.2f}% | {max(cpu):.2f}% |"
            if pss and cpu
            else f"| {key} | — | — | — | — |"
        )

    vram = [r["vram_used_gib"] for r in rows if r["vram_used_gib"] is not None]
    asr_checks = [r["asr"] for r in rows if r.get("asr")]
    tts_checks = [r["tts"] for r in rows if r.get("tts")]
    tts_active = [check for check in tts_checks if check.get("ok") is not None]
    tts_skipped = len(tts_checks) - len(tts_active)
    pings = [r["ping"]["avg_ms"] for r in rows if r.get("ping", {}).get("avg_ms")]
    journal: dict[str, int] = {}
    for row in rows:
        for key, value in (row.get("journal") or {}).items():
            journal[key] = journal.get(key, 0) + value
    lines += [
        "",
        "## Health",
        "",
        f"- VRAM max: {max(vram):.2f} GiB" if vram else "- VRAM: unavailable",
        f"- ASR checks: {len(asr_checks)}; fail {sum(1 for check in asr_checks if not check.get('ok'))}",
        f"- TTS checks: {len(tts_active)}; fail {sum(1 for check in tts_active if check.get('ok') is False)}; skipped {tts_skipped}",
        f"- Board ping avg: {statistics.mean(pings):.2f} ms" if pings else "- Board ping: unavailable",
        f"- Journal totals: {journal or 'none'}",
    ]
    if errors:
        lines += ["", "## Harness errors", ""] + [f"- {e}" for e in errors[-20:]]
    text = "\n".join(lines) + "\n"
    (output / "summary.md").write_text(text, encoding="utf-8")
    return text


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--hours", type=float, default=24.0)
    parser.add_argument("--interval", type=float, default=60.0)
    parser.add_argument("--asr-every", type=float, default=900.0)
    parser.add_argument("--tts-every", type=float, default=900.0)
    parser.add_argument("--ping-every", type=float, default=300.0)
    parser.add_argument("--board-ip", default=os.environ.get("VOICE_BOARD_IP", ""))
    parser.add_argument("--faults", action="store_true")
    parser.add_argument("--output", type=Path, default=None)
    args = parser.parse_args()

    output = args.output or (
        Path.home()
        / "voice-music-soak"
        / datetime.now().strftime("%Y%m%d-%H%M%S")
    )
    output.mkdir(parents=True, exist_ok=True)
    jsonl_path = output / "metrics.jsonl"
    started = datetime.now(timezone.utc)
    wav = output / "silence.wav"
    make_test_wav(wav)
    tts_cfg = tts_config()
    journal = Journal("voicemusicd")
    rows: list[dict] = []
    errors: list[str] = []
    previous_ticks: dict[int, int] = {}
    last_asr = 0.0
    last_tts = 0.0
    last_ping = 0.0
    last_fault_hour = 0
    start_mono = time.monotonic()
    print(f"Soak output: {output}")
    print(f"Duration: {args.hours:.2f} h; interval: {args.interval:.0f}s", flush=True)

    def stop(_signum=None, _frame=None):
        raise KeyboardInterrupt

    signal.signal(signal.SIGTERM, stop)
    try:
        while time.monotonic() - start_mono < args.hours * 3600:
            elapsed = time.monotonic() - start_mono
            sample: dict = {
                "ts": now_iso(),
                "elapsed_s": round(elapsed, 1),
                "services": {},
                "journal": {},
            }
            for key, unit in SERVICES.items():
                pid = service_pid(unit)
                proc = proc_sample(pid, previous_ticks)
                if pid and "_ticks" in proc:
                    previous_ticks[pid] = proc.pop("_ticks")
                proc["active"] = bool(pid) and systemctl("is-active", f"{unit}.service") == "active"
                sample["services"][key] = proc
            sample.update(memory_sample())
            sample["vram_used_gib"] = vram_used_gib()
            sample["gpu_temp_c"] = gpu_temp()

            events = []
            drain(journal, events)
            counts = sample["journal"]
            for event in events:
                msg = event.message
                counts["events"] = counts.get("events", 0) + 1
                if "device authenticated" in msg:
                    counts["authentications"] = counts.get("authentications", 0) + 1
                if "session ended" in msg:
                    counts["session_ends"] = counts.get("session_ends", 0) + 1
                if "WARN" in msg or "ERROR" in msg:
                    counts["warnings"] = counts.get("warnings", 0) + 1
                if "device feedback error" in msg:
                    counts["feedback_errors"] = counts.get("feedback_errors", 0) + 1

            if args.board_ip and elapsed - last_ping >= args.ping_every:
                sample["ping"] = ping_board(args.board_ip)
                last_ping = elapsed
            if elapsed - last_asr >= args.asr_every:
                sample["asr"] = asr_health(wav, "http://127.0.0.1:8080/inference")
                last_asr = elapsed
            if elapsed - last_tts >= args.tts_every:
                sample["tts"] = tts_health(tts_cfg)
                last_tts = elapsed

            if args.faults and elapsed // 14400 > last_fault_hour:
                last_fault_hour = int(elapsed // 14400)
                unit = ["voicemusicd", "voice-music-asr", "soloist", "voice-music-tts"][
                    (last_fault_hour - 1) % 4
                ]
                subprocess.run(["systemctl", "--user", "restart", unit], timeout=60)
                sample["fault"] = f"restarted {unit}"

            rows.append(sample)
            with jsonl_path.open("a", encoding="utf-8") as handle:
                handle.write(json.dumps(sample, ensure_ascii=False) + "\n")
            print(
                f"{sample['ts']} {elapsed/3600:.2f}h "
                f"daemon={sample['services']['daemon']['pss_mib']}MiB "
                f"vram={sample['vram_used_gib']}GiB "
                f"asr={sample.get('asr', {}).get('ms', '—')}ms",
                flush=True,
            )
            time.sleep(args.interval)
    except KeyboardInterrupt:
        pass
    finally:
        journal.close()
        text = summary(rows, output, started, errors)
        print("\n" + text)
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
