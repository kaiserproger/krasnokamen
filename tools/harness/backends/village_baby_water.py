"""Server-residency and frozen-restart witnesses for the baby villager pond scene."""
from __future__ import annotations

from dataclasses import replace
import json
import math
from pathlib import Path
import re
from statistics import median
import subprocess

from .. import runtime
from . import native_client, scene_shot_scenario
from .probe_steps import ProbeSteps
from .scene_shot_execute import execute

OVERWORLD = "minecraft:overworld"
VILLAGER = "minecraft:villager"
POND_FLOOR = (1012, 200, 1002)
POND_UPPER = (1012, 201, 1002)
SUBMERGED = (1012.5, 200.0, 1002.5)
BANK_CAMERA = [1013.5, 204, 1008.5, 180, 28]
RELOAD_CAMERA = [1012.5, 200, 1005.5, 180, 21]
RESIDENCY_EVENT = re.compile(
    r"\bDEBUG chunk_residency: chunk (admitted|evicted) dimension=(\d+) "
    r'chunk_x=(-?\d+) chunk_z=(-?\d+) tick=(\d+)$'
)


def _position(row):
    return [row[axis] for axis in "xyz"]


def _at(position, expected):
    return (isinstance(position, (tuple, list)) and len(position) == 3
            and all(abs(a - b) <= 0.01 for a, b in zip(position, expected)))


def _subject(artifact):
    # This snapshot is the original route assertion, not a newly summoned witness.
    return json.loads((artifact / "same_baby_remains_on_dry_bank.json").read_text())["matched"]


def _alive_baby(row):
    health = row.get("health")
    return (row.get("entity_type") == VILLAGER and row.get("received_baby") is True
            and health is not None and health > 0)


def _sample(probe, uuid):
    sample = probe.call("minecraft_list_entities", {"radius": 32, "limit": 128})
    probe.check("complete_baby_sample", sample.get("truncated") is False
                and type(sample.get("game_time")) is int)
    rows = [row for row in sample["entities"] if row.get("entity_uuid") == uuid]
    return {"game_time": sample["game_time"], "entity": rows[0] if len(rows) == 1 else None}


def _wait_for_baby(probe, uuid, label, predicate=lambda _: True, timeout=30):
    def ready(_):
        nonlocal sample
        sample = _sample(probe, uuid)
        return bool(sample["entity"] and _alive_baby(sample["entity"]) and predicate(sample))

    sample = None
    probe.wait(ready, label, timeout_seconds=timeout)
    return sample


def _residency_event(text, expected, chunk, after_tick):
    for line in text.splitlines():
        if match := RESIDENCY_EVENT.search(line):
            kind, dimension, x, z, tick = match.groups()
            # ChunkSource uses native dimension IDs; 0 is the Overworld.
            if ((kind, int(dimension), int(x), int(z)) == (expected, 0, *chunk)
                    and int(tick) > after_tick):
                return {"tick": int(tick), "line": line}
    return None


def _wait_residency(probe, log, offset, expected, chunk, label, after_tick=-1):
    def arrived():
        with log.open("rb") as source:
            source.seek(offset)
            # A live append is not evidence until the line is complete.
            text = source.read().decode(errors="replace").rpartition("\n")[0]
        event = _residency_event(text, expected, chunk, after_tick)
        return event is not None, event

    try:
        event = runtime.wait_for_path_condition(log, probe.remaining(limit=30), arrived)
    except TimeoutError:
        probe.check(label, False)
        raise
    probe.check(label, True)
    return event


def residency(probe: ProbeSteps, artifact: Path, steps: list[dict], client: str) -> list[str]:
    shots = execute(probe, artifact, steps, client)
    subjects = _subject(artifact)
    probe.check("one_bank_baby_for_residency", len(subjects) == 1 and _alive_baby(subjects[0]))
    subject, = subjects
    uuid = subject["entity_uuid"]
    chunk = (math.floor(subject["x"]) // 16, math.floor(subject["z"]) // 16)
    log = artifact / "server.log"
    events = {"uuid": uuid, "chunk": chunk, "client_generation_before_departure": subject["generation"],
              "log": str(log)}
    probe.report["chunk_residency"] = events
    events["initial"] = _wait_residency(probe, log, 0, "admitted", chunk, "server_chunk_initially_admitted")

    departure = log.stat().st_size
    execute(probe, artifact, [{"tp": [0.5, 180, 0.5, 0, 0]},
                              {"cmd": "save-all flush"}, {"wait_chat": "Saved the game"}], client)
    # The post-departure checkpoint releases dirty pins; a client unload alone never passes.
    events["departure_offset"] = departure
    events["eviction"] = _wait_residency(probe, log, departure, "evicted", chunk,
                                         "server_chunk_evicted_after_departure", events["initial"]["tick"])
    returned = log.stat().st_size
    execute(probe, artifact, [{"tp": BANK_CAMERA}], client)
    events["return_offset"] = returned
    events["readmission"] = _wait_residency(probe, log, returned, "admitted", chunk,
                                            "server_chunk_readmitted_after_return", events["eviction"]["tick"])
    events["returned_baby"] = _wait_for_baby(
        probe, uuid, "same_baby_received_after_readmission",
        lambda sample: sample["entity"]["generation"] > subject["generation"],
    )
    row = events["returned_baby"]["entity"]
    probe.check("same_baby_on_bank_after_readmission", 1014 <= row["x"] < 1021
                and abs(row["y"] - 200) <= 0.1 and 1002 <= row["z"] < 1003)
    return shots + [native_client.capture(probe.client, artifact, "baby-after-chunk-return")["retained_path"]]


def _place_before_stop(probe, artifact, steps, client):
    shots = execute(probe, artifact, steps, client)
    subjects = _subject(artifact)
    probe.check("one_bank_baby_for_reload", len(subjects) == 1 and _alive_baby(subjects[0]))
    uuid = subjects[0]["entity_uuid"]
    execute(probe, artifact, [{"cmd": "tick freeze"}, {"wait_chat": "The game is frozen"},
                              {"cmd": "time set 6000"},
                              {"cmd": f"tp {uuid} {' '.join(map(str, SUBMERGED))}"},
                              {"cmd": "say baby_reload_placement_processed"},
                              {"wait_chat": "baby_reload_placement_processed"}], client)
    before = _wait_for_baby(probe, uuid, "same_baby_received_before_stop")
    probe.report["baby_before_stop"] = before
    return shots


def _submerged_checkpoint(receipt, uuid):
    rows = receipt.get("selected_entities", [])
    if (receipt.get("status") != "PASS" or receipt.get("read_only") is not True
            or receipt.get("source_unchanged") is not True or type(receipt.get("checkpoint_tick")) is not int
            or len(rows) != 1):
        return False
    baby = rows[0]
    water = {(cell["x"], cell["y"], cell["z"]) for cell in receipt["blocks"]
             if cell.get("dimension") == OVERWORLD and cell.get("block") == "minecraft:water"}
    return (baby.get("uuid") == uuid and baby.get("dimension") == OVERWORLD
            and baby.get("entity_type") == VILLAGER and baby.get("alive") is True
            and baby.get("health", 0) > 0 and type(baby.get("villager_age")) is int
            and baby["villager_age"] < 0 and _at(baby.get("position"), SUBMERGED)
            and water == {POND_FLOOR, POND_UPPER})


def _stopped_probe(ctx, source):
    path = ctx.artifact_dir / "stopped-world-probe.json"
    command = [ctx.client_evidence["server_binary_path"], "--config", str(source / "scene-shot.toml"),
               "world", "probe", "--source", str(source / "world"), "--receipt", str(path),
               "--entity", ctx.client_evidence["baby_reload_uuid"]]
    for cell in (POND_FLOOR, POND_UPPER):
        command += ["--block", ",".join(map(str, cell))]
    ctx.commands.append(command)
    ctx.cwds.append(str(runtime.REPO_ROOT))
    log = ctx.artifact_dir / "stopped-world-probe.log"
    ctx.logs.append(str(log))
    ctx.exits.append(None)
    with log.open("wb") as output:
        result = subprocess.run(command, cwd=runtime.REPO_ROOT, stdout=output,
                                stderr=subprocess.STDOUT, timeout=120, check=False)
    ctx.exits[-1] = result.returncode
    if result.returncode != 0:
        raise RuntimeError(f"stopped baby world probe failed ({result.returncode}); see {log}")
    return path, json.loads(path.read_text())


def _drawn_baby(frame, baby, position):
    pose = [row for row in frame["gait_frame"] if row.get("entity_uuid") == baby["entity_uuid"]]
    meshes = frame["entity_extraction"]["entities"]
    return (len(pose) == 1 and pose[0].get("entity_type") == VILLAGER
            and _at(pose[0].get("position"), position)
            and any(row.get("entity_id") == baby["entity_id"] and row.get("entity_type") == VILLAGER
                    and row.get("rig") == "minecraft:villager_baby#main" for row in meshes)
            and frame["entity_geometry"]["gpu_completed_indices"] > 0)


def _baby_pixel_contrast(path):
    from PIL import Image

    with Image.open(path) as png:
        if png.size != (1280, 720):
            raise RuntimeError(f"expected a 1280x720 reload frame: {path}")
        image = png.convert("RGB")
        # Fixed camera: the skin behind the glass is less blue-green than
        # water on either side. Stay above the crosshair and glass frame.
        def green_minus_red(box):
            return median(green - red for red, green, _ in image.crop(box).getdata())

        head = green_minus_red((620, 304, 661, 329))
        left = green_minus_red((545, 304, 583, 329))
        right = green_minus_red((690, 304, 710, 329))
    return min(left, right) - head


def _capture_reload(probe, artifact, steps, client, saved, game_time):
    uuid, position = saved["uuid"], saved["position"]
    execute(probe, artifact, steps, client)
    loaded = _wait_for_baby(probe, uuid, "stopped_baby_received_at_saved_position",
                            lambda sample: _at(_position(sample["entity"]), position)
                            and sample["entity"].get("cached_rig_status") == "resolved")
    frame = native_client.capture(probe.client, artifact, "baby-submerged-on-frozen-reload")
    after = _sample(probe, uuid)
    probe.report["frozen_reload"] = {"before_frame": loaded, "after_frame": after,
                                     "frame": frame["retained_path"], "before_stop_game_time": game_time}
    probe.check("saved_simulation_time_held_through_frame", game_time == loaded["game_time"] == after["game_time"])
    probe.check("saved_baby_still_submerged_after_frame", after["entity"] is not None
                and _alive_baby(after["entity"]) and _at(_position(after["entity"]), position))
    probe.check("saved_baby_drawn_submerged_on_reload", _drawn_baby(frame, loaded["entity"], position))
    contrast = _baby_pixel_contrast(frame["retained_path"])
    probe.report["frozen_reload"]["head_water_contrast"] = contrast
    probe.check("saved_baby_pixels_visible_through_water", contrast >= 6)
    probe.fixture("tick unfreeze")
    probe.report["after_unfreeze"] = _wait_for_baby(
        probe, uuid, "same_baby_survives_400_simulation_ticks_after_reload",
        lambda sample: sample["game_time"] >= game_time + 400, timeout=60,
    )
    return [frame["retained_path"]]


def reload(ctx, scenario):
    root = ctx.artifact_dir

    def phase(name, steps, script, *, start_frozen=False, **fixture):
        artifact = root / name
        artifact.mkdir()
        child = replace(ctx, artifact_dir=artifact, scenario_id=None)
        server_index = len(ctx.commands)
        try:
            result = scene_shot_scenario.run(child, {**scenario, **fixture, "steps": steps}, script,
                                             start_frozen=start_frozen)
        except Exception:
            ctx.failure_scenario = child.failure_scenario
            raise
        if ctx.exits[server_index] != 0:
            raise RuntimeError(f"{name} server did not stop cleanly: exit {ctx.exits[server_index]}")
        return result

    prepared = phase("prepare", scenario["steps"], _place_before_stop)
    before = prepared["scenario"]["baby_before_stop"]
    uuid = before["entity"]["entity_uuid"]
    ctx.client_evidence["baby_reload_uuid"] = uuid
    path, receipt = _stopped_probe(ctx, root / "prepare")
    with ProbeSteps(None, root / "offline", 1, "baby-water-stopped-world") as probe:
        probe.report["world_probe"] = str(path)
        try:
            probe.check("same_live_baby_persisted_in_two_water_cells", _submerged_checkpoint(receipt, uuid))
        except RuntimeError as error:
            ctx.failure_scenario = {"scenario": probe.report, "error": str(error)}
            raise

    snapshot = receipt["selected_entities"][0]
    steps = [{"tp": RELOAD_CAMERA}]
    for name, cell in (("reload_pond_floor", POND_FLOOR), ("reload_pond_upper", POND_UPPER)):
        steps.append({"assert_block": {"name": name, "args": dict(zip("xyz", cell)),
                                       "expect": "minecraft:water"}})

    def reload_script(probe, artifact, steps, client):
        return _capture_reload(probe, artifact, steps, client, snapshot, before["game_time"])

    reopened = phase("reload", steps, reload_script, start_frozen=True, world=str(root / "prepare/world"))
    return {**reopened, "prepare": prepared, "stopped_world_probe": str(path)}
