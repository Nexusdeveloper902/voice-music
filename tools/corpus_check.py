#!/usr/bin/env python3
"""Run the Phase 2 real-command corpus against the live device.

Each prompt is spoken after "Hey, real quick". The script watches the daemon
journal and records intent, resolved entity, feedback, and latency. Failures
are printed with the actual transcript so they can become regression tests.

    python3 tools/corpus_check.py --output docs/corpus-results-$(date +%F).md

Use --start/--limit to run a slice, --category to focus, or --list to inspect
the commands without touching the device.
"""

from __future__ import annotations

import argparse
import json
import re
import sys
import time
from collections import Counter
from dataclasses import dataclass
from datetime import datetime, timezone
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))

from hil_check import (  # noqa: E402
    Journal,
    drain,
    feedback_state,
    find_wake,
    transcript,
    wait_for,
)

CORPUS_PATH = Path(__file__).resolve().parent / "corpus" / "commands.json"


@dataclass
class CorpusRow:
    id: str
    prompt: str
    intent: str
    language: str
    category: str
    entity: str | None = None
    feedback_state: str | None = None


def load_corpus() -> list[CorpusRow]:
    raw = json.loads(CORPUS_PATH.read_text(encoding="utf-8"))
    return [
        CorpusRow(
            id=item["id"],
            prompt=item["prompt"],
            intent=item["intent"],
            language=item.get("language", "unknown"),
            category=item.get("category", "other"),
            entity=item.get("entity"),
            feedback_state=item.get("feedback_state"),
        )
        for item in raw
    ]


def command_of(message: str) -> str:
    match = re.search(r"command=(.*?)(?: confidence=|$)", message)
    return match.group(1).strip() if match else ""


def feedback_text(message: str) -> str:
    match = re.search(r'text=Some\("(.*)"\)', message)
    return match.group(1) if match else ""


def result_row(row: CorpusRow, reason: str = "") -> dict:
    return {
        "id": row.id,
        "prompt": row.prompt,
        "intent": row.intent,
        "language": row.language,
        "category": row.category,
        "expected_entity": row.entity or "",
        "transcript": "",
        "command": "",
        "feedback": "",
        "confirmed": False,
        "speech_ms": None,
        "asr_ms": None,
        "action_ms": None,
        "total_ms": None,
        "result": "FAIL",
        "reason": reason,
    }


def run_row(
    journal: Journal, row: CorpusRow, timeout: float, retries: int
) -> dict:
    last_reason = "no matching command"
    for attempt in range(1, retries + 1):
        history = []
        drain(journal, history)
        print(f"\n[{row.id}] {row.language}/{row.category}")
        print(f"  Say: “Hey, real quick — {row.prompt}”")
        print("  (If it asks to confirm a match, say “yes”.)", flush=True)

        parsed = wait_for(
            journal,
            history,
            lambda msg: "transcript parsed" in msg
            and f"command={row.intent}" in msg,
            timeout,
        )
        if parsed is None:
            last_reason = "no matching transcript/intent"
            print(f"  MISS ({attempt}/{retries}): {last_reason}")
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
        )
        if feedback is None:
            last_reason = "no feedback"
            print(f"  FAIL ({attempt}/{retries}): {last_reason}")
            continue

        state = feedback_state(feedback.message)
        confirmed = False
        if state == "confirm":
            question = feedback_text(feedback.message)
            print(f"  Confirmation requested: {question}")
            print("  Say: “yes”", flush=True)
            final = wait_for(
                journal,
                history,
                lambda msg: "device feedback sent" in msg
                and feedback_state(msg) not in (None, "confirm"),
                20,
            )
            if final is None:
                last_reason = "confirmation timed out"
                print(f"  FAIL ({attempt}/{retries}): {last_reason}")
                continue
            feedback = final
            state = feedback_state(feedback.message)
            confirmed = True

        detail = transcript(parsed.message) or ""
        command = command_of(parsed.message)
        text = feedback_text(feedback.message)
        combined = f"{command} {text} {detail}".lower()

        if state == "error":
            last_reason = f"feedback error: {text or state}"
        elif row.feedback_state and state != row.feedback_state:
            last_reason = f"expected state {row.feedback_state}, got {state}"
        elif row.entity and row.entity.lower() not in combined:
            last_reason = f"missing entity {row.entity!r} in command/feedback/transcript"
        else:
            print(
                f"  PASS transcript={detail!r} command={command!r} state={state}"
                + (" (confirmed)" if confirmed else "")
            )
            return {
                "id": row.id,
                "prompt": row.prompt,
                "intent": row.intent,
                "language": row.language,
                "category": row.category,
                "expected_entity": row.entity or "",
                "transcript": detail,
                "command": command,
                "feedback": text,
                "confirmed": confirmed,
                "speech_ms": round((speech_end_us - wake_us) / 1000),
                "asr_ms": round((parsed.us - speech_end_us) / 1000),
                "action_ms": round((feedback.us - parsed.us) / 1000),
                "total_ms": round((feedback.us - wake_us) / 1000),
                "result": "PASS",
                "reason": "",
            }

        print(f"  FAIL ({attempt}/{retries}): {last_reason}")
        print(f"    transcript={detail!r} command={command!r} state={state}")

    result = result_row(row, last_reason)
    return result


def summarize(rows: list[dict], field: str) -> list[tuple[str, int, int]]:
    values = sorted({row[field] for row in rows})
    output = []
    for value in values:
        subset = [row for row in rows if row[field] == value]
        passed = sum(1 for row in subset if row["result"] == "PASS")
        output.append((value, passed, len(subset)))
    return output


def render(rows: list[dict]) -> str:
    now = datetime.now(timezone.utc).strftime("%Y-%m-%dT%H:%M:%SZ")
    passed = sum(1 for row in rows if row["result"] == "PASS")
    lines = [
        f"# Phase 2 corpus results — {now}",
        "",
        f"**Result:** {passed}/{len(rows)} commands passed.",
        "",
        "## By language",
        "",
        "| Language | Passed | Total |",
        "|---|---:|---:|",
    ]
    for language, ok, total in summarize(rows, "language"):
        lines.append(f"| {language} | {ok} | {total} |")
    lines += ["", "## By category", "", "| Category | Passed | Total |", "|---|---:|---:|"]
    for category, ok, total in summarize(rows, "category"):
        lines.append(f"| {category} | {ok} | {total} |")

    failures = [row for row in rows if row["result"] != "PASS"]
    lines += ["", "## Failures", ""]
    if not failures:
        lines.append("None.")
    else:
        lines += [
            "| ID | Prompt | Transcript | Parsed command | Feedback | Reason |",
            "|---|---|---|---|---|---|",
        ]
        for row in failures:
            lines.append(
                f"| {row['id']} | {row['prompt']} | {row['transcript']} | "
                f"{row['command']} | {row['feedback']} | {row['reason']} |"
            )

    lines += [
        "",
        "## All commands",
        "",
        "| ID | Lang | Category | Prompt | Transcript | Parsed | Feedback | Speech | ASR | Action | Result |",
        "|---|---|---|---|---|---|---|---:|---:|---:|---|",
    ]
    for row in rows:
        lines.append(
            f"| {row['id']} | {row['language']} | {row['category']} | {row['prompt']} | "
            f"{row['transcript']} | {row['command']} | {row['feedback']} | "
            f"{row['speech_ms'] or '—'} ms | {row['asr_ms'] or '—'} ms | "
            f"{row['action_ms'] or '—'} ms | {row['result']} |"
        )
    lines += [
        "",
        "Notes:",
        "- Speech = wake detection to VAD end; ASR = VAD end to parsed transcript; Action = parsed to feedback.",
        "- Entity checks accept the resolved feedback, not only the raw ASR query (e.g. “Soda Studio” → “Soda Stereo”).",
        "- A confirmation row passes after the user says yes and the final feedback is non-error.",
        "",
    ]
    return "\n".join(lines)


def failed_ids_from_report(path: Path) -> list[str]:
    """Read the IDs from the `## Failures` table of a corpus report."""
    ids: list[str] = []
    in_failures = False
    for line in path.read_text(encoding="utf-8").splitlines():
        if line.startswith("## Failures"):
            in_failures = True
            continue
        if in_failures and line.startswith("## "):
            break
        if not in_failures or not line.startswith("|"):
            continue
        cells = [cell.strip() for cell in line.strip().strip("|").split("|")]
        if not cells or cells[0] in ("ID", "---") or set(cells[0]) <= {"-"}:
            continue
        if len(cells) > 1:
            ids.append(cells[0])
    return ids


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--unit", default="voicemusicd")
    parser.add_argument("--timeout", type=float, default=14.0)
    parser.add_argument("--retries", type=int, default=2)
    parser.add_argument("--start", type=int, default=0, help="0-based index")
    parser.add_argument("--limit", type=int, default=0, help="0 = all")
    parser.add_argument("--category", action="append", default=[])
    parser.add_argument("--language", action="append", default=[])
    parser.add_argument("--ids", default="", help="comma-separated corpus IDs")
    parser.add_argument(
        "--failed",
        type=Path,
        default=None,
        help="rerun only IDs in the Failures table of this report",
    )
    parser.add_argument("--output", type=Path, default=None)
    parser.add_argument("--list", action="store_true", help="print commands and exit")
    args = parser.parse_args()

    corpus = load_corpus()
    selected_ids: list[str] = [
        item.strip() for item in args.ids.split(",") if item.strip()
    ]
    if args.failed:
        selected_ids.extend(failed_ids_from_report(args.failed))
    if args.failed and not selected_ids:
        print(f"No failures found in {args.failed}")
        return 0
    if selected_ids:
        wanted = set(selected_ids)
        corpus = [row for row in corpus if row.id in wanted]
        missing = wanted - {row.id for row in corpus}
        if missing:
            print(f"Unknown corpus IDs: {', '.join(sorted(missing))}", file=sys.stderr)
    if args.category:
        corpus = [row for row in corpus if row.category in args.category]
    if args.language:
        corpus = [row for row in corpus if row.language in args.language]
    if args.start:
        corpus = corpus[args.start :]
    if args.limit:
        corpus = corpus[: args.limit]

    if args.list:
        for index, row in enumerate(corpus, 1):
            print(f"{index:2d}. [{row.language}/{row.category}] {row.prompt}")
        return 0

    if not corpus:
        print("No corpus rows selected.", file=sys.stderr)
        return 2

    journal = Journal(args.unit)
    rows: list[dict] = []
    try:
        print("Phase 2 corpus")
        print("==============")
        print("Say “Hey, real quick” before each command. Say “yes” if asked to confirm.")
        print(f"Running {len(corpus)} commands.\n")
        time.sleep(0.5)
        for row in corpus:
            rows.append(run_row(journal, row, args.timeout, args.retries))
    finally:
        journal.close()

    output = args.output
    if output is None:
        output = Path(f"corpus-results-{datetime.now().strftime('%Y%m%d-%H%M%S')}.md")
    output.write_text(render(rows), encoding="utf-8")

    passed = sum(1 for row in rows if row["result"] == "PASS")
    print(f"\nCorpus result: {passed}/{len(rows)} passed")
    print(f"Report: {output}")

    # A compact failure list for copy/paste.
    failures = [row for row in rows if row["result"] != "PASS"]
    if failures:
        print("\nFailures:")
        for row in failures:
            print(
                f"  {row['id']}: {row['prompt']!r} -> {row['transcript']!r} "
                f"({row['reason']})"
            )
    return 0 if not failures else 1


if __name__ == "__main__":
    raise SystemExit(main())
