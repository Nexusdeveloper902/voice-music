#!/usr/bin/env python3
"""Expose Spotify Soloist as a standard MPRIS media player.

This lets the Quickshell/ii bar, playerctl, media keys, and other MPRIS clients
observe and control the same Spotify playback that the voice daemon uses.

The bridge keeps a read-only WebSocket subscription to Soloist for playback
state/events and opens short-lived connections for commands. It does not touch
Soloist credentials or expose the WebSocket outside loopback.
"""

from __future__ import annotations

import argparse
import asyncio
import contextlib
import hashlib
import json
import logging
import time
from typing import Any

import websockets
from dbus_fast import BusType, NameFlag, PropertyAccess, RequestNameReply, Variant
from dbus_fast.aio import MessageBus
from dbus_fast.service import ServiceInterface, dbus_property, dbus_signal, method

LOGGER = logging.getLogger("voice-music-mpris")

SERVICE_NAME = "org.mpris.MediaPlayer2.voicemusic"
OBJECT_PATH = "/org/mpris/MediaPlayer2"
ROOT_INTERFACE = "org.mpris.MediaPlayer2"
PLAYER_INTERFACE = "org.mpris.MediaPlayer2.Player"

DEFAULT_SOLOIST = "ws://127.0.0.1:9091"
RESTART_THRESHOLD_MS = 3_000
SECOND_SKIP_DELAY = 0.350
COMMAND_TIMEOUT = 5.0


class NoActiveDevice(RuntimeError):
    """Soloist reports that Spotify has no active Connect device."""


class CommandRejected(RuntimeError):
    """Soloist rejected a command."""


def _clamp(value: float, low: float, high: float) -> float:
    return max(low, min(high, value))


def _track_id(uri: str | None) -> str:
    if not uri:
        return "/org/mpris/MediaPlayer2/Track/NoTrack"
    digest = hashlib.sha1(uri.encode("utf-8")).hexdigest()[:24]
    return f"/org/mpris/MediaPlayer2/Track/{digest}"


def _cover_url(item: dict[str, Any] | None) -> str | None:
    if not item:
        return None
    decorations = item.get("decorations") or {}
    visual = decorations.get("visual_identity") or {}
    covers = visual.get("cover") or []
    if not isinstance(covers, list):
        return None
    by_size = {
        cover.get("size"): cover.get("url")
        for cover in covers
        if isinstance(cover, dict) and cover.get("url")
    }
    return by_size.get("large") or by_size.get("default") or by_size.get("xlarge") or next(
        iter(by_size.values()), None
    )


def _track_metadata(item: dict[str, Any] | None) -> tuple[str, list[str], str | None, int | None]:
    if not item:
        return "", [], None, None
    decorations = item.get("decorations") or {}
    identity = decorations.get("identity") or {}
    title = identity.get("name") or ""
    artists = []
    for creator in decorations.get("creators") or []:
        if not isinstance(creator, dict):
            continue
        entity = creator.get("entity") or {}
        entity_decorations = entity.get("decorations") or {}
        entity_identity = entity_decorations.get("identity") or {}
        name = entity_identity.get("name") or creator.get("name")
        if name:
            artists.append(str(name))
    parent = decorations.get("parent") or {}
    parent_entity = parent.get("entity") or {}
    parent_identity = (parent_entity.get("decorations") or {}).get("identity") or {}
    album = parent_identity.get("name")
    playback = decorations.get("playback") or {}
    duration = playback.get("duration_ms")
    return title, artists, album, int(duration) if duration is not None else None


class MprisRoot(ServiceInterface):
    def __init__(self, bridge: "SoloistMprisBridge") -> None:
        super().__init__(ROOT_INTERFACE)
        self.bridge = bridge

    @dbus_property(access=PropertyAccess.READ)
    def Identity(self) -> "s":
        return "Voice Music"

    @dbus_property(access=PropertyAccess.READ)
    def DesktopEntry(self) -> "s":
        return "voicemusic"

    @dbus_property(access=PropertyAccess.READ)
    def CanQuit(self) -> "b":
        return False

    @dbus_property(access=PropertyAccess.READ)
    def CanRaise(self) -> "b":
        return False

    @dbus_property(access=PropertyAccess.READ)
    def HasTrackList(self) -> "b":
        return False

    @dbus_property(access=PropertyAccess.READ)
    def SupportedUriSchemes(self) -> "as":
        return ["spotify"]

    @dbus_property(access=PropertyAccess.READ)
    def SupportedMimeTypes(self) -> "as":
        return []

    @method()
    def Raise(self):
        pass

    @method()
    def Quit(self):
        pass


class MprisPlayer(ServiceInterface):
    def __init__(self, bridge: "SoloistMprisBridge") -> None:
        super().__init__(PLAYER_INTERFACE)
        self.bridge = bridge

    @method()
    def Next(self):
        self.bridge.spawn(self.bridge.next())

    @method()
    def Previous(self):
        self.bridge.spawn(self.bridge.previous())

    @method()
    def Pause(self):
        self.bridge.spawn(self.bridge.pause())

    @method()
    def PlayPause(self):
        self.bridge.spawn(self.bridge.play_pause())

    @method()
    def Stop(self):
        self.bridge.spawn(self.bridge.pause())

    @method()
    def Play(self):
        self.bridge.spawn(self.bridge.play())

    @method()
    def Seek(self, offset: "x"):
        self.bridge.spawn(self.bridge.seek_relative(int(offset)))

    @method()
    def SetPosition(self, track_id: "o", position: "x"):
        self.bridge.spawn(self.bridge.set_position(str(track_id), int(position)))

    @method()
    def OpenUri(self, uri: "s"):
        self.bridge.spawn(self.bridge.open_uri(str(uri)))

    @dbus_property(access=PropertyAccess.READ)
    def PlaybackStatus(self) -> "s":
        return self.bridge.playback_status

    @dbus_property(access=PropertyAccess.READWRITE)
    def LoopStatus(self) -> "s":
        return self.bridge.loop_status

    @LoopStatus.setter
    def LoopStatus(self, value: "s"):
        self.bridge.set_loop_status(str(value))

    @dbus_property(access=PropertyAccess.READWRITE)
    def Rate(self) -> "d":
        return 1.0

    @Rate.setter
    def Rate(self, value: "d"):
        if abs(float(value) - 1.0) > 0.01:
            LOGGER.warning("rate changes are not supported: %s", value)

    @dbus_property(access=PropertyAccess.READWRITE)
    def Shuffle(self) -> "b":
        return self.bridge.shuffle

    @Shuffle.setter
    def Shuffle(self, value: "b"):
        self.bridge.set_shuffle(bool(value))

    @dbus_property(access=PropertyAccess.READ)
    def Metadata(self) -> "a{sv}":
        return self.bridge.metadata()

    @dbus_property(access=PropertyAccess.READWRITE)
    def Volume(self) -> "d":
        return self.bridge.volume

    @Volume.setter
    def Volume(self, value: "d"):
        self.bridge.set_volume(float(value))

    @dbus_property(access=PropertyAccess.READ)
    def Position(self) -> "x":
        return self.bridge.position_us()

    @dbus_property(access=PropertyAccess.READ)
    def MinimumRate(self) -> "d":
        return 1.0

    @dbus_property(access=PropertyAccess.READ)
    def MaximumRate(self) -> "d":
        return 1.0

    @dbus_property(access=PropertyAccess.READ)
    def CanGoNext(self) -> "b":
        return self.bridge.can_go_next

    @dbus_property(access=PropertyAccess.READ)
    def CanGoPrevious(self) -> "b":
        return self.bridge.can_go_previous

    @dbus_property(access=PropertyAccess.READ)
    def CanPlay(self) -> "b":
        return self.bridge.can_play

    @dbus_property(access=PropertyAccess.READ)
    def CanPause(self) -> "b":
        return self.bridge.can_pause

    @dbus_property(access=PropertyAccess.READ)
    def CanSeek(self) -> "b":
        return self.bridge.can_seek

    @dbus_property(access=PropertyAccess.READ)
    def CanControl(self) -> "b":
        return self.bridge.can_control

    @dbus_signal()
    def Seeked(self, position: "x") -> "x":
        return position


class SoloistMprisBridge:
    def __init__(self, soloist_url: str) -> None:
        self.soloist_url = soloist_url
        self.player = MprisPlayer(self)
        self.root = MprisRoot(self)
        self.bus: MessageBus | None = None
        self._connected = False
        self._logged_in = False
        self._status = "idle"
        self._item: dict[str, Any] | None = None
        self._available: dict[str, Any] = {}
        self._position_ms = 0
        self._position_anchor = time.monotonic()
        self._speed = 0.0
        self._volume = 0.0
        self._shuffle = False
        self._repeat = "off"
        self._tasks: set[asyncio.Task[Any]] = set()
        self._refresh_task: asyncio.Task[Any] | None = None
        self._command_lock = asyncio.Lock()
        self._closed = False

    # ---- lifecycle -----------------------------------------------------

    async def run(self) -> None:
        self.bus = await MessageBus(bus_type=BusType.SESSION).connect()
        self.bus.export(OBJECT_PATH, self.root)
        self.bus.export(OBJECT_PATH, self.player)
        reply = await self.bus.request_name(SERVICE_NAME, NameFlag.DO_NOT_QUEUE)
        if reply not in (RequestNameReply.PRIMARY_OWNER, RequestNameReply.ALREADY_OWNER):
            LOGGER.error("could not own %s: %s", SERVICE_NAME, reply)
            return
        LOGGER.info("MPRIS player %s registered at %s", SERVICE_NAME, OBJECT_PATH)
        state_task = asyncio.create_task(self._state_loop())
        try:
            await self.bus.wait_for_disconnect()
        finally:
            self._closed = True
            state_task.cancel()
            with contextlib.suppress(asyncio.CancelledError):
                await state_task

    def spawn(self, coro) -> None:
        task = asyncio.create_task(coro)
        self._tasks.add(task)
        task.add_done_callback(self._task_done)

    def _task_done(self, task: asyncio.Task[Any]) -> None:
        self._tasks.discard(task)
        if task.cancelled():
            return
        try:
            exception = task.exception()
        except asyncio.CancelledError:
            return
        if exception:
            LOGGER.exception("background task failed", exc_info=exception)

    # ---- state ---------------------------------------------------------

    @property
    def playback_status(self) -> str:
        if not self._connected or not self._logged_in:
            return "Stopped"
        if self._status == "playing":
            return "Playing"
        if self._status == "paused":
            return "Paused"
        return "Stopped"

    @property
    def loop_status(self) -> str:
        if self._repeat == "track":
            return "Track"
        if self._repeat == "context":
            return "Playlist"
        return "None"

    @property
    def shuffle(self) -> bool:
        return self._shuffle

    @property
    def volume(self) -> float:
        return self._volume

    @property
    def can_control(self) -> bool:
        return self._connected and self._logged_in

    @property
    def can_play(self) -> bool:
        return self.can_control

    @property
    def can_pause(self) -> bool:
        return self.can_control and self._status in ("playing", "buffering")

    @property
    def can_go_next(self) -> bool:
        return self.can_control and "skip_next" in self._available

    @property
    def can_go_previous(self) -> bool:
        return self.can_control and "skip_prev" in self._available

    @property
    def can_seek(self) -> bool:
        return self.can_control and self._item is not None

    @property
    def current_track_id(self) -> str:
        uri = (self._item or {}).get("uri")
        return _track_id(uri)

    def position_ms(self) -> int:
        if self._status == "playing" and self._speed > 0:
            elapsed = (time.monotonic() - self._position_anchor) * 1000.0 * self._speed
            position = self._position_ms + int(elapsed)
        else:
            position = self._position_ms
        duration = (self._item or {}).get("decorations", {}).get("playback", {}).get("duration_ms")
        if duration:
            position = min(position, int(duration))
        return max(0, position)

    def position_us(self) -> int:
        return self.position_ms() * 1000

    def metadata(self) -> dict[str, Variant]:
        title, artists, album, duration = _track_metadata(self._item)
        item = self._item or {}
        meta: dict[str, Variant] = {
            "mpris:trackid": Variant("o", self.current_track_id),
        }
        if title:
            meta["xesam:title"] = Variant("s", title)
        if artists:
            meta["xesam:artist"] = Variant("as", artists)
        if album:
            meta["xesam:album"] = Variant("s", album)
        uri = item.get("uri")
        if uri:
            meta["xesam:url"] = Variant("s", str(uri))
        if duration:
            meta["mpris:length"] = Variant("x", int(duration) * 1000)
        art = _cover_url(self._item)
        if art:
            meta["mpris:artUrl"] = Variant("s", art)
        return meta

    def _emit(self, *names: str) -> None:
        if not self.bus:
            return
        changed: dict[str, Any] = {}
        for name in names:
            changed[name] = getattr(self.player, name)
        if changed:
            self.player.emit_properties_changed(changed)

    def _emit_all(self) -> None:
        self._emit(
            "PlaybackStatus",
            "Metadata",
            "Volume",
            "LoopStatus",
            "Shuffle",
            "Position",
            "CanGoNext",
            "CanGoPrevious",
            "CanPlay",
            "CanPause",
            "CanSeek",
            "CanControl",
        )

    def _set_position(self, position: Any) -> None:
        if not isinstance(position, dict):
            return
        self._position_ms = max(0, int(position.get("position_ms", 0)))
        self._position_anchor = time.monotonic()
        speed = float(position.get("speed", 1.0 if self._status == "playing" else 0.0))
        self._speed = speed if self._status == "playing" else 0.0

    def _apply_state(self, state: dict[str, Any]) -> None:
        self._connected = True
        self._logged_in = True
        self._status = str(state.get("status") or "idle")
        self._item = state.get("item") if isinstance(state.get("item"), dict) else None
        self._available = state.get("available_actions") or {}
        options = state.get("options") or {}
        self._shuffle = bool(options.get("shuffle", False))
        self._repeat = str(options.get("repeat", "off"))
        volume = state.get("volume", 0)
        try:
            self._volume = _clamp(float(volume) / 100.0, 0.0, 1.0)
        except (TypeError, ValueError):
            self._volume = 0.0
        self._set_position(state.get("position"))
        self._emit_all()

    def _apply_position(self, payload: dict[str, Any]) -> None:
        position = payload.get("position")
        if isinstance(position, dict):
            self._position_ms = max(0, int(position.get("position_ms", 0)))
            self._position_anchor = time.monotonic()
            speed = float(position.get("speed", 1.0 if self._status == "playing" else 0.0))
            self._speed = speed if self._status == "playing" else 0.0

    async def _state_loop(self) -> None:
        backoff = 1.0
        while not self._closed:
            try:
                async with websockets.connect(
                    self.soloist_url,
                    open_timeout=3.0,
                    close_timeout=1.0,
                    max_size=2**20,
                    ping_interval=20.0,
                    ping_timeout=10.0,
                ) as websocket:
                    LOGGER.info("connected to Soloist at %s", self.soloist_url)
                    self._connected = True
                    backoff = 1.0
                    await websocket.send(json.dumps({"type": "command", "command": "get_state"}))
                    async for raw in websocket:
                        try:
                            message = json.loads(raw)
                        except (TypeError, json.JSONDecodeError):
                            LOGGER.warning("ignoring non-JSON Soloist message")
                            continue
                        self._handle_event(message)
            except asyncio.CancelledError:
                raise
            except Exception as exc:  # noqa: BLE001 - reconnect on any transport error
                LOGGER.warning("Soloist connection lost: %s", exc)
            finally:
                self._connected = False
                self._emit_all()
            if not self._closed:
                await asyncio.sleep(backoff)
                backoff = min(backoff * 2.0, 30.0)

    def _handle_event(self, message: dict[str, Any]) -> None:
        event = message.get("type")
        if event == "playback_state":
            self._apply_state(message)
        elif event == "auth_state":
            self._logged_in = bool(message.get("logged_in", False))
            if not self._logged_in:
                self._status = "idle"
            self._emit_all()
        elif event == "position_sync":
            self._apply_position(message)
        elif event == "volume_changed":
            try:
                self._volume = _clamp(float(message.get("volume", 0)) / 100.0, 0.0, 1.0)
            except (TypeError, ValueError):
                return
            self._emit("Volume")
        elif event == "options_changed":
            options = message.get("options") or {}
            self._shuffle = bool(options.get("shuffle", self._shuffle))
            self._repeat = str(options.get("repeat", self._repeat))
            self._emit("Shuffle", "LoopStatus")
        elif event in ("playback_changed", "track_changed", "queue_changed"):
            if event == "playback_changed" and message.get("status"):
                current = self.position_ms()
                self._position_ms = current
                self._status = str(message["status"])
                self._speed = 1.0 if self._status == "playing" else 0.0
                self._position_anchor = time.monotonic()
                self._emit("PlaybackStatus", "CanPause", "CanPlay")
            self._schedule_refresh()
        elif event == "error":
            LOGGER.warning("Soloist event error: %s", message.get("message"))

    def _schedule_refresh(self) -> None:
        if self._refresh_task and not self._refresh_task.done():
            return
        self._refresh_task = asyncio.create_task(self._refresh_after(0.15))
        self._refresh_task.add_done_callback(self._task_done)

    async def _refresh_after(self, delay: float) -> None:
        await asyncio.sleep(delay)
        try:
            state = await self._query_state()
        except Exception as exc:  # noqa: BLE001 - state refresh is best effort
            LOGGER.debug("state refresh failed: %s", exc)
            return
        if state:
            self._apply_state(state)

    async def _query_state(self) -> dict[str, Any] | None:
        async with websockets.connect(
            self.soloist_url,
            open_timeout=3.0,
            close_timeout=1.0,
            max_size=2**20,
        ) as websocket:
            await websocket.send(json.dumps({"type": "command", "command": "get_state"}))
            deadline = time.monotonic() + COMMAND_TIMEOUT
            while True:
                remaining = deadline - time.monotonic()
                if remaining <= 0:
                    raise TimeoutError("Soloist state query timed out")
                raw = await asyncio.wait_for(websocket.recv(), timeout=remaining)
                message = json.loads(raw)
                if message.get("type") == "playback_state":
                    return message
                if message.get("type") == "auth_state" and not message.get("logged_in", False):
                    self._logged_in = False
                    return None
                if message.get("type") == "error":
                    raise CommandRejected(str(message.get("message", "Soloist error")))

    # ---- commands ------------------------------------------------------

    async def _send_and_wait(self, websocket, command: dict[str, Any]) -> None:
        name = str(command.get("command"))
        await websocket.send(json.dumps(command))
        deadline = time.monotonic() + COMMAND_TIMEOUT
        while True:
            remaining = deadline - time.monotonic()
            if remaining <= 0:
                raise TimeoutError(f"Soloist command {name} timed out")
            raw = await asyncio.wait_for(websocket.recv(), timeout=remaining)
            message = json.loads(raw)
            event = message.get("type")
            if event == "command_result":
                if message.get("command") in (None, name):
                    return
            elif event == "error":
                text = str(message.get("message", ""))
                if "NO_ACTIVE_DEVICE" in text or "no active device" in text.lower():
                    raise NoActiveDevice(text)
                raise CommandRejected(text or f"Soloist rejected {name}")
            elif event == "auth_state" and not message.get("logged_in", False):
                raise CommandRejected("Spotify is not logged in")
            # Other events can arrive while waiting; ignore them.

    async def _send_command(self, command: str, **fields: Any) -> None:
        payload = {"type": "command", "command": command, **fields}
        async with self._command_lock:
            async with websockets.connect(
                self.soloist_url,
                open_timeout=3.0,
                close_timeout=1.0,
                max_size=2**20,
            ) as websocket:
                try:
                    await self._send_and_wait(websocket, payload)
                except NoActiveDevice:
                    LOGGER.info("no active Spotify device; activating Soloist")
                    await self._send_and_wait(
                        websocket, {"type": "command", "command": "activate"}
                    )
                    await self._send_and_wait(websocket, payload)

    async def play_pause(self) -> None:
        if self.playback_status == "Playing":
            await self.pause()
        else:
            await self.play()

    async def play(self) -> None:
        await self._send_command("play")
        await self._refresh_after(0.1)

    async def pause(self) -> None:
        await self._send_command("pause")
        await self._refresh_after(0.1)

    async def next(self) -> None:
        await self._send_command("skip_next")
        await self._refresh_after(0.1)

    async def previous(self) -> None:
        position = self.position_ms()
        await self._send_command("skip_prev")
        if position > RESTART_THRESHOLD_MS:
            await asyncio.sleep(SECOND_SKIP_DELAY)
            await self._send_command("skip_prev")
        await self._refresh_after(0.1)

    async def seek_relative(self, offset_us: int) -> None:
        position = max(0, self.position_ms() + offset_us // 1000)
        await self._seek_ms(position)

    async def set_position(self, track_id: str, position_us: int) -> None:
        if track_id != self.current_track_id:
            LOGGER.debug("ignoring SetPosition for stale track %s", track_id)
            return
        await self._seek_ms(max(0, position_us // 1000))

    async def _seek_ms(self, position_ms: int) -> None:
        await self._send_command("seek", position_ms=position_ms)
        self._position_ms = position_ms
        self._position_anchor = time.monotonic()
        self.player.Seeked(position_ms * 1000)
        await self._refresh_after(0.1)

    def set_volume(self, value: float) -> None:
        self._volume = _clamp(float(value), 0.0, 1.0)
        self._emit("Volume")
        self.spawn(self._set_volume_command(round(self._volume * 100)))

    async def _set_volume_command(self, percent: int) -> None:
        try:
            await self._send_command("set_volume", volume=percent)
        except Exception as exc:  # noqa: BLE001 - MPRIS has no return channel
            LOGGER.warning("set_volume failed: %s", exc)

    def set_shuffle(self, enabled: bool) -> None:
        self._shuffle = bool(enabled)
        self._emit("Shuffle")
        self.spawn(self._set_shuffle_command(bool(enabled)))

    async def _set_shuffle_command(self, enabled: bool) -> None:
        try:
            await self._send_command("set_shuffle", enabled=enabled)
        except Exception as exc:  # noqa: BLE001
            LOGGER.warning("set_shuffle failed: %s", exc)

    def set_loop_status(self, status: str) -> None:
        if status not in ("None", "Track", "Playlist"):
            return
        self._repeat = {"None": "off", "Track": "track", "Playlist": "context"}[status]
        self._emit("LoopStatus")
        self.spawn(self._set_loop_commands(status))

    async def _set_loop_commands(self, status: str) -> None:
        try:
            if status == "Track":
                await self._send_command("set_repeat_track", enabled=True)
                await self._send_command("set_repeat_context", enabled=False)
            elif status == "Playlist":
                await self._send_command("set_repeat_track", enabled=False)
                await self._send_command("set_repeat_context", enabled=True)
            else:
                await self._send_command("set_repeat_track", enabled=False)
                await self._send_command("set_repeat_context", enabled=False)
        except Exception as exc:  # noqa: BLE001
            LOGGER.warning("set_loop_status failed: %s", exc)

    async def open_uri(self, uri: str) -> None:
        if not uri.startswith("spotify:"):
            LOGGER.warning("unsupported OpenUri scheme: %s", uri)
            return
        await self._send_command("play", uri=uri)
        await self._refresh_after(0.1)


async def async_main(soloist_url: str) -> None:
    bridge = SoloistMprisBridge(soloist_url)
    await bridge.run()


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--soloist", default=DEFAULT_SOLOIST, help="Soloist WebSocket URL")
    parser.add_argument("--verbose", action="store_true")
    args = parser.parse_args()
    logging.basicConfig(
        level=logging.DEBUG if args.verbose else logging.INFO,
        format="%(asctime)s %(levelname)s %(name)s: %(message)s",
    )
    try:
        asyncio.run(async_main(args.soloist))
    except KeyboardInterrupt:
        return 0
    except Exception:  # noqa: BLE001
        LOGGER.exception("MPRIS bridge failed")
        return 1
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
