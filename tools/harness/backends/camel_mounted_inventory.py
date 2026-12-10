"""Open a fresh adult camel's inventory using the Java inventory key."""
from __future__ import annotations

import os
import subprocess

from .probe_steps import ObservationDeadlineExpired
from .scene_shot_client import capture_java
from .scene_shot_execute import execute as scene_execute


def execute(probe, artifact, steps, client):
    scene_execute(probe, artifact, steps, client)
    state = probe.wait(
        lambda s: s["player"]["game_mode"] == "survival"
        and (s.get("target") or {}).get("entity_type") == "minecraft:camel",
        "camel_survival_target", timeout_seconds=12,
    )
    camel = state["target"]["entity_uuid"]
    player = state["player"]["entity_uuid"]
    window = probe.client.p4_window
    width, height = probe.client.scene_window_size

    def physical(*args):
        probe.report.setdefault("physical_input", []).append(args)
        subprocess.run(["xdotool", *map(str, args)],
                       env={**os.environ, "DISPLAY": window["display"]}, check=True, timeout=5)

    def same_rider(_):
        rows = probe.call("minecraft_list_entities", {"radius": 12, "limit": 32})["entities"]
        return any(row["entity_uuid"] == camel and row.get("passengers") == [player] for row in rows)

    physical("windowfocus", window["window_id"], "mousemove", width // 2, height // 2, "click", 3)
    probe.wait(same_rider, "camel_same_mount_has_rider", timeout_seconds=10)
    physical("key", "e")
    try:
        opened = probe.wait(lambda s: s["container"]["container_id"] != 0,
                            "camel_mounted_player_menu", timeout_seconds=10, record=False)
    except ObservationDeadlineExpired:
        opened = probe.observe()
    mounted = same_rider(opened)
    menu = opened["container"]
    probe.report["inventory_key_outcome"] = {"still_mounted": mounted, "menu": menu}
    # The pre-image turns this particular key request into a secondary use
    # that dismounts the verified rider. Both conditions describe one outcome.
    probe.check("camel_mounted_player_menu", mounted and menu["container_id"] != 0
                and menu["menu_class"].endswith("HorseInventoryMenu"))
    return [capture_java(probe, artifact, "camel-mounted-player-menu")]
