"""Land-animal float: console-measured depth and feet, witnessed by Java and Horizon."""
from __future__ import annotations

import json
import os
import re
import struct
import subprocess
import tempfile
from contextlib import ExitStack
from pathlib import Path
from threading import Event

from .. import runtime
from ..java_clients import client_group
from ..java_matrix_client import JavaMatrixClient
from ..profiles import ProfileContext, _server_binary
from .horizon_lod_live import Ctl, ENV_NAMES
from .light_wire import LightWireProxy, Reader
from .protocol_lifecycle import ProtocolServer, reserve_matrix_port

SCENARIO = "fauna-float"
ASSERTION = "land_animals_rise_in_deep_and_diagonal_water"
FLOOR = 144.0


class MotionWitness:
    """Read one entity's feet from the unmodified stream to a real client."""

    def __init__(self, packets, types):
        self.packets, self.types = packets, types
        self.species = None
        self.spawn = ()
        self.entity = None
        self.heights = []
        self.marker = b""
        self.delivered = Event()

    def arm(self, species, spawn):
        self.species, self.spawn = species, spawn
        self.entity = None
        self.heights = []
        self.y = spawn[1]

    def observe(self, _wire, phase, packet_id, raw):
        kind = self.packets.get(packet_id)
        if phase != "play" or kind is None:
            return
        if kind == "system_chat":
            if self.marker and self.marker in raw:
                self.delivered.set()
            return
        reader = Reader(raw)
        entity = reader.varint()
        if kind == "add_entity":
            reader.take(16)
            species = reader.varint()
            if self.species is not None and species == self.types[self.species]:
                pos = struct.unpack(">ddd", reader.take(24))
                if max(abs(a - b) for a, b in zip(pos, self.spawn, strict=True)) < 0.01:
                    self.entity = entity
                    self.y = pos[1]
                    self.heights.append(self.y)
        elif entity == self.entity:
            self._movement(kind, reader)

    def _movement(self, kind, reader):
        # 26.3 VecDelta and PositionPath also carry intermediate steps.
        if kind == "entity_position_sync":
            path = reader.varint()
            if path not in (0, 1):
                raise ValueError(f"unknown PositionPath kind {path}")
            count = reader.varint() if path else 1
            for _ in range(count):
                _, self.y, _ = struct.unpack(">ddd", reader.take(24))
                self.heights.append(self.y)
                if path:
                    reader.varint()
            reader.take(9)
        else:
            count = reader.varint() >> 1
            for _ in range(count or 1):
                if count:
                    reader.varint()
                _, dy, _ = struct.unpack(">hhh", reader.take(6))
                if dy:
                    self.y = (round(self.y * 4096) + dy) / 4096
                self.heights.append(self.y)
            if kind == "move_entity_pos_rot":
                reader.take(2)
        if reader.offset != len(reader.data):
            raise ValueError(f"trailing bytes in {kind}")


def validate_args(ctx: ProfileContext) -> dict[str, Path]:
    if ctx.extra_args or ctx.platform or ctx.plugins_dir or ctx.client != "java":
        raise ValueError(f"{SCENARIO} uses plain Java and Horizon, without Loader or plugins")
    kit = {}
    for key, name in ENV_NAMES.items():
        value = os.environ.get(name)
        path = Path(value).resolve() if value else None
        if path is None or not (path.is_dir() if key == "resources"
                                else path.is_file() and os.access(path, os.X_OK)):
            raise ValueError(f"{SCENARIO} requires {name} for the sealed Horizon kit")
        kit[key] = path
    return kit


def _horizon(stack, artifact, address, timeout, commands, kit):
    directory = artifact / "horizon"
    directory.mkdir()
    env = os.environ.copy()
    for key in ("HOME", "HORIZON_HOME", "HORIZON_LAUNCHER_HOME", "XDG_DATA_HOME",
                "XDG_CONFIG_HOME", "XDG_CACHE_HOME", "XDG_RUNTIME_DIR"):
        home = directory / key.lower()
        home.mkdir(mode=0o700)
        env[key] = str(home)
    weston, display, log = runtime.start_weston(directory)
    stack.callback(log.close)
    stack.callback(runtime.stop_process, weston)
    runtime.use_weston(env, display)
    env.update(HORIZON_NO_AUDIO="1", HORIZON_LAUNCHER_NO_SELF_UPDATE="1",
               ALSOFT_DRIVERS="null", PULSE_SERVER="unix:/nonexistent", PIPEWIRE_REMOTE="/nonexistent")
    socket = Path(stack.enter_context(tempfile.TemporaryDirectory(prefix="fauna-ctl-", dir="/tmp"))) / "ctl.sock"
    logfile = stack.enter_context((directory / "client.log").open("wb"))
    argv = [str(kit["client"]), "--control-socket", str(socket), "--offscreen",
            "--resources", str(kit["resources"]), "--game-dir", str(directory), "--render-distance", "4"]
    client = subprocess.Popen(argv, cwd=directory, env=env, stdout=logfile,
                              stderr=subprocess.STDOUT, start_new_session=True)
    stack.callback(runtime.stop_process, client)
    runtime._wait_for_file(socket, timeout, client)
    ctl = Ctl(kit["ctl"], socket, directory, env, timeout, commands)
    ctl("connect", address, "HzWitness")
    ctl("wait-for", "loaded", "--timeout", timeout)
    runtime.horizon_renderer(directory / "client.log")
    return ctl


def _ticks(server):
    feedback = server.query("time query gametime")
    match = re.search(r"The time is (\d+)", feedback)
    if not match:
        raise RuntimeError(f"cannot read server gametime: {feedback!r}")
    return int(match[1])


def _position(server, selector):
    feedback = server.query(f"data get entity {selector} Pos")
    match = re.search(r"\[\s*([-+\d.eE]+)d?,\s*([-+\d.eE]+)d?,\s*([-+\d.eE]+)d?\s*\]", feedback)
    if not match:
        raise RuntimeError(f"cannot read {selector} feet: {feedback!r}")
    return [float(value) for value in match.groups()]


def _blocks(server, cells):
    replies = [server.query(f"execute if block {x} {y} {z} minecraft:{block}") for x, y, z, block in cells]
    if not all("test passed" in reply.lower() for reply in replies):
        raise RuntimeError(f"unexpected fixture blocks for {cells}: {replies!r}")
    return replies


def _client_ticks(ctl, count):
    for start in range(0, count, 25):
        ctl("wait", min(25, count - start))


def _arena(server, java, ctl, artifact, witnesses, report):
    def fence(label):
        marker = f"fauna-{label}"
        for witness in witnesses.values():
            witness.delivered.clear()
            witness.marker = marker.encode()
        server.command(f'tellraw @a {{"text":"{marker}"}}')
        for role, witness in witnesses.items():
            if not witness.delivered.wait(10):
                raise RuntimeError(f"{role} did not receive {marker}")

    def case(label, species, pos, ticks, cells=(), *, no_ai=False, tail=0, shot=False):
        server.command("tick freeze")
        row = {"case": label, "before_blocks": _blocks(server, cells)}
        report["cases"].append(row)
        for witness in witnesses.values():
            witness.arm(species, pos)
        nbt = "{NoAI:1b}" if no_ai else "{}"
        server.command(f"summon minecraft:{species} {' '.join(map(str, pos))} {nbt}")
        selector = f"@e[type=minecraft:{species},x=8,y=144,z=8,distance=..16,limit=1]"
        row["before"] = _position(server, selector)
        if max(abs(a - b) for a, b in zip(row["before"], pos, strict=True)) > 0.001:
            raise RuntimeError(f"{label}: selected entity did not start at the authored position: {row}")
        fence(f"{label}-spawn")
        phases = (ticks - tail, tail) if tail else (ticks,)
        row["observed"] = []
        for index, count in enumerate(phases):
            begin = _ticks(server)
            server.command(f"tick step {count}")
            _client_ticks(ctl, count + 8)
            end = _ticks(server)
            if end - begin != count:
                raise RuntimeError(f"{label}: expected {count} server ticks, measured {end - begin}")
            fence(f"{label}-{index}")
            row["observed"].append({"ticks": [begin, end], "feet": _position(server, selector),
                                    "wire_samples": {role: len(w.heights) for role, w in witnesses.items()}})
        row["after_blocks"] = _blocks(server, cells)
        row["observers"] = {role: {"id": w.entity, "y": w.heights.copy()} for role, w in witnesses.items()}
        ids = {w.entity for w in witnesses.values()}
        if len(ids) != 1 or None in ids:
            raise RuntimeError(f"{label}: Java and Horizon did not both receive the fixture entity: {ids}")
        entity = ids.pop()
        java_rows = java.call("minecraft_list_entities", {"radius": 32, "limit": 128})["entities"]
        horizon_rows = ctl("entities")["entities"]
        java_row = next((mob for mob in java_rows if mob["entity_id"] == entity), None)
        horizon_row = next((mob for mob in horizon_rows if mob["id"] == entity), None)
        if (java_row is None or java_row["entity_type"] != f"minecraft:{species}"
                or horizon_row is None or horizon_row["type"] != f"minecraft:{species}"):
            raise RuntimeError(f"{label}: fixture entity {entity} not tracked by both clients")
        row["observers"]["java"]["client_feet"] = [java_row[axis] for axis in ("x", "y", "z")]
        row["observers"]["horizon"]["client_feet"] = horizon_row["pos"]
        if shot:
            ctl("screenshot", artifact / f"{label}.png")
        server.command(f"teleport {selector} 40.5 144 40.5")
        server.command(f"kill @e[type=minecraft:{species},x=40,y=144,z=40,distance=..4,limit=1]")
        server.command("tick unfreeze")
        return row

    for command in ("fill 2 143 2 17 143 17 minecraft:stone",
                    "fill 2 144 2 17 151 17 minecraft:air"):
        server.command(command)
    java.teleport_to(8.5, FLOOR, 13.5)
    for index, x in enumerate((4, 8, 12)):
        server.command(f"fill {x-1} 143 {x-1} {x+2} 147 {x+2} minecraft:glass outline")
        server.command(f"teleport HzWitness {x-0.5} 145 {x+2.5}")
        ctl("look-at", x + 0.8, 144.7, x + 0.8)
        server.command("tick freeze")
        server.command(f"fill {x+1} 144 {x+1} {x+1} 146 {x+1} minecraft:water")
        row = case(f"bank-{index}", "cow", (x + 0.8, FLOOR, x + 0.8), 4,
                   ((x, 144, x, "air"), (x + 1, 144, x + 1, "water[level=0]")), shot=index == 0)
        if not all(x + 0.55 < row["observed"][-1]["feet"][axis] < x + 1 for axis in (0, 2)):
            raise RuntimeError(f"diagonal cow left the dry centre or lost corner overlap: {row}")

    for command in ("fill 2 143 2 17 143 17 minecraft:stone",
                    "fill 2 144 2 17 151 17 minecraft:air",
                    "fill 5 144 5 11 147 11 minecraft:glass outline",
                    "fill 6 144 6 10 147 10 minecraft:air",
                    "teleport HzWitness 13.5 146 8.5"):
        server.command(command)
    ctl("look-at", 8.5, 145.2, 8.5)
    centre = (8.5, FLOOR, 8.5)
    case("dry-chicken", "chicken", centre, 35, ((8, 144, 8, "air"),))
    server.command("fill 6 144 6 10 146 10 minecraft:water")
    pond = tuple((8, y, 8, "water[level=0]") for y in (144, 145, 146))
    for species in ("chicken", "cow", "sheep"):
        case(f"pond-{species}", species, centre, 100, pond, tail=40, shot=species == "cow")
    case("no-ai-chicken", "chicken", centre, 100, pond, no_ai=True)
    case("pond-zombie", "zombie", centre, 100, pond)

    for command in ("fill 5 144 5 15 148 11 minecraft:air", "fill 5 144 7 14 145 7 minecraft:glass",
                    "fill 5 144 9 14 145 9 minecraft:glass", "setblock 5 144 8 minecraft:glass",
                    "setblock 14 144 8 minecraft:glass", "setblock 6 144 8 minecraft:water",
                    "teleport HzWitness 13.5 144 11.5"):
        server.command(command)
    ctl("look-at", 12.5, 144.6, 8.5)
    _client_ticks(ctl, 70)
    trough = tuple((x, 144, 8, f"water[level={x - 6}]") for x in (6, 11, 12, 13))
    case("shallow-flow-cow", "cow", (12.8, FLOOR, 8.5), 80, trough, shot=True)


def _score(report):
    verdicts = report["case_verdicts"] = {}
    cases = {row["case"]: row for row in report["cases"]}
    controls = ("dry-chicken", "no-ai-chicken", "pond-zombie", "shallow-flow-cow")
    report["assertions"]["dry_no_ai_zombie_and_shallow_stay_at_floor"] = all(
        abs(cases[name]["observed"][-1]["feet"][1] - FLOOR) <= 0.02
        and max(abs(y - FLOOR) for y in observer["y"]) <= 0.02
        for name in controls for observer in cases[name]["observers"].values()
    )
    for species in ("chicken", "cow", "sheep"):
        row = cases[f"pond-{species}"]
        bobbing = []
        for role, observer in row["observers"].items():
            late = observer["y"][row["observed"][0]["wire_samples"][role]:]
            bobbing.append(len(late) >= 2 and max(late) - min(late) > 0.004
                           and min(late) > 146.0 and max(observer["y"]) <= 147.05)
        verdicts[f"{species}_rises_and_bobs_in_pond"] = (
            146.0 < row["observed"][-1]["feet"][1] <= 147.05 and all(bobbing)
        )
    verdicts["diagonal_cows_rise_with_dry_centres"] = sum(
        cases[f"bank-{i}"]["observed"][-1]["feet"][1] - FLOOR > 0.10 for i in range(3)
    ) >= 2
    # Keep non-target failures separate: a broken control or missing witness is not the bug.
    if not report["assertions"]["dry_no_ai_zombie_and_shallow_stay_at_floor"]:
        raise AssertionError(f"{SCENARIO} assertion failed: dry_no_ai_zombie_and_shallow_stay_at_floor")
    report["assertions"][ASSERTION] = all(verdicts.values())
    if not report["assertions"][ASSERTION]:
        raise AssertionError(f"{SCENARIO} assertion failed: {ASSERTION}")


def run(ctx: ProfileContext) -> dict:
    kit = validate_args(ctx)
    artifact = ctx.artifact_dir
    timeout = ctx.timeout_seconds or 55
    data = Path(os.environ.get("KRASNOKAMEN_VANILLA_DATA_ROOT", runtime.REPO_ROOT / "data")) / "vanilla"
    reports = data / "reports"
    names = json.loads((reports / "packets.json").read_bytes())["play"]["clientbound"]
    drowning = ctx.scenario_id == "drowned-conversion"
    kinds = ["system_chat", "add_entity", "move_entity_pos", "move_entity_pos_rot", "entity_position_sync"]
    if drowning:
        kinds.extend(("set_entity_data", "set_equipment", "remove_entities"))
    packets = {names[f"minecraft:{name}"]["protocol_id"]: name for name in kinds}
    registries = json.loads((reports / "registries.json").read_bytes())
    types = registries["minecraft:entity_type"]["entries"]
    species = ("zombie", "drowned") if drowning else ("chicken", "cow", "sheep", "zombie")
    types = {name: types[f"minecraft:{name}"]["protocol_id"] for name in species}
    report = {"id": "drowned-conversion" if drowning else SCENARIO,
              "assertions": {}, "cases": [], "horizon_commands": []}
    ctx.failure_scenario = report
    (artifact / "plugins").mkdir()
    binary = _server_binary(ctx)
    if drowning:
        import hashlib

        with binary.open("rb") as source:
            ctx.client_evidence.update(server_binary_path=str(binary),
                                       server_binary_sha256=hashlib.file_digest(source, "sha256").hexdigest())
    if drowning:
        from . import fauna_drowning

        items = {entry["protocol_id"]: name for name, entry in
                 registries["minecraft:item"]["entries"].items()}
        witnesses = {role: fauna_drowning.Witness(packets, types, items) for role in ("java", "horizon")}
    else:
        witnesses = {role: MotionWitness(packets, types) for role in ("java", "horizon")}
    with ExitStack() as stack:
        server = stack.enter_context(ProtocolServer(
            binary=binary, run_dir=artifact / "server", port=reserve_matrix_port(), vanilla_data=data,
            seed=81, view_distance=4, plugins_dir=artifact / "plugins", startup_timeout_seconds=timeout,
            command_timeout_seconds=timeout,
        ))
        server.config_overrides = {"server": {"spawn_protection": 0}}
        server.start()
        for command in ("setworldspawn 8 144 8", "difficulty normal", "time set midnight",
                        "gamerule minecraft:advance_time false", "gamerule minecraft:spawn_mobs false",
                        "gamerule minecraft:natural_health_regeneration false"):
            server.command(command)
        proxies = {}
        for role, witness in witnesses.items():
            directory = artifact / f"{role}-wire"
            directory.mkdir()
            proxy = LightWireProxy(server.port, directory, witness.observe, decode_light=False)
            stack.callback(proxy.close)
            proxies[role] = proxy
        address = proxies["java"].address
        peers = stack.enter_context(client_group(artifact / "java", 1, address, timeout_seconds=timeout))
        java = JavaMatrixClient("JMatrix00", peers[0], address, artifact, fixture_command=server.command)
        java.wait_for_chunk((8, 144, 8))
        server.command("gamemode creative JMatrix00")
        ctl = _horizon(stack, artifact, proxies["horizon"].address, timeout, report["horizon_commands"], kit)
        server.command("gamemode creative HzWitness")
        server.command("effect give HzWitness minecraft:night_vision 600 0 true")
        if drowning:
            fauna_drowning.scene(server, java, ctl, artifact, witnesses, report)
        else:
            _arena(server, java, ctl, artifact, witnesses, report)
        ctl("quit")
        report["server_exit"] = server.stop()
    for role, proxy in proxies.items():
        if proxy.errors:
            raise RuntimeError(f"{role} observation failed: {proxy.errors}")
    if not drowning:
        _score(report)
    return {"scenario": report}
