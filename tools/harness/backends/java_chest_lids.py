"""FRIENDS-CHEST-LID-DESYNC: the same two Java 26.3 clients on stock and Core."""
from __future__ import annotations

from contextlib import closing
import hashlib
import json
import math
import os
import socket
import struct
from threading import Condition
import time
from uuid import UUID

from PIL import Image

from .. import wire
from ..protocol_entities import _Cursor, _skip_metadata_value
from ..quirk_parity.player import VanillaMatrixServer
from ..quirk_parity.vanilla import resolve_jar, resolve_java
from . import java_player_pair as pair
from .java_efficiency import _game_time
from .java_peer_chest import _closed_menu, _difference, _menu
from .light_wire import LightWireProxy, Reader
from .probe_steps import ProbeSteps
from .scene_shot_client import capture_java, wait_play

SCENARIO = "java-chest-lids"
PROVING_ASSERTION = "observer_renders_chest_lids_in_opener_order_after_chunk_delivery"
TOOLS = {"minecraft_connect", "minecraft_disconnect", "minecraft_wait_for_play", "minecraft_observe",
         "minecraft_wait_for_state_change", "minecraft_wait_for_loaded_block", "minecraft_read_block",
         "minecraft_look", "minecraft_wait_ticks", "minecraft_screenshot", "minecraft_use_item_on",
         "minecraft_close_screen"}
CHESTS = {"single": ((166, 144, 169),), "double": ((170, 144, 169), (171, 144, 169))}
BEDS = {"single": (167, 144, 164), "double": (171, 144, 164)}
CELLS = {wire.pack_block_position(p): p for points in CHESTS.values() for p in points}
CELLS.update({wire.pack_block_position(p): p for p in BEDS.values()})
FAR = (360.5, 144, 165.5)
CHUNK = (10, 10)
CHEST = "minecraft:chest"
LIME = "minecraft:lime_concrete"


def _require(ok, reason):
    if not ok:
        raise RuntimeError(f"{SCENARIO} evidence: {reason}")


class CutProxy(LightWireProxy):
    """The only fault is EOF on one selected Java socket. No crafted game packets."""

    def __init__(self, port, root, receive, send):
        self.clients = {}
        super().__init__(port, root, receive, send, decode_light=False)

    def _forward(self, client, conn):
        with self.lock:
            self.clients[conn] = client
        try:
            super()._forward(client, conn)
        finally:
            with self.lock:
                del self.clients[conn]

    def cut(self, conn):
        with self.lock:
            self.clients[conn].shutdown(socket.SHUT_RDWR)


class Trace:
    """Global indices are tap order, not a claim about simultaneous client application."""

    def __init__(self, reports):
        play = json.loads((reports / "packets.json").read_bytes())["play"]
        names = {"clientbound": ("login", "respawn", "level_chunk_with_light", "forget_level_chunk",
                                "block_event", "open_screen", "container_set_content", "container_close",
                                "player_info_remove", "set_entity_data", "set_time"),
                 "serverbound": ("container_close", "use_item_on", "client_tick_end")}
        self.ids = {d: {play[d]["minecraft:" + k]["protocol_id"]: k for k in keys} for d, keys in names.items()}
        registry = json.loads((reports / "registries.json").read_bytes())
        self.block = registry["minecraft:block"]["entries"][CHEST]["protocol_id"]
        self.menus = {n: registry["minecraft:menu"]["entries"][f"minecraft:generic_9x{n * 3}"]["protocol_id"]
                      for n in (1, 2)}
        self.changed = Condition()
        self.sessions, self.ticks, self.rows = {}, {}, []

    def receive(self, conn, phase, packet, raw):
        self.record(conn, phase, packet, raw, "clientbound")

    def send(self, conn, phase, packet, raw):
        self.record(conn, phase, packet, raw, "serverbound")

    def record(self, conn, phase, packet, raw, direction):
        if phase != "play" or (kind := self.ids[direction].get(packet)) is None:
            return
        with self.changed:
            if kind == "login":
                _require(conn not in self.sessions, "duplicate login on a Play stream")
                self.sessions[conn] = (len(self.sessions), Reader(raw).int32())
                self.ticks[conn] = 0
            if conn not in self.sessions:
                return
            if kind == "client_tick_end":
                self.ticks[conn] += 1
                return
            number, entity = self.sessions[conn]
            fields = _fields(kind, raw, entity)
            if fields is not None:
                row = dict(index=len(self.rows), ns=time.monotonic_ns(), conn=number, kind=kind,
                           direction=direction, client_tick=self.ticks[conn], **fields)
                conn.events.append(row)
                self.rows.append(row)
                self.changed.notify_all()

    def mark(self):
        with self.changed:
            return len(self.rows)

    def since(self, mark, conn, end=None):
        with self.changed:
            return [r for r in self.rows[mark:end] if r["conn"] == conn]

    def wait(self, mark, conn, kind, predicate, timeout):
        def next_row():
            nonlocal mark
            while mark < len(self.rows):
                row = self.rows[mark]
                mark += 1
                if row["conn"] == conn and row["kind"] == kind and predicate(row):
                    return row
            return None

        with self.changed:
            return self.changed.wait_for(next_row, timeout)


def _fields(kind, raw, entity):
    cur = Reader(raw)
    if kind == "login":
        return dict(entity=entity)
    if kind in ("level_chunk_with_light", "forget_level_chunk"):
        pos = struct.unpack_from(">ii", raw)
        if kind == "forget_level_chunk":
            pos = pos[::-1]  # packed ChunkPos, X in the low word
        return dict(chunk=pos) if pos == CHUNK else None
    if kind == "block_event":
        pos = CELLS.get(cur.take(8))
        if pos is None:
            return None
        action, count = cur.take(2)
        block = cur.varint()
        _require(cur.offset == len(raw), "trailing block event bytes")
        return dict(pos=pos, action=action, count=count, block=block, raw=raw.hex())
    if kind == "use_item_on":
        return dict(hand=cur.varint(), pos=CELLS.get(cur.take(8)), face=cur.varint(), raw=raw.hex())
    if kind == "open_screen":
        return dict(menu=cur.varint(), menu_type=cur.varint())
    if kind in ("container_close", "container_set_content"):
        return dict(menu=cur.varint())
    if kind == "player_info_remove":
        return dict(removed=[str(UUID(bytes=cur.take(16))) for _ in range(cur.varint())])
    if kind == "set_entity_data":
        meta = _Cursor(raw)
        if meta.varint() != entity:
            return None
        while (index := meta.u8()) != 255:
            serializer = meta.varint()
            if index == 6 and serializer == 20:
                return dict(pose=meta.varint(), entity=entity, raw=raw.hex())
            _skip_metadata_value(meta, serializer)
        return None
    if kind == "set_time":
        return dict(game_time=struct.unpack_from(">q", raw)[0])
    return {}  # respawn invalidates the previous level


def _delivery(rows, cells, block, before, after, cause, *, fresh=False):
    """Every open half needs its own event in the *last* generation, not just a nonzero sum."""
    loaded, seen = not fresh, set()
    for r in rows:
        kind = r["kind"]
        if kind in ("forget_level_chunk", "respawn", "level_chunk_with_light"):
            loaded = kind == "level_chunk_with_light"
            seen.clear()
        elif kind == "block_event" and (pos := r["pos"]) in cells:
            if not loaded or r["block"] != block or r["action"] != 1:
                return False
            if r["index"] > cause and r["count"] == after:
                seen.add(pos)
            elif fresh or pos in seen or r["count"] != before:
                return False  # includes a false close followed by a compensating reopen
    # Neither the initial closed control nor a fresh closed chunk needs a
    # spurious close. A resident 1 -> 0, on the other hand, needs both halves.
    return loaded and ((after == 0 and (fresh or before == 0)) or len(seen) == len(cells))


def _stock_reentry(rows, cells, block, before, after, cause):
    # Vanilla broadcasts to nearby players even before their first chunk.
    # Those events have no block entity to reach. They can neither establish
    # the visible state nor excuse a wrong count on any resident generation.
    admitted = False
    delivered = []
    early = []
    for row in rows:
        if row["kind"] in ("level_chunk_with_light", "forget_level_chunk", "respawn"):
            admitted = row["kind"] == "level_chunk_with_light"
        if not admitted and row["kind"] == "block_event" and row["pos"] in cells:
            early.append(row)
        else:
            delivered.append(row)
    return _delivery(delivered, cells, block, before, after, cause, fresh=True), early


def _menu_order(rows, cell, menu, menu_type):
    uses = [r for r in rows if r["kind"] == "use_item_on"]
    screens = [r for r in rows if r["kind"] == "open_screen"]
    content = [r for r in rows if r["kind"] == "container_set_content" and r["menu"] == menu]
    return (len(uses) == len(screens) == 1 and uses[0]["pos"] == cell and uses[0]["hand"] == 0
            and screens[0]["menu"] == menu and screens[0]["menu_type"] == menu_type and bool(content)
            and uses[0]["index"] < screens[0]["index"] < content[0]["index"]
            and not any(r["kind"] == "container_close" and r["menu"] == menu for r in rows))


def _patches(frame, halves):
    # Pair window 1, FOV 70. Offset yaw keeps even the rightmost sample to the
    # left of the real scale-1 ChestScreen. The actor stands outside these rays.
    yaw, pitch = map(math.radians, (30, 13))
    focal = frame.height / (2 * math.tan(math.radians(35)))

    def point(x, y, z):
        forward = z * math.cos(yaw) - x * math.sin(yaw)
        depth = forward * math.cos(pitch) + (1.62 - y) * math.sin(pitch)
        u = frame.width / 2 - focal * (x * math.cos(yaw) + z * math.sin(yaw)) / depth
        v = frame.height / 2 + focal * ((1.62 - y) * math.cos(pitch) - forward * math.sin(pitch)) / depth
        return round(u), round(v)

    def fraction(at, predicate):
        u, v = at
        patch = frame.crop((u - 9, v - 7, u + 9, v + 7)).convert("RGB")
        return round(sum(predicate(*rgb) for rgb in patch.getdata()) / (18 * 14), 4)

    def green(r, g, b):
        return g > max(18, 1.25 * r, 1.4 * b)

    for dx in ((0,) if halves == 1 else (-.5, .5)):
        # The raised panel occludes a lime wall *above* the closed box. Both a
        # warm chest base and unobstructed green above the panel must survive.
        lid = point(dx, 1.17, 4.18)
        u, v = lid
        box = (u - 26, v - 29, u + 26, v + 48)
        _require(box[0] > 0 and box[2] < frame.width // 2 - 88, "lid overlaps menu or crop boundary")
        yield dict(box=box, wall=fraction(point(dx, 1.80, 4.18), green), exposed=fraction(lid, green),
                   chest=fraction(point(dx, .28, 3.32), lambda r, g, b: r > 1.08 * g and g > 1.08 * b)), \
            frame.crop(box).convert("RGB")


def _visible(metrics, opened):
    return (metrics["wall"] >= .8 and metrics["chest"] >= .5
            and (metrics["exposed"] <= .15 if opened else metrics["exposed"] >= .85))


def _ready(s, i, pos):
    p = s["player"]
    return (s["dimension"] == "minecraft:overworld" and p["name"] == pair.NAMES[i]
            and p["game_mode"] == "survival" and p["on_ground"] and not p["in_water"] and p["health"] > 0
            and not s["overlay"]["open"] and math.dist(pos, [p[k] for k in "xyz"]) < .05)


class Scene:
    def __init__(self, gate, server, players, proxy, trace, arm, controls):
        self.gate, self.server, self.players = gate, server, players
        self.proxy, self.trace, self.arm, self.controls = proxy, trace, arm, controls
        self.report = gate.report["arms"][arm] = dict(wire=str(proxy.path), sessions=[], cases={})
        self.conn = [None, None]
        self.uids = [None, None]
        self.menu = [0, 0]
        self.viewer = players[1]

    def command(self, text):
        self.gate.remaining()
        self.gate.report["fixture_commands"].append(text)
        response = self.server.command(text)
        self.gate.report["console"].append(response)
        return response

    def healthy(self):
        self.gate.remaining()
        _require(not self.proxy.errors, f"{self.arm}: wire failed: {self.proxy.errors}")

    def expect(self, label, checks):
        self.healthy()
        self.case.setdefault("checks", {})[label] = checks
        if not all(checks.values()):
            self.gate.report["failed_at"] = dict(arm=self.arm, case=self.key, phase=label, checks=checks)
            if self.arm == "stock":
                raise RuntimeError(f"stock 26.3 did not establish {self.key}/{label}: {checks}")
            self.gate.check(PROVING_ASSERTION, False)

    def wait_packet(self, start, i, kind, test, limit=15):
        row = self.trace.wait(start, self.conn[i], kind, test, self.gate.remaining(limit=limit))
        self.healthy()
        _require(row is not None, f"{self.arm} missing {kind} on stream {self.conn[i]} after {start}")
        return row

    def connect(self, i):
        start = self.trace.mark()
        p = self.players[i]
        p.call("minecraft_connect", {"server_addr": self.proxy.address})
        wait_play(p)
        player = p.observe()["player"]
        with self.trace.changed:
            login, = [row for row in self.trace.rows[start:] if row["kind"] == "login"]
        uid = player["entity_uuid"]
        _require(login["entity"] == player["entity_id"] and player["name"] == pair.NAMES[i]
                 and self.uids[i] in (None, uid) and uid != self.uids[1-i], "wrong Java identity or login")
        self.uids[i], self.conn[i] = uid, login["conn"]
        self.report["sessions"].append(dict(login=login, name=player["name"], uuid=uid))
        return login["index"]

    def leave(self, i, label, *, cut=False):
        p, number = self.players[i], self.conn[i]
        start = self.trace.mark()
        if cut:
            _require(self.menu[i] != 0, "cannot test EOF without a chest menu")
            with self.trace.changed:
                conn, = [c for c, (n, _) in self.trace.sessions.items() if n == number]
            self.proxy.cut(conn)
        else:
            p.call("minecraft_disconnect")
        # Let the peer witness the server-side departure before asking
        # the departing render thread for a snapshot during level teardown.
        removed = self.wait_packet(start, 1-i, "player_info_remove", lambda r: self.uids[i] in r["removed"])
        p.wait(lambda s: not s["in_play"], label + "_out", outside_play=True, timeout_seconds=20)
        rows = self.trace.since(start, number)
        self.case.setdefault("departures", {})[label] = dict(start=start, conn=number, cut=cut, removed=removed)
        _require(not any(r["kind"] == "container_close" for r in rows), "menu close preceded transport loss")
        self.conn[i], self.menu[i] = None, 0
        return start - 1

    def loaded(self, p, pos):
        p.call("minecraft_wait_for_loaded_block", dict(zip("xyz", pos)) | {"timeout_seconds": p.remaining(limit=30)})

    def setup(self, scenario):
        for i in range(2):
            self.connect(i)
        self.command("gamemode spectator @a")
        # Admit the distant landing pad before building it. The scored trip is
        # entirely in Survival; the observer never changes level or identity.
        self.command("teleport JMatrix01 360.5 146 165.5")
        self.loaded(self.viewer, (360, 143, 165))
        self.command("fill 358 143 163 362 143 167 minecraft:lime_concrete")
        self.command("fill 358 144 163 362 149 167 minecraft:air")
        for i, p in enumerate(self.players):
            self.command(f"teleport {pair.NAMES[i]} 168.5 146 165.5")
            self.loaded(p, CHESTS["single"][0])
        for step in scenario["steps"]:
            self.command(step["cmd"])

    def place(self, i, *, teleport=True):
        p, pos = self.players[i], self.positions[i]
        if teleport:
            angles = "30 13" if i else "-60 25"
            self.command(f"teleport {pair.NAMES[i]} {' '.join(map(str, pos))} {angles}")
        self.loaded(p, self.cells[0])
        p.wait(lambda s: _ready(s, i, pos) and not s["screen"]["open"] and not s["container"]["container_id"],
               f"{self.key}_grounded_{i}", timeout_seconds=20)
        x, _, z = map(math.floor, pos)
        for height, block in ((143, LIME), (144, "minecraft:air"), (145, "minecraft:air")):
            _require(pair._read(p, (x, height, z))["block_id"] == block, "bad support or body clearance")
        parts = ("single",) if len(self.cells) == 1 else ("left", "right")
        for cell, part in zip(self.cells, parts, strict=True):
            b = pair._read(p, cell)
            _require(b["block_id"] == CHEST and b["properties"]["type"] == part
                     and b["properties"]["facing"] == "north" and b["fluid"]["empty"], f"wrong {cell}: {b}")
        if i == 1:
            p.call("minecraft_look", {"yaw_deg": 30, "pitch_deg": 13})

    def menus(self):
        result = {}
        for i, p in enumerate(self.players):
            if self.conn[i] is None:
                continue
            state = p.observe()
            person, box = state["player"], state["container"]
            _require(person["entity_uuid"] == self.uids[i] and _ready(state, i, self.positions[i]),
                     f"{pair.NAMES[i]} left the fixture or Play")
            _require(box["container_id"] == self.menu[i] and state["screen"]["open"] == bool(self.menu[i])
                     and (not self.menu[i] or (box["menu_class"] == "net.minecraft.world.inventory.ChestMenu"
                                               and box["slot_count"] == self.slots)), f"unexpected menu {box}")
            if i == 1:
                _require(abs(person["yaw"] - 30) < .1 and abs(person["pitch"] - 13) < .1,
                         "observer camera moved")
            result[pair.NAMES[i]] = dict(conn=self.conn[i], player=person, screen=state["screen"], menu=box)
        return result

    def shot(self, label, i=1):
        name = f"{self.arm}-{self.key}-{label}-{i}"
        p = self.players[i]
        before = self.trace.mark()
        path = capture_java(p, p.artifact_dir, name)
        self.case["frames"][name] = dict(path=path, conn=self.conn[i], before=before, after=self.trace.mark())
        return path

    def change(self, i, opened, label):
        p, start = self.players[i], self.trace.mark()
        cell = self.cells[-1 if i else 0]
        if opened:
            state = _menu(p, cell, self.slots, label + "_menu")
            # use_item_on aims at the hit location. Restore the calibrated
            # observer view before measuring the lid through the open menu.
            if i == 1:
                p.call("minecraft_look", {"yaw_deg": 30, "pitch_deg": 13})
            self.menu[i] = state["container"]["container_id"]
            self.wait_packet(start, i, "container_set_content", lambda r: r["menu"] == self.menu[i])
            rows = self.trace.since(start, self.conn[i])
            _require(_menu_order(rows, cell, self.menu[i], self.trace.menus[len(self.cells)]),
                     f"{label}: use, screen and inventory did not match")
            return next(r["index"] for r in rows if r["kind"] == "use_item_on")
        _closed_menu(p, label + "_closed")
        row = self.wait_packet(start, i, "container_close", lambda r: r["menu"] == self.menu[i]
                               and r["direction"] == "serverbound")
        self.menu[i] = 0
        return row["index"]

    def actor_only(self, opening, label):
        cause = self.change(0, opening, label)
        # The absent observer cannot witness this input. Establish the server
        # count on the opener's own stream before allowing a login/return.
        for cell in self.cells:
            self.wait_packet(cause + 1, 0, "block_event", lambda r: r["pos"] == cell
                             and r["action"] == 1 and r["block"] == self.trace.block
                             and r["count"] == int(opening))
        self.case.setdefault("unobserved_actions", {})[label] = dict(cause=cause, published=self.trace.mark())

    def sample(self, label, before, cause, *, fresh=False, motion=False):
        count = sum(bool(m) for m in self.menu)
        view = self.case["views"][label] = dict(conn=self.conn[1], start=self.cursor, cause=cause,
                                           before=before, expected=count, fresh_chunk=fresh)
        # A missing lid is scored only after a healthy observation and a real
        # frame. Do not turn MCP failures or budget exhaustion into a red control.
        needs_event = count or (before and not fresh)
        if needs_event:
            event = self.trace.wait(cause + 1, self.conn[1], "block_event",
                                    lambda r: r["pos"] in self.cells and r["count"] == count,
                                    self.gate.remaining(limit=6))
            self.healthy()
            view["first_matching_event"] = event
            if motion and event:
                view["motion"] = []
                for tick in (1, 3):
                    self.viewer.call("minecraft_wait_ticks", {"ticks": 1 if tick == 1 else 2})
                    view["motion"].append(self.shot(f"{label}-motion-{tick}"))
        self.viewer.call("minecraft_wait_ticks", {"ticks": 16})  # Java interpolation, not a server ack
        view["players"] = self.menus()
        frame_start = view["frame_start"] = self.trace.mark()
        view["path"] = self.shot(label)
        view["after_frame"] = self.menus()
        if self.menu[0]:
            view["actor_menu"] = self.shot(label + "-menu", 0)
        end = view["end"] = self.trace.mark()
        rows = self.trace.since(self.cursor, self.conn[1], frame_start)
        during = self.trace.since(frame_start, self.conn[1], end)
        self.cursor = end
        ordered = _delivery(rows, self.cells, self.trace.block, before, count, cause, fresh=fresh)
        view["strict_wire_order"] = ordered
        if self.arm == "stock" and fresh:
            ordered, view["events_without_chunk"] = _stock_reentry(
                rows, self.cells, self.trace.block, before, count, cause)
        checks = {
            "event_by_deadline": not needs_event or event is not None,
            "chunk_then_counts": ordered,
            "stable_through_frame": not any(r["kind"] in ("forget_level_chunk", "level_chunk_with_light", "respawn")
                or (r["kind"] == "block_event" and r["pos"] in self.cells
                    and (r["action"], r["block"], r["count"]) != (1, self.trace.block, count)) for r in during),
        }
        view["halves"] = []
        with Image.open(view["path"]) as frame:
            patches = list(_patches(frame, len(self.cells)))
        if self.arm == "stock" and label in ("closed", "first_open", "two_open"):
            self.controls[self.key, label] = [image for _, image in patches]
        for j, (metrics, image) in enumerate(patches):
            view["halves"].append(metrics)
            checks[f"visible_{j}"] = _visible(metrics, count > 0)
            if not (self.arm == "stock" and label == "closed"):
                ref = "two_open" if self.menu[1] else "first_open"
                metrics["vs_stock"] = result = _difference(self.controls[self.key, "closed"][j],
                                                           self.controls[self.key, ref][j], image)
                checks[f"stock_{j}"] = result["state"] == ("open" if count else "closed")
        self.expect(label, checks)

    def flip(self, i, opened, label, *, motion=False):
        self.menus()
        before = sum(bool(m) for m in self.menu)
        cause = self.change(i, opened, label)
        self.sample(label, before, cause, motion=motion)

    def animation(self):
        # Check the gesture itself, not only the two settled endpoints. An
        # instant swap, duplicate PNGs or a static half are not motion evidence.
        views = self.case["views"]
        early = [path for name in ("first_open", "last_close") for path in views[name].get("motion", ())]
        moving = self.case["animation"] = []
        for j, half in enumerate(views["closed"]["halves"]):
            def patch(path):
                with Image.open(path) as frame:
                    return frame.crop(half["box"]).convert("RGB")
            a, b = (patch(views[k]["path"]) for k in ("closed", "first_open"))
            separation = _difference(a, b, b)["closed_distance"]
            samples = [_difference(a, b, patch(path)) for path in early]
            moving.append(dict(half=j, separation=separation, paths=early, samples=samples))
        self.expect("motion", {str(m["half"]): any(min(s["open_distance"], s["closed_distance"]) > .05 * m["separation"]
                                                   for s in m["samples"]) for m in moving})

    def late(self):
        self.leave(1, "late_observer")
        self.actor_only(True, "unseen_open")
        self.menus()
        login = self.connect(1)
        self.place(1, teleport=False)
        self.sample("late_login", 0, login, fresh=True)

    def range_trip(self, close_away):
        label = "back_closed" if close_away else "back_open"
        self.menus()
        start = self.trace.mark()
        self.command("teleport JMatrix01 360.5 144 165.5 30 13")
        self.loaded(self.viewer, (360, 143, 165))
        self.viewer.wait(lambda s: _ready(s, 1, FAR) and not s["screen"]["open"], label + "_away", timeout_seconds=30)
        _require(pair._read(self.viewer, (360, 143, 165))["block_id"] == LIME, "far pad not received")
        forget = self.wait_packet(start, 1, "forget_level_chunk", lambda _: True)
        held = self.trace.since(self.cursor, self.conn[1], forget["index"])
        self.expect(label + "_leaving", {"no_false_close": not any(r["kind"] == "block_event"
                    and r["pos"] in self.cells and r["count"] != 1 for r in held)})
        if close_away:
            self.actor_only(False, "closed_while_away")
        back = self.trace.mark()
        self.case.setdefault("trips", {})[label] = dict(start=start, forget=forget, returning=back, pos=FAR)
        self.place(1)
        self.cursor = forget["index"]
        self.sample(label, 1, back - 1, fresh=True)
        rows = self.trace.since(forget["index"], self.conn[1])
        self.expect(label + "_terrain", {"reentered": any(r["kind"] == "level_chunk_with_light" and r["index"] >= back
                                                        for r in rows),
                                        "absent_while_away": not any(r["kind"] == "level_chunk_with_light"
                                                                      and r["index"] < back for r in rows)})

    def bed_state(self, bed, occupied, label):
        def received(_state):
            nonlocal block
            block = pair._read(self.viewer, bed)
            return (block["block_id"] == "minecraft:red_bed" and block["properties"]["part"] == "head"
                    and block["properties"]["occupied"] == occupied)

        block = None
        self.viewer.wait(received, label, timeout_seconds=10)
        return block

    def sleep(self, opening):
        label = "woke_open" if opening else "woke_closed"
        bed = BEDS[self.kind]
        record = self.case.setdefault("sleep", {})[label] = dict(head=bed)
        self.menus()
        self.command("time set 18000")
        # BedRule consults the level's cached skyDarken, not the command's
        # clock value. Require a later world tick before the one bed click.
        night = self.clock()
        record["night_clock"] = self.wait_packet(self.trace.mark(), 1, "set_time",
                                                 lambda r: r["game_time"] > night["tick"])
        start = self.trace.mark()
        self.viewer.call("minecraft_use_item_on", dict(zip("xyz", bed)) | {"face": "up", "hand": "main_hand"})
        record["down"] = self.wait_packet(start, 1, "set_entity_data", lambda r: r["pose"] == 2)
        uses = [r for r in self.trace.since(start, self.conn[1]) if r["kind"] == "use_item_on"]
        _require(len(uses) == 1 and uses[0]["pos"] == bed and uses[0]["index"] < record["down"]["index"],
                 "no ordinary bed use before sleep")
        record["occupied"] = self.bed_state(bed, "true", label + "_occupied")
        record["sleep_frame"] = self.shot(label + "-sleeping")
        cause = self.change(0, opening, label)
        if opening:
            record["actor_menu"] = self.shot(label + "-menu-before-wake", 0)
        # Bound the action inside sleep by a fresh clock publication, including
        # when no lid packet arrives. A subsequent wake is not the action.
        first = self.wait_packet(cause + 1, 1, "set_time", lambda _: True)
        record["sleep_clock"] = self.wait_packet(first["index"] + 1, 1, "set_time",
                                                  lambda r: r["game_time"] > first["game_time"])
        wake = self.trace.mark()
        _require(not any(r["kind"] == "set_entity_data" and r["pose"] != 2
                         for r in self.trace.since(record["down"]["index"], self.conn[1])), "observer woke early")
        self.command("time set noon")
        record["up"] = self.wait_packet(wake, 1, "set_entity_data", lambda r: r["pose"] == 0)
        self.viewer.wait(lambda s: not s["screen"]["open"] and not s["overlay"]["open"] and s["player"]["on_ground"],
                         label + "_awake", timeout_seconds=20)
        record["free"] = self.bed_state(bed, "false", label + "_free")
        self.place(1)
        self.sample(label, int(not opening), cause)

    def lost(self, shared):
        label = "nonlast_eof" if shared else "last_eof"
        self.flip(0, True, label + "_open")
        if shared:
            self.flip(1, True, label + "_shared")
        self.menus()
        cause = self.leave(0, label, cut=True)
        self.sample(label, 2 if shared else 1, cause)
        if shared:
            self.flip(1, False, "survivor_closed")
        self.connect(0)
        self.place(0, teleport=False)
        self.menus()

    def clock(self):
        t = _game_time(self.command("time query gametime"))
        _require(t is not None, "no server game time")
        return dict(tick=t, ns=time.monotonic_ns())

    def play(self, kind, rate):
        self.kind, self.key = kind, f"{kind}-{rate}"
        self.case = self.report["cases"][self.key] = dict(views={}, frames={})
        self.cells = CHESTS[kind]
        self.slots = 36 + len(self.cells) * 27
        x = self.cells[0][0]
        self.positions = ((x - 1.5, 144, 168.5), (x + len(self.cells) / 2, 144, 165.75))
        for i in range(2):
            self.place(i)
        self.case["tick_query"] = self.command("tick query")
        self.case["start"] = start = self.clock()
        self.cursor = self.trace.mark()
        terrain = [r for r in self.trace.since(0, self.conn[1], self.cursor)
                   if r["kind"] in ("level_chunk_with_light", "forget_level_chunk", "respawn")]
        _require(terrain and terrain[-1]["kind"] == "level_chunk_with_light", "no initial observer terrain")
        self.case["observer_terrain"] = terrain[-1]
        # Establish a real closed image without requiring a spurious close on
        # initial terrain. No positive event may arrive during the control.
        self.sample("closed", 0, self.cursor - 1, fresh=False)
        self.flip(0, True, "first_open", motion=True)
        self.flip(1, True, "two_open")
        self.flip(1, False, "second_left_first")
        self.flip(0, False, "last_close", motion=True)
        self.animation()
        self.flip(0, True, "reverse_open")
        self.flip(1, True, "reverse_shared")
        self.flip(0, False, "first_left_first")
        self.flip(1, False, "observer_last_close")
        self.late()
        self.range_trip(False)
        self.range_trip(True)
        self.sleep(True)
        self.sleep(False)
        self.lost(True)
        self.lost(False)
        self.flip(0, True, "after_eof_open")
        self.flip(0, False, "after_eof_close")
        self.case["end"] = end = self.clock()
        delta = end["tick"] - start["tick"]
        measured = self.case["measured_tps"] = delta * 1e9 / (end["ns"] - start["ns"])
        _require(delta >= 20 and (1 <= measured < 9 if rate == 5 else 12 <= measured <= 23),
                 f"{self.arm} {self.key}: observed {measured} TPS in the actual action window")

    def run(self, scenario):
        self.setup(scenario)
        for rate in (20, 5):
            self.command(f"tick rate {rate}")
            for kind in CHESTS:
                self.play(kind, rate)
        self.healthy()
        _require(len(self.trace.sessions) == len(self.report["sessions"]), "unaccounted Java login")


def run(ctx, scenario):
    root = (ctx.artifact_dir / SCENARIO).resolve()
    gate = ProbeSteps(None, root, ctx.timeout_seconds or 1200, SCENARIO)
    gate.report.update(arms={}, scope=[
        "Two continuous vanilla Java 26.3 processes; declared reconnects only. No plugins or audio assertion.",
        "Opener counts are server block events versus real open menus, not introspection of private server state.",
        "Wire order is recorded before forwarding. PNGs are bracketed samples, not simultaneous front-buffer reads.",
        "Range means client forget and fresh terrain, not server eviction. Sleep is a received player pose plus an occupied bed."])
    controls = {}
    try:
        with gate:
            jar = resolve_jar("26.3", os.environ.get("KRASNOKAMEN_ORACLE_JAR")).resolve()
            reports = pair.vanilla_content() / "reports"
            trace = Trace(reports)
            with pair.launch(ctx, scenario, gate, receive=trace.receive, send=trace.send, required_tools=TOOLS,
                             proxy_type=CutProxy, connect_on_start=False) as (server, players, group, proxy):
                with jar.open("rb") as stream:
                    ctx.client_evidence["inputs"]["stock_server"] = dict(path=str(jar),
                        sha256=hashlib.file_digest(stream, "sha256").hexdigest())
                stock_root = root / "stock"
                stock_root.mkdir()
                oracle = VanillaMatrixServer(stock_root / "server", seed=scenario["seed"], jar=jar,
                    java=resolve_java(), use_mem_run=False, timeout=20,
                    properties={"view-distance": str(scenario["server_view_distance"]), "max-players": "2",
                                "white-list": "false", "difficulty": "peaceful",
                                "generator-settings": json.dumps({"biome": "minecraft:plains", "features": False,
                                    "layers": [{"height": 208, "block": "minecraft:stone"}], "lakes": False,
                                    "structure_overrides": []})})
                ctx.logs.append(str(oracle.log_path))
                stock_trace = Trace(reports)
                with oracle, closing(CutProxy(oracle.port, stock_root, stock_trace.receive, stock_trace.send)) as tap:
                    stock = Scene(gate, oracle, players, tap, stock_trace, "stock", controls)
                    for command in ("gamerule minecraft:spawn_mobs false", "time set noon",
                                    "gamerule minecraft:advance_time false", "weather clear",
                                    "setworldspawn 168 144 165"):
                        stock.command(command)
                    stock.run(scenario)
                    for p in players:
                        p.call("minecraft_disconnect")
                        p.wait(lambda s: not s["in_play"], "left_stock", outside_play=True, timeout_seconds=20)
                _require(not tap.errors and oracle.process.returncode == 0, "stock trace or shutdown failed")
                Scene(gate, server, players, proxy, trace, "solaris", controls).run(scenario)
            stock_cases, cases = (gate.report["arms"][arm]["cases"] for arm in ("stock", "solaris"))
            expected = {f"{kind}-{rate}" for kind in CHESTS for rate in (20, 5)}
            _require(stock_cases.keys() == cases.keys() == expected, "incomplete rate/chest matrix")
            outcomes = gate.report["outcomes"] = {
                key: case["views"].keys() == stock_cases[key]["views"].keys()
                     and bool(case["checks"]) and all(all(checks.values()) for checks in case["checks"].values())
                for key, case in cases.items()}
            gate.check(PROVING_ASSERTION, all(outcomes.values()))
    except Exception as error:
        ctx.failure_scenario = {"scenario": gate.report, "error": str(error)}
        raise
    return {"scenario": gate.report, "screenshots": gate.report["screenshots"], "seed": scenario["seed"],
            "client_evidence": ctx.client_evidence}
