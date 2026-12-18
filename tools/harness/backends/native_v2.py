"""Bounded native v2 gameplay probes through the ordinary MCP action owner.

Operator setup is explicit; predicates use received blocks, menus and inventory,
never a local dispatch acknowledgement. Windowed runs retain the shared capture.
"""
from __future__ import annotations

import os
import math
import uuid
from pathlib import Path
from typing import Any

from .. import scenarios as scenario_catalog
from .gameplay import require_tools
from .probe_steps import ProbeSteps, container_slot, item_count

NATIVE_SCENARIO_IDS = frozenset(
    entry.scenario_id for entry in scenario_catalog.SCENARIOS.values()
    if "tools/harness/backends/native_v2.py" in entry.sources and entry.scenario_id is not None
)
REQUIRED_TOOLS = frozenset({
    "minecraft_observe", "minecraft_wait_for_state_change", "minecraft_send_chat", "minecraft_wait_for_play",
    "minecraft_read_block", "minecraft_wait_for_block_state", "minecraft_use_item_on",
    "minecraft_set_hotbar_slot", "minecraft_wait_for_inventory", "minecraft_wait_ticks",
    "minecraft_look", "minecraft_press_inputs", "minecraft_close_screen",
    "minecraft_click_container_slot", "minecraft_quick_move_container_slot",
    "minecraft_read_item_components", "minecraft_wait_for_visible_entity",
    "minecraft_wait_for_entity_removed", "minecraft_respawn", "minecraft_list_entities",
})


def _point(origin: tuple[int, int, int], dx: int = 0, dy: int = 0, dz: int = 2) -> dict[str, int]:
    return dict(zip(("x", "y", "z"), (origin[0] + dx, origin[1] + dy, origin[2] + dz)))


def _block(steps: ProbeSteps, point: dict[str, int], block: str,
           properties: dict[str, str] | None = None) -> dict[str, Any]:
    return steps.call("minecraft_wait_for_block_state", {
        **point, "block_id": block, "properties": properties or {}, "timeout_seconds": steps.remaining(),
    })


def _set(steps: ProbeSteps, point: dict[str, int], state: str) -> None:
    steps.fixture(f"setblock {point['x']} {point['y']} {point['z']} {state}")
    _block(steps, point, state.split("[", 1)[0])


def _echo(steps: ProbeSteps, label: str) -> dict[str, Any]:
    marker = f"native v2 {uuid.uuid4().hex}"
    steps.call("minecraft_send_chat", {"message": marker, "command": False})
    return steps.wait(lambda state: marker in "\n".join(state["recent_chat"]), label)


def _standard_inventory_empty(state: dict[str, Any]) -> bool:
    """Known empty slots are omitted; unknown ordinary slots must still fail."""
    # Native slots 41/42 are auxiliary body/saddle, outside standard 0..40.
    return all(stack.get("count") == 0 for stack in state["inventory"]
               if stack.get("slot") not in (41, 42))


def _prepare(steps: ProbeSteps) -> tuple[int, int, int]:
    before = steps.wait(lambda state: state["player"]["on_ground"], "initial_grounded")
    origin = tuple(math.floor(before["player"][key]) for key in ("x", "y", "z"))
    x, y, z = origin
    steps.fixture("clear @s")
    cleared = steps.wait(_standard_inventory_empty, "fixture_standard_inventory_empty")
    steps.report["fixture_inventory_scope"] = "hotbar/main/armor/offhand (native slots 0..40)"
    steps.report["fixture_auxiliary_equipment"] = [
        stack for stack in cleared["inventory"] if stack.get("slot") in (41, 42)
    ]
    steps.fixture(f"fill {x - 5} {y - 1} {z - 12} {x + 5} {y - 1} {z + 6} minecraft:obsidian")
    steps.fixture(f"fill {x - 5} {y} {z - 12} {x + 5} {y + 5} {z + 6} minecraft:air")
    _block(steps, _point(origin, dy=-1), "minecraft:obsidian")
    _block(steps, _point(origin), "minecraft:air")
    steps.call("minecraft_set_hotbar_slot", {"slot": 8})
    steps.report.update(origin=origin, player_uuid=before["player"]["entity_uuid"],
                        dimension=before["dimension"],
                        setup="declared clear/fill/setblock/give fixtures, not earned survival")
    return origin


def _give(steps: ProbeSteps, item: str, slot: int = 0) -> None:
    steps.fixture(f"debug give {item} 1 {slot}")
    steps.call("minecraft_wait_for_inventory", {
        "item_id": item, "count": 1, "timeout_seconds": steps.remaining(),
    })


def _use(steps: ProbeSteps, point: dict[str, int], face: str = "up") -> None:
    steps.call("minecraft_use_item_on", {**point, "face": face, "hand": "main_hand"})


def _open(steps: ProbeSteps, point: dict[str, int], menu: str, slots: int) -> dict[str, Any]:
    steps.call("minecraft_set_hotbar_slot", {"slot": 8})
    _use(steps, point)
    state = steps.wait(lambda state: state["container"]["container_id"] != 0
                       and state["container"]["menu_class"] == f"net.minecraft.world.inventory.{menu}",
                       f"{menu}_received")
    steps.check(f"{menu}_slot_count", state["container"]["slot_count"] == slots)
    return state


def _click(steps: ProbeSteps, slot: int, quick: bool = False) -> dict[str, Any]:
    args: dict[str, Any] = {"slot": slot, "timeout_seconds": steps.remaining()}
    if not quick:
        args["button"] = "primary"
    return steps.call("minecraft_quick_move_container_slot" if quick else "minecraft_click_container_slot", args)


def _insert(steps: ProbeSteps, item: str, target: int) -> None:
    state = steps.observe()
    sources = [stack for stack in state["container"]["slots"]
               if stack["item_id"] == item and stack["count"] == 1 and stack["slot"] != target]
    steps.check(f"{item}_unique_source", len(sources) == 1)
    _click(steps, sources[0]["slot"])
    _click(steps, target)
    state = steps.observe()
    placed = container_slot(state, target)
    steps.check(f"{item}_inserted_{target}", placed["item_id"] == item and placed["count"] == 1
                and state["container"]["carried"]["count"] == 0 and item_count(state, item) == 0)


def _capture_ledger(steps: ProbeSteps, name: str) -> None:
    from .native_p1 import _capture

    _capture(steps, name)


def _ledger_painting(steps: ProbeSteps, origin: tuple[int, int, int]) -> None:
    from .native_p1 import _aim

    support = _point(origin, dy=1, dz=3)
    _set(steps, support, "minecraft:stone")
    _give(steps, "minecraft:painting")
    steps.call("minecraft_set_hotbar_slot", {"slot": 0})
    _use(steps, support, "north")
    target = steps.call("minecraft_wait_for_visible_entity", {
        "entity_type": "minecraft:painting", "radius": 8, "timeout_seconds": steps.remaining(),
    })
    identity = {key: target[key] for key in ("entity_id", "entity_uuid", "entity_type")}
    _aim(steps, target)
    _capture_ledger(steps, "painting-on-support")
    _set(steps, support, "minecraft:air")
    steps.call("minecraft_wait_for_entity_removed", {**identity, "timeout_seconds": steps.remaining()})
    steps.check("painting_removed_after_support_loss", True)
    _capture_ledger(steps, "painting-support-removed")


def _ledger_axe(steps: ProbeSteps, origin: tuple[int, int, int]) -> None:
    point = _point(origin)
    _give(steps, "minecraft:iron_axe")
    for source, result, properties in (
        ("minecraft:oak_log[axis=x]", "minecraft:stripped_oak_log", {"axis": "x"}),
        ("minecraft:oxidized_copper", "minecraft:weathered_copper", {}),
        ("minecraft:waxed_weathered_copper", "minecraft:weathered_copper", {}),
    ):
        _set(steps, point, source)
        steps.call("minecraft_set_hotbar_slot", {"slot": 0})
        _use(steps, point)
        _block(steps, point, result, properties)
        steps.check(f"axe_{source}_transformed", True)
        steps.call("minecraft_look_at_block", {**point, "face": "north"})
        _capture_ledger(steps, "axe-" + source.split(":", 1)[1].split("[", 1)[0])


def _ledger_sponge(steps: ProbeSteps, origin: tuple[int, int, int]) -> None:
    water = _point(origin, dx=1)
    sponge = _point(origin)
    _set(steps, water, "minecraft:water")
    steps.call("minecraft_look_at_block", {**water, "face": "north"})
    _capture_ledger(steps, "sponge-before-placement")
    _give(steps, "minecraft:sponge")
    steps.call("minecraft_set_hotbar_slot", {"slot": 0})
    _use(steps, _point(origin, dy=-1))
    _block(steps, sponge, "minecraft:wet_sponge")
    _block(steps, water, "minecraft:air")
    steps.check("sponge_placement_absorbs_adjacent_source", True)
    steps.call("minecraft_look_at_block", {**sponge, "face": "north"})
    _capture_ledger(steps, "sponge-after-placement")


def _ledger_setblock_snbt(steps: ProbeSteps, origin: tuple[int, int, int]) -> None:
    point = _point(origin)
    steps.fixture(f"setblock {point['x']} {point['y']} {point['z']} "
                  'minecraft:chest{Items:[{Slot:0b,id:"minecraft:diamond",count:7}]}')
    _block(steps, point, "minecraft:chest")
    state = _open(steps, point, "ChestMenu", 63)
    stack = container_slot(state, 0)
    _capture_ledger(steps, "setblock-snbt-chest-open")
    steps.check("setblock_snbt_chest_contains_seven_diamonds",
                stack["item_id"] == "minecraft:diamond" and stack["count"] == 7)
    _click(steps, 0, quick=True)
    state = steps.wait(lambda s: item_count(s, "minecraft:diamond") == 7,
                       "setblock_snbt_diamonds_withdrawn")
    steps.check("setblock_snbt_no_duplicate", container_slot(state, 0)["count"] == 0)
    steps.call("minecraft_close_screen")


def _ledger_summon_nbt(steps: ProbeSteps, origin: tuple[int, int, int]) -> None:
    import re

    from .native_p1 import _capture, _rows

    x, y, z = origin
    steps.fixture("gamerule spawn_mobs false")
    _echo(steps, "summon_nbt_fixtures_ordered")
    steps.fixture(f"summon minecraft:tnt {x + .5} {y + 1} {z + 2.5} {{fuse:1000s}}")
    steps.fixture(f"summon minecraft:falling_block {x + .5} {y + 2} {z + 5.5} "
                  '{BlockState:{Name:"minecraft:sand"},NoGravity:1b}')

    def at(kind: str, px: float, pz: float) -> dict | None:
        return next((row for row in _rows(steps, 16) if row["entity_type"] == kind
                     and abs(row["x"] - px) < .6 and abs(row["z"] - pz) < .6), None)

    # A refused summon is the row's symptom, so it is also a settled outcome:
    # waiting for it keeps a reverted server failing at the assertion below
    # instead of at a wait timeout.
    refusal = "Unknown or unsupported summon NBT field"

    def settled(state: dict) -> bool:
        return ((at("minecraft:tnt", x + .5, z + 2.5) is not None
                 and at("minecraft:falling_block", x + .5, z + 5.5) is not None)
                or any(refusal in line for line in state["recent_chat"]))

    steps.wait(settled, "summon_nbt_settled", timeout_seconds=20)
    tnt = at("minecraft:tnt", x + .5, z + 2.5)
    falling = at("minecraft:falling_block", x + .5, z + 5.5)
    steps.check("tnt_summon_accepts_fuse", tnt is not None)
    steps.check("falling_block_summon_accepts_block_state", falling is not None)
    if tnt is None or falling is None:
        steps.report["summon_nbt"] = {"tnt": None, "falling_block": None}
        return
    _capture(steps, "summon-nbt-entities")
    # The answer arrives, so assert the authored value (a wrong value still
    # answers). The fuse has been ticking since the summon: vanilla's default is
    # 80 and the authored 1000 can only decay slowly, so anything above 500 is
    # the authored fuse, not the default.
    steps.fixture(f"data get entity {tnt['entity_uuid']} fuse")
    state = steps.wait(lambda s: any("entity data:" in line for line in s["recent_chat"]),
                       "tnt_fuse_query_answered", timeout_seconds=20)
    steps.check("tnt_authored_fuse_is_counting_down_from_thousand",
                any((m := re.search(r"entity data: (-?\d+)s", line)) and 500 < int(m.group(1)) <= 1000
                    for line in state["recent_chat"]))
    steps.fixture(f"data get entity {falling['entity_uuid']} BlockState")
    state = steps.wait(lambda s: any("entity data:" in line and "Name" in line
                                     for line in s["recent_chat"]),
                       "falling_block_block_state_query_answered", timeout_seconds=20)
    steps.check("falling_block_authored_block_state_read_back",
                any("minecraft:sand" in line for line in state["recent_chat"]))
    steps.report["summon_nbt"] = {"tnt": tnt["entity_uuid"], "falling_block": falling["entity_uuid"]}


def _ledger_crafting_pickup(steps: ProbeSteps, origin: tuple[int, int, int]) -> None:
    point = _point(origin)
    _set(steps, point, "minecraft:crafting_table")
    steps.fixture("debug give minecraft:oak_planks 16 0")
    steps.call("minecraft_wait_for_inventory", {"item_id": "minecraft:oak_planks", "count": 16,
                                                  "timeout_seconds": steps.remaining()})
    state = _open(steps, point, "CraftingMenu", 46)
    menu_id = state["container"]["container_id"]
    sources = [s for s in state["container"]["slots"]
               if s["item_id"] == "minecraft:oak_planks" and s["count"] == 16]
    steps.check("crafting_pickup_one_source", len(sources) == 1)
    _click(steps, sources[0]["slot"])
    state = _echo(steps, "crafting_pickup_ordered")
    steps.check("crafting_menu_stays_open_after_pickup",
                state["container"]["container_id"] == menu_id
                and state["container"]["menu_class"] == "net.minecraft.world.inventory.CraftingMenu"
                and state["container"]["carried"]["item_id"] == "minecraft:oak_planks"
                and state["container"]["carried"]["count"] == 16)
    from .native_craft_drag import Pointer

    pointer = Pointer(steps.client.p4_window)
    try:
        pointer.move(80, 80)
        _capture_ledger(steps, "crafting-menu-after-pickup")
    finally:
        pointer.close()
    steps.call("minecraft_close_screen")


def _chat_has(steps: ProbeSteps, label: str, *needles: str, timeout_seconds: float = 20) -> dict[str, Any]:
    def hit(state: dict[str, Any]) -> bool:
        return any(all(needle in line for needle in needles) for line in state["recent_chat"])
    return steps.wait(hit, label, timeout_seconds=timeout_seconds)


def _ledger_spawn_protection(steps: ProbeSteps, origin: tuple[int, int, int]) -> None:
    target = _point(origin, dx=2, dz=1)
    _set(steps, target, "minecraft:stone")
    _give(steps, "minecraft:diamond_pickaxe")
    _give(steps, "minecraft:dirt", 1)
    steps.fixture("gamemode survival @s")
    steps.call("minecraft_set_hotbar_slot", {"slot": 0})
    steps.call("minecraft_look_at_block", {**target, "face": "up"})
    steps.call("minecraft_break_block", {
        **target, "face": "up", "expected_drop_item_id": "minecraft:cobblestone",
        "expected_drop_count": 0, "timeout_seconds": steps.remaining()})
    _block(steps, target, "minecraft:air")
    steps.check("operator_breaks_inside_spawn_radius", True)
    _set(steps, target, "minecraft:stone")
    # The world spawn (seed 81) is far from the probe pad: move it onto the pad
    # first, else the protected radius never covers the target cell.
    x, y, z = origin
    steps.fixture(f"setworldspawn {x} {y} {z}")
    # Console commands have no `@s`: deop the connected probe player by name,
    # else the operator snapshot keeps the actor exempt from spawn protection
    # (the probe config keeps a second operator entry so the list stays non-empty).
    from .client_probes import probe_username

    steps.fixture(f"deop {probe_username('entities')}")
    steps.call("minecraft_wait_ticks", {"ticks": 10})
    refused = False
    try:
        steps.call("minecraft_look_at_block", {**target, "face": "up"})
        steps.call("minecraft_break_block", {
            **target, "face": "up", "expected_drop_item_id": "minecraft:cobblestone",
            "expected_drop_count": 0, "timeout_seconds": 20})
    except RuntimeError:
        refused = True
    # Commands cannot observe the refusal, and the client may predict the break
    # before the server's resync arrives: wait for the block to settle, then read.
    steps.call("minecraft_wait_ticks", {"ticks": 10})
    still = steps.call("minecraft_read_block", target)
    steps.report["nonop_break_read"] = still
    steps.report["nonop_break_tool_refused"] = refused
    steps.check("nonop_break_refused_inside_spawn_radius",
                still.get("block_id") == "minecraft:stone")
    steps.call("minecraft_set_hotbar_slot", {"slot": 1})
    _use(steps, target, "up")
    steps.call("minecraft_wait_ticks", {"ticks": 10})
    above = steps.call("minecraft_read_block", _point(origin, dx=2, dy=1, dz=1))
    steps.check("nonop_place_refused_inside_spawn_radius",
                above.get("block_id") == "minecraft:air")
    steps.report["limits"] = ["Spawn radius around the world spawn; one break and one place refusal, operator control first."]


def _ledger_dragon_egg(steps: ProbeSteps, origin: tuple[int, int, int]) -> None:
    point = _point(origin)
    # The egg has gravity: a target outside the shared pad would fall out of the
    # sampled window. Extend the pad over the whole +-15/-13..+17 sample range and
    # clear the air the egg can land in.
    x, y, z = origin
    steps.fixture(f"fill {x - 16} {y - 1} {z - 16} {x + 16} {y - 1} {z + 18} minecraft:obsidian")
    steps.fixture(f"fill {x - 16} {y} {z - 16} {x + 16} {y + 7} {z + 18} minecraft:air")
    _block(steps, _point(origin, dy=-1), "minecraft:obsidian")
    _set(steps, point, "minecraft:dragon_egg")
    _use(steps, point)
    moved: dict[str, Any] | None = None
    for _ in range(12):
        moved = steps.call("minecraft_read_block", point)
        if moved.get("block_id") != "minecraft:dragon_egg":
            break
        steps.call("minecraft_wait_ticks", {"ticks": 5})
    steps.report["egg_origin_after_click"] = moved
    steps.check("egg_left_original_cell", moved is not None and moved.get("block_id") != "minecraft:dragon_egg")

    def scan_eggs() -> list[dict[str, Any]]:
        # The egg teleports within +-15 horizontal and +-7 vertical of its cell
        # (vanilla draws two bounded samples per axis). Scan 8^3 boxes: an 8^3
        # box is 512 cells, while a 16^3 box (4096 cells) came back empty for a
        # block that was there (2026-11-24), so the box size is kept well under
        # the tool's per-call cell budget.
        ex, ey, ez = point["x"], point["y"], point["z"]
        found: list[dict[str, Any]] = []
        for bx in range(-16, 16, 8):
            for by in range(-8, 8, 8):
                for bz in range(-16, 16, 8):
                    scan = steps.call("minecraft_scan_blocks", {
                        "min_x": ex + bx, "max_x": ex + bx + 7,
                        "min_y": ey + by, "max_y": ey + by + 7,
                        "min_z": ez + bz, "max_z": ez + bz + 7, "max_blocks": 512})
                    found.extend(row for row in scan.get("blocks", [])
                                 if row.get("block_id") == "minecraft:dragon_egg")
        return found

    found: list[dict[str, Any]] = []
    scans = 0
    for _ in range(8):
        steps.call("minecraft_wait_ticks", {"ticks": 10})
        scans += 1
        found = scan_eggs()
        if len(found) == 1:
            break
    steps.report["egg_scan_passes"] = scans
    steps.report["egg_targets"] = found
    steps.check("egg_teleported_exactly_once", len(found) == 1)
    steps.check("egg_not_consumed", item_count(steps.observe(), "minecraft:dragon_egg") == 0)
    steps.report["limits"] = ["One teleport inside the vanilla sample range; not the falling-block path. Scan boxes are 8^3 because a 16^3 box returned an empty result for a present block."]


def _ledger_brush(steps: ProbeSteps, origin: tuple[int, int, int]) -> None:
    point = _point(origin)
    steps.fixture(
        f"setblock {point['x']} {point['y']} {point['z']} "
        'minecraft:suspicious_sand{id:"minecraft:brushable_block",'
        'LootTable:"minecraft:archaeology/desert_pyramid",LootTableSeed:42L}')
    _block(steps, point, "minecraft:suspicious_sand", {"dusted": "0"})
    _give(steps, "minecraft:brush")
    steps.call("minecraft_set_hotbar_slot", {"slot": 0})
    steps.call("minecraft_look_at_block", {**point, "face": "up"})
    for _ in range(4):
        steps.call("minecraft_press_inputs", {"keys": ["use"], "ticks": 60})
        if steps.call("minecraft_read_block", point).get("block_id") == "minecraft:sand":
            break
    _block(steps, point, "minecraft:sand")
    steps.check("brushing_completed_to_sand", True)
    steps.call("minecraft_wait_for_visible_entity", {
        "entity_type": "minecraft:item", "radius": 8, "timeout_seconds": 30})
    steps.check("brushing_dropped_loot_item", True)
    steps.report["limits"] = ["One desert-pyramid suspicious sand; the loot drop is seen, not its table entry."]


def _ledger_infiniburn(steps: ProbeSteps, origin: tuple[int, int, int]) -> None:
    steps.fixture("weather clear")
    props = "age=14,east=false,north=false,south=false,up=false,west=false"
    nether_fire = _point(origin, dx=0, dy=1, dz=1)
    _set(steps, _point(origin, dx=0, dz=1), "minecraft:netherrack")
    _set(steps, nether_fire, f"minecraft:fire[{props}]")
    stone_fire = _point(origin, dx=3, dy=1, dz=1)
    _set(steps, _point(origin, dx=3, dz=1), "minecraft:stone")
    _set(steps, stone_fire, f"minecraft:fire[{props}]")
    steps.call("minecraft_wait_ticks", {"ticks": 120})
    eternal = steps.call("minecraft_read_block", nether_fire)
    steps.report["netherrack_fire"] = eternal
    age = eternal.get("properties", {}).get("age")
    steps.check("fire_past_age_15_survives_on_netherrack",
                eternal.get("block_id") == "minecraft:fire" and age is not None and int(age) >= 15)
    ordinary: dict[str, Any] | None = None
    for _ in range(10):
        ordinary = steps.call("minecraft_read_block", stone_fire)
        if ordinary.get("block_id") == "minecraft:air":
            break
        steps.call("minecraft_wait_ticks", {"ticks": 20})
    steps.check("fire_at_age_15_expires_on_stone",
                ordinary is not None and ordinary.get("block_id") == "minecraft:air")
    steps.report["limits"] = ["Netherrack infiniburn versus an ordinary stone control, both lit at age 14."]


def _ledger_pot_shelf(steps: ProbeSteps, origin: tuple[int, int, int]) -> None:
    pot = _point(origin, dx=0, dz=1)
    _give(steps, "minecraft:decorated_pot")
    steps.call("minecraft_set_hotbar_slot", {"slot": 0})
    _use(steps, _point(origin, dy=-1, dz=1), "up")
    _block(steps, pot, "minecraft:decorated_pot")
    steps.check("pot_placed", True)
    steps.fixture("debug give minecraft:diamond 3 1")
    steps.call("minecraft_wait_for_inventory", {
        "item_id": "minecraft:diamond", "count": 3, "timeout_seconds": steps.remaining()})
    steps.call("minecraft_set_hotbar_slot", {"slot": 1})
    _use(steps, pot, "up")
    # Read the client's own count in bounded steps and assert it, instead of
    # waiting for a change: a scenario whose verdict is a wait timeout cannot be
    # a ledger control (a timeout is unrunnable, never a red assertion), and
    # SPEC-001's product question is exactly "did one diamond leave the hand".
    counts: list[int] = []
    state = steps.observe()
    for _ in range(20):
        counts.append(item_count(state, "minecraft:diamond"))
        if counts[-1] == 2:
            break
        steps.call("minecraft_wait_ticks", {"ticks": 10})
        state = steps.observe()
    steps.report["diamond_counts_after_pot_use"] = counts
    steps.check("pot_stored_one_item", counts[-1] == 2)
    steps.fixture(f"data get block {pot['x']} {pot['y']} {pot['z']}")
    _chat_has(steps, "pot_block_entity_lists_diamond", "minecraft:diamond")
    steps.check("pot_block_entity_holds_diamond", True)
    shelf = _point(origin, dx=3, dz=1)
    _set(steps, shelf, "minecraft:oak_shelf[facing=north,waterlogged=false]")
    _give(steps, "minecraft:book", 2)
    steps.call("minecraft_set_hotbar_slot", {"slot": 2})
    _use(steps, shelf, "north")
    steps.wait(lambda state: item_count(state, "minecraft:book") == 0, "shelf_stored_book")
    steps.check("shelf_stored_book", True)
    steps.fixture(f"data get block {shelf['x']} {shelf['y']} {shelf['z']}")
    _chat_has(steps, "shelf_block_entity_lists_book", "minecraft:book")
    steps.check("shelf_block_entity_holds_book", True)
    steps.report["limits"] = ["One decorated-pot insertion and one shelf insertion, proven by block-entity reads."]


def _redstone(steps: ProbeSteps, origin: tuple[int, int, int]) -> None:
    fixtures = ((-2, "minecraft:lever[face=floor,facing=east]"),
                (-1, "minecraft:redstone_wire"), (0, "minecraft:repeater[facing=west,delay=1]"),
                (1, "minecraft:redstone_wire"), (2, "minecraft:redstone_lamp"))
    for dx, state in fixtures:
        _set(steps, _point(origin, dx=dx, dz=1), state)
    for powered in (False, True, False):
        if powered or steps.report["assertions"].get("circuit_off_received"):
            _use(steps, _point(origin, dx=-2, dz=1))
        value = "true" if powered else "false"
        for dx, block, props in ((-2, "lever", {"powered": value}),
                                 (-1, "redstone_wire", {"power": "15" if powered else "0"}),
                                 (0, "repeater", {"powered": value, "facing": "west"}),
                                 (1, "redstone_wire", {"power": "15" if powered else "0"}),
                                 (2, "redstone_lamp", {"lit": value})):
            _block(steps, _point(origin, dx=dx, dz=1), f"minecraft:{block}", props)
        steps.check(f"circuit_{'on' if powered else 'off'}_received", True)
    # Adversarial reversibility: another complete cycle cannot stick powered.
    _use(steps, _point(origin, dx=-2, dz=1))
    _block(steps, _point(origin, dx=2, dz=1), "minecraft:redstone_lamp", {"lit": "true"})
    _use(steps, _point(origin, dx=-2, dz=1))
    _block(steps, _point(origin, dx=2, dz=1), "minecraft:redstone_lamp", {"lit": "false"})
    steps.check("adversarial_second_cycle_reversible", True)


def _stations(steps: ProbeSteps, origin: tuple[int, int, int]) -> None:
    point = _point(origin)
    # Menu admission is distinct from completing each station's operation.
    for block, menu, count in (("crafting_table", "CraftingMenu", 46),
                               ("anvil", "AnvilMenu", 39),
                               ("enchanting_table", "EnchantmentMenu", 38),
                               ("crafter", "CrafterMenu", 46)):
        _set(steps, point, f"minecraft:{block}")
        _open(steps, point, menu, count)
        steps.call("minecraft_close_screen")
    _set(steps, point, "minecraft:smithing_table")
    inputs = ("minecraft:netherite_upgrade_smithing_template", "minecraft:diamond_sword",
              "minecraft:netherite_ingot")
    for slot, item in enumerate(inputs):
        _give(steps, item, slot)
    _open(steps, point, "SmithingMenu", 40)
    for slot, item in enumerate(inputs):
        _insert(steps, item, slot)
    preview = steps.wait(lambda state: container_slot(state, 3)["item_id"] == "minecraft:netherite_sword"
                         and container_slot(state, 3)["count"] == 1, "smithing_exact_preview")
    steps.check("smithing_no_early_credit", item_count(preview, "minecraft:netherite_sword") == 0)
    _click(steps, 3, quick=True)
    state = steps.wait(lambda state: item_count(state, "minecraft:netherite_sword") == 1,
                       "smithing_result_received")
    steps.check("smithing_inputs_consumed_once", all(item_count(state, item) == 0 for item in inputs)
                and all(container_slot(state, slot)["count"] == 0 for slot in range(4))
                and state["container"]["carried"]["count"] == 0)
    steps.call("minecraft_close_screen")
    for block in ("chest", "copper_chest"):
        _set(steps, point, f"minecraft:{block}")
        _open(steps, point, "ChestMenu", 63)
        _insert(steps, "minecraft:netherite_sword", 0)
        steps.call("minecraft_close_screen")
        _open(steps, point, "ChestMenu", 63)
        state = steps.observe()
        steps.check(f"{block}_reopen_preserved_one", container_slot(state, 0)["count"] == 1
                    and container_slot(state, 0)["item_id"] == "minecraft:netherite_sword"
                    and item_count(state, "minecraft:netherite_sword") == 0)
        _click(steps, 0, quick=True)
        state = steps.wait(lambda state: item_count(state, "minecraft:netherite_sword") == 1,
                           f"{block}_returned_one")
        steps.check(f"{block}_no_duplicate_or_cursor", container_slot(state, 0)["count"] == 0
                    and state["container"]["carried"]["count"] == 0)
        steps.call("minecraft_close_screen")
    steps.report["limits"] = ["anvil/enchanting/crafter menu admission only; not their recipe/button behavior"]


def _brewing(steps: ProbeSteps, origin: tuple[int, int, int]) -> None:
    point = _point(origin)
    _set(steps, point, "minecraft:brewing_stand")
    steps.fixture('give @s minecraft:potion[potion_contents={potion:"minecraft:water"}] 1')
    steps.call("minecraft_wait_for_inventory", {"item_id": "minecraft:potion", "count": 1,
                                                "timeout_seconds": steps.remaining()})
    _give(steps, "minecraft:nether_wart", 1)
    _give(steps, "minecraft:blaze_powder", 2)
    _open(steps, point, "BrewingStandMenu", 41)
    _insert(steps, "minecraft:potion", 0)
    before = steps.call("minecraft_read_item_components", {"source": "container", "slot": 0})
    steps.report["water_components"] = before
    steps.check("water_input_component", before["components"]["minecraft:potion_contents"]["potion"]
                == "minecraft:water")
    _insert(steps, "minecraft:nether_wart", 3)
    state = steps.observe()
    source = next(stack["slot"] for stack in state["container"]["slots"]
                  if stack["item_id"] == "minecraft:blaze_powder" and stack["count"] == 1)
    _click(steps, source, quick=True)
    steps.wait(lambda state: container_slot(state, 3)["count"] == 0
               and item_count(state, "minecraft:blaze_powder") == 0, "brewing_ingredient_consumed")
    after = steps.call("minecraft_read_item_components", {"source": "container", "slot": 0})
    steps.report["brewed_components"] = after
    steps.check("awkward_result_component", after["item_id"] == "minecraft:potion"
                and after["count"] == 1
                and after["components"]["minecraft:potion_contents"]["potion"] == "minecraft:awkward")
    _click(steps, 0, quick=True)
    final = steps.wait(lambda state: item_count(state, "minecraft:potion") == 1, "brewed_bottle_returned")
    steps.check("brew_conserved", all(container_slot(final, slot)["count"] == 0 for slot in range(5))
                and item_count(final, "minecraft:nether_wart") == 0
                and item_count(final, "minecraft:blaze_powder") == 0
                and final["container"]["carried"]["count"] == 0)
    steps.call("minecraft_close_screen")
    steps.report["limits"] = ["received potion components/conservation; no brewing progress/fuel HUD assertion"]


def _jukebox(steps: ProbeSteps, origin: tuple[int, int, int]) -> None:
    point = _point(origin)
    baseline = steps.call("minecraft_list_entities", {"radius": 8, "limit": 128})
    steps.check("no_preexisting_ejected_item", not any(row["entity_type"] == "minecraft:item"
                                                     for row in baseline["entities"]))
    _set(steps, point, "minecraft:jukebox")
    _block(steps, point, "minecraft:jukebox", {"has_record": "false"})
    _give(steps, "minecraft:music_disc_13")
    steps.call("minecraft_set_hotbar_slot", {"slot": 0})
    _use(steps, point)
    _block(steps, point, "minecraft:jukebox", {"has_record": "true"})
    inserted = steps.wait(lambda state: item_count(state, "minecraft:music_disc_13") == 0,
                          "record_debited_once")
    steps.call("minecraft_set_hotbar_slot", {"slot": 8})
    _use(steps, point)
    _block(steps, point, "minecraft:jukebox", {"has_record": "false"})
    # Ejection's actual item is server state, not inferred from a music event.
    item = steps.call("minecraft_wait_for_visible_entity", {
        "entity_type": "minecraft:item", "radius": 8, "timeout_seconds": steps.remaining(),
    })
    def exact_ejected(_: dict[str, Any]) -> bool:
        rows = steps.call("minecraft_list_entities", {"radius": 8, "limit": 128})["entities"]
        return any(row["entity_uuid"] == item["entity_uuid"]
                   and row.get("item") == {"item_id": "minecraft:music_disc_13", "count": 1}
                   for row in rows)
    steps.wait(exact_ejected, "uuid_fenced_exact_disc_ejected")
    steps.report.update(record_debit_inventory=inserted["inventory"], ejected_item=item,
                        limits=["record insertion/debit/ejection; no audible playback claim"])
    _echo(steps, "post_ejection_server_receipt")
    steps.check("record_not_duplicated_in_inventory", item_count(steps.observe(), "minecraft:music_disc_13") <= 1)


def _tnt_fire_light(steps: ProbeSteps, origin: tuple[int, int, int]) -> None:
    point = _point(origin)
    sample = _point(origin, dx=1)
    steps.call("minecraft_wait_ticks", {"ticks": 10})
    before = steps.call("minecraft_read_block", sample)
    steps.report["light_before"] = before
    _give(steps, "minecraft:torch")
    steps.call("minecraft_set_hotbar_slot", {"slot": 0})
    _use(steps, _point(origin, dy=-1))
    _block(steps, point, "minecraft:torch")
    # Light publications wake the same state-event producer as block updates.
    state = steps.observe()
    while True:
        after = steps.call("minecraft_read_block", sample)
        if after["block_light"] is not None and before["block_light"] is not None \
                and after["block_light"] > before["block_light"]:
            break
        steps.call("minecraft_wait_for_state_change", {"observed_version": state["state_version"],
                                                        "timeout_seconds": steps.remaining()})
        state = steps.observe()
    steps.report["light_after"] = after
    steps.check("received_block_light_increased", True)
    steps.wait(lambda state: item_count(state, "minecraft:torch") == 0, "torch_consumed_once")
    _set(steps, point, "minecraft:netherrack")
    _give(steps, "minecraft:flint_and_steel")
    steps.call("minecraft_set_hotbar_slot", {"slot": 0})
    _use(steps, point)
    _block(steps, _point(origin, dy=1), "minecraft:fire")
    steps.check("ordinary_ignition_received", True)
    _set(steps, _point(origin, dy=1), "minecraft:air")
    _set(steps, point, "minecraft:tnt")
    victim = _point(origin, dx=1)
    _set(steps, victim, "minecraft:dirt")
    _use(steps, point, "north")
    target = steps.call("minecraft_wait_for_visible_entity", {
        "entity_type": "minecraft:tnt", "radius": 8, "timeout_seconds": steps.remaining(),
    })
    identity = {key: target[key] for key in ("entity_id", "entity_uuid", "entity_type")}
    steps.call("minecraft_look", {"yaw_deg": 0, "pitch_deg": 0})
    steps.call("minecraft_press_inputs", {"keys": ["back", "sprint"], "ticks": 40})
    _block(steps, point, "minecraft:air")
    steps.call("minecraft_wait_for_entity_removed", {**identity, "timeout_seconds": steps.remaining()})
    _block(steps, victim, "minecraft:air")
    final = steps.observe()
    steps.check("tnt_blast_live_player", final["player"]["health"] is not None and final["player"]["health"] > 0)
    steps.report.update(primed_tnt=identity,
                        limits=["torch block-light, fire ignition, TNT blast; no fire-spread/extinguishing claim"])


def _dimensions(steps: ProbeSteps, origin: tuple[int, int, int]) -> None:
    identity = steps.observe()["player"]["entity_uuid"]
    steps.fixture("gamemode creative")
    steps.report["travels"] = []
    for dimension in ("the_nether", "the_end"):
        steps.fixture(f"execute in {dimension} run tp @s 8 150 8")
        arrived = steps.wait(lambda state: state["dimension"] == f"minecraft:{dimension}",
                             f"{dimension}_travel_received", wait_for_play=True)
        steps.check(f"{dimension}_identity_preserved", arrived["player"]["entity_uuid"] == identity)
        _echo(steps, f"{dimension}_own_chat")
        steps.fixture("kill")
        steps.wait(lambda state: state["player"]["health"] == 0 and state["screen"]["open"],
                   f"{dimension}_death_received")
        steps.call("minecraft_respawn", {"timeout_seconds": steps.remaining()})
        alive = steps.wait(lambda state: state["dimension"] == "minecraft:overworld"
                           and state["player"]["health"] is not None and state["player"]["health"] > 0
                           and not state["screen"]["open"], f"{dimension}_overworld_respawn",
                           wait_for_play=True)
        steps.check(f"{dimension}_respawn_uuid_preserved", alive["player"]["entity_uuid"] == identity)
        steps.report["travels"].append({"dimension": dimension, "arrived": arrived["player"],
                                          "respawned": alive["player"]})
    steps.report["limits"] = ["explicit dimension command travel and default multi-dimension death/respawn; not portal entry or dragon fight"]


def _ranged(steps: ProbeSteps, origin: tuple[int, int, int]) -> None:
    x, y, z = origin
    steps.fixture(f"fill {x - 5} {y - 1} {z + 7} {x + 5} {y - 1} {z + 14} minecraft:obsidian")
    steps.fixture(f"fill {x - 5} {y} {z + 7} {x + 5} {y + 5} {z + 14} minecraft:air")
    # Iron golems do not naturally despawn; only stationary AI is needed here.
    steps.fixture(f'summon minecraft:iron_golem {x + 0.5} {y} {z + 8.5} {{NoAI:1b}}')
    receipt = _echo(steps, "ranged_target_fixture_ordered_receipt")
    steps.report["target_fixture_chat"] = receipt["recent_chat"]
    target = steps.call("minecraft_wait_for_visible_entity", {
        "entity_type": "minecraft:iron_golem", "radius": 16, "timeout_seconds": steps.remaining(),
    })
    identity = {key: target[key] for key in ("entity_id", "entity_uuid", "entity_type")}
    steps.report["target"] = identity
    steps.report["shots"] = []
    for weapon, projectile in (("bow", "arrow"), ("crossbow", "arrow"), ("trident", "trident")):
        rows = steps.call("minecraft_list_entities", {"radius": 16, "limit": 128})["entities"]
        mob = next(row for row in rows if row["entity_uuid"] == identity["entity_uuid"])
        health = mob.get("health")
        steps.check(f"{weapon}_target_health_received", health is not None and health > 0)
        before_ids = {row["entity_uuid"] for row in rows if row["entity_type"] == f"minecraft:{projectile}"}
        player = steps.observe()["player"]
        box = mob["bounding_box"]
        dx, dz = mob["x"] - player["x"], mob["z"] - player["z"]
        dy = (box["min_y"] + box["max_y"]) / 2 - (player["y"] + 1.62)
        steps.call("minecraft_look", {
            "yaw_deg": round(math.degrees(math.atan2(-dx, dz))),
            "pitch_deg": round(-math.degrees(math.atan2(dy, math.hypot(dx, dz)))),
        })
        _give(steps, f"minecraft:{weapon}")
        if weapon != "trident":
            _give(steps, "minecraft:arrow", 1)
        steps.call("minecraft_set_hotbar_slot", {"slot": 0})
        steps.call("minecraft_press_inputs", {"keys": ["use"], "ticks": 30})
        if weapon == "crossbow":
            _echo(steps, "crossbow_load_server_receipt")
            components = steps.call("minecraft_read_item_components", {"source": "selected"})
            steps.check("crossbow_server_loaded_one",
                        len(components["components"].get("minecraft:charged_projectiles", [])) == 1)
            steps.call("minecraft_press_inputs", {"keys": ["use"], "ticks": 1})
        shot: dict[str, Any] = {}
        def new_projectile(_: dict[str, Any]) -> bool:
            for row in steps.call("minecraft_list_entities", {"radius": 24, "limit": 128})["entities"]:
                if row["entity_type"] == f"minecraft:{projectile}" and row["entity_uuid"] not in before_ids:
                    shot.update(row)
                    return True
            return False
        steps.wait(new_projectile, f"{weapon}_new_projectile_uuid")
        steps.call("minecraft_wait_for_inventory", {
            "item_id": "minecraft:trident" if weapon == "trident" else "minecraft:arrow",
            "count": 0, "timeout_seconds": steps.remaining(),
        })
        received_damage: dict[str, Any] = {}
        def damaged(_: dict[str, Any]) -> bool:
            for row in steps.call("minecraft_list_entities", {"radius": 24, "limit": 128})["entities"]:
                if all(row[key] == value for key, value in identity.items()) and row.get("health") is not None:
                    if 0 < row["health"] < health:
                        received_damage.update(row)
                        return True
            return False
        steps.wait(damaged, f"{weapon}_uuid_fenced_received_damage")
        steps.report["shots"].append({"weapon": weapon, "projectile": shot,
                                      "health_before": health, "health_after": received_damage["health"]})
    steps.report["limits"] = ["bow/crossbow/trident launch, exact ammunition debit and received target damage; no pickup/Loyalty/enchantment parity"]


def _automation_storage(steps: ProbeSteps, origin: tuple[int, int, int]) -> None:
    point = _point(origin)
    lever = _point(origin, dx=1)
    _set(steps, point, "minecraft:crafter[orientation=north_up]")
    _set(steps, lever, "minecraft:lever[face=floor,facing=north]")
    _give(steps, "minecraft:oak_log")
    _open(steps, point, "CrafterMenu", 46)
    _insert(steps, "minecraft:oak_log", 0)
    steps.call("minecraft_close_screen")
    _use(steps, lever)
    steps.call("minecraft_look", {"yaw_deg": 0, "pitch_deg": 0})
    steps.call("minecraft_press_inputs", {"keys": ["forward"], "ticks": 4})
    state = steps.wait(lambda state: item_count(state, "minecraft:oak_planks") == 4,
                       "crafter_one_pulse_four_planks_received")
    steps.check("crafter_input_debited", item_count(state, "minecraft:oak_log") == 0)
    steps.call("minecraft_wait_ticks", {"ticks": 20})
    _open(steps, point, "CrafterMenu", 46)
    held = steps.observe()
    steps.check("crafter_held_power_no_duplicate", container_slot(held, 0)["count"] == 0
                and item_count(held, "minecraft:oak_planks") == 4
                and held["container"]["carried"]["count"] == 0)
    steps.call("minecraft_close_screen")
    _set(steps, lever, "minecraft:air")
    _set(steps, point, "minecraft:oak_shelf[facing=north]")
    _give(steps, "minecraft:diamond", 0)
    steps.call("minecraft_set_hotbar_slot", {"slot": 0})
    _use(steps, point, "north")
    steps.wait(lambda state: item_count(state, "minecraft:diamond") == 0,
               "shelf_deposited_one_diamond")
    _give(steps, "minecraft:emerald", 0)
    _use(steps, point, "north")
    swapped = steps.wait(lambda state: item_count(state, "minecraft:diamond") == 1
                         and item_count(state, "minecraft:emerald") == 0,
                         "shelf_swap_returns_diamond_debits_emerald")
    steps.check("shelf_selected_returned_diamond", swapped["selected_item"]["item_id"] == "minecraft:diamond"
                and swapped["selected_item"]["count"] == 1)
    steps.call("minecraft_set_hotbar_slot", {"slot": 8})
    _use(steps, point, "north")
    final = steps.wait(lambda state: item_count(state, "minecraft:diamond") == 1
                       and item_count(state, "minecraft:emerald") == 1, "shelf_empty_hand_withdraw_exact_one")
    steps.check("shelf_selected_returned_emerald", final["selected_item"]["item_id"] == "minecraft:emerald"
                and final["selected_item"]["count"] == 1)
    steps.call("minecraft_set_hotbar_slot", {"slot": 7})
    _use(steps, point, "north")
    _echo(steps, "shelf_empty_use_ordered_receipt")
    final = steps.observe()
    steps.check("shelf_empty_no_duplicate", item_count(final, "minecraft:diamond") == 1
                and item_count(final, "minecraft:emerald") == 1 and final["selected_item"]["count"] == 0)
    _set(steps, point, "minecraft:lever[face=floor,facing=north]")
    sensor = _point(origin, dx=2)
    _set(steps, sensor, "minecraft:sculk_sensor")
    _block(steps, sensor, "minecraft:sculk_sensor", {"sculk_sensor_phase": "inactive", "power": "0"})
    _use(steps, point)
    active = _block(steps, sensor, "minecraft:sculk_sensor", {"sculk_sensor_phase": "active"})
    steps.report["sensor_active_wait"] = active
    read = steps.call("minecraft_read_block", sensor)
    steps.check("sensor_ordinary_use_vibration_power", int(read["properties"]["power"]) > 0)
    # Cooldown lasts ten ticks and can fall between two observations, so
    # an observer may legitimately see active and then inactive. The cooldown
    # phase itself is asserted by the Rust sculk tests; here the client must see
    # the pulse and then a quiet sensor.
    _block(steps, sensor, "minecraft:sculk_sensor", {"sculk_sensor_phase": "inactive", "power": "0"})
    steps.check("sensor_active_then_inactive_received", True)
    _sculk_latch(steps, origin)
    steps.report["limits"] = ["one crafter pulse/no held-power duplicate; one unpowered shelf slot swap; sensor phase, output and downward-latch cases; no powered shelf chains, shrieker/warden or visual model parity"]


def _sculk_latch(steps: ProbeSteps, origin: tuple[int, int, int], fixture=None) -> None:
    # Same downward-facing bulb geometry as the corrected matrix fixture;
    # every value below comes from received client block state.
    fixture = fixture or steps.fixture
    x, y, z = origin
    z += 8
    # Bulbs toggle: an ambient mob's footsteps can undo the intended pulse.
    fixture("gamerule doMobSpawning false")
    fixture("kill @e[type=!minecraft:player]")
    results = []
    for calibrated, distance, selected in (
        (False, 2, 0), (False, 6, 0),
        (True, 2, 10), (True, 2, 8), (True, 12, 10),
    ):
        kind = "minecraft:calibrated_sculk_sensor" if calibrated else "minecraft:sculk_sensor"
        fixture(f"fill {x - 18} {y} {z - 14} {x + 17} {y + 2} {z + 3} minecraft:air")
        fixture(f"fill {x - 18} {y - 1} {z - 14} {x + 17} {y - 1} {z + 3} minecraft:stone")
        fixture(f"setblock {x} {y} {z} {kind}" + ("[facing=north]" if calibrated else ""))
        fixture(f"fill {x + 1} {y - 1} {z} {x + 15} {y - 1} {z} minecraft:copper_bulb")
        fixture(f"fill {x + 1} {y} {z} {x + 15} {y} {z} minecraft:redstone_wire")
        # Perpendicular bulb is the historical incorrect latch geometry.
        fixture(f"setblock {x + 3} {y} {z + 1} minecraft:copper_bulb")
        # Diode FACING points toward its input, not its output.
        fixture(f"setblock {x - 1} {y} {z} minecraft:comparator[facing=east]")
        fixture(f"fill {x - 16} {y - 1} {z} {x - 2} {y - 1} {z} minecraft:copper_bulb")
        fixture(f"fill {x - 16} {y} {z} {x - 2} {y} {z} minecraft:redstone_wire")
        if calibrated:
            fixture(f"setblock {x} {y} {z + 3} minecraft:cake[bites={(14 - selected) // 2}]")
            fixture(f"setblock {x} {y} {z + 2} minecraft:comparator[facing=south]")
            fixture(f"setblock {x} {y} {z + 1} minecraft:redstone_wire")
        fixture(f"setblock {x} {y} {z - distance} minecraft:note_block")
        _echo(steps, "sculk_latch_fixture_ordered")
        steps.call("minecraft_wait_ticks", {"ticks": 45})
        sensor = {"x": x, "y": y, "z": z}
        _block(steps, sensor, kind, {"sculk_sensor_phase": "inactive"})
        _block(steps, {"x": x + 1, "y": y - 1, "z": z}, "minecraft:copper_bulb", {"lit": "false"})
        _block(steps, {"x": x - 2, "y": y - 1, "z": z}, "minecraft:copper_bulb", {"lit": "false"})
        accepts = not calibrated or selected == 10
        strength = max(1, 15 - (15 * distance // (16 if calibrated else 8))) if accepts else 0
        # Keep scheduled comparator updates on the ordinary simulation clock.
        # The preceding sensor probe observes phases; these bulbs retain the
        # entire pulse without freezing between network observations.
        fixture(f"setblock {x - 1} {y} {z - distance} minecraft:redstone_block")
        steps.call("minecraft_wait_ticks", {"ticks": distance + 45})
        _block(steps, sensor, kind, {"sculk_sensor_phase": "inactive", "power": "0"})
        note = steps.call("minecraft_read_block", {"x": x, "y": y, "z": z - distance})
        steps.check("sculk_note_powered", note["properties"]["powered"] == "true")
        horizontal = steps.call("minecraft_read_block", {"x": x + 3, "y": y, "z": z + 1})
        steps.check(f"sculk_perpendicular_control_{calibrated}_{distance}_{selected}",
                    horizontal["properties"]["lit"] == "false")
        strength_lights = []
        frequency_lights = []
        for index in range(1, 16):
            for lights, bx, expected in (
                (strength_lights, x + index, index <= strength),
                (frequency_lights, x - 1 - index, accepts and index <= 10),
            ):
                block = steps.call("minecraft_read_block", {"x": bx, "y": y - 1, "z": z})
                lit = block["properties"]["lit"] == "true"
                lights.append(lit)
                steps.check(f"sculk_latch_{calibrated}_{distance}_{selected}_{bx}", lit == expected)
        results.append({"calibrated": calibrated, "distance": distance, "selected": selected,
                        "horizontal": horizontal,
                        "strength_lights": strength_lights, "frequency_lights": frequency_lights})
    steps.report["sculk_downward_latches"] = results


def _storage_adversarial(steps: ProbeSteps, origin: tuple[int, int, int]) -> None:
    """Close with a carried stack, then swap into an occupied chest slot."""
    point = _point(origin)
    _set(steps, point, "minecraft:chest")
    _give(steps, "minecraft:diamond", 0)
    _give(steps, "minecraft:emerald", 1)
    _open(steps, point, "ChestMenu", 63)
    _insert(steps, "minecraft:diamond", 0)
    _click(steps, 0)
    carried = steps.wait(lambda state: state["container"]["carried"]["item_id"] == "minecraft:diamond"
                         and state["container"]["carried"]["count"] == 1
                         and container_slot(state, 0)["count"] == 0,
                         "adversarial_carried_diamond_received")
    steps.check("adversarial_no_early_inventory_credit", item_count(carried, "minecraft:diamond") == 0)
    steps.call("minecraft_close_screen")
    steps.wait(lambda state: state["container"]["container_id"] == 0
               and item_count(state, "minecraft:diamond") == 1
               and item_count(state, "minecraft:emerald") == 1,
               "adversarial_close_returns_carried_exactly_once")
    reopened = _open(steps, point, "ChestMenu", 63)
    steps.check("adversarial_reopen_no_hidden_duplicate", container_slot(reopened, 0)["count"] == 0
                and reopened["container"]["carried"]["count"] == 0)
    _insert(steps, "minecraft:diamond", 0)
    sources = [stack for stack in steps.observe()["container"]["slots"]
               if stack["item_id"] == "minecraft:emerald" and stack["count"] == 1]
    steps.check("adversarial_unique_emerald_source", len(sources) == 1)
    _click(steps, sources[0]["slot"])
    _click(steps, 0)
    swapped = steps.wait(lambda state: container_slot(state, 0)["item_id"] == "minecraft:emerald"
                         and container_slot(state, 0)["count"] == 1
                         and state["container"]["carried"]["item_id"] == "minecraft:diamond"
                         and state["container"]["carried"]["count"] == 1,
                         "adversarial_occupied_slot_swap_received")
    steps.check("adversarial_swap_no_inventory_duplicate",
                item_count(swapped, "minecraft:diamond") == 0
                and item_count(swapped, "minecraft:emerald") == 0)
    steps.call("minecraft_close_screen")
    steps.wait(lambda state: item_count(state, "minecraft:diamond") == 1
               and item_count(state, "minecraft:emerald") == 0,
               "adversarial_swap_close_returns_only_carried")
    reopened = _open(steps, point, "ChestMenu", 63)
    steps.check("adversarial_swap_reopen_retains_exact_emerald",
                container_slot(reopened, 0)["item_id"] == "minecraft:emerald"
                and container_slot(reopened, 0)["count"] == 1
                and reopened["container"]["carried"]["count"] == 0)
    _click(steps, 0, quick=True)
    final = steps.wait(lambda state: item_count(state, "minecraft:diamond") == 1
                       and item_count(state, "minecraft:emerald") == 1
                       and container_slot(state, 0)["count"] == 0,
                       "adversarial_final_two_items_conserved")
    steps.check("adversarial_final_cursor_empty", final["container"]["carried"]["count"] == 0)
    steps.call("minecraft_close_screen")
    steps.report["limits"] = ["one occupied-slot swap and two close-with-cursor boundaries; no crash/reconnect or full-inventory overflow"]


def _p1(steps: ProbeSteps, origin: tuple[int, int, int]) -> None:
    from . import native_p1

    native_p1.run(steps, origin, steps.report["id"].split("-", 3)[3])

def _p4(steps: ProbeSteps, origin: tuple[int, int, int]) -> None:
    from . import native_p4

    native_p4.run(steps, origin, steps.report["id"].split("-", 3)[3])


def _team_deaths(steps: ProbeSteps, origin: tuple[int, int, int]) -> None:
    from . import native_team_deaths

    native_team_deaths.run(steps, origin)


def _p5(steps: ProbeSteps, origin: tuple[int, int, int]) -> None:
    from . import native_p5

    native_p5.run(steps, origin)


def _light(steps: ProbeSteps, origin: tuple[int, int, int]) -> None:
    from . import native_light

    native_light.run(steps, origin)


def _radius(steps: ProbeSteps, origin: tuple[int, int, int]) -> None:
    from . import native_radius

    native_radius.run(steps, origin)

def _craft_drag(steps: ProbeSteps, _origin: tuple[int, int, int]) -> None:
    from . import native_craft_drag

    if not getattr(steps.client, "p4_window", None):
        raise RuntimeError("craft drag requires the harness-owned windowed Weston client")
    _give(steps, "minecraft:oak_log", 0)
    _give(steps, "minecraft:diamond", 1)
    _echo(steps, "craft_drag_fixture_ordered")
    steps.call("minecraft_open_inventory")
    steps.wait(lambda state: state["screen"]["open"]
               and state["container"]["container_id"] == 0,
               "craft_drag_real_inventory_open")
    native_craft_drag.run(steps, steps.artifact_dir.parent, steps.client.p4_window)


def _shift_double_click(steps: ProbeSteps, origin: tuple[int, int, int]) -> None:
    from . import native_shift_double_click, shift_matrix

    if not getattr(steps.client, "p4_window", None):
        raise RuntimeError("shift double-click requires the harness-owned Weston window")
    native_shift_double_click.run(steps, steps.artifact_dir.parent, steps.client.p4_window)
    shift_matrix.run(steps, origin, steps.artifact_dir.parent, steps.client.p4_window)


def _shift_components(steps: ProbeSteps, _origin: tuple[int, int, int]) -> None:
    from . import shift_matrix

    if not getattr(steps.client, "p4_window", None):
        raise RuntimeError("shift components requires the harness-owned Weston window")
    shift_matrix.run_different(steps, steps.artifact_dir.parent, steps.client.p4_window)


def _shift_chest_correction(steps: ProbeSteps, origin: tuple[int, int, int]) -> None:
    from . import shift_matrix

    if not getattr(steps.client, "p4_window", None):
        raise RuntimeError("shift chest correction requires the harness-owned Weston window")
    shift_matrix.run_chest(steps, origin, steps.artifact_dir.parent, steps.client.p4_window)


def _craft_drag_paced(steps: ProbeSteps, _origin: tuple[int, int, int]) -> None:
    from . import native_craft_drag_paced

    if not getattr(steps.client, "p4_window", None):
        raise RuntimeError("paced craft drag requires the harness-owned windowed Weston client")
    _give(steps, "minecraft:oak_log", 0)
    _echo(steps, "paced_drag_fixture_ordered")
    steps.call("minecraft_open_inventory")
    steps.wait(lambda state: state["screen"]["open"]
               and state["container"]["container_id"] == 0,
               "paced_drag_real_inventory_open")
    native_craft_drag_paced.run(steps, steps.artifact_dir.parent, steps.client.p4_window)


def _chest_drag_disconnect(steps: ProbeSteps, origin: tuple[int, int, int]) -> None:
    from . import native_chest_drag_disconnect

    native_chest_drag_disconnect.run(steps, origin, steps.artifact_dir.parent)


def _settlement_storage(steps: ProbeSteps, origin: tuple[int, int, int]) -> None:
    from . import native_settlement_storage

    native_settlement_storage.run(steps, origin)



def _destroyed_chest(steps: ProbeSteps, origin: tuple[int, int, int]) -> None:
    from .native_custody import destroyed_chest

    destroyed_chest(steps, origin)


def _destroyed_chest_race(steps: ProbeSteps, origin: tuple[int, int, int]) -> None:
    from .native_custody import destroyed_chest_race

    destroyed_chest_race(steps, origin)


def _command_persist(steps: ProbeSteps, origin: tuple[int, int, int]) -> None:
    from .native_command_persist import run

    run(steps, origin)


def _command_rows(steps: ProbeSteps, origin: tuple[int, int, int]) -> None:
    from .native_command_rows import run

    run(steps, origin)


def _duplicate_login(steps: ProbeSteps, origin: tuple[int, int, int]) -> None:
    from .native_duplicate_login import run

    run(steps, origin)


def _corrupt_block_entities(steps: ProbeSteps, origin: tuple[int, int, int]) -> None:
    from .native_corrupt_block_entities import run

    run(steps, origin)


def _corrupt_chunk_near_camera(steps: ProbeSteps, origin: tuple[int, int, int]) -> None:
    from .native_corrupt_block_entities import run_near_camera

    run_near_camera(steps, origin)


def _mount_beside_refused_column(steps: ProbeSteps, origin: tuple[int, int, int]) -> None:
    from .native_mount_refused_column import run

    run(steps, origin)


def _promotion_banner(steps: ProbeSteps, origin: tuple[int, int, int]) -> None:
    from .native_promotion_items import banner_placement

    banner_placement(steps, origin)


def _promotion_mobs(steps: ProbeSteps, origin: tuple[int, int, int]) -> None:
    from .native_promotion_mobs import run

    run(steps, origin, steps.report["id"].removeprefix("native-v2-"))


def _promotion_commands(steps: ProbeSteps, origin: tuple[int, int, int]) -> None:
    from .native_promotion_commands import run

    run(steps, origin)


def _promotion_wave1(steps: ProbeSteps, origin: tuple[int, int, int]) -> None:
    from .native_promotion_wave1 import run

    run(steps, origin, steps.report["id"].removeprefix("native-v2-"))



def _frozen_witness(steps: ProbeSteps, origin: tuple[int, int, int]) -> None:
    from .native_frozen_witness import run

    run(steps, origin)


def _map_marker_region(steps: ProbeSteps, origin: tuple[int, int, int]) -> None:
    from .native_map_marker_region import run

    run(steps, origin)


def _control_q(steps: ProbeSteps, origin: tuple[int, int, int]) -> None:
    from .native_control_q import run

    run(steps, origin)


def _promotion_maps(steps: ProbeSteps, origin: tuple[int, int, int]) -> None:
    from .native_promotion_maps import run

    run(steps, origin, steps.report["id"].removeprefix("native-v2-map-"))


def _promotion_cursor(steps: ProbeSteps, origin: tuple[int, int, int]) -> None:
    from .native_promotion_items import cursor_close

    cursor_close(steps, origin)


def _promotion_world(steps: ProbeSteps, origin: tuple[int, int, int]) -> None:
    from .native_promotion_world import run

    run(steps, origin, steps.report["id"].removeprefix("native-v2-"))


def _promotion_custody(steps: ProbeSteps, origin: tuple[int, int, int]) -> None:
    from .native_promotion_custody import run

    run(steps, origin, steps.report["id"])


def _camel_saddle(steps: ProbeSteps, origin: tuple[int, int, int]) -> None:
    from .native_camel_saddle import run

    run(steps, origin)


def _happy_ghast(steps: ProbeSteps, origin: tuple[int, int, int]) -> None:
    from .native_happy_ghast import run
    run(steps, origin)


def _mob_metadata(steps: ProbeSteps, origin: tuple[int, int, int]) -> None:
    from .native_mob_metadata import run
    run(steps, origin)


def _player_input(steps: ProbeSteps, origin: tuple[int, int, int]) -> None:
    from . import native_player_input

    if not getattr(steps.client, "p4_window", None):
        raise RuntimeError("player-input probes require the owned native window")
    kind = steps.report["id"].removeprefix("native-v2-input-")
    {"menus": native_player_input.menus, "camera": native_player_input.camera,
     "pick": native_player_input.pick, "sand": native_player_input.sand}[kind](steps, origin)


def _lease_navigation(steps: ProbeSteps, origin: tuple[int, int, int]) -> None:
    from .native_lease_navigation import run

    run(steps, origin)


def _ledger_tag_refusals(steps: ProbeSteps, origin: tuple[int, int, int]) -> None:
    from .native_ledger_tags import run

    run(steps, origin)


def _ledger_lectern(steps: ProbeSteps, origin: tuple[int, int, int]) -> None:
    from .native_ledger_lectern import run

    run(steps, origin)


def _ledger_op_selector(steps: ProbeSteps, origin: tuple[int, int, int]) -> None:
    from .native_ledger_op_selector import run

    run(steps, origin)


def _ledger_donkey_cargo(steps: ProbeSteps, origin: tuple[int, int, int]) -> None:
    from .native_ledger_donkey_cargo import run

    run(steps, origin)


def _ledger_copper_chest(steps: ProbeSteps, origin: tuple[int, int, int]) -> None:
    from .native_ledger_copper_chest import run

    run(steps, origin)


def _ledger_tag_duplicates(steps: ProbeSteps, origin: tuple[int, int, int]) -> None:
    from .native_ledger_tag_duplicates import run

    run(steps, origin)


def _ledger_hopper_vehicle(steps: ProbeSteps, origin: tuple[int, int, int]) -> None:
    from .native_ledger_hopper_vehicle import run

    run(steps, origin)


def _ledger_potion_custom(steps: ProbeSteps, origin: tuple[int, int, int]) -> None:
    from .native_ledger_potion_custom import run

    run(steps, origin)


def _ledger_sculk_downward(steps: ProbeSteps, origin: tuple[int, int, int]) -> None:
    from .native_ledger_sculk_downward import run

    run(steps, origin)


def _ledger_mob_attack(steps: ProbeSteps, origin: tuple[int, int, int]) -> None:
    from .native_ledger_mob_attack import run

    run(steps, origin)


def _ledger_map_pocket(steps: ProbeSteps, origin: tuple[int, int, int]) -> None:
    from .native_ledger_map_pocket import run

    run(steps, origin)


def _ledger_daylight_detector(steps: ProbeSteps, origin: tuple[int, int, int]) -> None:
    from .native_ledger_daylight_detector import run

    run(steps, origin)


def _ledger_summon_horse_cargo(steps: ProbeSteps, origin: tuple[int, int, int]) -> None:
    from .native_ledger_summon_horse_cargo import run

    run(steps, origin)


def _ledger_gravity_tick(steps: ProbeSteps, origin: tuple[int, int, int]) -> None:
    from .native_ledger_gravity_tick import run

    run(steps, origin)


def _ledger_forceload_ring(steps: ProbeSteps, origin: tuple[int, int, int]) -> None:
    from .native_ledger_forceload_ring import run

    steps.fixture("forceload remove all")
    run(steps, origin)


def _ledger_datapack_hover(steps: ProbeSteps, origin: tuple[int, int, int]) -> None:
    from .native_ledger_datapack_hover import run

    run(steps, origin)


def _ledger_freeze_export(steps: ProbeSteps, origin: tuple[int, int, int]) -> None:
    from .native_ledger_freeze_export import run

    run(steps, origin)


def _donkey_saddle_seat(steps: ProbeSteps, origin: tuple[int, int, int]) -> None:
    from .native_equine_seat import run

    run(steps, origin)


def _survival_loot(steps: ProbeSteps, origin: tuple[int, int, int]) -> None:
    from . import native_survival_loot

    name = steps.report["id"].removeprefix("native-v2-survival-")
    {"path": native_survival_loot.path, "gravel": native_survival_loot.gravel,
     "wheat": native_survival_loot.wheat}[name](steps, origin)


RUNNERS = {
    "native-v2-survival-path": _survival_loot,
    "native-v2-survival-gravel": _survival_loot,
    "native-v2-survival-wheat": _survival_loot,
    "native-v2-happy-ghast-harness": _happy_ghast,
    "native-v2-camel-saddle-attachment": _camel_saddle,
    "native-v2-donkey-saddle-seat": _donkey_saddle_seat,
    "native-v2-mob-metadata-spot": _mob_metadata,
    "native-v2-input-menus": _player_input,
    "native-v2-input-camera": _player_input,
    "native-v2-input-pick": _player_input,
    "native-v2-input-sand": _player_input,
    "native-v2-lease-navigation": _lease_navigation,
    "native-v2-ledger-painting": _ledger_painting,
    "native-v2-ledger-axe": _ledger_axe,
    "native-v2-ledger-sponge": _ledger_sponge,
    "native-v2-ledger-setblock-snbt": _ledger_setblock_snbt,
    "native-v2-summon-nbt": _ledger_summon_nbt,
    "native-v2-ledger-crafting-pickup": _ledger_crafting_pickup,
    "native-v2-ledger-spawn-protection": _ledger_spawn_protection,
    "native-v2-ledger-dragon-egg": _ledger_dragon_egg,
    "native-v2-ledger-brush": _ledger_brush,
    "native-v2-ledger-infiniburn": _ledger_infiniburn,
    "native-v2-ledger-pot-shelf": _ledger_pot_shelf,
    "native-v2-ledger-tag-refusals": _ledger_tag_refusals,
    "native-v2-ledger-lectern": _ledger_lectern,
    "native-v2-ledger-op-selector": _ledger_op_selector,
    "native-v2-ledger-donkey-cargo": _ledger_donkey_cargo,
    "native-v2-ledger-copper-chest-open": _ledger_copper_chest,
    "native-v2-ledger-tag-duplicates": _ledger_tag_duplicates,
    "native-v2-frozen-witness": _frozen_witness,
    "native-v2-map-markers": _map_marker_region,
    "native-v2-control-q-stack": _control_q,
    "native-v2-ledger-hopper-vehicle": _ledger_hopper_vehicle,
    "native-v2-ledger-potion-custom": _ledger_potion_custom,
    "native-v2-ledger-sculk-downward": _ledger_sculk_downward,
    "native-v2-ledger-datapack-hover": _ledger_datapack_hover,
    "native-v2-ledger-forceload-ring": _ledger_forceload_ring,
    "native-v2-ledger-summon-horse-cargo": _ledger_summon_horse_cargo,
    "native-v2-ledger-daylight-detector": _ledger_daylight_detector,
    "native-v2-ledger-map-pocket": _ledger_map_pocket,
    "native-v2-ledger-mob-attack": _ledger_mob_attack,
    "native-v2-ledger-gravity-tick": _ledger_gravity_tick,
    "native-v2-ledger-freeze-export": _ledger_freeze_export,
    "native-v2-map-frame-waypoint": _promotion_maps,
    "native-v2-map-framed-render": _promotion_maps,
    "native-v2-map-banner-removal": _promotion_maps,
    "native-v2-map-locked-banners": _promotion_maps,
    "native-v2-map-pumpkin-hiding": _promotion_maps,
    "native-v2-map-terrain-shading": _promotion_maps,
    "native-v2-map-nether-terrain": _promotion_maps,
    "native-v2-map-inventory-player-markers": _promotion_maps,
    "native-v2-banner-placement": _promotion_banner,
    "native-v2-snow-golem-shear": _promotion_mobs,
    "native-v2-peaceful-removal": _promotion_mobs,
    "native-v2-command-score-store": _promotion_commands,
    "native-v2-summon-age": _promotion_wave1,
    "native-v2-data-query": _promotion_wave1,
    "native-v2-death-messages": _promotion_wave1,
    "native-v2-score-food": _promotion_wave1,
    "native-v2-spawner-egg": _promotion_wave1,
    "native-v2-golem": _promotion_wave1,
    "native-v2-axolotl-play-dead": _promotion_wave1,
    "native-v2-dolphin-treasure": _promotion_wave1,
    "native-v2-goat-ram": _promotion_wave1,
    "native-v2-golem-gossip": _promotion_wave1,
    "native-v2-cursor-close": _promotion_cursor,
    "native-v2-custody-mount-export": _promotion_custody,
    "native-v2-p2-optional-pack": _promotion_custody,
    "native-v2-console-shutdown": _promotion_world,
    "native-v2-end-restart": _promotion_world,
    "native-v2-entity-gallery": _promotion_world,
    "native-v2-destroyed-chest": _destroyed_chest,
    "native-v2-destroyed-chest-race": _destroyed_chest_race,
    "native-v2-duplicate-login": _duplicate_login,
    "native-v2-command-rows": _command_rows,
    "native-v2-command-persist": _command_persist,
    "native-v2-corrupt-block-entities": _corrupt_block_entities,
    "native-v2-corrupt-chunk-near-camera": _corrupt_chunk_near_camera,
    "native-v2-mount-beside-refused-column": _mount_beside_refused_column,
    "native-v2-craft-drag": _craft_drag,
    "native-v2-craft-drag-paced": _craft_drag_paced,
    "native-v2-shift-double-click": _shift_double_click,
    "native-v2-shift-components": _shift_components,
    "native-v2-shift-chest-correction": _shift_chest_correction,
    "native-v2-chest-drag-disconnect": _chest_drag_disconnect,
    "native-v2-settlement-storage": _settlement_storage,
    "native-v2-redstone": _redstone, "native-v2-stations": _stations,
    "native-v2-brewing": _brewing, "native-v2-jukebox": _jukebox,
    "native-v2-tnt-fire-light": _tnt_fire_light, "native-v2-dimensions": _dimensions,
    "native-v2-ranged": _ranged,
    "native-v2-automation-storage": _automation_storage,
    "native-v2-storage-adversarial": _storage_adversarial,
    "native-v2-p1-armor-stand": _p1,
    "native-v2-p1-signs": _p1,
    "native-v2-p1-piglin": _p1,
    "native-v2-p1-trader": _p1,
    "native-v2-p1-leaves": _p1,
    "native-v2-p1-helmet-equip": _p1,
    "native-v2-p1-player-observer": _p1,
    "native-v2-p2-slime": _p1,
    "native-v2-p2-enderman": _p1,
    "native-v2-p2-fishing": _p1,
    "native-v2-p2-creaking": _p1,
    "native-v2-p4-nameplates": _p4,
    "native-v2-p4-advancements": _p4,
    "native-v2-p4-damage": _p4,
    "native-v2-p4-identities": _p4,
    "native-v2-p4-death-protection": _p4,
    "native-v2-p4-totem": _p4,
    "native-v2-team-deaths": _team_deaths,
    "native-v2-p4-hopper": _p4,
    "native-v2-p4-statistics": _p4,
    "native-v2-p5-humanoid-armor": _p5,
    "native-v2-light-seam": _light,
    "native-v2-radius-full-view": _radius,
}


def run(client: Any, artifact: Path, timeout: float, scenario: str) -> dict[str, Any]:
    if scenario not in RUNNERS:
        raise ValueError(f"unknown native v2 scenario: {scenario}")
    require_tools(client.list_tools(), REQUIRED_TOOLS, scenario)
    with ProbeSteps(client, artifact / scenario, timeout, scenario) as steps:
        if os.environ.get("BREAK_DL_AUTH"):
            # BREAK_DL_AUTH breaker glue (not for merge): unlock the first session before fixtures.
            steps.call("minecraft_send_chat", {"message": "register hunter2-pass hunter2-pass", "command": True})
            steps.wait(lambda state: any("Successfully registered" in line for line in state["recent_chat"]),
                       "break_auth_registered")
        origin = _prepare(steps)
        RUNNERS[scenario](steps, origin)
        final = _echo(steps, "final_ordered_server_chat_receipt")
        steps.check("player_identity_stable", final["player"]["entity_uuid"] == steps.report["player_uuid"])
        steps.report.update(evidence_domain="received_native_state; graphical only with --windowed capture",
                            final_inventory=final["inventory"], final_dimension=final["dimension"])
    return steps.report
