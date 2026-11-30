#!/usr/bin/env python3
"""Sync [asr] known_artists from a Spotify playlist.

The matcher uses this list to correct near-miss artist spellings after ASR.
Pass the playlist ID to sync. It reads the existing token in
~/.local/share/voice-music/spotify_tokens.json and does not print credentials.

    python3 tools/sync_musica_artists.py --playlist <playlist-id>
    python3 tools/sync_musica_artists.py --playlist <playlist-id> --dry-run
"""

from __future__ import annotations

import argparse
import collections
import json
import os
import re
import shutil
import time
import urllib.error
import urllib.request
from pathlib import Path

TOKEN_PATH = Path.home() / ".local/share/voice-music/spotify_tokens.json"
CONFIG_PATH = Path.home() / ".config/voice-music/config.toml"
DEFAULT_PLAYLIST = ""


def fetch(url: str, token: str) -> dict:
    request = urllib.request.Request(url, headers={"Authorization": f"Bearer {token}"})
    with urllib.request.urlopen(request, timeout=20) as response:
        return json.load(response)


def main() -> int:
    ap = argparse.ArgumentParser()
    ap.add_argument("--playlist", default=DEFAULT_PLAYLIST, required=not bool(DEFAULT_PLAYLIST))
    ap.add_argument("--token-file", default=str(TOKEN_PATH))
    ap.add_argument("--config", default=str(CONFIG_PATH))
    ap.add_argument("--min-tracks", type=int, default=1,
                    help="only keep artists with at least this many distinct tracks")
    ap.add_argument("--dry-run", action="store_true")
    args = ap.parse_args()

    token = json.loads(Path(args.token_file).read_text())["access_token"]
    data = None
    for suffix in ("/items", "/tracks"):
        try:
            data = fetch(
                f"https://api.spotify.com/v1/playlists/{args.playlist}{suffix}?limit=100",
                token,
            )
            break
        except urllib.error.HTTPError as exc:
            if exc.code not in (403, 404, 405):
                raise
            print(f"{suffix}: HTTP {exc.code}, trying fallback")
    if data is None:
        raise SystemExit(
            "playlist not accessible; refresh auth with tools/spotify_auth.py"
        )

    counts: collections.Counter[str] = collections.Counter()
    seen: set[str] = set()
    tracks = 0
    while True:
        for item in data.get("items", []):
            obj = item.get("item") or item.get("track") or {}
            track_id = obj.get("id") or obj.get("uri")
            if track_id:
                if track_id in seen:
                    continue
                seen.add(track_id)
            tracks += 1
            for artist in obj.get("artists", []) or []:
                name = artist.get("name")
                if name:
                    counts[name] += 1
        next_url = data.get("next")
        if not next_url:
            break
        data = fetch(next_url, token)

    artists = sorted(
        (name for name, count in counts.items() if count >= args.min_tracks),
        key=str.casefold,
    )
    print(
        f"playlist tracks={tracks} unique artists={len(counts)} "
        f"kept>={args.min_tracks}: {len(artists)}"
    )
    for name in artists:
        print(f"{counts[name]:2d}  {name}")

    if args.dry_run:
        return 0

    config_path = Path(args.config)
    text = config_path.read_text()
    value = "known_artists = [" + ", ".join(
        json.dumps(name, ensure_ascii=False) for name in artists
    ) + "]"
    updated, count = re.subn(
        r"(?ms)^known_artists\s*=\s*\[.*?\]", value, text, count=1
    )
    if count != 1:
        raise SystemExit("could not find a single known_artists array in config")
    backup = config_path.with_name(
        config_path.name + ".bak-" + time.strftime("%Y%m%d-%H%M%S")
    )
    shutil.copy2(config_path, backup)
    config_path.write_text(updated)
    os.chmod(config_path, 0o600)
    print(f"updated {config_path} (backup: {backup})")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
