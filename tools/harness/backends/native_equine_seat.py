"""Observe a real saddle in a donkey menu and the same rider across mount/dismount.

This is a custody and rider-presentation witness, not an oracle for saddle rig
geometry or vanilla parity. The fixture uses an ordinary tame donkey; it does not
assume that zombie horses accept saddles.
"""
from __future__ import annotations

from . import native_client
from .native_p1 import _aim
from .native_v2 import _echo, _insert
from .probe_steps import ProbeSteps, container_slot, item_count

DONKEY = "minecraft:donkey"
SADDLE = "minecraft:saddle"
MENU = "net.minecraft.world.inventory.HorseInventoryMenu"


def _rider_pose_checks(mount, mounted, released):
    """Check attachment from received bounds and pose from the submitted skin layer."""
    mb = mount["bounding_box"]
    seated = mounted["bounding_box"]
    standing = released["bounding_box"]
    return {
        "same_rider_uuid": mounted["entity_uuid"] == released["entity_uuid"],
        "rider_seated_over_mount": (
            seated["max_x"] > mb["min_x"] and seated["min_x"] < mb["max_x"]
            and seated["max_z"] > mb["min_z"] and seated["min_z"] < mb["max_z"]
            and mb["min_y"] < seated["min_y"] < mb["max_y"]
        ),
        "rider_pose_changes_after_dismount": (
            mounted["submitted_body_height"] + 0.05 < released["submitted_body_height"]
        ),
        "released_bounds_at_received_body": abs(standing["min_y"] - released["y"]) < 0.02,
    }


def run(observer: ProbeSteps, origin: tuple[int, int, int]) -> None:
    x, y, z = origin
    center = (x + 0.5, y, z - 7.5)
    observer.fixture("gamerule spawn_mobs false")
    observer.fixture(f"tp @s {x + 4.5} {y} {center[2]} 90 0")
    _echo(observer, "equine_side_camera_ready")
    observer.call("minecraft_press_inputs", {"keys": ["key.keyboard.f1"], "ticks": 1})
    observer.fixture(f"summon {DONKEY} {center[0]} {y} {center[2]} "
                     "{NoAI:1b,PersistenceRequired:1b,Tame:1b,Rotation:[0f,0f]}")
    donkey = observer.call("minecraft_wait_for_visible_entity", {
        "entity_type": DONKEY, "radius": 12, "timeout_seconds": observer.remaining(),
    })
    identity = {key: donkey[key] for key in ("entity_id", "entity_uuid", "entity_type")}
    rider_client = observer.client.start_peer("EquineRider")
    rider_client.call_tool("minecraft_wait_for_play", {"timeout_seconds": observer.remaining()})
    with ProbeSteps(rider_client, observer.artifact_dir / "rider", observer.remaining(), "equine-rider") as rider:
        observer.fixture(f"tp EquineRider {x + 1.5} {y} {center[2]} 0 0")
        rider.wait(lambda state: abs(state["player"]["x"] - (x + 1.5)) < 0.05, "rider_at_donkey")
        rider_state = rider.observe()
        rider_id = rider_state["player"]["entity_id"]
        rider_uuid = rider_state["player"]["entity_uuid"]
        ids = {identity["entity_id"], rider_id}

        def actors():
            rows = observer.call("minecraft_list_entities", {"radius": 12, "limit": 32})["entities"]
            return {row["entity_id"]: row for row in rows if row["entity_id"] in ids}

        def capture(name):
            frame = native_client.capture(observer.client, observer.artifact_dir.parent, name)
            drawing = frame["entity_extraction"]
            drawn = drawing["entities"]
            observer.check(f"{name}_both_bodies_submitted", ids <= {row["entity_id"] for row in drawn})
            texture = next(row["texture_layer"] for row in drawn if row["entity_id"] == rider_id)
            observer.check(f"{name}_rider_texture_is_unique",
                           sum(row["texture_layer"] == texture for row in drawn) == 1)
            body = [row for row in drawing["entity_layer_geometry"] if row["layer"] == texture]
            observer.check(f"{name}_rider_body_geometry_submitted", bool(body))
            height = max(row["max"][1] for row in body) - min(row["min"][1] for row in body)
            observer.report.setdefault("submitted_rider_body_heights", {})[name] = height
            return height

        observer.wait(lambda _: set(actors()) == ids, "observer_received_donkey_and_rider")
        capture("donkey-bare")
        observer.fixture("give EquineRider minecraft:saddle 1")
        rider.wait(lambda state: item_count(state, SADDLE) == 1, "rider_received_saddle")
        rider.call("minecraft_approach_entity", {"entity_id": identity["entity_id"],
                                                  "timeout_seconds": rider.remaining()})
        _aim(rider, {**donkey, **identity})
        rider.call("minecraft_set_hotbar_slot", {"slot": 8})
        rider.call("minecraft_press_inputs", {"keys": ["sneak", "use"], "ticks": 1})
        state = rider.wait(lambda state: state["container"]["container_id"] != 0
                           and state["container"]["menu_class"] == MENU, "donkey_menu_received")
        rider.check("saddle_slot_initially_empty", container_slot(state, 0)["count"] == 0)
        _insert(rider, SADDLE, 0)
        state = rider.observe()
        saddle = container_slot(state, 0)
        rider.check("donkey_physically_holds_saddle", saddle["item_id"] == SADDLE and saddle["count"] == 1)
        observer.report["donkey_saddle_slot"] = saddle
        rider.call("minecraft_close_screen")
        rider.call("minecraft_interact_entity", {**identity, "hand": "main_hand"})
        observer.wait(lambda _: (rows := actors()).keys() >= ids
                      and rows[identity["entity_id"]]["passenger_ids"] == [rider_id],
                      "observer_received_matching_donkey_passenger")
        mounted = actors()
        observer.check("mounted_rider_uuid_matches", mounted[rider_id]["entity_uuid"] == rider_uuid)
        mounted[rider_id]["submitted_body_height"] = capture("donkey-mounted")
        rider.call("minecraft_press_inputs", {"keys": ["sneak"], "ticks": 1})
        observer.wait(lambda _: (rows := actors()).keys() >= ids
                      and rows[identity["entity_id"]]["passenger_ids"] == []
                      and rows[rider_id]["crouching"] is False,
                      "observer_received_donkey_dismount")
        released = actors()
        released[rider_id]["submitted_body_height"] = capture("donkey-dismounted")
        rider.call("minecraft_approach_entity", {"entity_id": identity["entity_id"],
                                                  "timeout_seconds": rider.remaining()})
        _aim(rider, {**released[identity["entity_id"]], **identity})
        rider.call("minecraft_press_inputs", {"keys": ["sneak", "use"], "ticks": 1})
        reopened = rider.wait(lambda state: state["container"]["container_id"] != 0
                              and state["container"]["menu_class"] == MENU, "donkey_menu_reopened")
        retained = container_slot(reopened, 0)
        rider.check("same_donkey_retains_saddle_after_dismount",
                    retained["item_id"] == SADDLE and retained["count"] == 1)
        observer.report["donkey_saddle_slot_after_dismount"] = retained
        rider.call("minecraft_close_screen")
        observer.report["seat_observations"] = {"mount": mounted[identity["entity_id"]],
                                                "mounted": mounted[rider_id], "released": released[rider_id]}
        for name, result in _rider_pose_checks(mounted[identity["entity_id"]], mounted[rider_id], released[rider_id]).items():
            observer.check(name, result)
        observer.report["limits"] = [
            "One tame donkey; the menu slot proves saddle custody and received bounds prove attachment. "
            "The captured rider skin layer proves this pose change, not vanilla geometry, movement or reload."
        ]
