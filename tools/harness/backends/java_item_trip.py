"""Four Survival drops, observed by the same Java player across a clean server stop."""
from __future__ import annotations

import json
import math
import os
import re
from pathlib import Path

from .. import runtime
from ..battle_crash import fields, simulation_tick
from ..java_clients import client_group
from ..java_matrix_client import JavaMatrixClient
from ..profiles import ProfileContext, _server_binary
from .battle_recovery import nbt_uuid
from .gameplay import require_tools
from .java_airborne_fall_rise import _identity
from .java_matrix import PORT_RANGE
from .java_p5 import capture
from .java_sprint_swim import _held, _java_keys
from .probe_steps import ObservationDeadlineExpired, ProbeSteps, item_count
from .protocol_lifecycle import ProtocolServer, reserve_matrix_port

SCENARIO = "java-item-trip"
PROVING_ASSERTION = "dropped_items_visible_exactly_once_after_clean_restart"
PLAYER = "JMatrix00"
LANES = {"minecraft:pointed_dripstone": 3.5, "minecraft:dripstone_block": 6.5,
         "minecraft:diamond": 9.5, "minecraft:cobblestone": 12.5}
REQUIRED_TOOLS = {"minecraft_observe", "minecraft_wait_for_state_change", "minecraft_list_entities",
                  "minecraft_read_block", "minecraft_wait_for_loaded_block", "minecraft_wait_for_block_state",
                  "minecraft_set_hotbar_slot", "minecraft_screenshot",
                  "minecraft_disconnect", "minecraft_connect", "minecraft_wait_for_play"}


def _census(reply, player_uuid):
    """One selector, including the observer as a positive witness even if every drop vanished."""
    players, items, others = [], [], []
    for line in reply.splitlines():
        _, marker, data = line.partition(" has the following entity data: ")
        if not marker:
            continue
        row = fields(data.strip())
        identity = nbt_uuid(json.loads(row["UUID"].replace("[I;", "[")))
        if identity == player_uuid:
            players.append({"inventory": row["Inventory"], "game_type": int(row["playerGameType"])})
        elif "Item" in row:
            stack = fields(row["Item"])
            items.append({"uuid": identity, "item_id": json.loads(stack["id"]), "count": int(stack["count"]),
                          "age": int(row["Age"].removesuffix("s")),
                          # The entity NBT writer omits PickupDelay exactly at zero.
                          "pickup_delay": int(row.get("PickupDelay", "0").removesuffix("s")),
                          "pos": json.loads(re.sub(r"(?<=\d)[dD]", "", row["Pos"]))})
        else:
            others.append(identity)
    if len(players) != 1:
        raise RuntimeError(f"missing unique observer in authoritative item census: {reply!r}")
    return {"observer": players[0], "items": items, "other_entities": others}


def _server_sample(server, steps, phase):
    sample = steps.report[phase] = {"tick_lo": simulation_tick(server)}
    sample["raw"] = server.query("execute as @e[x=8,y=144,z=8,distance=..16] run data get entity @s")
    sample["tick_hi"] = simulation_tick(server)
    sample.update(_census(sample["raw"], steps.report["player_uuid"]))
    return sample


def _visible(steps):
    view = steps.call("minecraft_list_entities", {"radius": 16, "limit": 512})
    if view["truncated"] is not False or view["visible_count"] != len(view["entities"]):
        raise RuntimeError("Java entity census was incomplete")
    return [{"entity_id": e["entity_id"], "uuid": e["entity_uuid"], "item_id": e["item"]["item_id"],
             "count": e["item"]["count"], "pos": [e[a] for a in "xyz"], "in_water": e["in_water"]}
            for e in view["entities"] if e["entity_type"] == "minecraft:item"]


def _stacks(rows):
    # Keep multiplicity: a UUID-indexed dict alone would hide a duplicate.
    return sorted((r["uuid"], r["item_id"], r["count"]) for r in rows)


def _ids_unique(rows):
    return (all(type(row["entity_id"]) is int for row in rows)
            and len({row["entity_id"] for row in rows}) == len({row["uuid"] for row in rows}) == len(rows))


def _on_pad(row):
    x, y, z = row["pos"]
    return (row["item_id"] in LANES and abs(x - LANES[row["item_id"]]) < 1.5
            and abs(y - 144) < .15 and 6 <= z < 16)


def _checks(drops, sample, previous):
    server, client = sample["items"], sample["java_items"]
    expected = _stacks(drops)
    old = {row["uuid"]: row for row in previous["items"]}
    elapsed = sample["tick_hi"] - previous["tick_lo"]
    # Entity numbers are connection-local. The saved UUID and its stack must survive.
    return {
        "server_custody": _stacks(server) == expected and sample["observer"]["inventory"] == "[]",
        "client_custody": _stacks(client) == expected and _ids_unique(client) and sample["inventory"] == [],
        "isolated_survival": sample["observer"]["game_type"] == 0 and not sample["other_entities"],
        "safe_ground": len(server) == len(client) == len(LANES) and all(_on_pad(row) for row in server)
                       and all(_on_pad(row) and not row["in_water"] for row in client)
                       and sample["ground"] == [["minecraft:stone", "minecraft:air"]] * len(LANES),
        "clocks": len(server) == len(LANES) and all(
            row["uuid"] in old and 0 < row["age"] < 6000 and row["pickup_delay"] == 0
            and 0 <= row["age"] - old[row["uuid"]]["age"] <= elapsed for row in server),
    }


def _ready(steps, x, z, label):
    return steps.wait(lambda s: not s["screen"]["open"] and not s["overlay"]["open"]
                      and s["dimension"] == "minecraft:overworld" and (p := s["player"])["health"] > 0
                      and p["on_ground"] and not p["in_water"]
                      and math.dist([p[k] for k in "xyz"], (x, 144, z)) < .1,
                      label, timeout_seconds=20)


def _drop(steps, command, key):
    drops = steps.report["drops"] = []
    for slot, (item, x) in enumerate(LANES.items()):
        command(f"teleport {PLAYER} {x} 144 6.5 0 0")
        _ready(steps, x, 6.5, f"lane_{slot}_grounded")
        if not drops:
            steps.check("empty_pad_before_drops", not _visible(steps))
        steps.call("minecraft_set_hotbar_slot", {"slot": slot})
        before = steps.wait(lambda s: s["player"]["selected_hotbar_slot"] == slot
                            and s["selected_item"]["item_id"] == item and s["selected_item"]["count"] == 1,
                            f"lane_{slot}_selected", timeout_seconds=10)
        # Use the ordinary drop binding. LocalPlayer.drop(ItemStack, ...) isn't
        # the player's drop-key path and doesn't return a client-side item entity.
        with _held(key, "q"):
            after = steps.wait(lambda s: item_count(s, item) == 0, f"lane_{slot}_empty", timeout_seconds=12)
        steps.check(f"lane_{slot}_debit", item_count(before, item) == 1 and item_count(after, item) == 0)
        steps.wait(lambda _: any(r["item_id"] == item for r in _visible(steps)),
                   f"lane_{slot}_delivered", timeout_seconds=12)
        rows = _visible(steps)
        new = [r for r in rows if r["item_id"] == item]
        steps.check(f"lane_{slot}_single_drop", len(new) == 1 and new[0]["count"] == 1
                    and _ids_unique(rows) and _stacks(rows) == _stacks(drops + new))
        drops.append(new[0])
    command(f"teleport {PLAYER} 8 144 1.5 0 12")
    _ready(steps, 8, 1.5, "observer_clear_of_all_lanes")
    return drops


def _witness(steps, server, phase, previous):
    # Wait only for delivery/settling. A healthy observation deadline is an outcome;
    # MCP failures and exhaustion of the overall scenario budget are not.
    def landed(_state):
        rows = _visible(steps)
        return len(rows) >= len(LANES) and all(
            r["count"] > 0 and abs(r["pos"][1] - 144) < .15 for r in rows)

    try:
        steps.wait(landed, phase + "_delivery", timeout_seconds=12, record=False)
    except ObservationDeadlineExpired:
        pass
    state = steps.observe()
    steps.check(phase + "_same_observer", state["player"]["entity_uuid"] == steps.report["player_uuid"])
    sample = _server_sample(server, steps, phase)
    sample.update(java_items=_visible(steps), inventory=state["inventory"], player=state["player"], ground=[])
    for row in sample["items"]:
        if _on_pad(row):
            x, _, z = row["pos"]
            sample["ground"].append([steps.call("minecraft_read_block", {
                "x": int(x), "y": y, "z": int(z)})["block_id"] for y in (143, 144)])
    sample["frame"] = capture(steps, phase)
    sample["checks"] = _checks(steps.report["drops"], sample, previous)
    return sample


def _trip(steps, server, java, scenario, display):
    def command(text):
        steps.remaining()
        steps.report["fixture_commands"].append(text)
        return server.command(text)

    command(f"gamemode spectator {PLAYER}")
    command(f"teleport {PLAYER} 8 144 1.5 0 12")
    java.wait_for_chunk((8, 143, 8))
    for step in scenario["steps"]:
        command(step["cmd"])
    steps.report["player_uuid"] = steps.observe()["player"]["entity_uuid"]
    for x in LANES.values():
        steps.call("minecraft_wait_for_block_state", {"x": int(x), "y": 143, "z": 6,
                   "block_id": "minecraft:stone", "timeout_seconds": steps.remaining(limit=12)})
    mode = server.query(f"data get entity {PLAYER} playerGameType")
    steps.check("survival_dropper", bool(re.search(r"has the following entity data: 0$", mode, re.M)))
    drops = _drop(steps, command, _java_keys(display))
    fresh = _server_sample(server, steps, "fresh")
    steps.check("four_fresh_server_drops", _stacks(fresh["items"]) == _stacks(drops)
                and not fresh["other_entities"] and fresh["observer"]["inventory"] == "[]"
                and all(0 <= r["age"] < 6000 and 0 <= r["pickup_delay"] <= 40 for r in fresh["items"]))
    # Let every drop become collectible on the unoccupied stone pad. No NBT edits,
    # infinite lifetimes, forced pickup suppression or synchronization by wall time.
    steps.report["fixture_commands"].append("tick sprint 80")
    steps.report["settle"] = server.console("tick sprint 80", "tick sprint finished", steps.remaining(limit=20))
    before = _witness(steps, server, "before", fresh)
    steps.check("four_pickable_drops_before_shutdown", all(before["checks"].values())
                and before["tick_lo"] - fresh["tick_hi"] >= 80
                and all(row["age"] >= 80 for row in before["items"])
                and {r["uuid"]: r["entity_id"] for r in drops}
                == {r["uuid"]: r["entity_id"] for r in before["java_items"]})

    java.disconnect()
    world = server.world_dir.stat()
    restart = steps.report["restart"] = server.clean_restart()
    steps.check("same_world_and_server", restart["same_world_dir"] == str(server.world_dir)
                and restart["same_binary"] == str(server.binary) and os.path.samestat(world, server.world_dir.stat()))
    java.reconnect()
    java.wait_for_chunk((8, 143, 8))
    _ready(steps, 8, 1.5, "observer_rejoined_at_saved_viewpoint")
    after = _witness(steps, server, "after", before)
    steps.check("restart_within_item_lifetime", after["tick_lo"] >= before["tick_hi"]
                and max(r["age"] for r in before["items"]) + after["tick_hi"] - before["tick_lo"] < 6000)
    steps.check(PROVING_ASSERTION, all(after["checks"].values()))


def run(ctx: ProfileContext, scenario: dict) -> dict:
    if ctx.client != "java" or not ctx.windowed or ctx.platform is not None or ctx.plugins_dir is not None:
        raise ValueError(f"{SCENARIO} needs --client java --windowed without Loader or plugins")
    if not os.environ.get("KRASNOKAMEN_SERVER_BINARY") or os.environ.get("KRASNOKAMEN_JAVA_VERSION") != "26.3":
        raise ValueError(f"{SCENARIO} requires pinned Core and Java 26.3")
    binary = _server_binary(ctx)
    content = Path(os.environ.get("KRASNOKAMEN_SERVER_VANILLA_DATA_DIR", runtime.REPO_ROOT / "data/vanilla")).resolve()
    if json.loads((content / "version.json").read_bytes())["id"] != "26.3":
        raise ValueError(f"{SCENARIO} needs 26.3 server content")
    root = (ctx.artifact_dir / SCENARIO).resolve()
    plugins = root / "plugins"
    plugins.mkdir(parents=True)
    identity = _identity(binary, content)
    java_root = root / "java"
    ctx.client_evidence.update(probe_scope=SCENARIO, server_binary_path=str(binary),
                               server_binary_sha256=identity["server"]["sha256"], inputs=identity,
                               headless=False, java_version="26.3", java_client_profile="vanilla",
                               java_group_receipt=str(java_root / "group.json"), seed=scenario["seed"],
                               world_dir=str(root / "server/world"))
    steps = ProbeSteps(None, root, 180 if ctx.timeout_seconds is None else ctx.timeout_seconds, SCENARIO)
    steps.report["scope"] = ("Single clean restart, local authoritative and Java entity censuses; "
                             "no WAL-only crash, pickup, first-tick timing or pixel verdict.")
    try:
        with steps, ProtocolServer(binary=binary, run_dir=root / "server", vanilla_data=content,
                port=reserve_matrix_port(port_range=PORT_RANGE), port_range=PORT_RANGE, seed=scenario["seed"],
                plugins_dir=plugins, view_distance=4, command_timeout_seconds=25) as server:
            ctx.logs.extend(map(str, (server.log_path, java_root / "client-00/client.log", java_root / "weston.log")))
            server.start(timeout=steps.remaining(limit=75))
            try:
                address = f"127.0.0.1:{server.port}"
                with client_group(java_root, 1, address, client_profile="vanilla",
                                  timeout_seconds=steps.remaining(limit=65)) as (client,):
                    steps.client = client
                    require_tools(client.list_tools(), REQUIRED_TOOLS, SCENARIO)
                    java = JavaMatrixClient(PLAYER, client, address, root)
                    _trip(steps, server, java, scenario, json.loads((java_root / "group.json").read_bytes())["display"])
            finally:
                if server.running:
                    server.stop()
    except Exception as error:
        ctx.failure_scenario = {"scenario": steps.report, "error": str(error)}
        raise
    return {"scenario": steps.report, "screenshots": steps.report["screenshots"],
            "seed": scenario["seed"], "client_evidence": ctx.client_evidence}
