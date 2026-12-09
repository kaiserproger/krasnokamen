"""Observe one Survival saddle transfer and the wild horse's refusal."""
from __future__ import annotations

from . import native_client
from .probe_steps import item_count
from .scene_shot_execute import execute as scene_execute

SADDLE = "minecraft:saddle"
HORSE = "minecraft:zombie_horse"
CAMERA = [1004.5, 160, 999.5, 76, 1]
INTERACTION = [1002.5, 160, 1000.5, 90, 0]


def _horses(probe):
    snapshot = probe.call("minecraft_list_entities", {"radius": 8, "limit": 32})
    if snapshot.get("truncated") is not False:
        raise RuntimeError("zombie horse scene requires an untruncated received entity snapshot")
    return [row for row in snapshot["entities"]
            if row["entity_type"] == HORSE and row["state_origin"] == "received"]


def _new_horse(probe, previous, label):
    horses = []

    def received(_):
        nonlocal horses
        horses = _horses(probe)
        return (len(horses) == 1 and horses[0]["entity_uuid"] != previous
                and abs(horses[0]["pitch"] - 33.75) < 0.01)

    probe.wait(received, f"{label}_received", timeout_seconds=10)
    return horses[0]


def _gear_frame(probe, artifact, label, expected):
    # The camera is at the eye, while the teleport specifies the feet.
    expected_pose = [CAMERA[0], CAMERA[1] + 1.62, *CAMERA[2:]]

    def at_camera(row):
        pose = [*row["camera_position"], row["yaw"], row["pitch"]]
        return all(abs(actual - target) < 0.01 for actual, target in zip(pose, expected_pose))

    probe.wait(lambda state: at_camera(state["player"]), f"{label}_camera_arrived", timeout_seconds=10)
    frame = native_client.capture(probe.client, artifact, label)
    probe.check(f"{label}_fixed_camera", at_camera(frame))
    extraction = frame["entity_extraction"]
    probe.check(f"{label}_single_subject", extraction["submitted"] == 1
                and extraction["crowd"] == 0 and not extraction["unrendered"])
    gear = [layer["quads"] for layer in extraction["entity_layer_geometry"]
            if layer["material"] == "ArmorCutoutNoCull"]
    probe.check(f"{label}_saddle_layer", gear == expected)
    return frame["retained_path"]


def execute(probe, artifact, steps, client):
    shots = scene_execute(probe, artifact, steps, client)
    previous = None
    for tamed, label in ((True, "tamed"), (False, "wild")):
        tame_flag = {"kind": "byte", "value": 2 if tamed else 0}
        fixture = [{"cmd": "gamemode creative"}]
        if previous is not None:
            fixture.append({"cmd": "kill @e[tag=saddle_witness]"})
        # A separate owner reference must not make a horse with Tame:0b tame.
        fixture.append({"cmd": f"summon {HORSE} 1000.5 160 1000.5 "
                               f'{{NoAI:1b,Tame:{int(tamed)}b,Owner:[I;0,0,0,1],'
                               'PersistenceRequired:1b,Rotation:[180f,33.75f],Tags:["saddle_witness"]}'})
        scene_execute(probe, artifact, fixture, client)
        subject = _new_horse(probe, previous, label)
        previous = subject["entity_uuid"]
        if tamed:
            shots.append(_gear_frame(probe, artifact, "tamed_before", []))
        scene_execute(probe, artifact, [
            {"tp": INTERACTION}, {"cmd": "gamemode survival"},
            {"cmd": f"item replace entity @s hotbar.0 with {SADDLE}"}, {"hotbar": {"slot": 0}},
        ], client)
        probe.wait(lambda state: item_count(state, SADDLE) == 1
                   and (state.get("selected_item") or {}).get("item_id") == SADDLE,
                   f"{label}_one_saddle_in_hand", timeout_seconds=10)
        interaction = probe.call("minecraft_interact_entity", {
            **{key: subject[key] for key in ("entity_id", "entity_uuid", "entity_type")}, "hand": "main_hand",
        })
        probe.check(f"{label}_use_sent", interaction.get("dispatched") is True)
        probe.call("minecraft_wait_ticks", {"ticks": 8})
        after = item_count(probe.observe(), SADDLE)
        probe.check("tamed_saddle_transferred" if tamed else "wild_saddle_retained",
                    after == (0 if tamed else 1))
        # Summon metadata is a product observation, not a prerequisite for
        # sending the saddle use. Check the pre-use snapshot after custody.
        probe.check(f"{label}_summon_flag", subject["received_metadata"].get("18") == tame_flag)
        horses = _horses(probe)
        probe.check(f"{label}_same_horse_without_rider", len(horses) == 1
                    and horses[0]["entity_uuid"] == previous and horses[0]["passenger_ids"] == [])
        probe.check(f"{label}_tame_flag_preserved", horses[0]["received_metadata"].get("18") == tame_flag)
        scene_execute(probe, artifact, [{"tp": CAMERA}], client)
        shots.append(_gear_frame(probe, artifact, f"{label}_after", [42] if tamed else []))
    return shots
