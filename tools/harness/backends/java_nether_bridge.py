"""Physical Nether bridging: one backlogged Java stream versus ACK-fenced clicks.

One proxy read corresponds to one unmodified sendall, not a server tick. Only
server-side instrumentation can identify the simulation's input batch.
"""
from __future__ import annotations

from contextlib import closing, contextmanager
import json
import math
import os
from pathlib import Path
import re
import struct
from threading import Event
import time

from .. import runtime, wire
from . import scene_shot
from .java_sprint_swim import _held, _java_keys
from .light_wire import LightWireProxy, Reader
from .native_craft_drag import Pointer
from .probe_steps import ObservationDeadlineExpired, ProbeSteps, item_count
from .settlement_quickwins_console import ConsoleFixtures

NETHER = "minecraft:the_nether"
ROCK = "minecraft:netherrack"
AIR = "minecraft:air"
LANES = (6, 10)
SUPPORTS = (15, 16, 17)
REFUSAL = (16, 96, 10)
TRACKED = {wire.pack_block_position(pos): pos for pos in
           [(x, 95, z) for z in LANES for x in (14, *SUPPORTS)] + [REFUSAL]}
PROVING_ASSERTION = "bridge_all_supports_before_first_covering_ack"


class _BridgeProxy(LightWireProxy):
    def __init__(self, port, artifact, reports):
        play = json.loads((reports / "packets.json").read_bytes())["play"]
        blocks = json.loads((reports / "blocks.json").read_bytes())
        self.states = {name: blocks[name]["states"][0]["id"] for name in (AIR, ROCK)}
        self.arm, self.held, self.release = Event(), Event(), Event()
        self.read_id = 0
        self.client_tick = 0
        self.clientbound = {play["clientbound"]["minecraft:" + name]["protocol_id"]: name for name in (
            "block_update", "section_blocks_update", "block_changed_ack", "player_position", "respawn")}
        self.serverbound = {play["serverbound"]["minecraft:" + name]["protocol_id"]: name for name in (
            "use_item_on", "client_tick_end", "player_input", "move_player_pos", "move_player_pos_rot",
            "move_player_rot", "move_player_status_only")}
        super().__init__(port, artifact, self._receive, self._send, decode_light=False)

    def _frames(self, buffer, wire, phase, compressed, *, serverbound=False):
        if serverbound:
            self.read_id += 1
        result = super()._frames(buffer, wire, phase, compressed, serverbound=serverbound)
        # Stop *before* the first click, between complete frames, outside the
        # observer lock. The Java game loop continues, enqueuing its own bytes.
        if serverbound and phase == "play" and not buffer and self.arm.is_set():
            self.arm.clear()
            self.held.set()
            if not self.release.wait(15):
                raise TimeoutError("bridge transport hold exceeded 15s")
        return result

    @contextmanager
    def backlog(self, probe):
        self.held.clear()
        self.release.clear()
        self.arm.set()
        try:
            if not self.held.wait(probe.remaining(limit=5)):
                raise TimeoutError("no Java input boundary for bridge transport hold")
            yield
        finally:
            self.arm.clear()
            self.release.set()

    def _receive(self, conn, phase, ident, raw):
        if phase != "play" or (kind := self.clientbound.get(ident)) is None:
            return
        cur = Reader(raw)
        if kind == "section_blocks_update":
            for pos, state in wire.decode_section_blocks(raw).items():
                if pos in TRACKED.values():
                    conn.events.append({"packet": kind, "pos": pos, "state": state})
            return
        event = {"packet": kind}
        if kind == "block_update":
            pos = TRACKED.get(cur.take(8))
            if pos is None:
                return
            event.update(pos=pos, state=cur.varint())
        elif kind == "block_changed_ack":
            event["sequence"] = cur.varint()
        conn.events.append(event | {"raw": raw.hex()})

    def _send(self, conn, phase, ident, raw):
        if phase != "play" or (kind := self.serverbound.get(ident)) is None:
            return
        if kind == "client_tick_end":
            self.client_tick += 1
            return
        event = {"packet": kind, "read": self.read_id, "tick": self.client_tick, "raw": raw.hex()}
        if kind == "use_item_on":
            cur = Reader(raw)
            event.update(hand=cur.varint(), clicked=TRACKED.get(cur.take(8)), face=cur.varint(),
                         hit=struct.unpack(">fff", cur.take(12)), inside=cur.take(1)[0],
                         border=cur.take(1)[0], sequence=cur.varint())
            if cur.offset != len(raw):
                raise ValueError("trailing Java UseItemOn data")
        elif kind == "player_input":
            event["forward"] = bool(raw[0] & 1)
        else:
            event["ground"] = bool(raw[-1] & 1)
            if kind in ("move_player_pos", "move_player_pos_rot"):
                event["position"] = struct.unpack_from(">ddd", raw)
        conn.events.append(event)

    def since(self, mark):
        if self.errors:
            raise RuntimeError(f"bridge wire failed: {self.errors}")
        return self.query(lambda conn: conn.events[mark:])


def start_proxy(port, artifact):
    content = Path(os.environ.get("KRASNOKAMEN_SERVER_VANILLA_DATA_DIR", runtime.REPO_ROOT / "data/vanilla"))
    if (os.environ.get("KRASNOKAMEN_JAVA_VERSION") != "26.3" or
            json.loads((content / "version.json").read_bytes())["id"] != "26.3"):
        raise ValueError("java-nether-bridge requires Java and server content 26.3")
    return _BridgeProxy(port, artifact, content / "reports")


def _ordered(events, targets, state):
    """The first ACK covering each use must follow its own destination update."""
    uses = [(i, row["sequence"]) for i, row in enumerate(events) if row["packet"] == "use_item_on"]
    if len(uses) != len(targets):
        return False
    for (start, seq), pos in zip(uses, targets):
        ack = next((i for i, row in enumerate(events)
                    if row["packet"] == "block_changed_ack" and row["sequence"] >= seq), None)
        if ack is None or ack <= start:
            return False
        updates = [row["state"] for row in events[start + 1:ack] if row.get("pos") == pos]
        if not updates or updates[-1] != state:
            return False
    return True


def _backlogged(events):
    uses = [e for e in events if e["packet"] == "use_item_on"]
    if len(uses) != 3 or len({e["read"] for e in uses}) != 1:
        return False
    return any("position" in e and 17 <= e["position"][0] < 17.7 and e["ground"]
               and e["read"] == uses[-1]["read"] and e["tick"] > uses[-1]["tick"] for e in events)


def _crossed(events, z):
    if any(row["packet"] in ("player_position", "respawn") or row.get("ground") is False for row in events):
        return False
    if not any(row.get("forward") for row in events):
        return False
    reached = []
    for row in events:
        if "position" not in row:
            continue
        x, y, actual_z = row["position"]
        if y != 96 or abs(actual_z - z - .5) > .05:
            return False
        # The entire footprint must pass over D, C and B, not just touch an edge.
        if math.floor(x) in SUPPORTS and .299 <= x % 1 <= .701:
            if not reached or reached[-1] != math.floor(x):
                reached.append(math.floor(x))
    return reached == [17, 16, 15]


def _ready(state, x, z):
    p = state["player"]
    return (state["dimension"] == NETHER and not state["screen"]["open"] and not state["overlay"]["open"]
            and p["on_ground"] and p["health"] == 20 and not p["in_water"] and p["y"] == 96
            and abs(p["x"] - x) < .05 and abs(p["z"] - z - .5) < .05)


def _carrying(state, count):
    return (state["player"]["selected_hotbar_slot"] == 0 and state["selected_item"]["item_id"] == ROCK
            and state["selected_item"]["count"] == count and item_count(state, ROCK) == count)


class _Scene:
    def __init__(self, probe: ProbeSteps, artifact, pointer, key):
        self.probe, self.artifact, self.pointer, self.key = probe, artifact, pointer, key
        self.proxy = probe.client.scene_proxy
        self.console = ConsoleFixtures(artifact, probe.observe()["player"]["name"])
        probe.report.update(console=[], cases={}, states=self.proxy.states,
                            scope="Proxy receive groups are not server input batches; ticks on wire are Java ticks.")

    def command(self, text):
        lines = self.console.run(text, timeout=self.probe.remaining(limit=15))
        self.probe.report["console"].append({"command": text, "reply": lines})
        return "\n".join(lines)

    def data(self, field, actor="@s"):
        reply = self.command(f"execute in {NETHER} run data get entity {actor} {field}")
        match = re.search(r"has the following entity data: ([^\r\n]+)", reply)
        if not match:
            raise RuntimeError(f"missing authoritative {actor}.{field}: {reply}")
        return match[1].strip()

    def tick(self):
        reply = self.command(f"execute in {NETHER} run time query gametime")
        match = re.search(r"The time is (\d+)", reply)
        if not match:
            raise RuntimeError(f"missing authoritative game time: {reply}")
        return int(match[1])

    def fence(self, label):
        # A freshly received system message drains ordered block/ACK traffic;
        # neither proxy parsing nor a locally predicted stack is client receipt.
        marker = f"bridge-{label}-{time.monotonic_ns()}"
        self.console.send("say " + marker)
        return self.probe.wait(lambda s: any(marker in line for line in s["recent_chat"]),
                               label + "_received_fence", timeout_seconds=10)

    def block(self, pos):
        return self.probe.call("minecraft_read_block", dict(zip("xyz", pos)))

    def authority(self, pos, block):
        reply = self.command(f"execute at @s if block {' '.join(map(str, pos))} {block}")
        return "Test passed" in reply

    def custody(self, label, count, x, z, *, refusal=None):
        state = self.fence(label)
        pos = [float(part.rstrip("dD")) for part in self.data("Pos").strip("[]").split(",")]
        stack = self.data("Inventory")
        mode = self.data("playerGameType")
        self.probe.report.setdefault("custody", {})[label] = {
            "server_position": pos, "inventory": stack, "mode": mode,
            "java_player": state["player"], "java_inventory": state["inventory"]}
        if refusal is not None:
            # Preserve all outcomes even if the server placed into the cow,
            # rather than misclassifying that as just a missing air repair.
            refusal.update(server_air=self.authority(REFUSAL, AIR), server_rock=self.authority(REFUSAL, ROCK),
                           java_block=self.block(REFUSAL), received_occupant=self.occupant())
            self.probe.check("occupied_placement_refused", refusal["server_air"] and not refusal["server_rock"])
            self.probe.check("occupied_placement_repaired_before_ack", refusal["repair_before_ack"])
            self.probe.check("occupied_cell_reconciled", refusal["java_block"]["block_id"] == AIR)
            self.probe.check("received_cow_still_occupies_refused_cell", len(refusal["received_occupant"]) == 1)
        self.probe.check(label + "_supported_survival", mode == "0" and _ready(state, x, z)
                         and math.dist(pos, [state["player"][a] for a in "xyz"]) < .05)
        self.probe.check(label + "_matching_stack", _carrying(state, count) and bool(re.fullmatch(
            rf'\[\s*\{{\s*Slot:\s*0b,\s*count:\s*{count},\s*id:\s*"minecraft:netherrack"\s*\}}\s*\]', stack)))

    def setup(self, steps):
        for step in steps:
            if "cmd" in step:
                self.probe.report["fixture_commands"].append(step["cmd"])
                self.command(step["cmd"])
            elif "wait_play" in step:
                self.probe.wait(lambda s: s["dimension"] == NETHER and not s["screen"]["open"]
                                and not s["overlay"]["open"], "nether_play", wait_for_play=True, timeout_seconds=45)
                for x in (14, 18):
                    self.probe.call("minecraft_wait_for_loaded_block", {
                        "x": x, "y": 95, "z": 6, "timeout_seconds": self.probe.remaining(limit=30)})
            else:
                raise ValueError(f"unsupported bridge setup: {step}")
        self.probe.call("minecraft_set_hotbar_slot", {"slot": 0})

    def click(self, row, pos, face, count):
        target = dict(zip("xyz", pos)) | {"face": face}
        self.probe.call("minecraft_look_at_block", target)
        # No incoming network events while backlogged. Advance the actual Java
        # pick and input ticks, then read their effects instead of assuming them.
        self.probe.call("minecraft_wait_ticks", {"ticks": 2})
        state = self.probe.observe()
        hit = state["target"]
        if (hit.get("type") != "block" or hit.get("block_id") != ROCK or
                not all(hit[k] == v for k, v in target.items()) or not _carrying(state, count)
                or state["screen"]["open"] or state["overlay"]["open"]):
            raise RuntimeError(f"bridge input not ready: wanted {target}, got {hit}, held {state['selected_item']}")
        row.setdefault("physical_clicks", []).append(hit)
        self.pointer.button(True, 3)
        self.pointer.button(False, 3)
        self.probe.call("minecraft_wait_ticks", {"ticks": 2})

    def prediction(self, row, pos, count):
        cell, state = self.block(pos), self.probe.observe()
        row.setdefault("before_release", []).append({"block": cell, "held": state["selected_item"]})
        if cell["block_id"] != ROCK or not _carrying(state, count):
            raise RuntimeError(f"Java did not predict {pos} and consume one netherrack before transport release")

    def verdict(self, row, mark, targets, name, *, burst=False, refused=False):
        def acknowledged(_state):
            events = self.proxy.since(mark)
            uses = [e for e in events if e["packet"] == "use_item_on"]
            return len(uses) >= len(targets) and any(e["packet"] == "block_changed_ack"
                and e["sequence"] >= uses[-1]["sequence"] for e in events)

        try:
            self.probe.wait(acknowledged, name + "_ack", record=False, timeout_seconds=6)
            complete = True
        except ObservationDeadlineExpired:
            self.probe.observe()
            complete = False
        events = row["wire"] = self.proxy.since(mark)
        uses = [e for e in events if e["packet"] == "use_item_on"]
        expected = [(x, y - 1, z) if refused else (x - 1, y, z) for x, y, z in targets]
        if ([e["clicked"] for e in uses] != expected or any(e["hand"] != 0 or e["face"] != (1 if refused else 5)
                or e["inside"] or e["border"] for e in uses) or
                any(a["sequence"] >= b["sequence"] for a, b in zip(uses, uses[1:]))):
            raise RuntimeError(f"did not observe the physical main-hand use sequence: {uses}")
        if burst and not _backlogged(events):
            raise RuntimeError("the three uses and first step were not observed in a single proxy read")
        ordered = complete and _ordered(events, targets, self.proxy.states[AIR if refused else ROCK])
        if refused:
            row["repair_before_ack"] = ordered
        else:
            self.probe.check(name, ordered)

    def lane(self, z, count, *, burst):
        label = "backlogged" if burst else "separate"
        row = self.probe.report["cases"][label] = {"z": z}
        if not burst:
            self.command(f"execute in {NETHER} run tp @s 18.5 96 {z + .5} 90 31")
        self.probe.wait(lambda s: _ready(s, 18.5, z) and _carrying(s, count), label + "_ready", timeout_seconds=15)
        self.custody(label + "_before", count, 18.5, z)
        targets = [(x, 95, z) for x in SUPPORTS]
        self.probe.check(label + "_empty_span_over_lava",
            self.block((14, 95, z))["block_id"] == ROCK and self.block((18, 95, z))["block_id"] == "minecraft:stone"
            and all(self.block((x, 93, z))["fluid"]["fluid_id"] == "minecraft:lava"
                    and all(self.block((x, y, z))["block_id"] == AIR for y in range(94, 98)) for x in SUPPORTS))
        mark = self.proxy.query(lambda conn: len(conn.events))
        if burst:
            with self.proxy.backlog(self.probe):
                for i, pos in enumerate(targets):
                    self.click(row, (pos[0] - 1, 95, z), "east", count - i)
                    self.prediction(row, pos, count - i - 1)
                with _held(self.key, "w"):
                    self.probe.call("minecraft_wait_ticks", {"ticks": 7})
                step = row["predicted_step"] = self.probe.observe()["player"]
                if not (17 <= step["x"] < 17.7 and step["y"] == 96 and step["on_ground"]):
                    raise RuntimeError(f"missing predicted step onto D before release: {step}")
            self.verdict(row, mark, targets, PROVING_ASSERTION, burst=True)
        else:
            windows = row["server_tick_windows"] = []
            for i, pos in enumerate(targets):
                start = self.tick()
                self.click(row, (pos[0] - 1, 95, z), "east", count - i)
                self.verdict(row, mark, targets[:i + 1], f"separate_{i}_support_before_ack")
                windows.append([start, self.tick()])
                self.custody(f"separate_{i}", count - i - 1, 18.5, z)
            self.probe.check("disjoint_authoritative_tick_windows", all(start <= end for start, end in windows)
                             and all(a[1] < b[0] for a, b in zip(windows, windows[1:])))
        # The pre-built two-high stop above A arrests ordinary walking on B.
        with _held(self.key, "w"):
            self.probe.call("minecraft_wait_ticks", {"ticks": 21})
        self.custody(label + "_after", count - 3, 15.3, z)
        self.probe.check(label + "_three_server_and_java_supports", all(
            self.authority(pos, ROCK) and self.block(pos)["block_id"] == ROCK for pos in targets))
        row["wire"] = self.proxy.since(mark)
        self.probe.check(label + "_continuous_grounded_crossing", _crossed(row["wire"], z))
        self.probe.call("minecraft_look", {"yaw_deg": -90, "pitch_deg": 36})
        return scene_shot.capture_java(self.probe, self.artifact, label + "-bridge")

    def occupant(self):
        entities = self.probe.call("minecraft_list_entities", {"radius": 8, "limit": 32})
        if entities["truncated"]:
            raise RuntimeError("bridge collision observation truncated")
        return [e for e in entities["entities"] if e["entity_type"] == "minecraft:cow"
                and math.dist([e[k] for k in "xyz"], (16.5, 96, 10.5)) < .05]

    def refusal(self):
        row = self.probe.report["cases"]["occupied"] = {}
        self.probe.check("refusal_cell_initially_air", self.authority(REFUSAL, AIR) and self.block(REFUSAL)["is_air"])
        mark = self.proxy.query(lambda conn: len(conn.events))
        # The server sees a newly occupied cell, Java has not received the cow
        # yet. Neither side is given the expected block or inventory correction.
        with self.proxy.backlog(self.probe):
            self.command('execute in minecraft:the_nether run summon minecraft:cow 16.5 96 10.5 '
                         '{NoAI:1b,PersistenceRequired:1b,Tags:["BridgeOccupant"]}')
            actor = "@e[type=minecraft:cow,tag=BridgeOccupant,limit=1]"
            row["occupant"] = self.data("Pos", actor)
            pos = [float(s.rstrip("dD")) for s in row["occupant"].strip("[]").split(",")]
            self.probe.check("refusal_cell_occupied_on_server", math.dist(pos, (16.5, 96, 10.5)) < .01)
            self.probe.check("occupant_not_yet_received", not self.occupant())
            self.click(row, (16, 95, 10), "up", 2)
            self.prediction(row, REFUSAL, 1)
        self.verdict(row, mark, [REFUSAL], "occupied_placement", refused=True)
        self.custody("refused", 2, 15.3, 10, refusal=row)
        return scene_shot.capture_java(self.probe, self.artifact, "refusal-reconciled")


def execute(probe, artifact, steps, client):
    key = _java_keys(probe.client.p4_window["display"])
    with closing(Pointer(probe.client.p4_window)) as pointer:
        scene = _Scene(probe, artifact, pointer, key)
        scene.setup(steps)
        shots = [scene.lane(LANES[0], 8, burst=True), scene.lane(LANES[1], 5, burst=False), scene.refusal()]
        probe.check("single_uninterrupted_java_connection", not scene.proxy.errors and
                    scene.proxy.query(lambda _: sum(conn.played for conn in scene.proxy.connections) == 1))
        return shots
