#!/usr/bin/env python3
"""One-time Spotify Web API PKCE authorization.

Prints the authorization URL, waits for the loopback callback, exchanges the
code, stores tokens, and runs a small search/playlist probe.

The access/refresh tokens are never printed. The client ID is read from
~/.config/voice-music/spotify_client_id or the SPOTIFY_CLIENT_ID env var.
"""

from __future__ import annotations

import argparse
import base64
import hashlib
import json
import os
import secrets
import threading
import time
import urllib.error
import urllib.parse
import urllib.request
from http.server import BaseHTTPRequestHandler, HTTPServer
from pathlib import Path

REDIRECT_URI = "http://127.0.0.1:8888/callback"
SCOPES = " ".join(
    [
        "user-read-playback-state",
        "user-modify-playback-state",
        "user-read-currently-playing",
        "playlist-read-private",
        "playlist-read-collaborative",
        "user-library-read",
        "user-library-modify",
    ]
)
TOKEN_PATH = Path.home() / ".local/share/voice-music/spotify_tokens.json"


class CallbackHandler(BaseHTTPRequestHandler):
    code: str | None = None
    error: str | None = None
    state: str | None = None

    def do_GET(self) -> None:  # noqa: N802
        parsed = urllib.parse.urlparse(self.path)
        if parsed.path != "/callback":
            self.send_error(404)
            return
        query = urllib.parse.parse_qs(parsed.query)
        CallbackHandler.state = query.get("state", [None])[0]
        if "error" in query:
            CallbackHandler.error = query["error"][0]
        else:
            CallbackHandler.code = query.get("code", [None])[0]
        body = b"Spotify authorization received. You can close this tab."
        self.send_response(200)
        self.send_header("Content-Type", "text/plain; charset=utf-8")
        self.send_header("Content-Length", str(len(body)))
        self.end_headers()
        self.wfile.write(body)
        threading.Thread(target=self.server.shutdown, daemon=True).start()

    def log_message(self, *_args) -> None:
        pass


def api_get(access_token: str, path: str, params: dict[str, str]) -> dict:
    url = "https://api.spotify.com/v1" + path + "?" + urllib.parse.urlencode(params)
    request = urllib.request.Request(
        url, headers={"Authorization": f"Bearer {access_token}"}
    )
    with urllib.request.urlopen(request, timeout=20) as response:
        return json.load(response)


def main() -> int:
    parser = argparse.ArgumentParser()
    parser.add_argument("--client-id", default=None)
    parser.add_argument("--port", type=int, default=8888)
    args = parser.parse_args()

    client_id = args.client_id or os.environ.get("SPOTIFY_CLIENT_ID")
    if not client_id:
        client_id = (Path.home() / ".config/voice-music/spotify_client_id").read_text().strip()
    if not client_id:
        raise SystemExit("missing client ID")

    verifier = secrets.token_urlsafe(64)
    challenge = (
        base64.urlsafe_b64encode(hashlib.sha256(verifier.encode()).digest())
        .rstrip(b"=")
        .decode()
    )
    state = secrets.token_urlsafe(24)
    auth_url = "https://accounts.spotify.com/authorize?" + urllib.parse.urlencode(
        {
            "response_type": "code",
            "client_id": client_id,
            "scope": SCOPES,
            "redirect_uri": REDIRECT_URI,
            "state": state,
            "code_challenge_method": "S256",
            "code_challenge": challenge,
            "show_dialog": "true",
        }
    )

    server = HTTPServer(("127.0.0.1", args.port), CallbackHandler)
    print("AUTH_URL=" + auth_url, flush=True)
    server.serve_forever()

    if CallbackHandler.error:
        raise SystemExit(f"authorization error: {CallbackHandler.error}")
    if CallbackHandler.state != state:
        raise SystemExit("state mismatch")
    code = CallbackHandler.code
    if not code:
        raise SystemExit("no authorization code")

    body = urllib.parse.urlencode(
        {
            "grant_type": "authorization_code",
            "code": code,
            "redirect_uri": REDIRECT_URI,
            "client_id": client_id,
            "code_verifier": verifier,
        }
    ).encode()
    request = urllib.request.Request(
        "https://accounts.spotify.com/api/token",
        data=body,
        headers={"Content-Type": "application/x-www-form-urlencoded"},
    )
    with urllib.request.urlopen(request, timeout=20) as response:
        token = json.load(response)

    token["expires_at"] = int(time.time()) + int(token.get("expires_in", 3600)) - 30
    TOKEN_PATH.parent.mkdir(parents=True, exist_ok=True)
    TOKEN_PATH.write_text(json.dumps(token, indent=2))
    TOKEN_PATH.chmod(0o600)
    print(
        "TOKENS_SAVED",
        f"access_len={len(token.get('access_token', ''))}",
        f"refresh_len={len(token.get('refresh_token', ''))}",
        f"scope={token.get('scope', '')}",
        flush=True,
    )

    access = token["access_token"]
    try:
        result = api_get(
            access,
            "/search",
            {"q": "The Rumbling SiM", "type": "track", "limit": "5", "market": "US"},
        )
        tracks = result.get("tracks", {}).get("items", [])
        print("SEARCH_TRACKS", flush=True)
        for track in tracks:
            artists = ", ".join(a["name"] for a in track.get("artists", []))
            print(f"  {track.get('name')} — {artists} — {track.get('uri')}", flush=True)
        playlists = api_get(access, "/me/playlists", {"limit": "5"})
        print("USER_PLAYLISTS", flush=True)
        for playlist in playlists.get("items", []):
            print(f"  {playlist.get('name')} — {playlist.get('uri')}", flush=True)
    except urllib.error.HTTPError as error:
        print(f"API_PROBE_HTTP_{error.code}", flush=True)
        print(error.read().decode(errors="replace")[:1000], flush=True)
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
