"""One survival pickup earns Stone Age and unlocks recipes on the ordinary server."""

from . import scene_shot as qa
from .probe_steps import item_count
from .scene_shot_checks import _count, _load_shots
from .scene_shot_execute import execute


COBBLESTONE = "minecraft:cobblestone"


def run(probe, artifact, steps, client):
    execute(probe, artifact, steps, client)
    # Let the separate ten-second unsecure-server warning finish both 600 ms slides.
    execute(probe, artifact, [{"wait_ticks": 250}], client)
    before = probe.observe()
    probe.check("cobblestone_not_already_owned", item_count(before, COBBLESTONE) == 0)
    book_before = probe.call("minecraft_read_recipe_book")
    shots = [qa.capture_native(probe, artifact, "before-pickup")]
    # Supply only a loose drop; the server still has to pick it up and award its ordinary rewards.
    probe.fixture('summon minecraft:item 1000.5 160.1 1000.5 {Item:{id:"minecraft:cobblestone",count:1}}')
    probe.wait(lambda state: item_count(state, COBBLESTONE) == 1, "cobblestone_picked_up", timeout_seconds=10)
    # 18 ticks cover the 600 ms slide-in and the tick shipping the recipe/advancement updates.
    probe.call("minecraft_wait_ticks", {"ticks": 18})
    shots.append(qa.capture_native(probe, artifact, "pickup-toasts"))
    book_after = probe.call("minecraft_read_recipe_book")
    added = sorted(set(book_after["display_ids"]) - set(book_before["display_ids"]))
    probe.report["new_recipe_displays"] = added
    probe.check("pickup_unlocked_recipes", bool(added))
    # Ordinary gameplay toasts live for five seconds plus the slide-out after admission.
    execute(probe, artifact, [{"wait_ticks": 128}], client)
    shots.append(qa.capture_native(probe, artifact, "pickup-toasts-cleared"))
    check(probe, artifact)
    return shots


def check(probe, artifact):
    names = ("before-pickup", "pickup-toasts", "pickup-toasts-cleared")
    shots = _load_shots(probe, artifact, names)
    anchor = shots[names[0]][0]
    probe.check("pickup_toast_camera_unchanged", all(
        all(abs(a - b) < 0.01 for a, b in zip(anchor["camera_position"], frame["camera_position"]))
        and abs(anchor["yaw"] - frame["yaw"]) < 0.01 and abs(anchor["pitch"] - frame["pitch"]) < 0.01
        for frame, _ in shots.values()
    ))
    # Two 160x32 GUI slots at scale 3. The sprites use opaque #212121 and #dedede bodies;
    # their title ink (#ffff00 and #500050) distinguishes them from world/shadow changes.
    # Scan both slots: server packet order may put either toast first.
    kinds = {
        "advancement": (33, lambda r, g, b: r > 225 and g > 225 and b < 30),
        "recipe": (222, lambda r, g, b: 70 <= r <= 90 and g < 10 and 70 <= b <= 90),
    }
    pixels = {}
    for kind, (gray, title) in kinds.items():
        pixels[kind] = [
            [[_count(image, (800, y, 1280, y + 96), lambda r, g, b: max(abs(c - gray) for c in (r, g, b)) <= 3),
              _count(image, (890, y, 1280, y + 96), title)] for y in (0, 96)]
            for _, image in shots.values()
        ]
    probe.report["pickup_toast_pixels"] = pixels
    for kind, (before, active, cleared) in pixels.items():
        present = lambda slots: any(body > 16_000 and ink > 100 for body, ink in slots)
        probe.check(f"pickup_{kind}_toast_drawn", present(active) and not present(before) and not present(cleared))
