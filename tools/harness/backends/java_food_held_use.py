"""Real Java continuous eating with an independent Java observer and server custody."""
from __future__ import annotations

import json
import re
from contextlib import ExitStack
from pathlib import Path
from typing import Any

from ..java_clients import client_group
from ..java_matrix_client import JavaMatrixClient
from ..protocol_entities import _Cursor, _skip_metadata_value
from .java_p5 import capture
from .light_wire import LightWireProxy
from .probe_steps import ProbeSteps

SCENARIO = "java-food-held-use"
REQUIRED_TOOLS = frozenset({
    "minecraft_observe", "minecraft_wait_for_state_change", "minecraft_send_chat",
    "minecraft_set_hotbar_slot", "minecraft_press_inputs", "minecraft_wait_ticks",
    "minecraft_screenshot", "minecraft_wait_for_loaded_block", "minecraft_read_block",
})


def _server_reply(steps: ProbeSteps, command: str, marker: str) -> str:
    # The marker fences the chat ring: an older identical /data reply cannot
    # satisfy a later custody read. Recent chat is ordered newest first.
    steps.fixture(f"say {marker}")
    steps.wait(lambda state: any(marker in line for line in state["recent_chat"]),
               f"{marker}_fence")
    steps.fixture(command)

    def new_reply(state: dict[str, Any]) -> bool:
        lines = state["recent_chat"]
        fence = next((i for i, line in enumerate(lines) if marker in line), None)
        return fence is not None and any("has the following entity data:" in line for line in lines[:fence])

    state = steps.wait(new_reply, f"{marker}_data")
    lines = state["recent_chat"]
    fence = next(i for i, line in enumerate(lines) if marker in line)
    return next(line for line in lines[:fence] if "has the following entity data:" in line)


def _authoritative(steps: ProbeSteps, item: str, marker: str) -> dict[str, Any]:
    hunger = _server_reply(steps, "data get entity @s foodLevel", f"{marker}-hunger")
    stack = _server_reply(steps, "data get entity @s Inventory[{Slot:0b}]", f"{marker}-stack")
    level = re.search(r"entity data:\s*(\d+)", hunger)
    count = re.search(r"\bcount:\s*(\d+)", stack)
    if level is None or count is None or f"minecraft:{item}" not in stack:
        raise RuntimeError(f"food custody reply unavailable: {hunger!r}; {stack!r}")
    return {"hunger": int(level[1]), "count": int(count[1]), "raw": [hunger, stack]}


def run(client: Any, artifact: Path, timeout: float, port: int, data: Path) -> dict[str, Any]:
    packets = json.loads((data / "reports/packets.json").read_bytes())["play"]["clientbound"]
    metadata_id = packets["minecraft:set_entity_data"]["protocol_id"]
    wire: list[dict[str, Any]] = []
    active: str | None = None
    actor_id: int | None = None
    wire_path = artifact / "food-peer-wire.json"

    def receive(_connection: Any, phase: str, ident: int, raw: bytes) -> None:
        if phase != "play" or ident != metadata_id or active is None:
            return
        cursor = _Cursor(raw)
        if cursor.varint() != actor_id:
            return
        while (index := cursor.u8()) != 255:
            serializer = cursor.varint()
            if index == 8 and serializer == 0:
                wire.append({"case": active, "living_flags": cursor.u8()})
            else:
                _skip_metadata_value(cursor, serializer)
        cursor.end()

    try:
        with ProbeSteps(client, artifact / SCENARIO, timeout, SCENARIO) as steps:
            for command in ("difficulty normal", "gamerule minecraft:spawn_mobs false",
                            "gamerule minecraft:natural_health_regeneration false",
                            "gamemode spectator @s"):
                steps.fixture(command)
            fill_start, fill_end = "food-arena-fill-start", "food-arena-fill-end"
            steps.fixture(f"say {fill_start}")
            steps.fixture("teleport @s 8.5 144 8.5 -90 0")
            steps.call("minecraft_wait_for_loaded_block", {
                "x": 8, "y": 143, "z": 8, "timeout_seconds": steps.remaining(),
            })
            for command in ("fill 2 143 2 15 143 15 minecraft:stone",
                            "fill 2 144 2 15 150 15 minecraft:air"):
                steps.fixture(command)
            steps.fixture(f"say {fill_end}")
            replies: list[str] = []
            steps.report["arena_fill_replies"] = replies

            def fills_answered(state: dict[str, Any]) -> bool:
                chat = state["recent_chat"]
                end = next((i for i, line in enumerate(chat) if fill_end in line), None)
                if end is None:
                    return False
                start = next((i for i in range(end + 1, len(chat)) if fill_start in chat[i]), None)
                if start is None:
                    return False
                replies[:] = chat[end + 1:start]
                return True

            steps.wait(fills_answered, "arena_fill_replies_observed", record=False)
            wanted = {(8, y, z): "minecraft:stone" if y == 143 else "minecraft:air"
                      for z in (8, 10) for y in (143, 144, 145)}
            geometry: list[dict[str, Any]] = []
            steps.report["arena_geometry"] = geometry

            def arena_ready() -> bool:
                geometry[:] = [{"position": pos, "expected": block,
                    "block": steps.call("minecraft_read_block", dict(zip(("x", "y", "z"), pos)))["block_id"]}
                    for pos, block in wanted.items()]
                return all(cell["block"] == cell["expected"] for cell in geometry)

            # A reply can prove the fill was refused; an MCP timeout cannot.
            unloaded = any("Position is not loaded" in line for line in replies)
            if unloaded:
                arena_ready()
            steps.check("arena_fills_reached_loaded_chunk", not unloaded)
            steps.wait(lambda _state: arena_ready(), "arena_support_and_clearance")
            steps.fixture("gamemode survival @s")
            steps.call("minecraft_set_hotbar_slot", {"slot": 0})
            actor = steps.wait(lambda state: state["player"]["game_mode"] == "survival"
                and state["player"]["x"] == 8.5 and state["player"]["y"] == 144
                and state["player"]["z"] == 8.5 and state["player"]["on_ground"]
                and not state["player"]["in_water"] and not state["player"]["under_water"]
                and state["player"]["health"] == 20, "food_actor_on_verified_platform")["player"]
            steps.report["arena_actor"] = {key: actor[key] for key in
                ("x", "y", "z", "game_mode", "on_ground", "in_water", "under_water", "health")}
            actor_id, actor_uuid = actor["entity_id"], actor["entity_uuid"]
            with ExitStack() as stack:
                (artifact / "food-peer-wire").mkdir()
                proxy = LightWireProxy(port, artifact / "food-peer-wire", receive, decode_light=False)
                stack.callback(proxy.close)
                with client_group(artifact / "food-observer", 1, proxy.address,
                                  client_profile="vanilla", timeout_seconds=steps.remaining()) as peers:
                    peer = JavaMatrixClient("JMatrix00", peers[0], proxy.address, artifact / "food-observer")
                    steps.fixture("teleport JMatrix00 8.5 144 10.5 180 0")
                    peer.wait_for_chunk((8, 144, 10))
                    peer.wait_until(lambda: any(e.get("entity_uuid") == actor_uuid
                        and e.get("entity_id") == actor_id for e in
                        peer.call("minecraft_list_entities", {"radius": 8, "limit": 32})["entities"]),
                        description="food actor visible to observer")
                    cases = (("apple-hold", "apple", "hungry", (82,), 2),
                             ("kelp-hold", "dried_kelp", "hungry", (45,), 2),
                             ("apple-repress", "apple", "hungry", (45, 45), 2),
                             ("full-apple-hold", "apple", "full", (82,), 0))
                    steps.report.update(actor_uuid=actor_uuid, actor_entity_id=actor_id, cases={}, wire=str(wire_path))
                    for index, (case, item, hunger, durations, expected) in enumerate(cases):
                        steps.fixture(f"item replace entity @s hotbar.0 with minecraft:{item} 8")
                        if hunger == "hungry":
                            steps.fixture("effect give @s minecraft:hunger 20 255 true")
                            steps.call("minecraft_wait_ticks", {"ticks": 110})
                            steps.fixture("effect clear @s minecraft:hunger")
                        else:
                            steps.fixture("effect give @s minecraft:saturation 1 20 true")
                            steps.call("minecraft_wait_ticks", {"ticks": 24})
                        before = _authoritative(steps, item, f"food{index}before")
                        steps.check(f"{case}_fixture", before["count"] == 8 and
                                    (before["hunger"] <= 11 if hunger == "hungry" else before["hunger"] == 20))
                        active = case
                        for ticks in durations:
                            steps.call("minecraft_press_inputs", {"keys": ["use"], "ticks": ticks})
                            # Java pressInputs releases in finally; allow that release to tick.
                            steps.call("minecraft_wait_ticks", {"ticks": 6})
                        active = None
                        after = _authoritative(steps, item, f"food{index}after")
                        local = steps.observe()
                        stacks = [stack for stack in local["inventory"]
                                  if stack["slot"] == 0 and stack["item_id"] == f"minecraft:{item}"]
                        consumed = before["count"] - after["count"]
                        flags = [row["living_flags"] for row in wire if row["case"] == case]
                        steps.report["cases"][case] = {"before": before, "after": after,
                            "local_food": local["player"]["food"], "local_stacks": stacks,
                            "consumed": consumed, "peer_flags": flags}
                        capture(steps, case)
                        steps.check(f"{case}_server_consumed", consumed == expected)
                        steps.check(f"{case}_client_matches_server", len(stacks) == 1 and
                                    stacks[0]["count"] == after["count"] and
                                    local["player"]["food"] == after["hunger"])
                        if expected:
                            steps.check(f"{case}_peer_active_and_cleared", any(f & 1 for f in flags)
                                        and any(not f & 1 for f in flags))
                if proxy.errors:
                    raise RuntimeError(f"food observer wire incomplete: {proxy.errors}")
        return steps.report
    finally:
        wire_path.write_text(json.dumps(wire, indent=2) + "\n")
