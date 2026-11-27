#!/usr/bin/env python3
"""Send a 16 kHz mono s16le WAV to the daemon as one utterance.

This is a development tool for testing ASR/parser/player without the ESP32.
It performs the PSK/HMAC handshake, streams 20 ms audio frames, sends
utterance.end, and prints all control messages until the first feedback.
"""

from __future__ import annotations

import argparse
import hashlib
import hmac
import json
import struct
import wave
from pathlib import Path

from websockets.sync.client import connect

MAGIC = 0x564D
HEADER = struct.Struct("<HBBHIIH")


def handshake(ws, device_id: str, psk: bytes) -> None:
    ws.send(
        json.dumps(
            {
                "v": 1,
                "type": "hello",
                "device_id": device_id,
                "fw_version": "desktop-test",
                "proto_version": 1,
            }
        )
    )
    challenge = json.loads(ws.recv())
    timestamp = challenge["server_time"]
    server_nonce = challenge["server_nonce"]
    client_nonce = "desktop-nonce"
    material = f"{device_id}{server_nonce}{client_nonce}{timestamp}".encode()
    digest = hmac.new(psk, material, hashlib.sha256).hexdigest()
    ws.send(
        json.dumps(
            {
                "v": 1,
                "type": "auth",
                "client_nonce": client_nonce,
                "timestamp": timestamp,
                "hmac": digest,
            }
        )
    )
    hello_ok = json.loads(ws.recv())
    if hello_ok.get("type") != "hello_ok":
        raise RuntimeError(f"handshake failed: {hello_ok}")


def main() -> int:
    parser = argparse.ArgumentParser()
    parser.add_argument("wav", type=Path)
    parser.add_argument("--url", default="ws://127.0.0.1:8765")
    parser.add_argument("--psk-file", type=Path, default=Path.home() / ".config/voice-music/psk")
    parser.add_argument("--device-id", default="xh-s3e-ai-84c7bb59840c")
    args = parser.parse_args()

    with wave.open(str(args.wav), "rb") as wav:
        if (wav.getframerate(), wav.getnchannels(), wav.getsampwidth()) != (16000, 1, 2):
            raise SystemExit("expected 16 kHz mono s16le WAV")
        pcm = wav.readframes(wav.getnframes())

    psk = args.psk_file.read_text().strip().encode()
    with connect(args.url, max_size=2**20) as ws:
        handshake(ws, args.device_id, psk)
        ws.send(json.dumps({"v": 1, "type": "session.start", "reason": "wake"}))
        while True:
            message = json.loads(ws.recv())
            if message.get("type") == "session.started":
                break

        ws.send(
            json.dumps(
                {
                    "v": 1,
                    "type": "utterance.start",
                    "utterance_id": "desktop-test",
                    "pre_roll_ms": 0,
                    "wake_offset_ms": 0,
                }
            )
        )

        sequence = 0
        sample_offset = 0
        frame_bytes = 640
        for start in range(0, len(pcm), frame_bytes):
            chunk = pcm[start : start + frame_bytes]
            if len(chunk) % 2:
                chunk = chunk[:-1]
            ws.send(
                HEADER.pack(
                    MAGIC, 1, 1, 0, sequence, sample_offset, len(chunk)
                )
                + chunk
            )
            sequence += 1
            sample_offset += len(chunk) // 2

        ws.send(
            json.dumps(
                {
                    "v": 1,
                    "type": "utterance.end",
                    "utterance_id": "desktop-test",
                    "reason": "vad_silence",
                    "sample_offset": sample_offset,
                }
            )
        )

        while True:
            message = json.loads(ws.recv())
            print(json.dumps(message, ensure_ascii=False))
            if message.get("type") == "feedback":
                break
        ws.send(json.dumps({"v": 1, "type": "session.end", "reason": "done"}))
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
