"""The observer receives the same rider and saddle through ordinary actions."""

from . import native_client
from .native_v2 import _echo
from .probe_steps import ProbeSteps, item_count


def run(observer, origin):
    x, y, z = origin
    center = (x + 0.5, y, z - 7.5)
    observer.fixture("gamerule spawn_mobs false")
    observer.fixture(f"tp @s {x + 4.5} {y} {center[2]} 90 0")
    _echo(observer, "side_camera_ready")
    observer.call("minecraft_press_inputs", {"keys": ["key.keyboard.f1"], "ticks": 1})
    observer.fixture(f"summon minecraft:camel {center[0]} {y} {center[2]} "
                     "{NoAI:1b,PersistenceRequired:1b,Tame:1b,Rotation:[0f,0f]}")
    camel = observer.call("minecraft_wait_for_visible_entity", {
        "entity_type": "minecraft:camel", "radius": 12, "timeout_seconds": observer.remaining(),
    })
    identity = {k: camel[k] for k in ("entity_id", "entity_uuid", "entity_type")}
    rider_client = observer.client.start_peer("CamelRider")
    rider_client.call_tool("minecraft_wait_for_play", {"timeout_seconds": observer.remaining()})
    with ProbeSteps(rider_client, observer.artifact_dir / "rider", observer.remaining(), "camel-rider") as rider:
        observer.fixture(f"tp CamelRider {x + 1.5} {y} {center[2]} 0 0")
        rider.wait(lambda state: abs(state["player"]["x"] - (x + 1.5)) < 0.05, "rider_at_camel")
        rider_id = rider.observe()["player"]["entity_id"]
        ids = {identity["entity_id"], rider_id}

        def actors():
            listing = observer.call("minecraft_list_entities", {"radius": 12, "limit": 32})
            return {e["entity_id"]: e for e in listing["entities"] if e["entity_id"] in ids}

        def capture(name):
            frame = native_client.capture(observer.client, observer.artifact_dir.parent, name)
            drawing = frame["entity_extraction"]
            observer.check(f"{name}_both_bodies_submitted", ids <= {e["entity_id"] for e in drawing["entities"]})
            return [layer for layer in drawing["entity_layer_geometry"] if layer["material"] == "ArmorCutoutNoCull"]

        observer.wait(lambda _: set(actors()) == ids, "observer_received_camel_and_rider")
        bare = capture("camel-bare")
        observer.fixture("give CamelRider minecraft:saddle 1")
        rider.wait(lambda state: item_count(state, "minecraft:saddle") == 1, "rider_received_saddle")
        rider.call("minecraft_set_hotbar_slot", {"slot": 0})
        rider.call("minecraft_interact_entity", {**identity, "hand": "main_hand"})
        rider.wait(lambda state: item_count(state, "minecraft:saddle") == 0, "rider_equipped_saddle")
        rider.call("minecraft_interact_entity", {**identity, "hand": "main_hand"})

        def mounted(rows):
            return ids <= rows.keys() and rows[identity["entity_id"]]["passenger_ids"] == [rider_id]

        observer.wait(lambda _: mounted(actors()), "observer_received_matching_passenger")
        mount = actors()
        saddled = capture("camel-mounted")
        observer.report["saddle_layer_candidates"] = {"bare": bare, "saddled": saddled}
        observer.check("one_new_saddle_layer", not bare and len(saddled) == 1)
        saddle, = saddled
        camel_body = mount[identity["entity_id"]]
        # The saddle layer is one rigid body with head/hump covers above the pad, so its
        # overall maximum Y is not the seat. The stirrups are its lowest two cubes.
        # Their bottom is 11.3 model pixels below the pad top in camel_saddle_equipment.
        pad_y = saddle["min"][1] + 11.3 / 16
        observer.report["saddle_seat"] = {"pad_y": pad_y,
                                          "rider_bounds_y": mount[rider_id]["bounding_box"]["min_y"],
                                          "server_rider_y": mount[rider_id]["y"], "camel_y": camel_body["y"]}
        # The standing camel's first seat attachment is two blocks above its body origin.
        # The pre-fix body pivot puts the pad more than half a block below that.
        observer.check("camel_saddle_at_standing_seat", abs(pad_y - camel_body["y"] - 2) < 0.16)

        rider.call("minecraft_press_inputs", {"keys": ["forward"], "ticks": 10})
        observer.wait(lambda _: mounted(rows := actors())
                      and sum((rows[identity["entity_id"]][axis] - camel_body[axis]) ** 2 for axis in ("x", "z")) > 0.16,
                      "same_passenger_during_camel_motion")
        capture("camel-moving")
        rider.call("minecraft_press_inputs", {"keys": ["sneak"], "ticks": 1})
        observer.wait(lambda _: actors().get(identity["entity_id"], {}).get("passenger_ids") == [],
                      "observer_received_dismount")
        capture("camel-dismounted")
