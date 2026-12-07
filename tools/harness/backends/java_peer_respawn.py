"""A real Java death-screen respawn witnessed by another Java client."""
from __future__ import annotations

import json
from contextlib import ExitStack
from pathlib import Path
from typing import Any
from uuid import UUID

from ..java_clients import client_group
from ..java_matrix_client import JavaMatrixClient
from ..protocol_entities import _Cursor
from . import java_respawn_inventory
from .light_wire import LightWireProxy
from .probe_steps import ProbeSteps

SCENARIO = "java-peer-respawn"
REQUIRED_TOOLS = java_respawn_inventory.REQUIRED_TOOLS | {
    "minecraft_list_entities", "minecraft_read_block", "minecraft_wait_for_loaded_block",
}


def run(client: Any, artifact: Path, timeout: float, port: int, data: Path) -> dict[str, Any]:
    wire: list[dict[str, Any]] = []
    packets = json.loads((data / "reports/packets.json").read_bytes())["play"]["clientbound"]
    ids = {kind: packets["minecraft:" + kind]["protocol_id"]
           for kind in ("add_entity", "remove_entities", "entity_event")}
    wire_path = artifact / "peer-respawn-wire.json"
    screenshots = artifact / "screenshots"
    screenshots.mkdir(exist_ok=True)
    try:
        with ProbeSteps(client, artifact / SCENARIO, timeout, SCENARIO) as steps:
            for command in ("difficulty peaceful", "gamerule minecraft:spawn_mobs false",
                            "gamemode creative @s", "teleport @s 8.5 144 10.5",
                            "fill 2 143 2 15 143 15 minecraft:stone",
                            "fill 2 144 2 15 151 15 minecraft:air",
                            "setworldspawn 8 144 8", "spawnpoint @s 8 144 10",
                            "gamemode survival @s"):
                steps.fixture(command)
            actor = steps.call("minecraft_observe")["player"]
            actor_id = actor["entity_id"]
            actor_uuid = actor["entity_uuid"]

            def receive(_connection, phase, ident, raw):
                if phase != "play":
                    return
                if ident == ids["add_entity"]:
                    cursor = _Cursor(raw)
                    entity = cursor.varint()
                    uuid = str(UUID(bytes=cursor.take(16)))
                    if entity == actor_id:
                        wire.append({"kind": "add", "entity_id": entity, "uuid": uuid})
                elif ident == ids["remove_entities"]:
                    cursor = _Cursor(raw)
                    entities = [cursor.varint() for _ in range(cursor.varint())]
                    cursor.end()
                    if actor_id in entities:
                        wire.append({"kind": "remove", "entity_id": actor_id})
                elif ident == ids["entity_event"] and len(raw) == 5:
                    if int.from_bytes(raw[:4], "big", signed=True) == actor_id and raw[4] == 3:
                        wire.append({"kind": "death", "entity_id": actor_id})
                if len(wire) > 256:
                    raise RuntimeError(f"peer respawn observation for {actor_uuid}: more than 256 lifecycle packets")

            with ExitStack() as stack:
                (artifact / "peer-wire").mkdir()
                proxy = LightWireProxy(port, artifact / "peer-wire", receive, decode_light=False)
                stack.callback(proxy.close)
                with client_group(artifact / "observer", 1, proxy.address, client_profile="vanilla",
                                  timeout_seconds=steps.remaining()) as peers:
                    observer = JavaMatrixClient("JMatrix00", peers[0], proxy.address, artifact / "observer")
                    steps.fixture("teleport JMatrix00 8.5 144 6.5")
                    observer.wait_for_chunk((8, 144, 6))
                    observer.look_at(8.5, 145.0, 10.5)
                    wanted = {(8, y, z): "minecraft:stone" if y == 143 else "minecraft:air"
                              for z in (6, 10) for y in (143, 144, 145)}
                    observer.wait_until(
                        lambda: all(observer.read_block_state(pos)["block_id"] == block
                                    for pos, block in wanted.items()),
                        description="respawn arena support and body clearance")

                    def seen_actor():
                        entities = observer.call("minecraft_list_entities", {"radius": 16, "limit": 32})["entities"]
                        return next((entity for entity in entities
                                     if entity.get("entity_uuid") == actor_uuid), None)

                    observer.wait_until(seen_actor, description="the original actor is visible to its peer")
                    observer.call("minecraft_screenshot", {"path": str(screenshots / "peer-before-death.png")})
                    start = len(wire)
                    inventory = java_respawn_inventory.run(client, artifact, steps.remaining())
                    # Match the original field witness's post-respawn client-tick window.
                    observer.wait_ticks(25)
                    after = seen_actor()
                    observer.call("minecraft_screenshot", {"path": str(screenshots / "peer-after-respawn.png")})
                    records = wire[start:]
                    deaths = [index for index, event in enumerate(records) if event["kind"] == "death"]
                    removes = [index for index, event in enumerate(records) if event["kind"] == "remove"]
                    adds = [index for index, event in enumerate(records)
                            if event["kind"] == "add" and event["uuid"] == actor_uuid]
                    steps.report.update(actor_uuid=actor_uuid, actor_entity_id=actor_id,
                                        observer_after=after, lifecycle=records,
                                        inventory=inventory, wire=str(wire_path))
                    steps.check("peer_saw_actor_death", any(event["kind"] == "death" for event in records))
                    steps.check("peer_sees_alive_same_player", after is not None
                                and after["entity_id"] == actor_id and after["health"] == 20)
                    steps.check("peer_replaced_dead_entity_after_respawn",
                                any(death < remove < add for death in deaths for remove in removes for add in adds))
                if proxy.errors:
                    raise RuntimeError(f"peer respawn observation for {actor_uuid}: {proxy.errors}")
        return steps.report
    finally:
        wire_path.write_text(json.dumps(wire, indent=2) + "\n")
