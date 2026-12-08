"""Physical dry respawn with reset-bounded metadata from both real clients."""
from __future__ import annotations

import hashlib
import json
import math
import os
import time
import uuid
from contextlib import ExitStack
from pathlib import Path

from .. import runtime
from ..java_clients import client_group
from ..java_matrix_client import JavaMatrixClient
from ..profiles import ProfileContext, _server_binary
from . import java_sprint_swim as swim
from .gameplay import require_tools
from .probe_steps import ProbeSteps

SCENARIO = "java-dry-respawn-sprint"
PROVING_ASSERTION = "respawn_never_publishes_sprint_to_either_viewer"


class RespawnWire:
    """Capture lifecycle boundaries alongside the existing raw swim wire."""

    def __init__(self, content: Path):
        self.swim = swim.SwimWire(content)
        catalog = json.loads((content / "reports/packets.json").read_bytes())["play"]["clientbound"]
        self.ids = {catalog[f"minecraft:{name}"]["protocol_id"]: name
                    for name in ("respawn", "add_entity", "remove_entities")}
        self.lifecycle = []

    def capture(self, role, direction):
        base = self.swim.capture(role, direction)

        def packet(conn, phase, ident, raw):
            if phase == "play" and direction == "clientbound" and ident in self.ids:
                kind = self.ids[ident]
                row = {"ns": time.monotonic_ns(), "role": role, "kind": kind, "raw": raw.hex()}
                if kind == "add_entity":
                    cursor = swim._Cursor(raw)
                    row["entity"] = cursor.varint()
                    row["uuid"] = str(uuid.UUID(bytes=cursor.take(16)))
                elif kind == "remove_entities":
                    cursor = swim._Cursor(raw)
                    row["entities"] = [cursor.varint() for _ in range(cursor.varint())]
                    cursor.end()
                self.lifecycle.append(row)
            base(conn, phase, ident, raw)
        return packet

    def epochs(self, since, end, actor_uuid):
        result = {}
        for role, kind in (("java", "add_entity"), ("horizon", "respawn")):
            resets = [row for row in self.lifecycle if since <= row["ns"] <= end
                      and row["role"] == role and row["kind"] == kind
                      and (kind != "add_entity" or row.get("uuid") == actor_uuid)]
            if len(resets) != 1:
                raise RuntimeError(f"{role}: expected one respawn boundary, found {resets}")
            reset = resets[0]
            entity = reset["entity"] if role == "java" else result["java"]["entity"]
            metadata = [row for row in self.swim.rows[role] if reset["ns"] <= row["ns"] <= end
                        and row["packet"] == "set_entity_data" and row["entity"] == entity]
            flags = [row["flags"] for row in metadata if "flags" in row]
            poses = [row["pose"] for row in metadata if "pose" in row]
            result[role] = {"reset": reset, "entity": entity, "end_ns": end,
                            "first_flags": flags[0] if flags else None,
                            "first_pose": poses[0] if poses else None, "metadata": metadata}
        return result


def _sample(hz, java, actor_uuid):
    start = time.monotonic_ns()
    actor = hz("state")
    actor_end = time.monotonic_ns()
    entities = java.call("minecraft_list_entities", {"radius": 32, "limit": 32})
    end = time.monotonic_ns()
    peer = next((row for row in entities["entities"] if row["entity_uuid"] == actor_uuid), None)
    return {"start_ns": start, "actor_end_ns": actor_end, "end_ns": end,
            "actor": actor, "peer": peer, "java_game_time": entities.get("game_time")}


def _alive_dry(sample, previous):
    player, peer = sample["actor"]["player"], sample["peer"]
    return (player["health"] > 0 and player["position"] != previous and peer is not None
            and peer["health"] > 0 and not peer["in_water"])


def _judge(steps, epochs, first, later, dry_reply):
    steps.check(PROVING_ASSERTION, all(
        not (row["flags"] & 0x08) for epoch in epochs.values()
        for row in epoch["metadata"] if "flags" in row))
    steps.check("living_actor_and_peer_at_dry_spawn", all(
        _alive_dry(sample, steps.report["dead"]["actor"]["player"]["position"])
        and sample["actor"]["player"]["sprinting"] is False
        and sample["peer"]["health"] == 20
        and sample["peer"]["sprinting"] is False
        and sample["peer"]["swimming"] is False
        and sample["peer"]["pose"].upper() == "STANDING"
        and all(abs(a - b) < 1 for a, b in zip(sample["actor"]["player"]["position"],
                                                (sample["peer"]["x"], sample["peer"]["y"], sample["peer"]["z"])))
        for sample in (first, later)) and "test passed" in dry_reply.lower())


def run(ctx: ProfileContext) -> dict:
    if ctx.client != "java" or ctx.platform is not None or ctx.plugins_dir is not None:
        raise ValueError(f"{SCENARIO} needs --client java without Loader or plugins")
    if ctx.extra_args or not os.environ.get("KRASNOKAMEN_SERVER_BINARY"):
        raise ValueError(f"{SCENARIO} needs a pinned KRASNOKAMEN_SERVER_BINARY and no extra arguments")
    timeout = 180.0 if ctx.timeout_seconds is None else ctx.timeout_seconds
    if not math.isfinite(timeout) or timeout <= 0:
        raise ValueError(f"{SCENARIO} timeout must be finite and positive")
    inputs = swim._horizon_inputs()
    binary = _server_binary(ctx)
    content = Path(os.environ.get("KRASNOKAMEN_SERVER_VANILLA_DATA_DIR", runtime.REPO_ROOT / "data/vanilla")).resolve()
    if json.loads((content / "version.json").read_bytes()).get("id") != "26.3":
        raise ValueError(f"{SCENARIO} needs 26.3 server content: {content}")
    root = (ctx.artifact_dir / SCENARIO).resolve()
    root.mkdir(parents=True)
    wire = RespawnWire(content)
    hashes = {}
    paths = {"server": binary, "horizon": inputs["client"], "horizon_ctl": inputs["ctl"],
             "packets": content / "reports/packets.json"}
    for name, env in (("java_client", "KRASNOKAMEN_CLIENT_JAR"),
                      ("java_agent", "KRASNOKAMEN_JAVA_AGENT_JAR"),
                      ("java_version", "KRASNOKAMEN_JAVA_VERSION_METADATA")):
        if os.environ.get(env):
            paths[name] = Path(os.environ[env])
    for name, path in paths.items():
        with path.open("rb") as stream:
            hashes[name] = {"path": str(path), "sha256": hashlib.file_digest(stream, "sha256").hexdigest()}
    ctx.client_evidence.update(server_binary_path=str(binary), server_binary_sha256=hashes["server"]["sha256"],
                               world_dir=str(root / "server/world"), seed=81, inputs=hashes,
                               probe_scope=SCENARIO, headless=False)
    steps = ProbeSteps(None, root, timeout, SCENARIO)
    steps.report.update(horizon_controls=[], console=[], input_hashes=hashes,
                        bounds="proxy packet parse precedes delivery; MCP snapshots are not simultaneous; absent metadata is unknown")
    proxies = {}
    try:
        with steps, ExitStack() as stack:
            plugins = root / "plugins"
            plugins.mkdir()
            port = swim.reserve_matrix_port()
            server = stack.enter_context(swim.ProtocolServer(
                binary=binary, run_dir=root / "server", port=port,
                dashboard_port=swim.reserve_matrix_port(exclude=port), vanilla_data=content,
                seed=81, view_distance=4, plugins_dir=plugins, command_timeout_seconds=25))
            server.config_overrides = {"server": {"spawn_protection": 0}}
            ctx.logs.append(str(server.log_path))
            server.start(timeout=steps.remaining(limit=75))
            stack.callback(server.stop)

            def command(text):
                reply = server.command(text)
                steps.report["console"].append([text, reply])
                return reply

            for text in ("setworldspawn 12 144 5", "difficulty peaceful", "time set noon",
                         "gamerule minecraft:spawn_mobs false"):
                command(text)
            for role in swim.PLAYERS:
                folder = root / f"{role}-wire"
                folder.mkdir()
                proxy = swim.LightWireProxy(server.port, folder, wire.capture(role, "clientbound"),
                                            wire.capture(role, "serverbound"), decode_light=False)
                proxies[role] = proxy
                stack.callback(proxy.close)
            jroot = root / "java"
            address = proxies["java"].address
            with swim._software_gl():
                client, = stack.enter_context(client_group(jroot, 1, address, client_profile="vanilla",
                                                           timeout_seconds=steps.remaining(limit=65)))
            steps.client = client
            ctx.logs.extend((str(jroot / "client-00/client.log"), str(jroot / "xvfb.log")))
            require_tools(client.list_tools(), swim.REQUIRED_TOOLS, SCENARIO)
            java = JavaMatrixClient("JMatrix00", client, address, root)
            java.wait_for_chunk((12, 144, 5))
            steps.report["geometry"] = swim._course(command)
            hroot = root / "horizon"
            hz = swim._start_horizon(ctx, stack, hroot, inputs, steps)
            hz("connect", proxies["horizon"].address, "HzWitness")
            hz("wait-for", "loaded", "--timeout", steps.remaining(limit=45))
            if "Horizon renderer: llvmpipe" not in (hroot / "client.log").read_text(errors="replace"):
                raise RuntimeError(f"{SCENARIO} requires the private software Horizon renderer")
            identity = java.wait_until(lambda: next((row for row in java.call("minecraft_list_entities",
                {"radius": 32, "limit": 32})["entities"] if row["name"] == "HzWitness"), None),
                description="initial Horizon incarnation", timeout_seconds=steps.remaining(limit=12))
            steps.report["identity_before"] = identity
            command("teleport JMatrix00 11.65 143.3 17 90 7")
            command("gamemode survival HzWitness")
            command("teleport HzWitness 8.5 144.15 10.0 0 0")
            hz("wait", 10)
            with swim._held(lambda key, action: hz("key", key, action), "ctrl", "w"):
                steps.report["milestone"] = wire.swim.reach("horizon", 12.75, 8)
                before = steps.report["before"] = _sample(hz, java, identity["entity_uuid"])
                steps.check("physical_underwater_sprint_established", before["actor"]["player"]["health"] > 0
                            and before["actor"]["player"]["sprinting"] is True and before["peer"] is not None
                            and before["peer"]["sprinting"] is True and before["peer"]["swimming"] is True)
                command("kill HzWitness")
            java.wait_ticks(25)
            dead = steps.report["dead"] = _sample(hz, java, identity["entity_uuid"])
            steps.check("actor_died", dead["actor"]["player"]["health"] == 0)
            since = steps.report["respawn_request_ns"] = time.monotonic_ns()
            hz("respawn")

            def ready():
                sample = _sample(hz, java, identity["entity_uuid"])
                return sample if _alive_dry(sample, dead["actor"]["player"]["position"]) else None

            first = steps.report["first_alive_dry"] = java.wait_until(
                ready, description="living recreated actor at changed dry spawn", timeout_seconds=steps.remaining(limit=25))
            steps.report["spawn"] = swim._position(command, "HzWitness", "Pos")
            dry_reply = command("execute at HzWitness if block ~ ~ ~ minecraft:air")
            shots = root / "screenshots"
            shots.mkdir()
            hz("screenshot", shots / "first-alive-dry-horizon.png")
            java.call("minecraft_screenshot", {"path": str(shots / "first-alive-dry-java.png")})
            java.wait_ticks(10)
            later = steps.report["ten_ticks_later"] = _sample(hz, java, identity["entity_uuid"])
            end = later["end_ns"]
            # Drain any callback that timestamped a packet before this sample ended.
            for proxy in proxies.values():
                proxy.query(lambda _connection: None)
            epochs = steps.report["epochs"] = wire.epochs(since, end, identity["entity_uuid"])
            for role, proxy in proxies.items():
                if proxy.errors:
                    raise RuntimeError(f"{role} wire failed: {proxy.errors}")
            _judge(steps, epochs, first, later, dry_reply)
    except Exception as error:
        ctx.failure_scenario = {"scenario": steps.report, "error": str(error)}
        raise
    finally:
        (root / "wire.json").write_text(json.dumps(wire.swim.rows, separators=(",", ":")) + "\n")
        (root / "lifecycle-wire.json").write_text(json.dumps(wire.lifecycle, indent=2) + "\n")
    return {"scenario": steps.report, "client_evidence": ctx.client_evidence}
