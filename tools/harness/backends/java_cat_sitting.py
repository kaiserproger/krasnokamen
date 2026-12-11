"""Witness a tamed cat's sit order and visible pose across a flooded basin."""
from __future__ import annotations

import hashlib
import json
import os
import re
from contextlib import ExitStack
from pathlib import Path
from uuid import UUID

from .. import runtime
from ..java_clients import client_group
from ..java_matrix_client import JavaMatrixClient
from ..profiles import ProfileContext, _server_binary
from ..protocol_entities import _Cursor, _skip_metadata_value
from .java_p5 import capture
from .light_wire import LightWireProxy
from .probe_steps import ProbeSteps
from .protocol_lifecycle import ProtocolServer, reserve_matrix_port

SCENARIO = "java-cat-sitting"
PROVING_ASSERTION = "flooded_ordered_cat_stops_rendering_seated"
PLAYER = "JMatrix00"
BASINS = {"ordered": 8, "standing": 16}


class CatWire:
    def __init__(self, content):
        packets = json.loads((content / "reports/packets.json").read_bytes())["play"]["clientbound"]
        registry = json.loads((content / "reports/registries.json").read_bytes())
        self.add = packets["minecraft:add_entity"]["protocol_id"]
        self.metadata = packets["minecraft:set_entity_data"]["protocol_id"]
        self.cat = registry["minecraft:entity_type"]["entries"]["minecraft:cat"]["protocol_id"]
        self.uuids, self.flags = {}, {}
        self.samples = []

    def observe(self, _connection, phase, packet, payload):
        if phase != "play" or packet not in (self.add, self.metadata):
            return
        cur = _Cursor(payload)
        entity = cur.varint()
        if packet == self.add:
            identity = cur.take(16)
            if cur.varint() == self.cat:
                self.uuids[entity] = str(UUID(bytes=identity))
            return
        if entity not in self.uuids:
            return
        while (index := cur.u8()) != 255:
            serializer = cur.varint()
            if index == 18:
                if serializer != 0:
                    raise ValueError("cat tamable flags must be a metadata byte")
                identity = self.uuids[entity]
                flags = cur.u8()
                self.flags[identity] = flags
                self.samples.append({"uuid": identity, "flags": flags, "packet": payload.hex()})
                return
            _skip_metadata_value(cur, serializer)
        cur.end()


def _values(reply):
    return reply.strip().rsplit("[", 1)[1].removesuffix("]").split(",")


def _cat_sample(server, x):
    target = f"@e[type=minecraft:cat,x={x},y=144,z=8,distance=..5,limit=1]"
    identity = _values(server.query(f"data get entity {target} UUID"))
    identity[0] = identity[0].removeprefix("I;")
    value = UUID(bytes=b"".join((int(part) & 0xffffffff).to_bytes(4, "big") for part in identity))
    position = [float(part.strip().removesuffix("d")) for part in _values(server.query(f"data get entity {target} Pos"))]
    sitting = int(server.query(f"data get entity {target} Sitting").strip().split()[-1].removesuffix("b"))
    return {"uuid": str(value), "position": position, "sitting_order": sitting}


def _fixture(server, owner):
    server.command("fill 5 143 3 19 143 4 minecraft:stone")
    for label, x in BASINS.items():
        server.command(f"fill {x - 3} 143 5 {x + 3} 147 11 minecraft:glass outline")
        server.command(f"fill {x - 2} 144 6 {x + 2} 147 10 minecraft:air")
        server.command(f"summon cat {x + .5} 144 8.5 {{Owner:{owner},Sitting:{int(label == 'ordered')}b,PersistenceRequired:1b}}")
    server.command("tick freeze")


def _ticks(server):
    return int(re.findall(r"\d+", server.query("time query gametime"))[-1])


def _observe(steps, server, java, proxy, wire, owner):
    _fixture(server, owner)
    stages = steps.report["stages"] = {}
    for stage in ("dry", "flooded", "drained"):
        if stage != "dry":
            fluid = "water" if stage == "flooded" else "air"
            for x in BASINS.values():
                server.command(f"fill {x - 2} 144 6 {x + 2} 146 10 minecraft:{fluid}")
                for y in (144, 145, 146):
                    if "pass" not in server.query(f"execute if block {x} {y} 8 {fluid}").lower():
                        raise RuntimeError(f"{stage}: incorrect fluid column at {(x, y, 8)}")
        before = _ticks(server)
        server.command("tick step 40")
        java.call("minecraft_wait_ticks", {"ticks": 48})
        elapsed = _ticks(server) - before
        if elapsed != 40:
            raise RuntimeError(f"{stage}: stepped {elapsed} game ticks, expected 40")
        cats = {}
        for label, x in BASINS.items():
            row = _cat_sample(server, x)
            java.teleport_to(x + .5, 145.5 if stage == "flooded" else 144.05, 4.5)
            java.look_at(*row["position"])
            row["frame"] = capture(steps, f"{stage}-{label}")
            row["wire_flags"] = wire.flags.get(row["uuid"])
            cats[label] = row
        stages[stage] = {"ticks": elapsed, **cats}
    if proxy.errors or any(rows[label]["wire_flags"] is None for rows in stages.values() for label in BASINS):
        raise RuntimeError(f"missing cat metadata in the Java wire witness: {proxy.errors}")
    for label in BASINS:
        animals = [rows[label] for rows in stages.values()]
        steps.check(f"{label}_identity_and_sit_order_retained",
                    len({row["uuid"] for row in animals}) == 1
                    and all(row["sitting_order"] == int(label == "ordered") for row in animals))
        y = [row["position"][1] for row in animals]
        steps.check(f"{label}_rises_and_lands", abs(y[0] - 144) < .02 and y[1] >= 144.5 and abs(y[2] - 144) < .02)
    steps.check("standing_cat_does_not_sit", all(rows["standing"]["wire_flags"] == 4 for rows in stages.values()))
    steps.check("ordered_cat_sits_on_dry_ground", all(stages[name]["ordered"]["wire_flags"] == 5 for name in ("dry", "drained")))
    steps.check(PROVING_ASSERTION, stages["flooded"]["ordered"]["wire_flags"] == 4)


def run(ctx: ProfileContext) -> dict:
    if ctx.client != "java" or os.environ.get("KRASNOKAMEN_JAVA_VERSION") != "26.3":
        raise ValueError(f"{SCENARIO} requires the stock Java 26.3 client")
    binary = _server_binary(ctx)
    content = Path(os.environ.get("KRASNOKAMEN_SERVER_VANILLA_DATA_DIR", runtime.REPO_ROOT / "data/vanilla")).resolve()
    if json.loads((content / "version.json").read_bytes())["id"] != "26.3":
        raise ValueError(f"{SCENARIO} needs 26.3 server content")
    root = ctx.artifact_dir / SCENARIO
    plugins = root / "plugins"
    plugins.mkdir(parents=True)
    with binary.open("rb") as source:
        ctx.client_evidence.update(server_binary_path=str(binary),
                                   server_binary_sha256=hashlib.file_digest(source, "sha256").hexdigest(),
                                   headless=False, seed=81, probe_scope=SCENARIO)
    timeout = ctx.timeout_seconds or 90
    wire = CatWire(content)
    steps = ProbeSteps(None, root, timeout, SCENARIO)
    ctx.failure_scenario = steps.report
    try:
        with steps, ExitStack() as stack:
            port = reserve_matrix_port()
            server = stack.enter_context(ProtocolServer(
                binary=binary, run_dir=root / "server", port=port, vanilla_data=content, seed=81,
                view_distance=4, plugins_dir=plugins, command_timeout_seconds=20))
            ctx.logs.append(str(server.log_path))
            server.start(timeout=steps.remaining(limit=45))
            stack.callback(server.stop)
            server.command("setworldspawn 12 144 12")
            server.command("gamerule minecraft:spawn_mobs false")
            wire_root = root / "wire"
            wire_root.mkdir()
            proxy = LightWireProxy(server.port, wire_root, wire.observe, decode_light=False)
            stack.callback(proxy.close)
            client, = stack.enter_context(client_group(root / "java", 1, proxy.address,
                                                       client_profile="vanilla", timeout_seconds=steps.remaining(limit=45)))
            steps.client = client
            java = JavaMatrixClient(PLAYER, client, proxy.address, root, fixture_command=server.command)
            java.wait_for_chunk((12, 144, 12))
            server.command(f"gamemode creative {PLAYER}")
            reply = server.query(f"data get entity {PLAYER} UUID")
            owner = re.search(r"\[I;[^]]+\]", reply)
            if owner is None:
                raise RuntimeError(f"cannot read owner UUID: {reply}")
            _observe(steps, server, java, proxy, wire, owner[0])
    finally:
        (root / "cat-wire.json").write_text(json.dumps(wire.samples) + "\n")
    return {"scenario": steps.report, "client_evidence": ctx.client_evidence}
