"""Observe actual Survival use on authored tamed and wild skeleton horses."""
from __future__ import annotations

from . import native_client
from .native_p1 import _aim
from .probe_steps import ObservationDeadlineExpired, container_slot, item_count
from .scene_shot_execute import execute as scene_execute

HORSE = "minecraft:skeleton_horse"
SADDLE = "minecraft:saddle"
INTERACTION = [1002.5, 160, 1000.5, 90, 0]


def _horses(probe):
    snapshot = probe.call("minecraft_list_entities", {"radius": 8, "limit": 32})
    if snapshot.get("truncated") is not False:
        raise RuntimeError("skeleton horse scene requires an untruncated entity snapshot")
    return [row for row in snapshot["entities"]
            if row["entity_type"] == HORSE and row["state_origin"] == "received"]


def _target(probe, horse, label):
    _aim(probe, horse)
    probe.wait(lambda state: (state.get("target") or {}).get("entity_uuid") == horse["entity_uuid"],
               f"{label}_targeted", timeout_seconds=10)


def _spawn(probe, artifact, client, label, nbt, previous):
    steps = [{"cmd": "gamemode creative"}]
    if previous is not None:
        steps.append({"cmd": "kill @e[tag=skeleton_horse_witness]"})
    steps.extend([
        {"cmd": f"summon {HORSE} 1000.5 160 1000.5 "
                f'{{NoAI:1b,{nbt}PersistenceRequired:1b,Rotation:[180f,33.75f],'
                'Tags:["skeleton_horse_witness"]}'},
        {"tp": INTERACTION}, {"cmd": "gamemode survival"},
        {"cmd": "item replace entity @s hotbar.0 with minecraft:saddle"
                if previous is None else "clear @s"}, {"hotbar": {"slot": 0}},
    ])
    scene_execute(probe, artifact, steps, client)
    horses = []

    def received(_state):
        nonlocal horses
        horses = _horses(probe)
        return len(horses) == 1 and horses[0]["entity_uuid"] != previous

    probe.wait(received, f"{label}_received", timeout_seconds=12)
    horse = horses[0]
    _target(probe, horse, label)
    return horse


def _without_rider(probe, uuid, label):
    horses = _horses(probe)
    probe.check(f"{label}_same_horse_without_rider", len(horses) == 1
                and horses[0]["entity_uuid"] == uuid and horses[0]["passenger_ids"] == [])
    return horses[0]


def _entity_data(probe, uuid, label):
    marker = "Skeleton Horse has the following entity data:"
    replies = lambda state: [line for line in state["recent_chat"] if marker in line]
    before = len(replies(probe.observe()))
    probe.fixture(f"data get entity {uuid}")
    state = probe.wait(lambda state: len(replies(state)) > before, label, timeout_seconds=10)
    return replies(state)[0]


def _use(probe, keys, label):
    result = probe.call("minecraft_press_inputs", {"keys": keys, "ticks": 1})
    probe.check(f"{label}_input_sent", result.get("status") == "ok")


def execute(probe, artifact, steps, client):
    shots = scene_execute(probe, artifact, steps, client)
    tamed = _spawn(probe, artifact, client, "tamed", "Tame:1b,", None)
    uuid = tamed["entity_uuid"]
    probe.wait(lambda state: item_count(state, SADDLE) == 1
               and (state.get("selected_item") or {}).get("item_id") == SADDLE,
               "tamed_one_saddle_in_hand", timeout_seconds=10)
    before = _entity_data(probe, uuid, "tamed_nbt_before")
    probe.check("tamed_mount_starts_without_saddle", SADDLE not in before)
    _use(probe, ["sneak", "use"], "tamed_sneak_use")
    try:
        menu = probe.wait(lambda state: state["container"]["container_id"] != 0,
                          "tamed_menu_observed", timeout_seconds=6, record=False)
    except ObservationDeadlineExpired:
        menu = probe.observe()
    after = _without_rider(probe, uuid, "tamed_after_sneak_use")
    inventory = menu["container"]
    probe.check("tamed_sneak_use_opens_horse_inventory", inventory["container_id"] != 0
                and inventory["menu_class"].endswith("HorseInventoryMenu"))
    probe.check("tamed_authored_flag_retained", "Tame: 1b" in before
                and after["received_metadata"].get("18") == {"kind": "byte", "value": 2})
    probe.check("tamed_sneak_use_keeps_saddle_in_player_inventory", item_count(menu, SADDLE) == 1
                and container_slot(menu, 0)["count"] == 0 and inventory["carried"]["count"] == 0)
    probe.check("tamed_mount_still_without_saddle", SADDLE not in _entity_data(probe, uuid, "tamed_nbt_in_menu"))
    shots.append(native_client.capture(probe.client, artifact, "tamed-skeleton-horse-menu")["retained_path"])
    probe.call("minecraft_close_screen")
    probe.wait(lambda state: state["container"]["container_id"] == 0, "tamed_menu_closed", timeout_seconds=10)
    _target(probe, tamed, "tamed_plain_use")
    _use(probe, ["use"], "tamed_plain_use")
    probe.wait(lambda state: item_count(state, SADDLE) == 0, "tamed_saddle_left_hand", timeout_seconds=10)
    probe.check("tamed_mount_received_saddle", SADDLE in _entity_data(probe, uuid, "tamed_nbt_after_equip"))
    _without_rider(probe, uuid, "tamed_after_equip")

    for label, nbt in (("wild", ""), ("owner_only", "Owner:[I;0,0,0,1],")):
        horse = _spawn(probe, artifact, client, label, nbt, uuid)
        uuid = horse["entity_uuid"]
        probe.wait(lambda state: (state.get("selected_item") or {}).get("count") == 0,
                   f"{label}_empty_hand", timeout_seconds=10)
        _use(probe, ["use"], label)
        # Cross the original observation window after the single input; there
        # is no positive mount or menu event to await for a wild refusal.
        probe.call("minecraft_wait_ticks", {"ticks": 12})
        after = _without_rider(probe, uuid, label)
        probe.check(f"{label}_flag_untamed", after["received_metadata"].get("18") == {"kind": "byte", "value": 0})
        probe.check(f"{label}_inventory_stays_closed", probe.observe()["container"]["container_id"] == 0)
    return shots
