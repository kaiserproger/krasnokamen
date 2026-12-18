"""Scene-shot profile entry: the scenario file contract and the run that launches the
client, executes the steps and keeps the frames.

The client/report seams live on ``scene_shot`` (the tests patch them there), so this
module reaches them as ``_qa.<name>`` and never binds them.
"""

from __future__ import annotations

import hashlib
import json
import os
import shutil
import subprocess
import time
from collections.abc import Callable
from functools import partial
from pathlib import Path
from typing import Any

from .. import runtime
from ..profiles import ProfileContext
from . import native_client
from .gameplay import prepare_operator_fixture
from .probe_steps import ProbeSteps
from . import scene_shot as _qa
from .scene_shot_checks import (
    check_263_entity_rigs, check_banner_height, check_bed_shipped_assets, check_bell_wall_uv, check_crowd_stream, check_decorated_pot, check_decorated_pot_neck, check_double_chest_lid, check_dynamic_context, check_elytra,
    check_entity_visuals,
    check_element_emission, check_entity_relative_trajectory, check_gait_spider, check_held_tool_rest,
    check_item_bars, check_magma_eye_geometry, check_pig_saddle, check_pig_silhouette, check_pane_gui, check_entity_camel_husk,
    check_placed_head, check_placed_head_listed, check_cape, check_player_head, check_player_head_item_listed, check_player_head_registry, check_potion_impact, check_battle_pack_push, check_shade_override,
    check_player_head_unlisted,
    check_baby_armor, check_baby_armor_shells, check_entity_bogged, check_entity_stray, check_wither_skull_selection, check_pufferfish_uv, check_item_pose, check_entity_fire, check_entity_tnt, check_entity_falling_block, check_entity_lightning,
    check_rig_allay, check_rig_guardian, check_rig_hoglin, check_rig_parity, check_rig_strider,
    check_shelf_clock, check_shield_gui, check_shulker_box_uv, check_slime_face_geometry, check_structure_box,
    check_rig_allay, check_rig_guardian, check_rig_parity, check_shelf_clock, check_shield_gui, check_structure_box,
    check_rig_fauna, check_rig_horses,
    check_toasts,
    check_use_pose,
    check_crossbow_pose,
    check_cminor_chicken, check_cminor_cows, check_cminor_holy_chest, check_cminor_nautilus,
    check_zombie_limb_uv, check_giant_limb_uv,
    check_worn_head,
    player_head_skin_pack,
)
from .scene_shot_client import (
    LatencyProxy, NATIVE_FOV, NATIVE_GUI_SCALE, WINDOW, _validate_java_display,
    check_java_render_distance, find_java_window, scene_username, stage_plugins, start_java,
    wait_play,
)
from .scene_shot_execute import execute
from .scene_shot_steps import validate_steps



# A scene whose world/camera come from one JSON fixture (and may not be overridden).
NAMED_FIXTURES = {
    "java-matrix-system-chat": "java_matrix_system_chat_scene.json",
    "java-matrix-console-fence": "java_matrix_console_fence_scene.json",
    "java-stair-descent": "java_stair_descent_scene.json",
    "java-fall-surface-damage": "java_fall_surface_damage_scene.json",
    "java-fractional-fall-damage": "java_fall_surface_damage_scene.json",
    "native-263-entity-rigs": "entity_263_rigs_scene.json",
    "native-crowd-stream": "crowd_stream_scene.json",
    "native-shelf-clock": "shelf_clock_scene.json",
    "native-entity-visuals": "entity_visuals_scene.json",
    "native-elytra": "elytra_scene.json",
    "native-cape": "cape_scene.json",
    "native-placed-head-listed": "player_head_listed_scene.json",
    "native-player-head-item-listed": "player_head_item_listed_scene.json",
    "native-player-head-unlisted": "player_head_unlisted_scene.json",
    "native-potion-impact": "potion_impact_scene.json",
    "native-battle-pack-push": "battle_pack_push_scene.json",
    "native-toast": "toast_scene.json",
    "native-gameplay-toasts": "gameplay_toasts_scene.json",
    "native-item-bars": "item_bars_scene.json",
    "native-shield-gui": "shield_gui_scene.json",
    "native-pane-gui": "pane_gui_scene.json",
    "native-entity-camel-husk": "camel_husk_scene.json",
    "native-rig-parity": "rig_parity_scene.json",
    "native-rig-guardian": "rig_guardian_scene.json",
    "native-rig-allay": "rig_allay_scene.json",
    "native-rig-hoglin": "rig_hoglin_scene.json",
    "native-rig-strider": "rig_strider_scene.json",
    "native-rig-fauna": "rig_fauna_scene.json",
    "native-rig-horses": "rig_horses_scene.json",
    "native-entity-fire": "entity_fire_scene.json",
    "native-entity-tnt": "entity_tnt_scene.json",
    "native-entity-falling-block": "entity_falling_block_scene.json",
    "native-entity-lightning": "entity_lightning_scene.json",
    "native-baby-armor": "baby_armor_scene.json",
    "native-baby-armor-shells": "baby_armor_shells_scene.json",
    "native-cminor-chick": "cminor_models_scene.json",
    "native-zombie-limb-uv": "zombie_limb_scene.json",
    "native-giant-limb-uv": "zombie_limb_scene.json",
    "native-cminor-cows": "cminor_models_scene.json",
    "native-cminor-nautilus": "cminor_models_scene.json",
    "native-cminor-holy-chest": "cminor_models_scene.json",
    "native-entity-bogged": "bogged_scene.json",
    "native-entity-stray": "stray_scene.json",
    "native-wither-skull": "wither_skull_scene.json",
    "native-pufferfish": "pufferfish_scene.json",
    "native-item-pose": "item_pose_scene.json",
    "native-shade-override": "shade_override_scene.json",
    "native-decorated-pot": "decorated_pot_scene.json",
    "native-decorated-pot-neck": "decorated_pot_scene.json",
    "native-pig-saddle": "pig_saddle_scene.json",
    "native-zombie-horse-saddle": "zombie_horse_saddle_scene.json",
    "native-zombie-horse-inventory": "zombie_horse_saddle_scene.json",
    "native-skeleton-horse-tame-interaction": "zombie_horse_saddle_scene.json",
    "java-camel-mounted-inventory": "camel_mounted_inventory_scene.json",
    "java-dripstone-ceiling": "java_dripstone_ceiling_scene.json",
    "java-nether-bridge": "java_nether_bridge_scene.json",
    "java-nether-lava-delay": "java_nether_lava_delay_scene.json",
    "java-water-channel": "java_water_channel_scene.json",
    "java-water-excavation": "java_water_excavation_scene.json",
    "java-nether-ghast-range": "java_nether_ghast_range_scene.json",
    "java-creeper-course": "java_creeper_course_scene.json",
    "java-closed-doors-night": "java_closed_doors_night_scene.json",
    "java-chest-lids": "java_chest_lids_scene.json",
    "java-carriage-journey": "java_carriage_journey_scene.json",
    "java-item-trip": "java_item_trip_scene.json",
    "java-construction-status": "java_construction_scene.json",
    "java-construction-tooltip-ru": "java_construction_scene.json",
    "java-construction-tooltip-en": "java_construction_scene.json",
    "java-construction-materials": "java_construction_scene.json",
    "java-construction-slopes": "java_construction_scene.json",
    "java-saddle-use-horse": "java_saddle_use_scene.json",
    "java-saddle-use-pig": "java_saddle_use_scene.json",
    "java-hidden-pursuit": "java_hidden_pursuit_scene.json",
    "java-player-pair": "java_player_pair_scene.json",
    "java-peer-actions": "java_peer_actions_scene.json",
    "java-join-actions": "java_join_actions_scene.json",
    "java-peer-chest": "java_peer_chest_scene.json",
    "java-natural-regen": "java_natural_regen_scene.json",
    "java-meal-finish": "java_meal_finish_scene.json",
    "java-crossbow-hold": "java_crossbow_hold_scene.json",
    "java-skeleton-drop": "java_skeleton_drop_scene.json",
    "java-cow-shore": "java_cow_shore_scene.json",
    "java-horse-look": "java_horse_look_scene.json",
    "java-mob-audio": "java_mob_audio_scene.json",
    "java-nether-boar-geometry": "java_nether_boar_geometry_scene.json",
    "java-efficiency": "java_efficiency_scene.json",
    "java-rain-roof": "java_rain_roof_scene.json",
    "java-bee-bounds": "java_bee_bounds_scene.json",
    "native-pig-silhouette": "pig_silhouette_scene.json",
    "native-shulker-box-uv": "shulker_box_uv_scene.json",
    "native-double-chest-lid": "double_chest_lid_scene.json",
    "native-bed-shipped-assets": "bed_assets_scene.json",
    "native-slime-face-geometry": "slime_face_scene.json",
    "native-magma-eye-geometry": "magma_eye_scene.json",
    "native-bell-wall-uv": "bell_wall_uv_scene.json",
    "native-banner-height": "banner_height_scene.json",
    "native-element-emission": "element_emission_scene.json",
    "native-use-pose": "use_pose_scene.json",
    "native-crossbow-pose": "crossbow_pose_scene.json",
    "native-structure-box": "structure_box_scene.json",
    "native-test-instance-box": "test_instance_box_scene.json",
    "native-worn-head": "worn_head_scene.json",
    "native-player-head-registry": "player_head_registry_scene.json",
    "native-player-head": "player_head_scene.json",
    "native-placed-head": "player_head_scene.json",
    "native-dynamic-context": "dynamic_context_scene.json",
    "native-gait-spider": "gait_phase_scene.json",
    "native-death-tilt": "death_tilt_scene.json",
    "native-command-feedback": "command_feedback_scene.json",
    "native-f1-terrain-reach": "spain_terrain_reach_scene.json",
    "native-f2-daughter-outpost": "spain_daughter_outpost_scene.json",
    "native-f5-released-carry": "spain_released_carry_scene.json",
    "native-f3-construction-supply": "f3_construction_supply_scene.json",
    "native-basin-builder": "basin_builder_scene.json",
    "native-low-roof-house": "low_roof_house_scene.json",
    "native-falling-block-prediction": "falling_block_scene.json",
    "native-frozen-game-age": "frozen_game_age_scene.json",
    "native-unloaded-eye": "unloaded_eye_scene.json",
    "native-village-idle-stroll": "village_idle_stroll_scene.json",
    "native-village-night-door": "village_night_door_scene.json",
    "native-village-late-job": "village_late_job_scene.json",
    "native-village-distant-job": "village_distant_job_scene.json",
    "native-village-deep-water": "village_deep_water_scene.json",
    "native-village-baby-water": "village_baby_water_scene.json",
    "native-village-baby-water-reload": "village_baby_water_scene.json",
    "native-village-mob-doors": "village_mob_doors_scene.json",
    "native-village-after-hours-job": "village_after_hours_job_scene.json",
    "native-village-breeding": "village_breeding_scene.json",
    "native-village-moved-workstation": "village_moved_workstation_scene.json",
    "native-village-occupied-bed": "village_occupied_bed_scene.json",
    "native-bed-occupied-state": "bed_occupied_state_scene.json",
    "native-v2-spear-jab-decode": "spear_jab_scene.json",
    "native-v2-dimension-switch-knockback": "dimension_switch_knockback_scene.json",
    "native-allay-sample-pickup": "allay_pickup_scene.json",
    "native-nether-return-survival-delay": "dimension_switch_knockback_scene.json",
    "native-nether-return-creative-delay": "dimension_switch_knockback_scene.json",
    "native-mining-observer": "mining_observer_scene.json",
    "native-mining-observer-clear": "mining_observer_scene.json",
    "native-village-open-air-home": "village_open_air_home_scene.json",
    "native-village-stair-penetration": "village_stair_penetration_scene.json",
    "native-village-received-seat": "village_stair_penetration_scene.json",
    "native-village-exit-foliage": "village_exit_foliage_scene.json",
    "native-village-doorway-bed": "village_doorway_bed_scene.json",
    "native-entity-relative-trajectory": "entity_relative_trajectory_scene.json",
    "native-mob-yaw-knockback": "mob_yaw_knockback_scene.json",
    "native-battle-held-slot-reversal": "battle_held_slot_reversal_scene.json",
    "native-kelp-ocean-floor": "kelp_ocean_floor_scene.json",
    "native-settlement-radius-growth": "settlement_radius_scene.json",
    "native-settlement-buildings-upgrade": "settlement_buildings_scene.json",
    "issue1-01-villager-leg": "issue1_01_villager_leg_scene.json",
    "scene-shot-requires-subject": "issue1_01_villager_leg_scene.json",
    "issue1-02-held-tool": "held_tool_rest_scene.json",
    "issue1-03-drawn-index": "issue1_03_drawn_index_scene.json",
    "issue1-21-tool-clip": "tool_clipping_scene.json",
    "issue1-18-sheep-goat": "issue1_18_sheep_goat_scene.json",
    "issue1-19-hostile-motion": "issue1_19_hostile_motion_scene.json",
    "native-datapack-hover": "datapack_hover_scene.json",
    "issue1-23-held-items": "issue1_23_held_item_scene.json",
    "issue1-23-witch-potion": "issue1_23_witch_potion_scene.json",
    "command-selector-permission": "command_selector_permission_scene.json",
}


def validate_scenario(ctx: ProfileContext, scenario: dict[str, Any] | None = None):
    """Load and validate exactly the inputs used by the scene runner."""
    if ctx.client not in ("native", "java") or not ctx.windowed or ctx.platform is not None:
        raise ValueError("scene-shot requires --client native|java --windowed")
    named_fixtures = NAMED_FIXTURES
    if ctx.scenario_id == "java-gait-sidecar":
        if ctx.client != "java" or scenario is not None or ctx.extra_args or os.environ.get("SCENE_SHOT_SCENARIO"):
            raise ValueError("java-gait-sidecar requires its registered Java fixture without overrides")
        scenario = json.loads((runtime.REPO_ROOT / "tools/harness/gait_phase_scene.json").read_text())
        scenario["java_plain"] = True
    if ctx.scenario_id in named_fixtures:
        client = "java" if ctx.scenario_id.startswith("java-") else "native"
        if ctx.client != client or scenario is not None or ctx.extra_args or os.environ.get("SCENE_SHOT_SCENARIO"):
            raise ValueError(f"{ctx.scenario_id} requires its registered {client} fixture without overrides")
        scenario = json.loads((runtime.REPO_ROOT / "tools/harness" / named_fixtures[ctx.scenario_id]).read_text())
        if ctx.scenario_id in ("java-fall-surface-damage", "java-fractional-fall-damage"):
            # The shared old damage formula breaks both landings. Score the row under test first.
            cases = ("bed_steps", "fractional_steps")
            if ctx.scenario_id == "java-fractional-fall-damage":
                cases = cases[::-1]
            for case in cases:
                scenario["steps"].extend(scenario.pop(case))
    elif scenario is None:
        args = ctx.extra_args
        if args and args[0] == "--":
            args = args[1:]
        if len(args) > 1:
            raise ValueError("scene-shot accepts one scenario JSON path")
        scenario_path = args[0] if args else os.environ.get("SCENE_SHOT_SCENARIO")
        if not scenario_path:
            raise ValueError("set SCENE_SHOT_SCENARIO or pass a scenario JSON path")
        scenario = json.loads(Path(scenario_path).read_text())
    if not isinstance(scenario, dict) or not isinstance(scenario.get("steps"), list):
        raise ValueError("scenario must contain a steps array")
    if type(scenario.get("java_plain", False)) is not bool or (scenario.get("java_plain") and ctx.client != "java"):
        raise ValueError("java_plain requires --client java and a boolean value")
    if type(scenario.get("java_hide_chat", False)) is not bool or (scenario.get("java_hide_chat") and ctx.client != "java"):
        raise ValueError("java_hide_chat requires --client java and a boolean value")
    client_env = scenario.get("client_env", {})
    if not isinstance(client_env, dict) or any(
            not isinstance(key, str) or not key.startswith("KRASNOKAMEN_CLIENT_")
            or not isinstance(value, str) or not value
            for key, value in client_env.items()):
        # Only this client's own documented env switches (`KRASNOKAMEN_CLIENT_CROWD=0` and the
        # like), so a scene cannot reach into the server or the harness through the client.
        raise ValueError("client_env must map KRASNOKAMEN_CLIENT_* names to non-empty strings")
    if scenario.get("vanilla_singleplayer") is True:
        if ctx.client != "java":
            raise ValueError("vanilla singleplayer scenes require --client java")
        from . import integrated_scene

        return integrated_scene.run(ctx, scenario)
    seed = scenario.get("seed", 100)
    if type(seed) is not int:
        raise ValueError("seed must be an integer")
    server_view = scenario.get("server_view_distance", 4)
    if type(server_view) is not int or not 2 <= server_view <= 32:
        raise ValueError("server_view_distance must be in 2..32")
    spawn_protection = scenario.get("spawn_protection", 0)
    if type(spawn_protection) is not int or spawn_protection < 0:
        raise ValueError("spawn_protection must be a non-negative integer")
    operator = scenario.get("operator", True)
    if type(operator) is not bool:
        raise ValueError("operator must be true or false")
    if scenario.get("operator_level", 4) not in (1, 2, 3, 4):
        raise ValueError("operator_level must be 1..4")
    if type(scenario.get("server_console", False)) is not bool:
        raise ValueError("server_console must be true or false")
    if "lod_enabled" in scenario and type(scenario["lod_enabled"]) is not bool:
        raise ValueError("lod_enabled must be true or false")
    if "lod_share_terrain_keys" in scenario:
        if type(scenario["lod_share_terrain_keys"]) is not bool or scenario.get("lod_enabled") is not True:
            raise ValueError("lod_share_terrain_keys requires lod_enabled=true and a boolean value")
    if "forwarder" in scenario:
        forwarder = scenario["forwarder"]
        if ctx.client != "native":
            raise ValueError("forwarder requires --client native")
        if not isinstance(forwarder, dict) or set(forwarder) - {"secret", "profile", "profile_file"}:
            raise ValueError("forwarder must be {secret, profile|profile_file}")
        if not isinstance(forwarder["secret"], str) or len(forwarder["secret"]) < 8:
            raise ValueError("forwarder.secret must be at least 8 characters")
        if ("profile_file" in forwarder) == ("profile" in forwarder):
            raise ValueError("forwarder needs exactly one of profile/profile_file")
        if "profile_file" in forwarder:
            relative = forwarder["profile_file"]
            if not isinstance(relative, str) or ".." in relative.split("/"):
                raise ValueError("forwarder.profile_file must be a repository path")
            # The fixture keeps the sessionserver shape: identity plus the single
            # `textures` property exactly as Mojang published and signed it.
            raw = json.loads((runtime.REPO_ROOT / relative).read_text())
            forwarder["profile"] = {
                "uuid": raw["uuid"],
                "name": raw["name"],
                "properties": [raw["property"]],
            }
        profile = forwarder["profile"]
        if not isinstance(profile, dict) or set(profile) != {"uuid", "name", "properties"}:
            raise ValueError("forwarder.profile must be {uuid, name, properties}")
        if not isinstance(profile["properties"], list) or not profile["properties"]:
            raise ValueError("forwarder.profile needs at least one property")
        from .velocity_forwarder import forwarding_payload

        forwarding_payload({"address": "127.0.0.1", **profile})
    username = scene_username(scenario)
    client_latency_ms = scenario.get("client_latency_ms", 0)
    if type(client_latency_ms) is not int or not 0 <= client_latency_ms <= 5000:
        raise ValueError("client_latency_ms must be an integer in 0..5000")
    settings = scenario.get("client_settings", {})
    if not isinstance(settings, dict) or set(settings) - {"graphics_preset", "render_distance", "fov", "gui_scale",
                                                          "language", "screen_size", "entity_distance_scaling"}:
        raise ValueError("unsupported client settings")
    if {"gui_scale", "screen_size"} & settings.keys() and ctx.client != "java":
        raise ValueError("gui_scale and screen_size are Java-only scene settings")
    if {"gui_scale", "language", "screen_size"} & settings.keys():
        # The language reaches the native client as KRASNOKAMEN_CLIENT_LANGUAGE, the Java client
        # through options.txt; both accept exactly the pinned locales.
        _validate_java_display(settings.get("gui_scale", NATIVE_GUI_SCALE), settings.get("language", "en_us"),
                               settings.get("screen_size", WINDOW))
    if "fov" in settings and (type(settings["fov"]) is not int or not 30 <= settings["fov"] <= 110):
        raise ValueError("fov must be an integer in 30..110")
    if "graphics_preset" in settings:
        preset = settings["graphics_preset"]
        if not isinstance(preset, str) or preset.lower() not in ("low", "medium", "high"):
            raise ValueError("graphics_preset must be Low, Medium or High")
        settings["graphics_preset"] = preset.lower()
    if "render_distance" in settings and (type(settings["render_distance"]) is not int or not 2 <= settings["render_distance"] <= 32):
        raise ValueError("render_distance must be in 2..32")
    if "entity_distance_scaling" in settings:
        # Vanilla Options.entityDistanceScaling: slider stops 2..=20 mapped by i / 4.0.
        scaling = settings["entity_distance_scaling"]
        if type(scaling) not in (int, float) or not 0.5 <= scaling <= 5.0:
            raise ValueError("entity_distance_scaling must be in 0.5..5.0")
        if ctx.client == "java":
            raise ValueError("entity_distance_scaling is a native-client setting")
        settings["entity_distance_scaling"] = float(scaling)
    validate_steps(scenario["steps"], ctx.client)
    timeout = ctx.timeout_seconds if ctx.timeout_seconds is not None else 600.0
    if not 0 < timeout <= 3600:
        raise ValueError("timeout must be in (0, 3600]")
    if ctx.client == "java" and "graphics_preset" in settings:
        raise ValueError("graphics_preset is a native-client setting; the Java client keeps its default")
    return scenario, seed, server_view, spawn_protection, operator, username, client_latency_ms, settings, timeout


def _missing_subject_then_capture(probe: ProbeSteps, artifact: Path,
                                  steps: list[dict[str, Any]], client: str) -> list[str]:
    """First try capturing an absent subject, then capture the fixture's real villager."""
    absent = artifact / "missing-subject"
    absent.mkdir()
    missing = {"name": "subject", "args": {"radius": 16}, "types": ["minecraft:giant"]}
    attempted = [{"require_entities": missing}, {"shot": "missing-subject"}]
    refused = False
    try:
        with ProbeSteps(probe.client, absent, probe.remaining(), "missing-subject") as attempt:
            execute(attempt, absent, attempted, client)
    except RuntimeError as error:
        if str(error) != "missing-subject assertion failed: subject_minecraft:giant":
            raise
        refused = True
    probe.check("missing_subject_refused_before_capture",
                refused and not (absent / "screenshots" / "missing-subject.png").exists())
    return execute(probe, artifact, steps, client)


def run(
    ctx: ProfileContext,
    scenario: dict[str, Any] | None = None,
    script: Callable[[ProbeSteps, Path, list[dict[str, Any]], str], list[str]] = execute,
    *,
    start_frozen: bool = False,
) -> dict[str, Any]:
    """Run one scene; other profiles can supply a scenario and Python script."""
    (scenario, seed, server_view, spawn_protection, operator, username,
     client_latency_ms, settings, timeout) = validate_scenario(ctx, scenario)
    if ctx.scenario_id in ("native-village-baby-water", "native-village-baby-water-reload"):
        from . import village_baby_water

        if ctx.scenario_id == "native-village-baby-water-reload":
            return village_baby_water.reload(ctx, scenario)
        script = village_baby_water.residency
    if ctx.scenario_id == "native-f3-construction-supply":
        from .f3_construction_supply import execute as script
        from .f3_construction_supply import retained_world

        scenario["world"] = retained_world()
    if ctx.scenario_id == "native-f2-daughter-outpost":
        from .spain_daughter_outpost import retained_world

        scenario["world"] = retained_world()
    if ctx.scenario_id in ("native-f1-terrain-reach", "native-f2-daughter-outpost",
                           "native-f5-released-carry"):
        from .spain_construction_observation import execute as observe_construction

        script = partial(observe_construction, ctx.scenario_id)
    if ctx.scenario_id == "native-basin-builder":
        from .basin_builder import execute as script
    if ctx.scenario_id == "native-gameplay-toasts":
        from .gameplay_toasts import run as script
    if ctx.scenario_id == "native-allay-sample-pickup":
        from .allay_pickup_scene import execute as script
    if ctx.scenario_id == "native-zombie-horse-saddle":
        from .zombie_horse_saddle import execute as script
    if ctx.scenario_id == "native-skeleton-horse-tame-interaction":
        from .skeleton_horse_tame_interaction import execute as script
    if ctx.scenario_id == "java-camel-mounted-inventory":
        from .camel_mounted_inventory import execute as script
    if ctx.scenario_id == "java-dripstone-ceiling":
        from .java_dripstone_ceiling import execute as script
    if ctx.scenario_id == "java-bee-bounds":
        from .java_bee_bounds import execute as script
    if ctx.scenario_id == "java-player-pair":
        from . import java_player_pair

        return java_player_pair.run(ctx, scenario)
    if ctx.scenario_id == "java-peer-actions":
        from . import java_peer_actions

        return java_peer_actions.run(ctx, scenario)
    if ctx.scenario_id == "java-join-actions":
        from . import java_join_actions

        return java_join_actions.run(ctx, scenario)
    if ctx.scenario_id == "java-peer-chest":
        from . import java_peer_chest

        return java_peer_chest.run(ctx, scenario)
    if ctx.scenario_id == "java-natural-regen":
        from . import java_natural_regen

        return java_natural_regen.run(ctx, scenario)
    if ctx.scenario_id == "java-meal-finish":
        from . import java_meal_finish

        return java_meal_finish.run(ctx, scenario)
    if ctx.scenario_id == "java-crossbow-hold":
        from . import java_crossbow_hold

        return java_crossbow_hold.run(ctx, scenario)
    if ctx.scenario_id == "java-skeleton-drop":
        from . import java_skeleton_drop

        return java_skeleton_drop.run(ctx, scenario)
    if ctx.scenario_id == "java-cow-shore":
        from . import java_cow_shore

        return java_cow_shore.run(ctx, scenario)
    if ctx.scenario_id == "java-horse-look":
        from . import java_horse_look

        return java_horse_look.run(ctx, scenario)
    if ctx.scenario_id == "java-mob-audio":
        from . import java_mob_audio

        return java_mob_audio.run(ctx, scenario)
    if ctx.scenario_id == "java-nether-boar-geometry":
        from . import java_nether_boar_geometry

        return java_nether_boar_geometry.run(ctx, scenario)
    if ctx.scenario_id == "java-efficiency":
        from . import java_efficiency

        return java_efficiency.run(ctx, scenario)
    if ctx.scenario_id == "java-nether-lava-delay":
        from . import java_nether_lava_delay

        return java_nether_lava_delay.run(ctx, scenario)
    if ctx.scenario_id == "java-water-channel":
        from . import java_water_channel

        return java_water_channel.run(ctx, scenario)
    if ctx.scenario_id == "java-water-excavation":
        from . import java_water_excavation

        return java_water_excavation.run(ctx, scenario)
    if ctx.scenario_id == "java-nether-ghast-range":
        from . import java_nether_ghast_range

        return java_nether_ghast_range.run(ctx, scenario)
    if ctx.scenario_id == "java-creeper-course":
        from . import java_creeper_course

        return java_creeper_course.run(ctx, scenario)
    if ctx.scenario_id == "java-chest-lids":
        from . import java_chest_lids

        return java_chest_lids.run(ctx, scenario)
    if ctx.scenario_id == "java-carriage-journey":
        from . import java_carriage_journey

        return java_carriage_journey.run(ctx, scenario)
    if ctx.scenario_id == "java-item-trip":
        from . import java_item_trip

        return java_item_trip.run(ctx, scenario)
    if NAMED_FIXTURES.get(ctx.scenario_id) == "java_construction_scene.json":
        from . import java_construction

        return java_construction.run(ctx, scenario)
    if ctx.scenario_id in ("java-saddle-use-horse", "java-saddle-use-pig"):
        from . import java_saddle_use

        return java_saddle_use.run(ctx, scenario)
    if ctx.scenario_id in ("native-v2-dimension-switch-knockback",
                           "native-nether-return-survival-delay", "native-nether-return-creative-delay"):
        from . import dimension_switch_knockback

        scenario["world"] = dimension_switch_knockback.world_fixture(ctx.artifact_dir)
        script = (dimension_switch_knockback.execute if ctx.scenario_id == "native-v2-dimension-switch-knockback"
                  else partial(dimension_switch_knockback.execute_delay,
                               creative=ctx.scenario_id == "native-nether-return-creative-delay"))
        start_frozen = True
    if ctx.scenario_id == "scene-shot-requires-subject":
        script = _missing_subject_then_capture
    binary_text = os.environ.get("KRASNOKAMEN_SERVER_BINARY")
    if not binary_text:
        raise RuntimeError("scene-shot requires KRASNOKAMEN_SERVER_BINARY")
    binary = Path(binary_text).expanduser().resolve()
    if not binary.is_file() or not os.access(binary, os.X_OK):
        raise RuntimeError(f"missing executable server binary: {binary}")
    artifact = ctx.artifact_dir
    port = runtime.reserve_port()
    config = artifact / "scene-shot.toml"
    source = (runtime.REPO_ROOT / "playable.toml").read_text()
    # BREAK_CMD_BLOCK breaker glue (not for merge): vanilla enable-command-block for command-block feedback.
    command_block = "\nenable_command_block = true" if os.environ.get("BREAK_CMD_BLOCK") else ""
    replacements = (("[server]", f"[server]\nspawn_protection = {spawn_protection}{command_block}"),
                    ("view_distance = 4", f"view_distance = {server_view}"),
                    ("port = 25565", f"port = {port}"),
                    ('world_dir = ".analysis/test-world-v12"', f'world_dir = {json.dumps(str(artifact / "world"))}'),
                    ('directory = "plugins"', f'directory = {json.dumps(str(artifact / "plugins"))}'),
                    ("seed = 0", f"seed = {seed}"))
    for old, new in replacements:
        if source.count(old) != 1:
            raise RuntimeError(f"expected one config token: {old}")
        source = source.replace(old, new, 1)
    if "lod_enabled" in scenario:
        if "[lod]" in source:
            raise RuntimeError("playable.toml already contains a lod section")
        source += f'\n[lod]\nenabled = {str(scenario["lod_enabled"]).lower()}\n'
        if "lod_share_terrain_keys" in scenario:
            source += f'share_terrain_keys = {str(scenario["lod_share_terrain_keys"]).lower()}\n'
    forwarder = scenario.get("forwarder")
    if forwarder:
        if "[proxy]" in source:
            raise RuntimeError("playable.toml already contains a proxy section")
        # The backend trusts only a proxy's HMAC-signed player info; forwarder.secret is
        # the Velocity `forwarding.secret` contents, and velocity mode implies offline auth.
        source += f'\n[proxy]\nmode = "velocity"\nsecret = {json.dumps(forwarder["secret"])}\n'
    config.write_text(source)
    if scenario.get("world"):
        shutil.copytree(Path(scenario["world"]).expanduser().resolve(), artifact / "world")
    stage_plugins(ctx.plugins_dir, artifact / "plugins")
    if operator:
        _qa.prepare_operator_fixture(ctx, [username], scenario.get("operator_level", 4))
    xdg = artifact / "xdg"
    settings_path = xdg / "krasnokamen-client" / "client-settings.json"
    settings_path.parent.mkdir(parents=True)
    if ctx.client == "native":
        from ..preflight import CLIENT_CONTENT_DIRS, client_template

        # Link the read-only content of the data root the env names (the one
        # preflight checked). Settings are written below; caches (far-terrain),
        # saved runs and window state must not leak between runs.
        source_root = client_template()
        for name in CLIENT_CONTENT_DIRS:
            entry = source_root / name
            if entry.exists():
                (settings_path.parent / name).symlink_to(entry.resolve(), target_is_directory=entry.is_dir())
    # Only this scene's own settings reach the client: an inherited file (the operator's
    # environment or their data root) would make a reference comparison depend on the
    # machine, and a client test that saved a rebinding would silently change the gate.
    # The native client takes its language from KRASNOKAMEN_CLIENT_LANGUAGE (below), not the file.
    base = {"fov": NATIVE_FOV, **{key: value for key, value in settings.items()
                                  if not (key == "language" and ctx.client != "java")}}
    if ctx.client == "java" and "graphics_preset" in settings:
        raise ValueError("graphics_preset is a native-client setting; the Java client keeps its default")
    settings_path.write_text(json.dumps(base, indent=2) + "\n")
    server = client = weston = mcp = log = client_log = proxy = probe = None
    potion_events: list[dict] = []
    pack_server = pack_receipt = None
    server_index = len(ctx.commands)
    # `server_console`: the server reads operator commands from RUN_DIR/console.fifo (the battle runner's
    # mechanism, `battle_recovery.FifoConsole`), so privileged fixtures never depend on the player's own op level.
    console_fd = None
    if scenario.get("server_console", False):
        os.mkfifo(artifact / "console.fifo")
        console_fd = os.open(artifact / "console.fifo", os.O_RDWR)  # read+write: never blocks, never sees EOF
    server_stdin = subprocess.PIPE if ctx.scenario_id == "java-matrix-console-fence" else console_fd
    server_command = [str(binary), "--config", str(config)] + ([] if server_stdin is not None else ["--no-console"])
    # Look at the generated entrance before the simulation can change it.
    if start_frozen or ctx.scenario_id in {"native-village-exit-foliage", "native-village-doorway-bed"}:
        server_command.append("--start-frozen")
    ctx.commands.append(server_command)
    ctx.cwds.append(str(runtime.REPO_ROOT))
    ctx.exits.append(None)
    try:
        if ctx.scenario_id == "native-battle-pack-push":
            from .battle_pack_fixture import BattlePackServer
            pack_server = BattlePackServer(runtime.sibling_root("client") / "assets/battle_video", artifact)
            with config.open("a") as output:
                output.write(f'\n[resource_pack]\nurl = {json.dumps(pack_server.url)}\n'
                             f'sha1 = {json.dumps(pack_server.sha1)}\nrequired = false\n')
        (artifact / "lifecycle-progress.json").write_text(json.dumps({"phase": "server_start", "timeout_seconds": timeout, "started_unix": time.time()}) + "\n")
        log = (artifact / "server.log").open("wb")
        ctx.logs.append(str(artifact / "server.log"))
        with binary.open("rb") as server_executable:
            server_hash = hashlib.file_digest(server_executable, "sha256").hexdigest()
        ctx.client_evidence.update(server_binary_path=str(binary), server_binary_sha256=server_hash)
        server_env = None
        if ctx.scenario_id == "native-village-baby-water":
            server_env = {**os.environ, "RUST_LOG": "info,chunk_residency=debug"}
        server = runtime.start_server(server_command, cwd=runtime.REPO_ROOT, env=server_env,
                                      stdin=server_stdin, stdout=log, stderr=subprocess.STDOUT,
                                      start_new_session=True)
        runtime.wait_port(port, timeout, server, log_path=artifact / "server.log")
        client_port = port
        (artifact / "lifecycle-progress.json").write_text(json.dumps({"phase": "proxy_start", "timeout_seconds": 8, "started_unix": time.time()}) + "\n")
        if ctx.scenario_id == "native-unloaded-eye":
            from .unloaded_eye import UnloadedEyeProxy, execute as unloaded_eye_script

            proxy = UnloadedEyeProxy(port, artifact)
            client_port = proxy.start()
            script = unloaded_eye_script
        elif ctx.scenario_id == "native-zombie-horse-inventory":
            from . import light_wire, zombie_horse_saddle

            registry = json.loads((runtime.REPO_ROOT / "data/vanilla/reports/packets.json").read_text())
            packet_id = registry["play"]["serverbound"]["minecraft:interact"]["protocol_id"]
            proxy = light_wire.LightWireProxy(
                port, artifact, client_packet_observer=partial(zombie_horse_saddle.inventory_interaction, packet_id),
                decode_light=False)
            client_port = int(proxy.address.rsplit(":", 1)[1])
            script = partial(zombie_horse_saddle.execute_inventory, proxy=proxy)
        elif ctx.scenario_id == "native-potion-impact":
            from . import light_wire, potion_impact_wire
            packet_report = json.loads((runtime.REPO_ROOT / "data/vanilla/reports/packets.json").read_text())
            packet_id = packet_report["play"]["clientbound"]["minecraft:level_event"]["protocol_id"]
            proxy = light_wire.LightWireProxy(
                port, artifact,
                lambda _wire, phase, incoming, payload: potion_impact_wire.observe(
                    potion_events, packet_id, phase, incoming, payload),
                decode_light=False)
            client_port = int(proxy.address.rsplit(":", 1)[1])
        elif ctx.scenario_id == "native-entity-relative-trajectory":
            from . import light_wire, relative_trajectory_wire

            witness = relative_trajectory_wire.TrajectoryWire(
                runtime.REPO_ROOT / "data/vanilla/reports/packets.json")
            proxy = light_wire.LightWireProxy(port, artifact, witness.observe, decode_light=False)
            proxy.trajectory_wire = witness
            client_port = int(proxy.address.rsplit(":", 1)[1])
        elif ctx.scenario_id in ("native-mining-observer", "native-mining-observer-clear"):
            from . import light_wire, mining_observer

            mining_wire = mining_observer.MiningWire()
            proxy = light_wire.LightWireProxy(port, artifact, mining_wire.observe, decode_light=False)
            client_port = int(proxy.address.rsplit(":", 1)[1])
            script = partial(mining_observer.execute, port=port, wire=mining_wire,
                             miss_clear=ctx.scenario_id == "native-mining-observer")
        elif ctx.scenario_id == "native-battle-pack-push":
            from . import light_wire
            from .native_promotion_custody import PackWireReceipt
            pack_receipt = PackWireReceipt(runtime.REPO_ROOT / "data/vanilla/reports/packets.json", artifact)
            proxy = light_wire.LightWireProxy(port, artifact, pack_receipt.server_packet,
                                               pack_receipt.client_packet, decode_light=False)
            client_port = int(proxy.address.rsplit(":", 1)[1])
        elif ctx.scenario_id in ("java-nether-bridge", "java-hidden-pursuit", "java-rain-roof",
                                "java-closed-doors-night"):
            if ctx.scenario_id == "java-nether-bridge":
                from . import java_nether_bridge as scene
            elif ctx.scenario_id == "java-hidden-pursuit":
                from . import java_hidden_pursuit as scene
            elif ctx.scenario_id == "java-closed-doors-night":
                from . import java_closed_doors_night as scene
            else:
                from . import java_rain_roof as scene

            proxy = scene.start_proxy(port, artifact)
            client_port = int(proxy.address.rsplit(":", 1)[1])
            script = scene.execute
        elif forwarder:
            from .velocity_forwarder import ForwardingProxy

            proxy = ForwardingProxy(
                port,
                forwarder["secret"],
                {"address": "127.0.0.1", **forwarder["profile"]},
            )
            client_port = proxy.start()
            ctx.client_evidence["forwarder_profile"] = forwarder["profile"]["name"]
        elif client_latency_ms or any(step.get("server_eof") is True for step in scenario["steps"]):
            proxy = LatencyProxy(port, client_latency_ms)
            client_port = proxy.start()
        weston, display, _ = runtime.start_weston(artifact, tuple(settings.get("screen_size", WINDOW)))
        ctx.logs.append(str(artifact / "weston.log"))
        old_xdg = os.environ.get("XDG_DATA_HOME")
        old_packs = os.environ.get("KRASNOKAMEN_CLIENT_RESOURCE_PACKS")
        old_language = os.environ.get("KRASNOKAMEN_CLIENT_LANGUAGE")
        client_env = scenario.get("client_env") or {}
        old_scene_env = {key: os.environ.get(key) for key in client_env}
        try:
            os.environ["XDG_DATA_HOME"] = str(xdg)
            for key, value in client_env.items():
                os.environ[key] = value
            if ctx.scenario_id == "native-battle-pack-push":
                os.environ.pop("KRASNOKAMEN_CLIENT_RESOURCE_PACKS", None)
            if ctx.client != "java" and "language" in settings:
                os.environ["KRASNOKAMEN_CLIENT_LANGUAGE"] = settings["language"]
            if ctx.scenario_id in ("native-player-head", "native-placed-head"):
                pack = player_head_skin_pack(artifact)
                os.environ["KRASNOKAMEN_CLIENT_RESOURCE_PACKS"] = os.pathsep.join(
                    [old_packs, str(pack)] if old_packs else [str(pack)])
                ctx.client_evidence["head_skin_pack"] = str(pack)
            if ctx.client == "java":
                client, client_log, mcp = start_java(
                    ctx, artifact, f"127.0.0.1:{client_port}", username, timeout, display,
                    base.get("render_distance", 12), base["fov"], plain=scenario.get("java_plain", False),
                    gui_scale=settings.get("gui_scale", NATIVE_GUI_SCALE), language=settings.get("language", "en_us"),
                    screen_size=tuple(settings.get("screen_size", WINDOW)),
                    hide_chat=scenario.get("java_hide_chat", False))
            else:
                client, client_log, mcp = native_client.start(ctx, native_client.resolve_binary(ctx), f"127.0.0.1:{client_port}", username, timeout, display=display, settings=settings_path)
        finally:
            for key, old in (("XDG_DATA_HOME", old_xdg),
                             ("KRASNOKAMEN_CLIENT_RESOURCE_PACKS", old_packs),
                             ("KRASNOKAMEN_CLIENT_LANGUAGE", old_language),
                             *((key, value) for key, value in old_scene_env.items())):
                if old is None:
                    os.environ.pop(key, None)
                else:
                    os.environ[key] = old
        mcp.request_timeout_seconds = min(timeout + 10, 130.0)
        mcp.scene_address = f"127.0.0.1:{client_port}"
        mcp.scene_window_size = tuple(settings.get("screen_size", WINDOW))
        mcp.scene_proxy = proxy
        (artifact / "lifecycle-progress.json").write_text(json.dumps({"phase": "scenario", "timeout_seconds": timeout, "started_unix": time.time()}) + "\n")
        probe_id = ctx.scenario_id if ctx.scenario_id in (
            "native-unloaded-eye", "native-gait-spider", "java-gait-sidecar",
            "java-matrix-console-fence") else "scene-shot"
        with ProbeSteps(mcp, artifact / "scene-shot", timeout, probe_id) as probe:
            wait_play(probe)
            if ctx.client == "java":
                window_id = find_java_window(display)
                if window_id is None:
                    raise RuntimeError(f"Java client opened no window on the harness Weston {display}; refusing to run")
                ctx.client_evidence["window_focus"] = mcp.p4_window = {"display": display, "window_id": window_id}
                _qa.resize_window(mcp.p4_window, mcp.scene_window_size)
                probe.call("minecraft_wait_ticks", {"ticks": 10})
            else:
                from . import native_focus
                ctx.client_evidence["window_focus"] = mcp.p4_window = native_focus.acquire(display, client.pid, probe.remaining())
            before = probe.observe()
            probe.call("minecraft_wait_for_state_change", {
                "observed_version": before["state_version"], "timeout_seconds": probe.remaining(),
            })
            shots = script(probe, artifact, scenario["steps"], ctx.client)
            if ctx.scenario_id == "native-village-received-seat":
                from .resident_seat import check_resident_seat
                check_resident_seat(probe, artifact)
            if ctx.scenario_id == "native-potion-impact":
                if proxy.errors:
                    raise RuntimeError(f"potion wire observer failed: {proxy.errors}")
                events = proxy.query(lambda _wire: list(potion_events))
                probe.report["potion_impact_wire"] = events
                probe.check("potion_impact_event_received", any(event["event"] == 2002 for event in events))
                check_potion_impact(probe, artifact)
            if ctx.scenario_id == "native-battle-pack-push":
                if proxy.errors:
                    raise RuntimeError(f"battle pack wire observer failed: {proxy.errors}")
                probe.report["battle_pack_wire"] = proxy.query(lambda _wire: pack_receipt.receipt())
                probe.report["battle_pack_http_requests"] = list(pack_server.requests)
                check_battle_pack_push(probe, artifact)
            if ctx.scenario_id == "java-matrix-system-chat":
                from .java_system_chat import check
                check(probe, artifact)
            elif ctx.scenario_id == "java-matrix-console-fence":
                from .java_console_fence import check
                check(probe, server, artifact / "server.log")
            elif ctx.scenario_id == "native-crowd-stream":
                check_crowd_stream(probe, artifact)
            elif ctx.scenario_id == "native-263-entity-rigs":
                check_263_entity_rigs(probe, artifact)
            elif ctx.scenario_id == "native-shelf-clock":
                check_shelf_clock(probe, artifact)
            elif ctx.scenario_id == "native-elytra":
                check_elytra(probe, artifact)
            elif ctx.scenario_id == "issue1-02-held-tool":
                check_held_tool_rest(probe, artifact)
            elif ctx.scenario_id == "native-toast":
                check_toasts(probe, artifact)
            elif ctx.scenario_id == "native-entity-visuals":
                check_entity_visuals(probe, artifact)
            elif ctx.scenario_id == "native-item-bars":
                check_item_bars(probe, artifact)
            elif ctx.scenario_id == "native-shield-gui":
                check_shield_gui(probe, artifact)
            elif ctx.scenario_id == "native-pane-gui":
                check_pane_gui(probe, artifact)
            elif ctx.scenario_id == "native-entity-camel-husk":
                check_entity_camel_husk(probe, artifact)
            elif ctx.scenario_id == "native-rig-parity":
                check_rig_parity(probe, artifact)
            elif ctx.scenario_id == "native-rig-guardian":
                check_rig_guardian(probe, artifact)
            elif ctx.scenario_id == "native-rig-allay":
                check_rig_allay(probe, artifact)
            elif ctx.scenario_id == "native-rig-hoglin":
                check_rig_hoglin(probe, artifact)
            elif ctx.scenario_id == "native-rig-strider":
                check_rig_strider(probe, artifact)
            elif ctx.scenario_id == "native-rig-fauna":
                check_rig_fauna(probe, artifact)
            elif ctx.scenario_id == "native-rig-horses":
                check_rig_horses(probe, artifact)
            elif ctx.scenario_id == "native-entity-fire":
                check_entity_fire(probe, artifact)
            elif ctx.scenario_id == "native-entity-tnt":
                check_entity_tnt(probe, artifact)
            elif ctx.scenario_id == "native-entity-falling-block":
                check_entity_falling_block(probe, artifact)
            elif ctx.scenario_id == "native-entity-lightning":
                check_entity_lightning(probe, artifact)
            elif ctx.scenario_id == "native-baby-armor":
                check_baby_armor(probe, artifact)
            elif ctx.scenario_id == "native-baby-armor-shells":
                check_baby_armor_shells(probe, artifact)
            elif ctx.scenario_id == "native-cminor-chick":
                check_cminor_chicken(probe, artifact)
            elif ctx.scenario_id == "native-zombie-limb-uv":
                check_zombie_limb_uv(probe, artifact)
            elif ctx.scenario_id == "native-giant-limb-uv":
                check_giant_limb_uv(probe, artifact)
            elif ctx.scenario_id == "native-cminor-cows":
                check_cminor_cows(probe, artifact)
            elif ctx.scenario_id == "native-cminor-nautilus":
                check_cminor_nautilus(probe, artifact)
            elif ctx.scenario_id == "native-cminor-holy-chest":
                check_cminor_holy_chest(probe, artifact)
            elif ctx.scenario_id == "native-entity-bogged":
                check_entity_bogged(probe, artifact)
            elif ctx.scenario_id == "native-entity-stray":
                check_entity_stray(probe, artifact)
            elif ctx.scenario_id == "native-wither-skull":
                check_wither_skull_selection(probe, artifact)
            elif ctx.scenario_id == "native-pufferfish":
                check_pufferfish_uv(probe, artifact)
            elif ctx.scenario_id == "native-item-pose":
                check_item_pose(probe, artifact)
            elif ctx.scenario_id == "native-shade-override":
                check_shade_override(probe, artifact)
            elif ctx.scenario_id == "native-decorated-pot":
                check_decorated_pot(probe, artifact)
            elif ctx.scenario_id == "native-decorated-pot-neck":
                check_decorated_pot_neck(probe, artifact)
            elif ctx.scenario_id == "native-pig-saddle":
                check_pig_saddle(probe, artifact)
            elif ctx.scenario_id == "native-pig-silhouette":
                check_pig_silhouette(probe, artifact)
            elif ctx.scenario_id == "native-shulker-box-uv":
                check_shulker_box_uv(probe, artifact)
            elif ctx.scenario_id == "native-double-chest-lid":
                check_double_chest_lid(probe, artifact)
            elif ctx.scenario_id == "native-bed-shipped-assets":
                check_bed_shipped_assets(probe, artifact)
            elif ctx.scenario_id == "native-slime-face-geometry":
                check_slime_face_geometry(probe, artifact)
            elif ctx.scenario_id == "native-magma-eye-geometry":
                check_magma_eye_geometry(probe, artifact)
            elif ctx.scenario_id == "native-bell-wall-uv":
                check_bell_wall_uv(probe, artifact)
            elif ctx.scenario_id == "native-banner-height":
                check_banner_height(probe, artifact)
            elif ctx.scenario_id == "native-use-pose":
                check_use_pose(probe, artifact)
            elif ctx.scenario_id == "native-crossbow-pose":
                check_crossbow_pose(probe, artifact)
            elif ctx.scenario_id == "native-structure-box":
                check_structure_box(probe, artifact)
            elif ctx.scenario_id == "native-test-instance-box":
                from .test_instance_scene_checks import check_test_instance_box

                check_test_instance_box(probe, artifact)
            elif ctx.scenario_id == "native-worn-head":
                check_worn_head(probe, artifact)
            elif ctx.scenario_id == "native-element-emission":
                check_element_emission(probe, artifact)
            elif ctx.scenario_id == "native-player-head":
                check_player_head(probe, artifact)
            elif ctx.scenario_id == "native-player-head-registry":
                check_player_head_registry(probe, artifact)
            elif ctx.scenario_id == "native-player-head-unlisted":
                check_player_head_unlisted(probe, artifact)
            elif ctx.scenario_id == "native-placed-head":
                check_placed_head(probe, artifact)
            elif ctx.scenario_id == "native-placed-head-listed":
                check_placed_head_listed(probe, artifact)
            elif ctx.scenario_id == "native-player-head-item-listed":
                check_player_head_item_listed(probe, artifact)
            elif ctx.scenario_id == "native-cape":
                check_cape(probe, artifact)
            elif ctx.scenario_id == "native-dynamic-context":
                check_dynamic_context(probe, artifact)
            elif ctx.scenario_id == "native-gait-spider":
                check_gait_spider(probe, artifact)
            elif ctx.scenario_id == "native-entity-relative-trajectory":
                check_entity_relative_trajectory(probe, artifact)
            elif ctx.scenario_id == "native-mob-yaw-knockback":
                from .rotation_scene_checks import check_mob_yaw_knockback

                check_mob_yaw_knockback(probe, artifact)
            elif ctx.scenario_id == "native-battle-held-slot-reversal":
                from .rotation_scene_checks import check_held_slot_reversal

                check_held_slot_reversal(probe, artifact)
        result = {"screenshots": shots, "scenario": probe.report, "seed": seed, "settings": settings, "client_latency_ms": client_latency_ms}
    except Exception as error:
        # Keep the scenario's own report for the failure receipt: `assertions` says whether an
        # assertion failed, which a promotion control must tell apart from a timeout or a crash.
        if probe is not None:
            ctx.failure_scenario = {"scenario": dict(probe.report), "error": str(error)}
        raise
    finally:
        (artifact / "lifecycle-progress.json").write_text(json.dumps({"phase": "teardown", "started_unix": time.time()}) + "\n")
        (artifact / "teardown-progress.json").write_text(json.dumps({"component": "mcp", "timeout_seconds": getattr(mcp, "request_timeout_seconds", 0), "started_unix": time.time()}) + "\n")
        if mcp is not None:
            mcp.close()
        (artifact / "teardown-progress.json").write_text(json.dumps({"component": "client", "timeout_seconds": 13, "started_unix": time.time()}) + "\n")
        runtime.stop_process(client)
        if client is not None:
            ctx.exits[ctx.client_evidence["command_index"]] = client.returncode
        if client_log is not None:
            client_log.close()
        (artifact / "teardown-progress.json").write_text(json.dumps({"component": "proxy", "timeout_seconds": 8, "started_unix": time.time()}) + "\n")
        if proxy is not None:
            proxy.close()
        if pack_server is not None:
            pack_server.close()
        (artifact / "teardown-progress.json").write_text(json.dumps({"component": "server", "timeout_seconds": 13, "started_unix": time.time()}) + "\n")
        runtime.stop_process(server, interrupt=True)
        if server is not None:
            ctx.exits[server_index] = server.returncode
        if console_fd is not None:
            os.close(console_fd)
        (artifact / "teardown-progress.json").write_text(json.dumps({"component": "display", "timeout_seconds": 13, "started_unix": time.time()}) + "\n")
        runtime.stop_process(weston)
        if log is not None:
            log.close()
    if ctx.client == "java":
        check_java_render_distance(artifact / "game" / "options.txt", base.get("render_distance", 12))
    return result
