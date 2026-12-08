"""Advance a Spain scene in short batches until its native client sees the outcome."""
from __future__ import annotations

import json

from .scene_shot_execute import execute as scene_steps

# Each scene's original accelerated tick budget is a ceiling, not an outcome.
# The ordinary scene deadline also bounds setup, observations and assertions.
_LIMITS = {
    "native-f1-terrain-reach": ("settlement build storage", 200, 20_000),
    "native-f2-daughter-outpost": ("time set 3000", 400, 40_000),
    "native-f5-released-carry": ("time set 3000", 200, 8_000),
}


def _command_reply(probe, fence, command, prefix):
    probe.fixture(f"say {fence}")
    probe.fixture(command)

    def fresh_reply(state):
        reply = None
        for line in state["recent_chat"]:  # newest first
            if fence in line:
                return reply
            if reply is None and line.startswith(prefix):
                reply = line
        return None
    state = probe.wait(fresh_reply, fence, wait_for_play=True, timeout_seconds=120, record=False)
    return fresh_reply(state)


def _daughter_present(probe, sample):
    fence = f"spain_settlements_sample_{sample}"
    reply = _command_reply(probe, fence, "settlement list", "Settlements: ")
    return "colony_2" in reply.removeprefix("Settlements: ").removesuffix(".").split(", ")


def _observed_blocks(probe, checks):
    return {check["name"]: probe.call("minecraft_read_block", check["args"])["block_id"]
            for check in checks}


def _assert_released_inventory(probe, artifact):
    reply = _command_reply(
        probe, "spain_f5_released_inventory",
        "data get entity @e[type=minecraft:villager,tag=f5_donor,limit=1] Inventory",
        "Villager has the following entity data: [",
    )
    name = "f5_donor_kept_personal_items_not_owed_fences"
    (artifact / f"{name}.json").write_text(json.dumps({"reply": reply}, indent=2) + "\n")
    probe.check(f"{name}_contains_0", '{count: 3, id: "minecraft:diamond"}' in reply)
    probe.check(f"{name}_contains_1", '"minecraft:oak_fence"' not in reply)


def _observe_f5_block(probe, check, observations, batch_ticks, max_ticks):
    while True:
        block = probe.call("minecraft_read_block", check["args"]).get("block_id")
        observations["last_blocks"] = {check["name"]: block}
        if block == check["expect"]:
            return True
        remaining = max_ticks - observations["sprinted_ticks"]
        if not remaining:
            return False
        ticks = min(batch_ticks, remaining)
        total = observations["sprinted_ticks"] + ticks
        _command_reply(probe, f"spain_sprint_{total}", f"tick sprint {ticks}",
                       "Sprint completed with")
        observations["sprinted_ticks"] = total


def _execute_f5(probe, artifact, steps, client, boundary, batch_ticks, max_ticks):
    floor_index = next(i for i, step in enumerate(steps)
                       if step.get("assert_block", {}).get("name")
                       == "f5_original_builder_started_the_paid_floor")
    shots = scene_steps(probe, artifact, steps[:floor_index], client)
    observations = probe.report["spain_observation"] = {"sprinted_ticks": 0, "outcome_observed": False}

    # Sample closely while the original builder still owns the job so the
    # observation does not give it a full completion batch before release.
    _observe_f5_block(probe, steps[floor_index]["assert_block"], observations, 20, max_ticks)
    observations["paid_floor_sprinted_ticks"] = observations["sprinted_ticks"]
    # Run the original named assertion even at the ceiling. No release step
    # can run until the client actually reads the paid cobblestone here.
    shots.extend(scene_steps(probe, artifact, steps[floor_index:boundary], client))

    final = steps[boundary:]
    fence = next(step["assert_block"] for step in final if "assert_block" in step)
    observations["outcome_observed"] = _observe_f5_block(
        probe, fence, observations, batch_ticks, max_ticks)
    shots.extend(scene_steps(probe, artifact, final[:1], client))  # existing post-sprint wait
    # Capture both arms before a failing assertion can end the scene.
    shots.extend(scene_steps(probe, artifact, final[2:], client))
    scene_steps(probe, artifact, final[1:2], client)
    _assert_released_inventory(probe, artifact)
    return shots


def execute(scenario_id, probe, artifact, steps, client):
    last_setup_command, batch_ticks, max_ticks = _LIMITS[scenario_id]
    boundary = max(i for i, step in enumerate(steps) if step.get("cmd") == last_setup_command) + 1
    if scenario_id == "native-f5-released-carry":
        return _execute_f5(probe, artifact, steps, client, boundary, batch_ticks, max_ticks)
    final = steps[boundary:]
    blocks = [step["assert_block"] for step in final if "assert_block" in step]
    expected = {block["name"]: block["expect"] for block in blocks}
    shots = scene_steps(probe, artifact, steps[:boundary], client)
    observations = probe.report["spain_observation"] = {"sprinted_ticks": 0, "outcome_observed": False}
    for tick in range(0, max_ticks + 1, batch_ticks):
        if tick:
            fence = f"spain_sprint_{tick}"
            _command_reply(probe, fence, f"tick sprint {batch_ticks}", "Sprint completed with")
            observations["sprinted_ticks"] = tick
        if expected:
            observed = _observed_blocks(probe, blocks)
            observations["last_blocks"] = observed
            ready = observed == expected
        else:
            ready = _daughter_present(probe, tick)
        if ready:
            observations["outcome_observed"] = True
            break
    # Keep all original assertions after the observation (also after the
    # simulated-tick ceiling, so a complete reverse control can fail there).
    if scenario_id == "native-f1-terrain-reach":
        shots.extend(scene_steps(probe, artifact, [{"shot": "f1-trench-outcome"}], client))
        probe.check("f1_paid_trench_fills_both_depths", observations["outcome_observed"])
    shots.extend(scene_steps(probe, artifact, final, client))
    return shots
