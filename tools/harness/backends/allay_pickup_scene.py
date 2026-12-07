"""Survival Allay sample, original dropped entity, and return to the same player."""
from __future__ import annotations

import math
import re
import uuid
from pathlib import Path
from typing import Any

from . import scene_shot
from .battle_recovery import FifoConsole
from .native_p1 import _aim
from .probe_steps import ProbeSteps

FLESH = "minecraft:rotten_flesh"
ONE_FLESH = '{count: 1, id: "' + FLESH + '"}'
EMPTY_CARGO = "Inventory: []"


def _console(probe: ProbeSteps, console: FifoConsole, command: str) -> str:
    marker = "AllayFence" + uuid.uuid4().hex
    begin = marker + "Begin"
    end = marker + "End"
    mark = console.mark()
    probe.report["fixture_commands"].append(command)
    console.send("say " + begin)
    console.send(command)
    console.send("say " + end)
    console.wait(re.escape("[Server] " + end), mark, timeout=probe.remaining())
    text = console.text_since(mark)
    return text.split("[Server] " + begin, 1)[1].split("[Server] " + end, 1)[0]


def _clock(probe: ProbeSteps, console: FifoConsole) -> int:
    reply = _console(probe, console, "time query gametime")
    match = re.search(r"The time is (\d+)", reply)
    if match is None:
        raise RuntimeError(f"allay fixture could not read authoritative game time: {reply!r}")
    return int(match[1])


def _step(probe: ProbeSteps, console: FifoConsole, count: int, expected: int) -> None:
    _console(probe, console, f"tick step {count}")
    probe.call("minecraft_wait_ticks", {"ticks": count + 8})
    observed = _clock(probe, console)
    if observed != expected:
        raise RuntimeError(f"allay fixture expected game time {expected}, observed {observed}")


def _at(probe: ProbeSteps, x: float, y: float, z: float, label: str) -> None:
    probe.wait(lambda s: abs(s["player"]["x"] - x) < 1
               and abs(s["player"]["y"] - y) < 2
               and abs(s["player"]["z"] - z) < 1, label)


def _row(probe: ProbeSteps, entity_uuid: str) -> dict[str, Any] | None:
    rows = probe.call("minecraft_list_entities", {"radius": 32, "limit": 512})["entities"]
    return next((row for row in rows if row["entity_uuid"] == entity_uuid), None)


def _stack(probe: ProbeSteps, console: FifoConsole, actor: str, slot: int, item: str, count: int,
           label: str) -> None:
    state = probe.wait(lambda s: (stack := s.get("selected_item") or {}).get("item_id") == item
                       and stack.get("count") == count, label + "_client")
    selected = _console(probe, console, f"data get entity {actor} SelectedItemSlot")
    stack = _console(probe, console, f"data get entity {actor} Inventory[{{Slot:{slot}b}}]")
    probe.check(label, bool(re.search(r"data:\s*" + str(slot) + r"\s*$", selected, re.MULTILINE))
                and item in stack and bool(re.search(r"count:\s*" + str(count) + r"\b", stack)))
    probe.report.setdefault("stack_witnesses", {})[label] = {
        "client": state["selected_item"], "server_selected": selected, "server_stack": stack}


def _has_sample(nbt: str, expected: str | None) -> bool:
    hand = re.search(r"equipment:\s*\{[^}]*mainhand:\s*\{([^}]+)\}", nbt)
    return hand is None if expected is None else (
        hand is not None and hand[1] == f'count: 1, id: "{expected}"')


def _items(probe: ProbeSteps) -> list[dict[str, Any]]:
    rows = probe.call("minecraft_list_entities", {"radius": 16, "limit": 512})["entities"]
    return [row for row in rows if row["entity_type"] == "minecraft:item"]


def _platform(probe: ProbeSteps, console: FifoConsole, actor: str) -> None:
    _console(probe, console, "gamerule minecraft:spawn_mobs false")
    _console(probe, console, "gamerule minecraft:advance_time false")
    _console(probe, console, "forceload add 2 2 25 25")
    _console(probe, console, f"gamemode spectator {actor}")
    _console(probe, console, f"tp {actor} 8.5 144 10.5")
    _at(probe, 8.5, 144, 10.5, "fixture_viewpoint")
    corners = [(x, z) for x in (2, 25) for z in (2, 25)]
    for x, z in corners:
        probe.call("minecraft_wait_for_loaded_block", {
            "x": x, "y": 143, "z": z, "timeout_seconds": probe.remaining(),
        })

    floor = _console(probe, console, "fill 2 143 2 25 143 25 minecraft:stone")
    air = _console(probe, console, "fill 2 144 2 25 149 25 minecraft:air")
    probe.report["platform_fill_replies"] = {"floor": floor, "air": air}
    filled = re.compile(r"Successfully filled [1-9]\d* block\(s\)")
    probe.check("platform_floor_fill_accepted", bool(filled.fullmatch(floor.strip())))
    # The clearing fill preflights every cell even when the entire space is already air.
    probe.check("platform_air_fill_accepted", air.strip() == "No blocks were changed"
                or bool(filled.fullmatch(air.strip())))
    for x, z in corners + [(8, 8), (8, 10), (8, 14)]:
        for y, block in ((143, "minecraft:stone"), (144, "minecraft:air")):
            observed = probe.call("minecraft_wait_for_block_state", {
                "x": x, "y": y, "z": z, "block_id": block, "timeout_seconds": probe.remaining(),
            })
            probe.check(f"platform_block_{x}_{y}_{z}", observed.get("status") == "matched"
                        and (observed.get("block") or {}).get("block_id") == block)
    _console(probe, console, f"gamemode survival {actor}")


def execute(probe: ProbeSteps, artifact: Path, _steps: list, _client: str) -> list[str]:
    console = FifoConsole(artifact)
    initial = probe.observe()
    actor = initial["player"]["entity_uuid"]
    # Same flat platform and positions as the stock game-clock comparison.
    x = z = 8
    y = 144
    _platform(probe, console, actor)
    probe.report.update(actor_uuid=actor, cases={})
    shots = []
    for case in ("matching", "wrong_sample", "no_sample"):
        allay = str(uuid.uuid4())
        _console(probe, console, "tick freeze")
        start = _clock(probe, console)
        for command in (f"clear {actor}", f"tp {actor} {x+.5} {y} {z+2.5}",
                        f"summon minecraft:allay {x+.5} {y} {z+.5} {{UUID:'{allay}',PersistenceRequired:1b}}",
                        f"item replace entity {actor} hotbar.0 with "
                        + ("minecraft:stone 1" if case == "wrong_sample" else FLESH + " 8")):
            _console(probe, console, command)
        if case == "wrong_sample":
            _console(probe, console, f"item replace entity {actor} hotbar.1 with {FLESH} 8")
        _at(probe, x+.5, y, z+2.5, case + "_near_allay")
        target: list[dict[str, Any]] = []
        def visible(_state: dict[str, Any]) -> bool:
            found = _row(probe, allay)
            if found is not None:
                target.append(found)
            return found is not None
        probe.wait(visible, case + "_allay_visible")
        probe.call("minecraft_set_hotbar_slot", {"slot": 0})
        if case != "no_sample":
            remaining = 7 if case == "matching" else 0
            sample_item = FLESH if case == "matching" else "minecraft:stone"
            _stack(probe, console, actor, 0, sample_item, remaining + 1, case + "_before_sample_use")
            identity = {key: target[0][key] for key in ("entity_id", "entity_uuid", "entity_type")}
            probe.call("minecraft_interact_entity", {**identity, "hand": "main_hand"})
            probe.call("minecraft_wait_for_inventory", {
                "item_id": sample_item, "count": remaining, "timeout_seconds": probe.remaining(),
            })
        sample = _console(probe, console, f"data get entity {allay}")
        expected = FLESH if case == "matching" else "minecraft:stone" if case == "wrong_sample" else None
        probe.check(case + "_sample", _has_sample(sample, expected))
        probe.check(case + "_cargo_starts_empty", EMPTY_CARGO in sample)
        slot = 1 if case == "wrong_sample" else 0
        before = 7 if case == "matching" else 8
        probe.call("minecraft_set_hotbar_slot", {"slot": slot})
        _stack(probe, console, actor, slot, FLESH, before, case + "_before_drop")
        _console(probe, console, f"tp {actor} {x+.5} {y} {z+6.5}")
        _at(probe, x+.5, y, z+6.5, case + "_drop_position")
        target_now = _row(probe, allay)
        probe.check(case + "_same_allay_before_drop", target_now is not None)
        _aim(probe, target_now)
        # Solo blank pad, no naturally spawned mobs and no other drop producer.
        # In this window the one exact hotbar debit must create the sole item.
        probe.check(case + "_no_competing_item", not _items(probe))
        probe.call("minecraft_drop_selected_item", {"item_id": FLESH, "count": 1})
        _stack(probe, console, actor, slot, FLESH, before - 1, case + "_after_drop")
        dropped: list[dict[str, Any]] = []
        def find_drop(_state: dict[str, Any]) -> bool:
            found = _items(probe)
            if len(found) == 1:
                dropped.append(found[0])
            return len(found) == 1
        probe.wait(find_drop, case + "_original_item_visible")
        item = dropped[0]["entity_uuid"]
        ground = _console(probe, console, f"data get entity {item}")
        probe.check(case + "_original_item_is_flesh", f"Item: {ONE_FLESH}" in ground)
        pickup_start = _row(probe, allay)
        probe.check(case + "_same_allay_at_drop", pickup_start is not None)
        distance = math.dist([pickup_start[k] for k in "xyz"], [dropped[0][k] for k in "xyz"])
        probe.check(case + "_drop_requires_pursuit", distance > 5.5)
        _console(probe, console, f"tp {actor} 25.5 {y} 25.5")
        _at(probe, 25.5, y, 25.5, case + "_actor_away")
        if _clock(probe, console) != start:
            raise RuntimeError(f"allay fixture {case} advanced game time before the first step")
        phases = []
        # Stock had the exact original item in cargo at the 80-tick observation.
        offsets = (20, 40, 80) if case == "matching" else (20, 40, 80, 120, 180, 240, 400, 600)
        prior = 0
        for tick in offsets:
            _step(probe, console, tick - prior, start + tick)
            prior = tick
            item_nbt = _console(probe, console, f"data get entity {item}")
            allay_nbt = _console(probe, console, f"data get entity {allay}")
            phases.append({"tick": tick, "game_time": start + tick, "item": item_nbt, "allay": allay_nbt})
            probe.check(case + "_sample_unchanged", _has_sample(allay_nbt, expected))
            collected = ("No entity was found" in item_nbt
                         and f"Inventory: [{ONE_FLESH}]" in allay_nbt)
            if case != "matching":
                probe.check(case + "_item_retained", f"Item: {ONE_FLESH}" in item_nbt
                            and EMPTY_CARGO in allay_nbt)
        probe.report["cases"][case] = {"allay_uuid": allay, "item_uuid": item, "sample": sample,
                                      "ground": ground, "distance_at_drop": distance, "phases": phases}
        if case == "matching":
            probe.check("matching_original_item_entered_allay", bool(collected))
            _console(probe, console, "tick unfreeze")
            _stack(probe, console, actor, slot, FLESH, before, "matching_returned_to_same_player")
            returned = _console(probe, console, f"data get entity {allay}")
            probe.report["cases"][case]["after_return"] = returned
            probe.check("matching_sample_remains_and_cargo_empty_after_return",
                        _has_sample(returned, FLESH) and EMPTY_CARGO in returned)
            shots.append(scene_shot.capture_native(probe, artifact, "allay-returned-original-drop"))
        else:
            _stack(probe, console, actor, slot, FLESH, before - 1, case + "_player_stack_unchanged")
        _console(probe, console, f"kill {allay}")
        if case != "matching":
            _console(probe, console, f"kill {item}")
        _console(probe, console, "kill @e[type=minecraft:item]")
    _console(probe, console, "tick unfreeze")
    return shots
