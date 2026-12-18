"""One Survival stack, real Java ray hits, and independent server and client columns."""
from __future__ import annotations

import os
import re
import subprocess

from . import scene_shot
from .java_sprint_swim import _held, _java_keys

PROVING_ASSERTION = "dripstone_ceiling_down_tip_dry"
ITEM = "minecraft:pointed_dripstone"
STONE = "minecraft:stone"
AIR = "minecraft:air"
CAULDRON = "minecraft:cauldron"
WATER = "minecraft:water[level=0]"


# Java states: 26.3 reports/blocks.json; placement/columns: minecraft.wiki/w/Pointed_Dripstone.
# In particular the default is *up*, not the result of clicking the underside.
def _tip(direction, thickness="tip", wet=False):
    return f"{ITEM}[thickness={thickness},vertical_direction={direction},waterlogged={'true' if wet else 'false'}]"


def _matches(block, expected):
    props = block["properties"]
    state = block["block_id"]
    if props:
        state += "[" + ",".join(f"{key}={props[key]}" for key in sorted(props)) + "]"
    fluid = block["fluid"]
    if expected == WATER or props.get("waterlogged") == "true":
        correct_fluid = (fluid["fluid_id"] == "minecraft:water" and fluid["source"] is True
                         and fluid["empty"] is False and fluid["amount"] == 8)
    else:
        correct_fluid = fluid["empty"] is True
    return state == expected and correct_fluid


def _stack(state, count):
    return (state["player"]["selected_hotbar_slot"] == 0
            and state["selected_item"]["item_id"] == ITEM and state["selected_item"]["count"] == count
            and [(i["slot"], i["item_id"], i["count"]) for i in state["inventory"]] == [(0, ITEM, count)])


def _replies(lines, begin, end, size):
    # recent_chat is newest first. Never accept an older identical Test passed or
    # /data reply (in particular, removing the extension restores an earlier shape).
    if lines.count(begin) != 1 or lines.count(end) != 1 or lines.index(begin) <= lines.index(end):
        raise RuntimeError(f"missing ordered dripstone command fences: {lines!r}")
    replies = lines[lines.index(end) + 1:lines.index(begin)][::-1]
    verdicts = [s for s in replies if s in ("Test passed", "Test failed")]
    stacks = [s for s in replies if "has the following entity data:" in s]
    if len(verdicts) != size or len(stacks) != 1:
        raise RuntimeError(f"incomplete dripstone server observations: {replies!r}")
    count = re.search(r"\bcount:\s*(\d+)\b", stacks[0])
    if count is None or not re.search(r'\bid:\s*"minecraft:pointed_dripstone"', stacks[0]):
        raise RuntimeError(f"missing pointed dripstone in server hotbar.0: {stacks[0]}")
    return verdicts, int(count[1])


def _column(probe, label, x, z, bottom, expected, count):
    # Send these on the actor's own connection *after* the input. The conditional
    # opening marker also proves Survival; no placement is inferred from a local
    # prediction, command submission, elapsed ticks, or the absence of an error.
    begin, end = f"{label}_begin", f"{label}_end"
    probe.fixture(f'execute if entity @s[gamemode=survival] run tellraw @s {{"text":"{begin}"}}')
    probe.wait(lambda s: begin in s["recent_chat"], label + "_survival", timeout_seconds=10)
    for y, block in enumerate(expected, bottom):
        probe.fixture(f"execute if block {x} {y} {z} {block}")
    # Keep the closing fence in the same ordered execute queue as the checks.
    probe.fixture("execute if entity @s[gamemode=survival] run data get entity @s Inventory[{Slot:0b}]")
    probe.fixture(f'execute if entity @s[gamemode=survival] run tellraw @s {{"text":"{end}"}}')
    state = probe.wait(lambda s: end in s["recent_chat"], label + "_server_fence", timeout_seconds=10)
    verdicts, server_count = _replies(state["recent_chat"], begin, end, len(expected))
    scan = probe.call("minecraft_scan_blocks", {
        "min_x": x, "max_x": x, "min_z": z, "max_z": z,
        "min_y": bottom, "max_y": bottom + len(expected) - 1,
    })["blocks"]
    cells = {(b["x"], b["y"], b["z"]): b for b in scan}
    matches = [_matches(cells[x, y, z], block) for y, block in enumerate(expected, bottom)]
    probe.report.setdefault("columns", {})[label] = {
        "expected_bottom_up": expected, "server_bottom_up": verdicts, "client": scan,
        "client_matches_bottom_up": matches, "expected_count": count, "server_count": server_count,
        "client_stack": state["selected_item"],
    }
    probe.check(label + "_same_stack", server_count == count and _stack(state, count))
    return all(matches) and all(reply == "Test passed" for reply in verdicts)


def _at_pad(player):
    return (player["x"] == 8.5 and player["y"] == 144 and abs(player["z"] - 5.45) < 0.001)


def _ready(state):
    player = state["player"]
    return (_at_pad(player) and player["on_ground"] and not player["in_water"] and player["health"] > 0
            and not state["screen"]["open"] and not state["overlay"]["open"])


def _aim(probe, label, pos, face, block, angles, sneak=False):
    # This verb also sends the rotation to the server before the physical click.
    probe.call("minecraft_look", {"yaw_deg": angles[0], "pitch_deg": angles[1]})

    def targeted(state):
        hit = state["target"]
        return (_ready(state) and state["player"]["crouching"] is sneak
                and hit["type"] == "block" and hit["block_id"] == block and hit["face"] == face
                and (hit["x"], hit["y"], hit["z"]) == pos)

    state = probe.wait(targeted, label + "_ray", timeout_seconds=10)
    probe.report.setdefault("hits", {})[label] = {
        "target": state["target"], "crouching": state["player"]["crouching"], "hand": state["selected_item"],
    }


def execute(probe, artifact, steps, client):
    if client != "java" or os.environ.get("KRASNOKAMEN_JAVA_VERSION") != "26.3":
        raise ValueError("java-dripstone-ceiling requires plain Java with KRASNOKAMEN_JAVA_VERSION=26.3")
    # The entire platform fits in this one chunk. Admit it before the first fill.
    probe.fixture("gamemode spectator @s")
    probe.fixture("tp @s 8.5 144 5.45 0 0")
    probe.wait(lambda s: _at_pad(s["player"]), "dripstone_teleport", timeout_seconds=15)
    probe.call("minecraft_wait_for_loaded_block", {"x": 8, "y": 143, "z": 5, "timeout_seconds": probe.remaining()})
    scene_shot.execute(probe, artifact, steps, client)
    state = probe.wait(lambda s: _ready(s) and _stack(s, 9), "dripstone_ready", timeout_seconds=15)
    probe.report["actor"] = state["player"]
    display = probe.client.p4_window["display"]
    key = _java_keys(display)
    shots = []

    def mouse(action, button):
        subprocess.run(["xdotool", action, str(button)], env={**os.environ, "DISPLAY": display},
                       check=True, timeout=5)
        probe.report.setdefault("physical_input", []).append([action, button])

    def record(label, x, expected, count, *, z=8, bottom=143, view=None):
        if view is not None:
            probe.call("minecraft_look", {"yaw_deg": view[0], "pitch_deg": view[1]})
        matched = _column(probe, label, x, z, bottom, expected, count)
        if view is not None:
            # Retain the actual wrong shape on the inverse as well as on green.
            shots.append(scene_shot.capture_java(probe, artifact, label))
        probe.check(label, matched)

    def place(label, pos, face, angles, count, *, block=STONE, sneak=False):
        _aim(probe, label, pos, face, block, angles, sneak)
        mouse("click", 3)
        probe.wait(lambda s: _stack(s, count), label + "_debit", timeout_seconds=10)

    record("dripstone_footing", 8, [STONE, AIR, AIR], 9, z=5)
    shaft = [STONE, CAULDRON, AIR]
    single = shaft + [AIR, _tip("down"), STONE]
    front = (0, -8)
    record("dripstone_empty_shaft", 8, shaft + [AIR, AIR, STONE], 9, view=front)
    place("ceiling", (8, 148, 8), "down", (0, -38), 8)
    record(PROVING_ASSERTION, 8, single, 8, view=front)
    # The lower face of a vanilla hanging tip is inset 5/16 of a block. Aim
    # there, not at the empty bottom of its voxel, and require Java's actual hit.
    place("extension", (8, 147, 8), "down", (0, -29), 7, block=ITEM)
    record("dripstone_extension_frustum", 8, shaft + [_tip("down"), _tip("down", "frustum"), STONE],
           7, view=front)
    _aim(probe, "break_tip", (8, 146, 8), "north", ITEM, (0, -18))
    mouse("mousedown", 1)
    try:
        probe.call("minecraft_wait_for_block_state", {
            "x": 8, "y": 146, "z": 8, "block_id": AIR, "timeout_seconds": min(12, probe.remaining()),
        })
    finally:
        mouse("mouseup", 1)
    record("dripstone_break_restores_tip", 8, single, 7, view=front)

    for x, label, count, sneak, yaw in ((6, "normal", 6, False, 33), (10, "sneak", 4, True, -33)):
        view = (yaw, 8)
        record(label + "_empty", x, [STONE, AIR, AIR, STONE], count + 1)
        place(label + "_floor", (x, 143, 8), "up", (yaw, 24), count)
        record(label + "_floor_up_tip_dry", x, [STONE, _tip("up"), AIR, STONE], count, view=view)
        with _held(key, *(["Shift_L"] if sneak else [])):
            probe.wait(lambda s: s["player"]["crouching"] is sneak, label + "_posture", timeout_seconds=10)
            place(label + "_opposing", (x, 146, 8), "down", (yaw, -11 if sneak else -6),
                  count - 1, sneak=sneak)
            thickness = "tip" if sneak else "tip_merge"
            record(label + "_opposing_tips", x, [STONE, _tip("up", thickness), _tip("down", thickness), STONE],
                   count - 1, view=view)

    # A recessed one-block source behind the player cannot spill into the dry shaft.
    record("water_source", 8, [STONE, WATER], 3, z=4, bottom=142)
    place("wet_floor", (8, 142, 4), "up", (180, 70), 2)
    record("dripstone_waterlogged_tip", 8, [STONE, _tip("up", wet=True)], 2, z=4, bottom=142, view=(180, 65))
    record("dripstone_shaft_retained", 8, single, 2, view=front)
    return shots
