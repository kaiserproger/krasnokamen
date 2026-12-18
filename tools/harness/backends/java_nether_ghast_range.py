"""Java 26.3 / stock vs Core: a Nether ghast's target evidence is not its shot range.

Real, non-op Survival player on both localhost arms. Console builds the
fixture and reads authority; only Java movement can withdraw the bait after
launch. This is not a natural-spawn or portal-entry scenario.
"""
from __future__ import annotations

import hashlib
import json
import math
import os
import re
import struct
import time
from contextlib import ExitStack
from pathlib import Path
from threading import Lock
from uuid import UUID

from .. import runtime
from ..java_clients import client_group
from ..profiles import _server_binary
from ..protocol_entities import _Cursor, _skip_metadata_value
from ..quirk_parity.player import VanillaMatrixServer
from ..quirk_parity.vanilla import resolve_jar, resolve_java
from .gameplay import require_tools
from .java_join_actions import ENTITY_MOVES, MOVES, _fields
from .java_p5 import capture
from .light_wire import LightWireProxy, Reader
from .probe_steps import ProbeSteps
from .protocol_lifecycle import ProtocolServer, reserve_matrix_port

SCENARIO = "java-nether-ghast-range"
PROVING_ASSERTION = "java_nether_ghast_range_matches_stock"
NETHER = "minecraft:the_nether"
PLAYER = "JMatrix00"
GHAST, FIREBALL = "minecraft:ghast", "minecraft:fireball"
SPAWN = (168.5, 192., 168.5)
NEAR = (215.5, 192., 168.5)
FAR = (408.5, 192., 168.5)  # Same sub-chunk offset, 15 chunks east of SPAWN.
SIM_DISTANCE = 5
FORCED_CORRIDOR = "144 112 479 223"
SIGHT_WINDOW = 120
FLIGHT_WINDOW = 230
TRAVEL_15_CHUNKS = 240
TICK = re.compile(r"The (?:game )?time is (\d+)")
ENTITY = re.compile(r"has the following entity data: (\{[^\r\n]+\})")
TOOLS = {"minecraft_observe", "minecraft_wait_for_state_change", "minecraft_wait_for_play",
         "minecraft_wait_for_loaded_block", "minecraft_read_block", "minecraft_list_entities", "minecraft_wait_ticks",
         "minecraft_press_inputs", "minecraft_screenshot"}


def _xyz(row):
    return tuple(float(row[k]) for k in "xyz")


def _vec(data, field, size):
    match = re.search(rf'(?<![\w:])"?{field}"?:\s*\[([^\]]+)\]', data)
    if not match:
        raise RuntimeError(f"{SCENARIO}: missing entity field {field}: {data}")
    value = tuple(float(part.strip().rstrip("dDfF")) for part in match[1].split(","))
    if len(value) != size or not all(map(math.isfinite, value)):
        raise RuntimeError(f"{SCENARIO}: invalid entity field {field}: {data}")
    return value


def _uuid(data, field):
    match = re.search(rf'(?<![\w:])"?{field}"?:\s*\[I;([^\]]+)\]', data)
    return str(UUID(bytes=struct.pack(">4i", *map(int, match[1].split(","))))) if match else None


def _angle_away(pos, player, yaw):
    x, _, z = pos
    px, _, pz = player
    bearing = math.degrees(math.atan2(x - px, pz - z))
    return abs(math.remainder(yaw - bearing, 360))


def _horizontal(a, b):
    return math.hypot(a[0] - b[0], a[2] - b[2])


def _chunk(pos):
    return (math.floor(pos[0]) // 16, math.floor(pos[2]) // 16)


class Witness:
    """Passive Java connection. AddEntity is first delivery, not server birth time."""

    def __init__(self, content):
        reports = json.loads((content / "reports/packets.json").read_bytes())["play"]
        registry = json.loads((content / "reports/registries.json").read_bytes())
        entities = registry["minecraft:entity_type"]["entries"]
        self.kinds = {entities[kind]["protocol_id"]: kind for kind in (GHAST, FIREBALL)}
        self.ids = {side: {reports[side][f"minecraft:{name}"]["protocol_id"]: name
                           for name in names}
                    for side, names in (
                        ("clientbound", ENTITY_MOVES | {"add_entity", "remove_entities", "set_entity_data",
                                                        "rotate_head", "player_position", "respawn"}),
                        ("serverbound", MOVES | {"player_input"}),
                    )}
        self.lock = Lock()
        self.rows = []
        self.tracked = {}

    def mark(self):
        with self.lock:
            return len(self.rows)

    def since(self, mark):
        with self.lock:
            return self.rows[mark:]

    def observe(self, side):
        def packet(_connection, phase, ident, raw):
            name = self.ids[side].get(ident) if phase == "play" else None
            if name is None:
                return
            row = {"packet": name, "ns": time.monotonic_ns()}
            if name == "add_entity":
                cur = Reader(raw)
                entity, uid, kind = cur.varint(), str(UUID(bytes=cur.take(16))), cur.varint()
                if kind not in self.kinds:
                    return
                row.update(entity=entity, uuid=uid, kind=self.kinds[kind], pos=struct.unpack(">ddd", cur.take(24)))
                self.tracked[entity] = row["kind"]
            elif name == "remove_entities":
                ids = [entity for entity in _fields(name, raw)["removed"] if self.tracked.pop(entity, None)]
                if not ids:
                    return
                row["removed"] = ids
            elif name in ENTITY_MOVES | {"set_entity_data", "rotate_head"}:
                cur = _Cursor(raw)
                entity = cur.varint()
                if entity not in self.tracked:
                    return
                row["entity"] = entity
                if name == "set_entity_data":
                    if self.tracked[entity] != GHAST:
                        return
                    while (index := cur.u8()) != 255:
                        serializer = cur.varint()
                        if index == 16 and serializer == 8:
                            row["charging"] = cur.boolean()
                        else:
                            _skip_metadata_value(cur, serializer)
                    cur.end()
                    if "charging" not in row:
                        return
                elif name == "rotate_head":
                    row["head_yaw"] = cur.u8() * 360. / 256.
                    cur.end()
                else:
                    row.update(_fields(name, raw))
            else:
                row.update(_fields(name, raw))
            with self.lock:
                self.rows.append(row)
        return packet


class Range:
    def __init__(self, probe, server, witness):
        self.probe, self.server, self.witness = probe, server, witness
        self.console = probe.report["console"] = []

    def command(self, text, *, fixture=False):
        self.probe.remaining()
        if fixture:
            self.probe.report["fixture_commands"].append(text)
        reply = self.server.command(text)
        self.console.append([text, reply])
        return reply

    def world(self, text, *, fixture=False):
        return self.command(f"execute in {NETHER} run {text}", fixture=fixture)

    def tick(self):
        reply = self.world("time query gametime")
        if not (match := TICK.search(reply)):
            raise RuntimeError(f"{SCENARIO}: no server game_time: {reply}")
        return int(match[1])

    def entity(self, selector):
        reply = self.world(f"data get entity {selector}")
        if match := ENTITY.search(reply):
            data = match[1]
            uid = _uuid(data, "UUID")
            if uid is None:
                raise RuntimeError(f"{SCENARIO}: no UUID for {selector}: {reply}")
            return dict(uuid=uid, pos=_vec(data, "Pos", 3), motion=_vec(data, "Motion", 3),
                        yaw=_vec(data, "Rotation", 2)[0], owner=_uuid(data, "Owner"))
        if "No entity was found" in reply:
            return None
        raise RuntimeError(f"{SCENARIO}: cannot query {selector}: {reply}")

    @staticmethod
    def selector(kind):
        # Distance explicitly scopes the stock selector to the command's world.
        return f"@e[type={kind},x=168,y=192,z=168,distance=..550,sort=nearest,limit=1]"

    def local(self):
        state = self.probe.observe()
        player = state["player"]
        if (state["dimension"] != NETHER or player["game_mode"] != "survival"
                or state["screen"]["open"] or state["overlay"]["open"]):
            raise RuntimeError(f"{SCENARIO}: Java witness not in Nether Survival Play: {state['dimension']}")
        return {"dimension": state["dimension"], "uuid": player["entity_uuid"], "pos": _xyz(player),
                "ground": player["on_ground"], "game_mode": player["game_mode"]}

    def setup(self, steps):
        for step in steps:
            text = step["cmd"]
            if text.startswith(f"execute in {NETHER} run fill "):
                x, y, z, x1, _, z1 = text.split()[5:11]
                # Every chunk intersected by the floor fill, including interior chunks.
                for cx in range(int(x) // 16, int(x1) // 16 + 1):
                    for cz in range(int(z) // 16, int(z1) // 16 + 1):
                        self.probe.wait(lambda _: TICK.search(self.world(
                            f"execute if block {cx * 16} 220 {cz * 16} minecraft:air run time query gametime"
                        )) is not None, f"nether_fixture_resident_{cx}_{cz}", timeout_seconds=30, record=False)
            reply = self.command(text, fixture=True)
            if " run fill " in text and "Successfully filled" not in reply:
                raise RuntimeError(f"{SCENARIO}: Nether pad fill refused: {text}: {reply}")

    def place(self, xyz):
        self.world(f"tp {PLAYER} {' '.join(map(str, xyz))} 90 0", fixture=True)
        if self.probe.observe(outside_play=True).get("player", {}).get("game_mode") != "survival":
            # The unbuilt stock overworld is void. Do not carry a long fall
            # through the first level change and die on the observation pad.
            self.probe.wait(lambda s: s["dimension"] == NETHER and math.dist(_xyz(s["player"]), xyz) < .1,
                            "nether_pad_arrival", wait_for_play=True, timeout_seconds=30)
            self.command(f"gamemode survival {PLAYER}", fixture=True)
        self.probe.wait(lambda state: state["dimension"] == NETHER
                        and state["player"]["game_mode"] == "survival"
                        and state["player"]["health"] > 0 and state["player"]["on_ground"]
                        and math.dist(_xyz(state["player"]), xyz) < .1
                        and not state["screen"]["open"] and not state["overlay"]["open"],
                        "nether_survival_on_pad", wait_for_play=True, timeout_seconds=35, record=False)
        x, y, z = (math.floor(v) for v in xyz)
        block = {"x": x, "y": y - 1, "z": z}
        self.probe.call("minecraft_wait_for_loaded_block", block | {"timeout_seconds": self.probe.remaining(limit=10)})
        if self.probe.call("minecraft_read_block", block)["block_id"] != "minecraft:netherrack":
            raise RuntimeError(f"{SCENARIO}: support not received at {block}")
        witness = self.local()
        authority = self.entity(f"@a[name={PLAYER},x={x},y={y},z={z},distance=..8,limit=1]")
        if authority is None or authority["uuid"] != witness["uuid"] or math.dist(authority["pos"], xyz) >= .1:
            raise RuntimeError(f"{SCENARIO}: scoped Nether server player does not match Java: {authority}, {witness}")
        return witness

    def sample(self, player, *, ghast=None, shot=None, scan=False):
        start = self.tick()
        mob = self.entity(ghast) if ghast else None
        projectile = self.entity(shot) if shot else self.entity(self.selector(FIREBALL)) if scan else None
        actor = self.entity(f"@a[name={PLAYER},x=168,y=192,z=168,distance=..550,limit=1]")
        finish = self.tick()
        if actor is None or actor["uuid"] != player:
            raise RuntimeError(f"{SCENARIO}: lost the Nether bait player's authority")
        return {"game_time": [start, finish], "ghast": mob, "shot": projectile, "player": actor}

    def java_entities(self):
        snapshot = self.probe.call("minecraft_list_entities", {"radius": 96, "limit": 64})
        if snapshot.get("truncated") is not False:
            raise RuntimeError(f"{SCENARIO}: incomplete Java entity snapshot")
        return {"game_time": snapshot["game_time"], "entities": [row for row in snapshot["entities"]
            if row.get("local_player") or row.get("entity_type") in (GHAST, FIREBALL)]}

    def trial(self, row, name, bait, *, withdraw=False):
        actor = self.place(bait)
        row.update(nether_player=actor, bait=bait, samples=[], java=[])
        self.world(f"kill {self.selector(GHAST).replace(',limit=1', '')}", fixture=True)
        self.world(f"kill {self.selector(FIREBALL).replace(',limit=1', '')}", fixture=True)
        if self.entity(self.selector(GHAST)) or self.entity(self.selector(FIREBALL)):
            raise RuntimeError(f"{SCENARIO}: previous trial entities in {name}")
        start = self.tick()
        mark = row["wire_from"] = self.witness.mark()
        self.world(f"summon {GHAST} {' '.join(map(str, SPAWN))} "
                   "{PersistenceRequired:1b,Rotation:[90.0f,0.0f]}", fixture=True)
        mob = self.entity(self.selector(GHAST))
        if mob is None:
            raise RuntimeError(f"{SCENARIO}: no summoned Nether ghast in {name}")
        row["ghast"] = mob
        while True:
            self.probe.call("minecraft_wait_ticks", {"ticks": 4})
            frame = self.sample(actor["uuid"], ghast=mob["uuid"], scan=True)
            row["samples"].append(frame)
            packets = self.witness.since(mark)
            launch = next((event for event in packets if event.get("kind") == FIREBALL), None)
            if launch or (name == "far" and frame["shot"]) or frame["game_time"][1] - start >= SIGHT_WINDOW:
                break
            if name != "far":
                row["java"].append(self.java_entities())
        row["wire_launch"] = launch
        row["wire_through_launch"] = mark + len(packets)
        row["sight_elapsed"] = frame["game_time"][1] - start
        row["first_authoritative_launch_frame"] = next((f for f in row["samples"] if f["shot"]
            and (launch is None or f["shot"]["uuid"] == launch["uuid"])), None)
        auth = row["first_authoritative_launch_frame"]
        if launch and auth is None:
            auth = self.sample(actor["uuid"], shot=launch["uuid"])
            row["first_authoritative_launch_frame"] = auth
        row["auth_launch"] = auth["shot"] if auth else None
        if not withdraw or launch is None:
            row["java"].append(self.java_entities())
            if name == "near":
                capture(self.probe, self.probe.report["id"] + "-first-launch")
                if launch is not None:
                    # The sight window ends at launch. Step off the line before
                    # the independent rise observation: a direct hit can knock
                    # the witness over the edge of the three-block-wide pad.
                    self.probe.call("minecraft_press_inputs", {"keys": ["left"], "ticks": 45})
                    tail = row["airborne_samples"] = []
                    for _ in range(6):
                        self.probe.call("minecraft_wait_ticks", {"ticks": 12})
                        sample = self.sample(actor["uuid"], ghast=mob["uuid"])
                        tail.append(sample)
                        if sample["ghast"] and sample["ghast"]["pos"][1] > SPAWN[1] + .5:
                            break
            return

        projectile = launch["uuid"]
        first = self.sample(actor["uuid"], shot=projectile)
        row["flight"] = [first]
        moved = row["withdraw"] = {"wire_before_input": self.witness.mark(), "from": self.local()}
        self.probe.call("minecraft_press_inputs", {"keys": ["left"], "ticks": 45})
        self.probe.call("minecraft_wait_ticks", {"ticks": 3})
        moved.update(to=self.local(), wire_after_input=self.witness.mark())
        row["java"].append(self.java_entities())
        last_seen = first if first["shot"] else None
        while True:
            frame = self.sample(actor["uuid"], shot=projectile)
            row["flight"].append(frame)
            if frame["shot"]:
                last_seen = frame
                if _horizontal(frame["shot"]["pos"], launch["pos"]) >= TRAVEL_15_CHUNKS:
                    break
            if frame["game_time"][1] - first["game_time"][0] >= FLIGHT_WINDOW:
                break
            if not frame["shot"] and len(row["flight"]) >= 4 and all(
                    sample["shot"] is None for sample in row["flight"][-3:]):
                break
            self.probe.call("minecraft_wait_ticks", {"ticks": 7})
        row["last_authoritative"] = last_seen
        if not last_seen:
            return
        last = last_seen["shot"]["pos"]
        cx, cz = _chunk(last)
        px, pz = _chunk(last_seen["player"]["pos"])
        row["terminal_chunk"] = {
            "chunk": [cx, cz], "player_chunk": [px, pz],
            "chunk_distance_from_player": max(abs(cx - px), abs(cz - pz)),
            "still_queryable": frame["shot"] is not None,
            "force_query": self.world(f"forceload query {cx * 16} {cz * 16}"),
            "resident_air_query": self.world(f"execute if block {cx * 16} 220 {cz * 16} "
                                             "minecraft:air run time query gametime"),
        }
        if name == "withdraw_player_tickets" and len(row["flight"]) >= 4:
            tail = row["flight"][-3:]
            frozen = all(s["shot"] and math.dist(s["shot"]["pos"], last) < .01 for s in tail)
            if frozen:
                self.world(f"forceload add {cx * 16} {cz * 16}", fixture=True)
                resumed = row["after_terminal_ticket"] = []
                for _ in range(4):
                    self.probe.call("minecraft_wait_ticks", {"ticks": 4})
                    resumed.append(self.sample(actor["uuid"], shot=projectile))
                self.world(f"forceload remove {cx * 16} {cz * 16}", fixture=True)


def _sight(row, events):
    mob = row["ghast"]
    frames = row["samples"]
    shot = row["auth_launch"]
    positions = [mob["pos"], *(f["ghast"]["pos"] for f in frames if f["ghast"])]
    distances = [math.dist(f["ghast"]["pos"], f["player"]["pos"]) for f in frames if f["ghast"]]
    tracked = {e["entity"] for e in events if e.get("kind") == GHAST and e["uuid"] == mob["uuid"]}
    oriented = any(_angle_away(f["ghast"]["pos"], f["player"]["pos"], f["ghast"]["yaw"]) < 30.
                   for f in frames if f["ghast"])
    aim = None
    launch = row["wire_launch"]
    if launch and shot and shot["uuid"] == launch["uuid"] and shot["owner"] == mob["uuid"]:
        direction = shot["motion"]
        to_bait = tuple(b - a for a, b in zip(launch["pos"], frames[-1]["player"]["pos"]))
        if math.hypot(*direction) > 0 and math.hypot(*to_bait) > 0:
            aim = sum(a * b for a, b in zip(direction, to_bait)) / (math.hypot(*direction) * math.hypot(*to_bait))
    airborne = [f["ghast"]["pos"][1] for f in row.get("airborne_samples", []) if f["ghast"]]
    first_charge = next((e for e in events if e.get("charging") is True and e["entity"] in tracked), None)
    launch_frame = row["first_authoritative_launch_frame"]
    return {"stationary": all(math.dist(row["bait"], f["player"]["pos"]) < .2 for f in frames),
            "ghast_continuous": all(f["ghast"] and f["ghast"]["uuid"] == mob["uuid"] for f in frames),
            "movement_blocks": max(math.dist(positions[0], p) for p in positions),
            "altitude_gain_blocks": max([p[1] for p in positions] + airborne) - SPAWN[1],
            "separation_blocks": [min(distances), max(distances)] if distances else None,
            "oriented": oriented, "tracked": bool(tracked),
            "first_charge_java_ns": first_charge["ns"] if first_charge else None,
            "first_launch_java_ns": launch["ns"] if launch else None,
            "first_launch_authority_read_ticks": launch_frame["game_time"] if shot else None,
            "launch_seen": bool(launch or shot), "owner_confirmed_launch_cosine": aim}


def _flight(row, events):
    launch = row["wire_launch"]
    frames = row.get("flight", [])
    if not launch or not frames:
        return {"qualified": False, "blocks": None}
    movement = row["withdraw"]
    input_rows = events[movement["wire_before_input"]:movement["wire_after_input"]]
    positions = [frame["shot"]["pos"] for frame in frames if frame["shot"]]
    same_id = all(f["shot"]["uuid"] == launch["uuid"] for f in frames if f["shot"])
    clear = (frames[0]["shot"] and frames[0]["shot"]["owner"] == row["ghast"]["uuid"]
             and math.dist(frames[0]["player"]["pos"], row["bait"]) < .2
             and math.dist(frames[-1]["player"]["pos"], movement["to"]["pos"]) < .5)
    confirms_input = (any(e["packet"] == "player_input" and e["keys"] & 4 for e in input_rows)
                      and any(e["packet"] in MOVES for e in input_rows)
                      and not any(e["packet"] in ("player_position", "respawn") for e in input_rows))
    moved = abs(movement["to"]["pos"][2] - movement["from"]["pos"][2])
    last = row.get("last_authoritative")
    tail = frames[-3:]
    terminal = ("not_queryable" if frames[-1]["shot"] is None else
                "stationary" if len(tail) == 3 and all(f["shot"] and
                    math.dist(f["shot"]["pos"], positions[-1]) < .01 for f in tail) else "moving")
    terminal_pos = last["shot"]["pos"] if last else None
    return {"qualified": bool(same_id and clear and confirms_input and moved >= 4
                               and movement["to"]["ground"] and len(positions) >= 2),
            "blocks": max((_horizontal(p, launch["pos"]) for p in positions), default=None),
            "player_lateral_blocks": moved, "last_server_state": terminal,
            "terminal_near_ticket_edge": bool(terminal_pos and terminal_pos[0] > 216 and terminal_pos[1] > 130
                and row["terminal_chunk"]["chunk_distance_from_player"] >= SIM_DISTANCE - 1),
            "last_seen_game_time": last["game_time"] if last else None,
            "first_absent_after_last": next((f["game_time"] for f in frames
                if f["shot"] is None and last and f["game_time"][0] >= last["game_time"][1]), None),
            "resumed_same_uuid_after_ticket": any(f["shot"] and f["shot"]["uuid"] == launch["uuid"]
                and math.dist(f["shot"]["pos"], terminal_pos) > .1
                for f in row.get("after_terminal_ticket", [])) if terminal_pos else False}


def _arm(ctx, gate, root, scenario, content, server, stock):
    name = "stock" if stock else "core"
    arm = gate.report["arms"][name] = {"cases": {}, "client": str(root / "java/group.json")}
    witness = Witness(content)
    ctx.logs.extend(map(str, (server.log_path, root / "java/weston.log", root / "java/client-00/client.log")))
    with ExitStack() as stack:
        stack.enter_context(server)
        if not stock:
            server.start(timeout=gate.remaining(limit=75))
            stack.callback(server.stop)
        proxy = LightWireProxy(server.port, root, witness.observe("clientbound"), witness.observe("serverbound"),
                               decode_light=False)
        stack.callback(proxy.close)
        client, = stack.enter_context(client_group(root / "java", 1, proxy.address,
            client_profile="vanilla", timeout_seconds=gate.remaining(limit=65)))
        require_tools(client.list_tools(), TOOLS, SCENARIO)
        probe = stack.enter_context(ProbeSteps(client, root, gate.remaining(limit=None), SCENARIO + "-" + name))
        arena = Range(probe, server, witness)
        try:
            arena.setup(scenario["steps"])
            for case, bait, withdraw in (("near", NEAR, False), ("far", FAR, False),
                                         ("withdraw_player_tickets", NEAR, True),
                                         ("withdraw_forced_corridor", NEAR, True)):
                row = arm["cases"][case] = {}
                if case == "withdraw_forced_corridor":
                    arena.world(f"forceload add {FORCED_CORRIDOR}", fixture=True)
                    probe.wait(lambda _: TICK.search(arena.world("execute if block 408 220 168 "
                        "minecraft:air run time query gametime")) is not None,
                        "forced_flight_corridor_resident", timeout_seconds=60, record=False)
                arena.trial(row, case, bait, withdraw=withdraw)
                events = witness.since(0)
                row["sight"] = _sight(row, events[row["wire_from"]:row["wire_through_launch"]])
                if withdraw:
                    row["flight_summary"] = _flight(row, events)
        finally:
            arm["probe"] = probe.report
            (root / "ghast-wire.json").write_text(json.dumps(witness.since(0), indent=2) + "\n")
        if proxy.errors:
            raise RuntimeError(f"{name}: Java wire errors: {proxy.errors}")
    return arm["cases"]


def _outcomes(cases):
    near, far = (cases[name]["sight"] for name in ("near", "far"))
    near_cos = near["owner_confirmed_launch_cosine"]
    cold, hot = (cases[name]["flight_summary"] for name in ("withdraw_player_tickets", "withdraw_forced_corridor"))
    return {
        "near_tracking_charge_aimed_launch": (near["stationary"] and near["ghast_continuous"] and near["tracked"]
            and near_cos is not None and near_cos > .9 and near["first_charge_java_ns"] is not None
            and near["first_charge_java_ns"] <= near["first_launch_java_ns"] and near["oriented"]),
        "far_ticking_no_launch": (far["stationary"] and far["ghast_continuous"] and far["movement_blocks"] >= 1.
            and far["separation_blocks"][0] >= 216. and not far["launch_seen"]
            and cases["far"]["sight_elapsed"] >= SIGHT_WINDOW),
        "flight_outlives_stop_at_player_ticket_edge": (cold["qualified"] and hot["qualified"]
            and cold["blocks"] < TRAVEL_15_CHUNKS <= hot["blocks"] and cold["terminal_near_ticket_edge"]
            and cold["last_server_state"] in ("stationary", "not_queryable")),
    }


def run(ctx, scenario):
    if (ctx.client != "java" or not ctx.windowed or ctx.platform is not None or ctx.plugins_dir is not None
            or ctx.extra_args or not os.environ.get("KRASNOKAMEN_SERVER_BINARY")
            or os.environ.get("KRASNOKAMEN_JAVA_VERSION") != "26.3"):
        raise ValueError(f"{SCENARIO} requires Java 26.3, --client java --windowed, pinned Core, no Loader or plugins")
    binary = _server_binary(ctx).resolve()
    content = Path(os.environ.get("KRASNOKAMEN_SERVER_VANILLA_DATA_DIR", runtime.REPO_ROOT / "data/vanilla")).resolve()
    if json.loads((content / "version.json").read_bytes())["id"] != "26.3":
        raise ValueError(f"{SCENARIO} requires 26.3 server content")
    jar = resolve_jar("26.3", os.environ.get("KRASNOKAMEN_ORACLE_JAR")).resolve()
    inputs = {"vanilla_data_version": "26.3"}
    for name, path in (("server", binary), ("stock_server", jar), ("packets", content / "reports/packets.json"),
                       ("registries", content / "reports/registries.json")):
        with path.open("rb") as stream:
            inputs[name] = {"path": str(path), "sha256": hashlib.file_digest(stream, "sha256").hexdigest()}
    root = ctx.artifact_dir / SCENARIO
    seed, view = scenario["seed"], scenario["server_view_distance"]
    ctx.client_evidence.update(probe_scope=SCENARIO, headless=False, java_version="26.3", seed=seed,
        java_client_profile="vanilla", inputs=inputs, server_binary_path=str(binary),
        server_binary_sha256=inputs["server"]["sha256"], world_dir=str(root / "core/server/world"))
    gate = ProbeSteps(None, root, 600 if ctx.timeout_seconds is None else ctx.timeout_seconds, SCENARIO)
    gate.report.update(inputs=inputs, arms={}, scope={
        "dimension": NETHER, "simulation_distance": SIM_DISTANCE, "server_view_distance": view,
        "target": "Charge metadata + facing + owned launch show actionable close-range acquisition; no shared target-slot observer.",
        "flight": "Measure same-UUID horizontal distance from the first Java add packet; game_time brackets console reads.",
        "absence": "Missing Java tracking is not inactivity. Missing server UUID is not proof of removal versus unload.",
        "intervention": "Only an ordinary Java side step after the first owned shot; no ghast or projectile teleports.",
        "controls": "Open initial sightline above the Nether roof, side cover after withdrawal, no natural spawning or mob block edits.",
    })
    try:
        with gate:
            stock = VanillaMatrixServer(root / "stock/server", seed=seed, jar=jar, java=resolve_java(),
                use_mem_run=False, timeout=30, properties={"view-distance": str(view),
                    "simulation-distance": str(SIM_DISTANCE), "white-list": "false", "spawn-protection": "0"})
            oracle = _arm(ctx, gate, root / "stock", scenario, content, stock, True)
            plugins = root / "core/plugins"
            plugins.mkdir(parents=True)
            port = reserve_matrix_port()
            core = ProtocolServer(binary=binary, run_dir=root / "core/server", port=port,
                dashboard_port=reserve_matrix_port(exclude=port), vanilla_data=content,
                seed=seed, view_distance=view, plugins_dir=plugins, command_timeout_seconds=20)
            core.config_overrides = {"server": {"spawn_protection": 0, "simulation_distance": SIM_DISTANCE}}
            candidate = _arm(ctx, gate, root / "core", scenario, content, core, False)
            stock_checks, core_checks = _outcomes(oracle), _outcomes(candidate)
            oracle_rise, core_rise = (cases["near"]["sight"]["altitude_gain_blocks"] for cases in (oracle, candidate))
            gate.report["comparison"] = {"stock": stock_checks, "core": core_checks,
                "unassisted_rise": {"stock_blocks": oracle_rise, "core_blocks": core_rise,
                                    "stock_resolved": oracle_rise > .5, "core_seen": core_rise > .5}}
            if not all(stock_checks.values()):
                raise RuntimeError(f"{SCENARIO}: stock did not resolve the experiment: {stock_checks}")
            if oracle_rise > .5:
                core_checks["near_unassisted_rise_confirmed"] = core_rise > .5
            gate.report["assertions"].update(core_checks)
            gate.check(PROVING_ASSERTION, all(core_checks.values()))
    except Exception as error:
        ctx.failure_scenario = {"scenario": gate.report, "error": str(error)}
        raise
    return {"scenario": gate.report, "seed": seed, "client_evidence": ctx.client_evidence}
