"""A real Java rider releases Riptide, then dismounts and launches on foot."""
from __future__ import annotations

from contextlib import ExitStack
import hashlib
import json
import math
import os
from pathlib import Path
import re
from threading import Lock
import time

from .. import runtime
from ..audio import private_audio_preflight
from ..java_clients import client_group
from ..java_matrix_client import JavaMatrixClient
from ..profiles import ProfileContext, _server_binary
from . import java_sprint_swim as mixed
from .gameplay import require_tools
from .light_wire import LightWireProxy, Reader
from .probe_steps import ProbeSteps
from .protocol_lifecycle import ProtocolServer, reserve_matrix_port

SCENARIO = "java-mounted-riptide"
PROVING_ASSERTION = "mounted_release_preserves_durability"
PLAYER = "JMatrix00"
BOAT = "minecraft:oak_boat"
REQUIRED_TOOLS = {
    "minecraft_observe", "minecraft_wait_for_state_change", "minecraft_wait_ticks",
    "minecraft_wait_for_loaded_block", "minecraft_list_entities", "minecraft_screenshot",
    "minecraft_press_inputs", "minecraft_look", "minecraft_read_item_components",
}


class MountedWire:
    def __init__(self, content: Path):
        play = json.loads((content / "reports/packets.json").read_bytes())["play"]
        self.ids = {
            direction: {play[direction][f"minecraft:{name}"]["protocol_id"]: name for name in names}
            for direction, names in (
                ("clientbound", ("set_passengers", "set_entity_motion")),
                ("serverbound", ("interact", "player_action", "use_item")),
            )
        }
        self.events = []
        self.lock = Lock()

    def observer(self, direction):
        def capture(_wire, phase, ident, payload):
            name = self.ids[direction].get(ident)
            if phase != "play" or name is None:
                return
            event = {"ns": time.monotonic_ns(), "direction": direction,
                     "packet": name, "raw": payload.hex()}
            reader = Reader(payload)
            if name == "set_passengers":
                event["vehicle"], count = reader.varint(), reader.varint()
                if not 0 <= count <= 2:
                    raise ValueError(f"unexpected passenger count {count}")
                event["passengers"] = [reader.varint() for _ in range(count)]
                if reader.offset != len(payload):
                    raise ValueError("trailing set_passengers bytes")
            elif name == "use_item":
                event["hand"] = reader.varint()
            elif name == "player_action":
                event["action"] = reader.varint()
            with self.lock:
                self.events.append(event)
        return capture

    def snapshot(self):
        with self.lock:
            return list(self.events)

    def seat(self, vehicle):
        return next((event["passengers"] for event in reversed(self.snapshot())
                     if event.get("vehicle") == vehicle), None)


def _inventory(server):
    answer = server.query(f"data get entity {PLAYER} Inventory")
    if "entity data:" not in answer:
        raise RuntimeError(f"cannot read player inventory: {answer!r}")
    damage = re.search(r'"minecraft:damage": (\d+)', answer)
    return {"nbt": answer, "one_trident": len(re.findall(r'id: "minecraft:trident"', answer)) == 1
            and "count: 1" in answer,
            "damage": int(damage[1]) if damage else 0}


def _position(server):
    answer = server.query(f"data get entity {PLAYER} Pos")
    match = re.search(r"\[\s*([-+\d.eE]+)d?,\s*([-+\d.eE]+)d?,\s*([-+\d.eE]+)d?\s*\]", answer)
    if not match:
        raise RuntimeError(f"cannot read authoritative player position: {answer!r}")
    return [float(value) for value in match.groups()]


def _boat(java):
    rows = java.call("minecraft_list_entities", {"radius": 10, "limit": 16})
    if rows["truncated"]:
        raise RuntimeError("boat observation was truncated")
    boats = [row for row in rows["entities"] if row["entity_type"] == BOAT]
    if len(boats) > 1:
        raise RuntimeError(f"fixture has multiple boats: {boats}")
    return boats[0] if boats else None


def _release(java, server, wire, proxy, vehicle, player):
    before = _inventory(server)
    client_before = java.call("minecraft_observe")["player"]
    server_before = _position(server)
    seat_before = wire.seat(vehicle)
    start = time.monotonic_ns()
    java.use_item(ticks=30)
    java.wait_ticks(12)
    end = time.monotonic_ns()
    after = _inventory(server)
    client_after = java.call("minecraft_observe")["player"]
    server_after = _position(server)
    events = [event for event in wire.snapshot() if start <= event["ns"] <= end]
    uses = [event for event in events if event["packet"] == "use_item"]
    releases = [event for event in events if event["packet"] == "player_action" and event["action"] == 6]
    if proxy.errors:
        raise RuntimeError(f"passive wire failed: {proxy.errors}")
    if len(uses) != 1 or uses[0]["hand"] != 0 or len(releases) != 1:
        raise RuntimeError(f"expected exactly one main-hand use and release: {events}")
    return {"before": before, "after": after, "before_seat": seat_before,
            "after_seat": wire.seat(vehicle), "player_id": player,
            "use_packets": len(uses), "releases": len(releases),
            "server_before": server_before, "server_after": server_after,
            "client_before": [client_before[k] for k in ("x", "y", "z")],
            "client_after": [client_after[k] for k in ("x", "y", "z")]}


def run(ctx: ProfileContext) -> dict:
    if ctx.client != "java" or ctx.platform is not None or ctx.plugins_dir is not None or ctx.extra_args:
        raise ValueError(f"{SCENARIO} requires Java without Loader, plugins or extra arguments")
    if not os.environ.get("KRASNOKAMEN_SERVER_BINARY") or os.environ.get("KRASNOKAMEN_JAVA_VERSION") != "26.3":
        raise ValueError(f"{SCENARIO} requires pinned Core and Java 26.3")
    timeout = 180.0 if ctx.timeout_seconds is None else ctx.timeout_seconds
    if not math.isfinite(timeout) or timeout <= 0:
        raise ValueError(f"{SCENARIO} timeout must be finite and positive")
    binary = _server_binary(ctx)
    content = Path(os.environ.get("KRASNOKAMEN_SERVER_VANILLA_DATA_DIR", runtime.REPO_ROOT / "data/vanilla")).resolve()
    version = content / "version.json"
    if json.loads(version.read_bytes())["id"] != "26.3":
        raise ValueError(f"{SCENARIO} requires 26.3 server content")
    root = (ctx.artifact_dir / SCENARIO).resolve()
    root.mkdir()
    for name, path in (("server_binary", binary), ("server_content_version", version)):
        with path.open("rb") as stream:
            ctx.client_evidence.update({f"{name}_path": str(path),
                                        f"{name}_sha256": hashlib.file_digest(stream, "sha256").hexdigest()})
    ctx.client_evidence.update(probe_scope=SCENARIO, headless=False, java_version="26.3",
                               java_profile="vanilla", server_content_path=str(content))
    steps = ProbeSteps(None, root, timeout, SCENARIO)
    steps.report.update(console=[], cases=[])
    wire = MountedWire(content)
    try:
        with steps, ExitStack() as stack:
            private_audio_preflight(root / "graph", require_alsa=True)
            port = reserve_matrix_port()
            plugins = root / "plugins"
            plugins.mkdir()
            server = stack.enter_context(ProtocolServer(
                binary=binary, run_dir=root / "server", port=port,
                dashboard_port=reserve_matrix_port(exclude=port), vanilla_data=content,
                seed=81, view_distance=4, plugins_dir=plugins, command_timeout_seconds=25))
            server.config_overrides = {"server": {"spawn_protection": 0}}
            ctx.logs.append(str(server.log_path))
            server.start(timeout=steps.remaining(limit=75))
            stack.callback(server.stop)

            def command(text):
                reply = server.command(text)
                steps.report["console"].append([text, reply])
                return reply

            command("setworldspawn 8 144 6")
            wire_dir = root / "wire"
            wire_dir.mkdir()
            proxy = LightWireProxy(port, wire_dir, wire.observer("clientbound"),
                                   wire.observer("serverbound"), decode_light=False)
            stack.callback(proxy.close)
            java_root = root / "java"
            with mixed._software_gl():
                peer, = stack.enter_context(client_group(java_root, 1, proxy.address,
                    client_profile="vanilla", timeout_seconds=steps.remaining(limit=65)))
            steps.client = peer
            ctx.logs.extend((str(java_root / "client-00/client.log"), str(java_root / "xvfb.log")))
            ctx.client_evidence["java_group_receipt"] = str(java_root / "group.json")
            require_tools(peer.list_tools(), REQUIRED_TOOLS, SCENARIO)
            java = JavaMatrixClient(PLAYER, peer, proxy.address, root, fixture_command=command,
                                    timeout_seconds=steps.remaining(limit=30))
            java.wait_for_chunk((8, 144, 6))
            for text in ("difficulty peaceful", "gamerule minecraft:spawn_mobs false",
                         "fill -5 144 -5 25 155 26 minecraft:air",
                         "fill -5 143 -5 25 143 26 minecraft:stone", "weather rain 6000t",
                         "time set noon", f"gamemode survival {PLAYER}", f"clear {PLAYER}",
                         f"teleport {PLAYER} 8.5 144 6.5 0 0", f"summon {BOAT} 8.5 144 8.5"):
                command(text)
                steps.report["fixture_commands"].append(text)
            player = java.call("minecraft_observe")["player"]["entity_id"]
            boat = java.wait_until(lambda: _boat(java), description="the fixture boat arrives",
                                   timeout_seconds=steps.remaining(limit=30))
            vehicle = boat["entity_id"]
            steps.report.update(player_id=player, vehicle_id=vehicle)
            java.look_at(boat["x"], boat["y"] + 0.35, boat["z"])
            java.use_item(ticks=1)
            java.wait_until(lambda: wire.seat(vehicle) == [player], description="physical boarding of fixture boat",
                            timeout_seconds=steps.remaining(limit=30))
            if proxy.errors:
                raise RuntimeError(f"passive wire failed: {proxy.errors}")
            steps.check("fixture_actual_boat_and_rider", wire.seat(vehicle) == [player] and _boat(java)["entity_id"] == vehicle)
            java.call("minecraft_look", {"yaw_deg": 90, "pitch_deg": 0})
            command(f'give {PLAYER} minecraft:trident[minecraft:enchantments={{"minecraft:riptide":1}}]')
            java.wait_until(lambda: any(s.get("item_id") == "minecraft:trident" and s.get("slot") == 0
                                      for s in java.call("minecraft_observe")["inventory"]),
                            description="Riptide trident in main slot", timeout_seconds=steps.remaining(limit=30))
            initial = _inventory(server)
            if not initial["one_trident"] or initial["damage"] != 0 or wire.seat(vehicle) != [player]:
                raise RuntimeError(f"invalid mounted trident fixture: {initial}")
            mounted = _release(java, server, wire, proxy, vehicle, player)
            steps.report["cases"].append({"case": "mounted", **mounted})
            shots = root / "screenshots"
            shots.mkdir()
            frame = shots / "mounted.png"
            java.call("minecraft_screenshot", {"path": str(frame)})
            if not frame.is_file() or frame.stat().st_size == 0:
                raise RuntimeError("mounted client frame was not written")
            same_boat = _boat(java)
            steps.check(PROVING_ASSERTION, mounted["before_seat"] == mounted["after_seat"] == [player]
                        and same_boat is not None and same_boat["entity_id"] == vehicle
                        and mounted["before"]["one_trident"] and mounted["before"]["damage"] == 0
                        and mounted["after"]["one_trident"] and mounted["after"]["damage"] == 0
                        and mounted["use_packets"] == mounted["releases"] == 1)
            java.call("minecraft_press_inputs", {"keys": ["sneak"], "ticks": 1})
            java.wait_until(lambda: wire.seat(vehicle) == [], description="ordinary dismount of same boat",
                            timeout_seconds=steps.remaining(limit=30))
            command(f"teleport {PLAYER} 8.5 144 6.5 90 0")
            java.call("minecraft_look", {"yaw_deg": 90, "pitch_deg": 0})
            on_foot = _release(java, server, wire, proxy, vehicle, player)
            steps.report["cases"].append({"case": "on_foot", **on_foot})
            steps.check("on_foot_same_trident_launches_and_spends_one_durability",
                        on_foot["before_seat"] == on_foot["after_seat"] == []
                        and on_foot["before"]["one_trident"] and on_foot["before"]["damage"] == 0
                        and on_foot["after"]["one_trident"] and on_foot["after"]["damage"] == 1
                        and on_foot["server_after"][0] - on_foot["server_before"][0] < -1
                        and on_foot["client_after"][0] - on_foot["client_before"][0] < -1)
    except Exception as error:
        ctx.failure_scenario = {"scenario": steps.report, "error": str(error)}
        raise
    finally:
        (root / "wire.json").write_text(json.dumps(wire.snapshot(), indent=2) + "\n")
    return {"scenario": steps.report, "client_evidence": ctx.client_evidence}
