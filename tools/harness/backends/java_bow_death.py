"""Death during a real Java bow draw, witnessed in Horizon with the same bow."""
from __future__ import annotations

from contextlib import ExitStack, contextmanager
import hashlib
import json
import math
import os
from pathlib import Path
import subprocess
from threading import Condition
import time

from .. import runtime
from ..java_clients import client_group
from ..java_matrix_client import JavaMatrixClient
from ..profiles import ProfileContext, _server_binary
from ..protocol_entities import _Cursor, _skip_metadata_value
from . import java_sprint_swim as mixed
from .gameplay import require_tools
from .probe_steps import ProbeSteps

SCENARIO = "java-bow-death"
PROVING_ASSERTION = "recovered_bow_is_not_drawn_on_peer"
REQUIRED_TOOLS = mixed.REQUIRED_TOOLS | {"minecraft_respawn", "minecraft_set_hotbar_slot"}
JAVA = mixed.PLAYERS["java"]
HORIZON = mixed.PLAYERS["horizon"]


class BowWire:
    def __init__(self, content: Path):
        play = json.loads((content / "reports/packets.json").read_bytes())["play"]
        self.use_id = play["serverbound"]["minecraft:use_item"]["protocol_id"]
        self.metadata_id = play["clientbound"]["minecraft:set_entity_data"]["protocol_id"]
        self.changed = Condition()
        self.actor_id = None
        self.uses = []
        self.flags = []

    def actor_packet(self, _connection, phase, packet_id, payload):
        if phase == "play" and packet_id == self.use_id:
            with self.changed:
                self.uses.append({"ns": time.monotonic_ns(), "hand": _Cursor(payload).varint()})
                self.changed.notify_all()

    def peer_packet(self, _connection, phase, packet_id, payload):
        if phase != "play" or packet_id != self.metadata_id or self.actor_id is None:
            return
        cursor = _Cursor(payload)
        if cursor.varint() != self.actor_id:
            return
        flags = None
        while (index := cursor.u8()) != 255:
            serializer = cursor.varint()
            if index == 8 and serializer == 0:
                flags = cursor.u8()
            else:
                _skip_metadata_value(cursor, serializer)
        cursor.end()
        if flags is not None:
            with self.changed:
                self.flags.append({"ns": time.monotonic_ns(), "flags": flags})
                self.changed.notify_all()

    def wait_for_draw(self, since: int, timeout: float) -> bool:
        with self.changed:
            return self.changed.wait_for(lambda: any(row["ns"] >= since and row["hand"] == 0
                for row in self.uses) and any(row["ns"] >= since and row["flags"] & 1
                for row in self.flags), timeout=timeout)


@contextmanager
def _right_button(display):
    mixed._java_keys(display)  # Focuses the unique window on this private Xvfb display.
    env = {**os.environ, "DISPLAY": display}
    started = time.monotonic_ns()
    subprocess.run(["xdotool", "mousedown", "3"], env=env, check=True, timeout=5)
    try:
        yield started
    finally:
        subprocess.run(["xdotool", "mouseup", "3"], env=env, check=True, timeout=5)


def _custody(state):
    return {stack["slot"]: (stack["item_id"], stack["count"], stack.get("damage", 0))
            for stack in state["inventory"] if stack["item_id"] in ("minecraft:bow", "minecraft:arrow")}


def _capture(java, horizon, directory, label):
    for role, suffix in ((java, "java"), (horizon, "horizon")):
        path = directory / f"{label}-{suffix}.png"
        if suffix == "java":
            role.call("minecraft_screenshot", {"path": str(path)})
        else:
            role("screenshot", path)
        if not path.is_file() or path.stat().st_size == 0:
            raise RuntimeError(f"{label}: {suffix} did not write a rendered frame")


def _arena(command, java, horizon):
    java.wait_for_chunk((8, 144, 10))
    for text in ("fill 2 143 2 15 143 15 minecraft:stone", "fill 2 144 2 15 151 15 minecraft:air"):
        command(text)
    for z in (6, 10):
        for y, block in ((143, "stone"), (144, "air"), (145, "air")):
            text = f"execute if block 8 {y} {z} minecraft:{block}"
            if "test passed" not in command(text).lower():
                raise RuntimeError(f"bow arena missing expected {block} at {(8, y, z)}")
    command(f"teleport {JAVA} 8.5 144 10.5")
    command(f"teleport {HORIZON} 8.5 144 6.5")
    command(f"spawnpoint {JAVA} 8 144 10")
    command(f"gamemode survival {JAVA}")
    command(f"clear {JAVA}")
    command(f"item replace entity {JAVA} hotbar.0 with minecraft:bow[minecraft:damage=17]")
    command(f"item replace entity {JAVA} hotbar.1 with minecraft:arrow 4")
    java.select_hotbar(0)
    java.look_at(8.5, 148, 13.5)
    horizon("look-at", 8.5, 145.2, 10.5)


def _play(steps, java, horizon, command, display, wire):
    shots = steps.artifact_dir / "screenshots"
    shots.mkdir()
    expected = {0: ("minecraft:bow", 1, 17), 1: ("minecraft:arrow", 4, 0)}
    before = steps.wait(lambda state: _custody(state) == expected
                        and state["player"]["on_ground"] and state["player"]["health"] == 20,
                        "actor_has_same_damaged_bow_and_known_arrows")
    wire.actor_id = before["player"]["entity_id"]
    with _right_button(display) as draw_started:
        steps.check("real_bow_draw_seen_by_peer", wire.wait_for_draw(draw_started, steps.remaining(limit=12)))
        java.wait_ticks(22)
        _capture(java, horizon, shots, "drawn")
        command(f"kill {JAVA}")
        steps.wait(lambda state: state["player"]["health"] == 0 and state["screen"]["open"], "died_during_draw")
    horizon("wait", 25)  # The death screen enables Respawn after 20 ticks.
    respawn_started = time.monotonic_ns()
    java.respawn()
    alive = steps.wait(lambda state: state["player"]["health"] == 20 and not state["screen"]["open"],
                       "local_player_alive_after_respawn")
    horizon("look-at", alive["player"]["x"], alive["player"]["y"] + 1.2, alive["player"]["z"])
    java.wait_ticks(12)
    _capture(java, horizon, shots, "respawned")
    alive = steps.observe()
    with wire.changed:
        flags = [row["flags"] for row in wire.flags if row["ns"] >= respawn_started]
        uses = [row for row in wire.uses if row["ns"] >= respawn_started]
    retained = _custody(alive)
    steps.report.update(respawned_bow={str(slot): stack for slot, stack in retained.items()},
                        respawned_peer_flags=flags, new_use_packets=uses)
    steps.check("same_bow_and_arrows_after_respawn", retained == expected)
    steps.check("no_use_requested_after_respawn", not uses)
    steps.check("peer_received_restored_actor_metadata", bool(flags))
    steps.check(PROVING_ASSERTION, all(not flag & 1 for flag in flags))

    java.look_at(8.5, 148, 13.5)
    with _right_button(display) as started:
        steps.check("genuine_fresh_draw_after_respawn", wire.wait_for_draw(started, steps.remaining(limit=12)))
        java.wait_ticks(22)
        _capture(java, horizon, shots, "fresh-draw")
    spent = {0: ("minecraft:bow", 1, 18), 1: ("minecraft:arrow", 3, 0)}
    steps.wait(lambda state: _custody(state) == spent, "fresh_release_spends_one_arrow_and_bow_durability")


def run(ctx: ProfileContext) -> dict:
    if ctx.client != "java" or ctx.platform is not None or ctx.plugins_dir is not None or ctx.extra_args:
        raise ValueError(f"{SCENARIO} requires entities --client java with no Loader or plugins")
    if not os.environ.get("KRASNOKAMEN_SERVER_BINARY") or os.environ.get("KRASNOKAMEN_JAVA_VERSION") != "26.3":
        raise ValueError(f"{SCENARIO} needs a pinned server and Java 26.3")
    timeout = 180.0 if ctx.timeout_seconds is None else ctx.timeout_seconds
    if not math.isfinite(timeout) or timeout <= 0:
        raise ValueError(f"{SCENARIO} timeout must be finite and positive")
    inputs = mixed._horizon_inputs()
    binary = _server_binary(ctx)
    content = Path(os.environ.get("KRASNOKAMEN_SERVER_VANILLA_DATA_DIR", runtime.REPO_ROOT / "data/vanilla")).resolve()
    if json.loads((content / "version.json").read_bytes())["id"] != "26.3":
        raise ValueError(f"{SCENARIO} requires 26.3 server content")
    root = ctx.artifact_dir / SCENARIO
    root.mkdir()
    for path_key, hash_key, path in (("server_binary_path", "server_binary_sha256", binary),
                                      ("horizon_client_path", "horizon_client_sha256", inputs["client"])):
        with path.open("rb") as stream:
            ctx.client_evidence.update({path_key: str(path), hash_key: hashlib.file_digest(stream, "sha256").hexdigest()})
    ctx.client_evidence.update(probe_scope=SCENARIO, headless=False)
    wire = BowWire(content)
    steps = ProbeSteps(None, root, timeout, SCENARIO)
    steps.report.update(horizon_controls=[], console=[])
    try:
        with steps, ExitStack() as stack:
            port = mixed.reserve_matrix_port()
            plugins = root / "plugins"
            plugins.mkdir()
            server = stack.enter_context(mixed.ProtocolServer(
                binary=binary, run_dir=root / "server", port=port,
                dashboard_port=mixed.reserve_matrix_port(exclude=port), vanilla_data=content,
                seed=81, view_distance=4, plugins_dir=plugins, command_timeout_seconds=25))
            server.config_overrides = {"server": {"spawn_protection": 0}}
            ctx.logs.append(str(server.log_path))
            server.start(timeout=steps.remaining(limit=75))
            stack.callback(server.stop)

            def command(text):
                reply = server.command(text)
                steps.report["console"].append([text, reply])
                return reply

            for text in ("setworldspawn 8 144 8", "difficulty peaceful", "time set noon",
                         "gamerule minecraft:spawn_mobs false", "gamerule minecraft:keep_inventory true"):
                command(text)
            proxies = {}
            for role, receive, send in (("java", None, wire.actor_packet), ("horizon", wire.peer_packet, None)):
                directory = root / f"{role}-wire"
                directory.mkdir()
                proxy = mixed.LightWireProxy(port, directory, receive, send, decode_light=False)
                proxies[role] = proxy
                stack.callback(proxy.close)
            java_root = root / "java"
            address = proxies["java"].address
            with mixed._software_gl():
                java_client, = stack.enter_context(client_group(java_root, 1, address,
                    client_profile="vanilla", timeout_seconds=steps.remaining(limit=65)))
            steps.client = java_client
            ctx.logs.extend((str(java_root / "client-00/client.log"), str(java_root / "xvfb.log")))
            require_tools(java_client.list_tools(), REQUIRED_TOOLS, SCENARIO)
            java = JavaMatrixClient(JAVA, java_client, address, root)
            display = json.loads((java_root / "group.json").read_bytes())["display"]
            horizon = mixed._start_horizon(ctx, stack, root / "horizon", inputs, steps)
            horizon("connect", proxies["horizon"].address, HORIZON)
            horizon("wait-for", "loaded", "--timeout", steps.remaining(limit=45))
            _arena(command, java, horizon)
            _play(steps, java, horizon, command, display, wire)
            for role, proxy in proxies.items():
                if proxy.errors:
                    raise RuntimeError(f"{role} bow wire failed: {proxy.errors}")
    except Exception as error:
        ctx.failure_scenario = {"scenario": steps.report, "error": str(error)}
        raise
    finally:
        (root / "bow-wire.json").write_text(json.dumps({"uses": wire.uses, "peer_flags": wire.flags}, indent=2) + "\n")
    return {"scenario": steps.report, "client_evidence": ctx.client_evidence}
