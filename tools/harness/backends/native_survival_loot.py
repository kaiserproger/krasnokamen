"""Real-player witnesses for path creation and block loot regressions."""
from __future__ import annotations

from .probe_steps import item_count
from .native_v2 import _block, _give, _point, _set, _use
from .native_p1 import _capture


def path(steps, origin):
    point = _point(origin)
    steps.fixture("gamemode survival @s")
    _give(steps, "minecraft:iron_shovel")
    steps.call("minecraft_set_hotbar_slot", {"slot": 0})
    for damage, source in enumerate(("minecraft:grass_block", "minecraft:dirt"), 1):
        _set(steps, point, source)
        _use(steps, point)
        steps.call("minecraft_wait_ticks", {"ticks": 5})
        actual = steps.call("minecraft_read_block", point)
        steps.check(f"path_from_{source}", actual.get("block_id") == "minecraft:dirt_path")
        selected = steps.observe().get("selected_item") or {}
        steps.check(f"shovel_wear_{damage}",
                    selected.get("item_id") == "minecraft:iron_shovel" and selected.get("damage") == damage)
    steps.report["shovel_after"] = steps.call("minecraft_read_item_components", {"source": "selected"})
    _block(steps, point, "minecraft:dirt_path")
    _capture(steps, "survival-path")


def _mine(steps, point, block):
    _set(steps, point, block)
    result = steps.call("minecraft_break_block", {
        **point, "face": "up", "expected_drop_item_id": "minecraft:air",
        "expected_drop_count": 0, "timeout_seconds": steps.remaining(),
    })
    steps.check("block_was_mined", result.get("became_air") is True)
    steps.call("minecraft_wait_ticks", {"ticks": 5})


def _count(steps, item):
    inventory = item_count(steps.observe(), item)
    entities = steps.call("minecraft_list_entities", {"radius": 8, "limit": 128})["entities"]
    ground = sum(int(row.get("item", {}).get("count", 0)) for row in entities
                 if row.get("item", {}).get("item_id") == item)
    return inventory + ground


def gravel(steps, origin):
    point = _point(origin)
    steps.fixture("gamemode survival @s")
    _give(steps, "minecraft:diamond_shovel")
    steps.call("minecraft_set_hotbar_slot", {"slot": 0})
    steps.fixture("enchant @s minecraft:fortune 3")
    _mine(steps, point, "minecraft:gravel")
    count = _count(steps, "minecraft:flint")
    steps.report["fortune_three_flint"] = count
    steps.check("fortune_three_gravel_drops_flint", count == 1)
    _capture(steps, "survival-gravel")


def wheat(steps, origin):
    point = _point(origin)
    steps.fixture("gamemode survival @s")
    steps.fixture("gamerule random_tick_speed 0")
    _set(steps, _point(origin, dy=-1), "minecraft:farmland[moisture=7]")
    _give(steps, "minecraft:diamond_hoe")
    steps.call("minecraft_set_hotbar_slot", {"slot": 0})
    for _ in range(8):
        _mine(steps, point, "minecraft:wheat[age=7]")
    seeds = _count(steps, "minecraft:wheat_seeds")
    grain = _count(steps, "minecraft:wheat")
    steps.report["harvest"] = {"seeds": seeds, "wheat": grain}
    steps.check("mature_wheat_base_bonus_seeds", seeds > 8)
    steps.check("mature_wheat_grain", grain == 8)
    _capture(steps, "survival-wheat")
