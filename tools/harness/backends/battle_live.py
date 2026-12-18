"""Battle-live gate: one small staged battle with a live holder and a bound spectator.

Rows (docs/bugs/rows):
- BATTLE-LIVE-RESPAWN-FAR-FROM-FIGHT: a respawned front-rank player must land in a file of his
  line that is in contact (nearest where he fell), not at his side's centre file far from the fight.
- BATTLE-LIVE-SPECTATOR-LEFT-BEHIND: after death the spectator follows the revived holder on
  the original connection. Rejoining as the same named holder additionally proves replacement IDs.

The run is one staged battle through ``tools/battle/run-battle.py`` (the runner owns the server, the
world and the recorder; the harness owns the two real Horizon clients and the console fifo). It is
deliberately small: field-1k with 200 a side. The respawn scene removes the holder's original
line and isolates one point of contact in another line. The spectator scene uses ordinary contact.
Both drive the holder's own client respawn and read the two clients' received state.

Missing setup or an unmeasured camera never counts as proof of a stranded spectator.
"""
from __future__ import annotations

import json
import re
import subprocess
import sys
import time
from math import dist
from pathlib import Path
from typing import Any

from .. import runtime, wal_frame
from ..profiles import ProfileContext
from ..runtime import REPO_ROOT
from . import battle_fixture, battle_recovery

HOLDER, VIEWER = battle_recovery.HOLDER, battle_recovery.VIEWER
PER_SIDE = 200
# The staged archers are 120 blocks behind the field's centre, so the
# eight-chunk view can exclude an entire rear regiment.
# Establish full-field visibility; the runner still requires every staged UUID.
VIEW_DISTANCE = 12
PRE_STAGE_TICKS = 120
BATTLE_TICKS_BOUND = 1200
FALL_TOLERANCE_BLOCKS = 40.0
# The row's symptom is being placed far from the fight. Measured with the same scene and pin pair:
# the fix places him 11.17 blocks from the nearest enemy file (client position vs the server image),
# the pre-fix control 30.17, and trial-7's symptom was ~230. 20 blocks sits between the two with
# ~9 and ~10 blocks of margin and leaves the 230-block jump far outside.
ENEMY_REACH_BLOCKS = 20.0
# PovRed is staged on the red side (`--live-player PovRed:red`).
HOLDER_SIDE = 1
CAMERA_FOLLOW_BLOCKS = 8.0
CAMERA_TEST_MOVE_BLOCKS = 24.0
CAMERA_RESPAWN = "spectator_camera_followed_the_respawn"
CAMERA_REJOIN = "spectator_camera_followed_the_reconnect"
RESPAWN_MARKERS = (
    re.compile(rf"Battle live respawned: {HOLDER} .*?at=(-?[\d.]+),(-?[\d.]+),(-?[\d.]+)"),
)
CONTACT_TRUE = re.compile(r"contact=true")
RESPAWN_SCENE = "battle-live-respawn-line-contact"


def scenario_ids() -> tuple[str, ...]:
    return (RESPAWN_SCENE, "battle-live-spectator-follows-respawn")


def check(report: dict[str, Any], name: str, condition: bool, detail: Any = None) -> None:
    report["assertions"][name] = bool(condition)
    if detail is not None:
        report.setdefault("observations", {})[name] = detail


def judge(report: dict[str, Any]) -> None:
    """Set `passed` and fail the step: a profile's own report is not evidence by itself."""
    report["passed"] = bool(report["assertions"]) and all(report["assertions"].values()) \
        and not report.get("incomplete")
    if not report["passed"]:
        failed = [name for name, ok in report["assertions"].items() if not ok]
        # A *measured* respawn witness gets the singular form the ledger's proving_assertions
        # parser reads. An incomplete report, or one with no numeric enemy distance, never takes
        # this path: it must stay an unrunnable checklist, not a red control.
        witness = report.get("observations", {}).get("respawn_enemy_witness") or {}
        if (not report.get("incomplete") and "holder_sees_an_enemy_after_respawn" in failed
                and report["assertions"].get("holder_back_in_play_after_respawn")
                and isinstance(witness.get("min_enemy_distance"), (int, float))):
            raise RuntimeError("battle-live-respawn-line-contact assertion failed: "
                               f"holder_sees_an_enemy_after_respawn: {witness}")
        samples = report.get("observations", {}).get(CAMERA_RESPAWN, {})
        camera = samples.get("displaced", {})
        if (not report.get("incomplete") and CAMERA_RESPAWN in failed
                and set(failed) <= {CAMERA_RESPAWN, CAMERA_REJOIN}
                and samples.get("respawn", {}).get("camera") is None
                and camera.get("camera") is None
                and camera.get("gap") is not None and camera["gap"] > CAMERA_FOLLOW_BLOCKS
                and camera.get("distance_from_death") is not None
                and camera["distance_from_death"] <= CAMERA_FOLLOW_BLOCKS):
            raise RuntimeError(f"{report['scenario']} assertion failed: {CAMERA_RESPAWN}: {camera}")
        raise RuntimeError(f"battle-live assertions failed: {failed or 'incomplete checklist'}")


def _parse_at(line: str) -> list[float] | None:
    for pattern in RESPAWN_MARKERS:
        found = pattern.search(line)
        if found:
            return [float(value) for value in found.groups()]
    return None


def _fallback_cut(observer: battle_fixture.PublishedBattle) -> dict[str, Any]:
    """A fresh opening with the old centre far from a single surviving contact file."""
    battle = observer.image["battle"]
    hold = next(h for h in battle["live"]["holds"] if h["name"] == HOLDER)
    formation = battle["formation"]
    members, regiments = formation["members"], formation["regiments"]
    own = hold["regiment"]
    # Teleport the outer file of the other red foot line to a blue melee
    # opponent. Keep that enemy at its authored position for the WAL witness.
    other = next(i for i, r in enumerate(regiments)
                 if i != own and r["spec"]["faction"] == HOLDER_SIDE
                 and r["spec"]["frontage"] == 1.0 and r["spec"]["order"] != "Hold")
    blue = next(i for i, r in enumerate(regiments)
                if r["spec"]["faction"] != HOLDER_SIDE
                and r["spec"]["frontage"] == 1.0 and r["spec"]["order"] != "Hold")
    erase = [m["id"] for m in members if m["regiment"] == own]
    edge = max((m for m in members if m["regiment"] == other and m["rank"] == 0),
               key=lambda m: abs(m["anchor"][0] - regiments[own]["spec"]["origin"][0]))
    enemy = min((m for m in members if m["regiment"] == blue and m["rank"] == 0),
                key=lambda m: abs(m["anchor"][0] - regiments[blue]["spec"]["origin"][0]))
    if not erase or any(not observer.entities[i]["alive"] for i in erase):
        raise battle_recovery.Incomplete("fallback fixture requires an intact original line")
    x, y, z = observer.entities[enemy["id"]]["pos"]
    return {"remove": erase, "contact_member": edge["id"], "contact_enemy": enemy["id"],
            "own_regiment": regiments[own]["spec"]["id"],
            "contact_regiment": regiments[other]["spec"]["id"], "contact_file": edge["file"],
            # This fixture's spear has a 1.0–2.25 block mob reach.
            "contact_at": [x, y, z - 2.0], "holder_at": [x, y, z - 4.0],
            "elapsed": battle["elapsed_ticks"]}


def _prepare_respawn_fallback(console, observer, process) -> dict[str, Any]:
    observer.wait_after(0, process)
    cut = _fallback_cut(observer)
    if cut["elapsed"] > 20:
        raise battle_recovery.Incomplete(f"fallback fixture missed the opening: {cut['elapsed']} ticks")
    mark = console.mark()
    for entity in cut["remove"]:
        console.send(f"kill {observer.entities[entity]['uuid']}")
    for target, point in ((observer.entities[cut["contact_member"]]["uuid"], cut["contact_at"]),
                          (HOLDER, cut["holder_at"])):
        console.send(f"tp {target} {' '.join(str(v) for v in point)}")
    console.send("say A11RespawnFallbackStaged")
    console.wait(r"\[Server\] A11RespawnFallbackStaged", mark)
    replies = console.text_since(mark)
    if replies.count("Killed ") != len(cut["remove"]) or replies.count("Teleported ") != 2:
        raise battle_recovery.Incomplete(f"failed to stage the respawn fallback: {replies}")
    elapsed = observer.image["battle"]["elapsed_ticks"]
    console.send("tick step 2")
    image = observer.wait_after(elapsed + 1, process)
    if not set(cut["remove"]).issubset(image["removed"]):
        raise battle_recovery.Incomplete("original holder line still has live members")
    separation = dist(observer.entities[cut["contact_member"]]["pos"],
                      observer.entities[cut["contact_enemy"]]["pos"])
    if not 1.0 <= separation <= 2.25:
        raise battle_recovery.Incomplete(f"the staged fighters are {separation:.2f} blocks apart")
    cut["contact_separation_blocks"] = separation
    cut["wal_tick"] = observer.tick
    return cut


def _step_fixture(console, observer, process) -> None:
    elapsed = observer.image["battle"]["elapsed_ticks"]
    console.send("tick step 1")
    observer.wait_after(elapsed, process)


def _freeze(console) -> None:
    mark = console.mark()
    console.send("tick freeze")
    console.wait(r"The game is frozen", mark)


def _client_fence(console, clients: list[battle_recovery.Horizon], marker: str) -> None:
    """Receive a later server event on both clients, never wait on the camera verdict."""
    sequences = [client.last_event() for client in clients]
    console.send(f"say {marker}")
    for client, since in zip(clients, sequences, strict=True):
        client.driver("wait_for", condition="chat", value=marker, since=since, timeout=30)


def _spectator_continuation(console, clients, address, holder_id, placement, death_eye, report) -> None:
    holder, viewer = clients
    # Test follow over a measurable displacement, independently of the
    # legitimate choice to respawn the holder close to where he died.
    x, y, z = placement
    mark = console.mark()
    console.send(f"tp {HOLDER} {x + CAMERA_TEST_MOVE_BLOCKS} {y} {z}")
    console.wait(r"Teleported ", mark)
    _client_fence(console, clients, "BattleSpectatorDisplacementSent")
    moved = holder.capture("after-displacement")["state"]
    observed = viewer.capture("after-displacement")["state"]
    moved_at = _point(moved)
    check(report, "holder_displaced_after_respawn",
          moved_at is not None and dist(placement, moved_at) >= 2 * CAMERA_FOLLOW_BLOCKS,
          {"from": placement, "to": moved_at})
    displaced = _camera_witness(observed, moved, holder_id, death_eye)
    after = report["observations"][CAMERA_RESPAWN]["respawn"]
    check(report, CAMERA_RESPAWN, _follows(after) and _follows(displaced),
          {"respawn": after, "displaced": displaced})

    console.send("tick unfreeze")
    mark = console.mark()
    holder.stop()
    console.wait(rf"Battle player offline: {HOLDER}", mark)
    holder.start(address, "rejoined")
    replacement = battle_recovery._holder_entity(console, mark)
    console.wait(rf"Battle live rearmed: {HOLDER}\b", mark)
    _client_fence(console, clients, "BattleSpectatorRejoinSent")
    joined = holder.capture("after-reconnect")["state"]
    observed = viewer.capture("after-reconnect")["state"]
    check(report, "holder_rejoined_as_a_new_entity",
          replacement != holder_id and joined.get("screen") == "playing",
          {"before": holder_id, "after": replacement, "screen": joined.get("screen")})
    rejoin = _camera_witness(observed, joined, replacement)
    check(report, CAMERA_REJOIN, _follows(rejoin), rejoin)


def run(ctx: ProfileContext) -> dict[str, Any]:
    scenario = ctx.scenario_id
    if scenario not in scenario_ids() or ctx.extra_args:
        raise ValueError(f"battle-live runs only its named scenarios ({', '.join(scenario_ids())})")
    inputs = battle_recovery.resolve_inputs(ctx, scenario)
    report: dict[str, Any] = {"scenario": scenario, "assertions": {}}
    ctx.failure_scenario = report
    display_process, display, display_log = runtime.start_weston(ctx.artifact_dir)
    clients: list[battle_recovery.Horizon] = []
    runner = None
    runner_log = None
    try:
        root = ctx.artifact_dir / "battle-live"
        root.mkdir(parents=True, exist_ok=True)
        # The runner creates its run directory itself and refuses an existing one.
        run_dir = root / "run"
        port, dashboard = runtime.reserve_port(), runtime.reserve_port()
        address = f"127.0.0.1:{port}"
        command = [
            sys.executable, str(REPO_ROOT / "tools" / "battle" / "run-battle.py"),
            "--pin", str(inputs["server"].parent), "--client", str(inputs["recorder"]),
            "--client-data", str(inputs["recorder_data"]), "--cache", str(inputs["cache"]),
            "--run-dir", str(run_dir), "--world", str(inputs["world"]),
            "--world-seed", str(inputs["world_seed"]), "--seed", "42", "--scenario", "field-1k",
            "--count", str(PER_SIDE), "--duration", "900", "--view-distance", str(VIEW_DISTANCE),
            "--pre-stage-ticks", str(PRE_STAGE_TICKS), "--port", str(port),
            "--dashboard-port", str(dashboard), "--live-player", f"{HOLDER}:red",
            "--live-spectator", VIEWER, "--live-timeout", "600", "--console-fifo",
            "--allow-marker-gaps", "--no-phase-log",
            # The WAL publication is the witness for the respawn symptom: the server's own
            # fighter positions per tick (review wave2-13 M3, Main-approved route).
            "--crash-handoff",
        ]
        runner_log = (ctx.artifact_dir / "battle-live-runner.log").open("x")
        runner, runner_index = battle_recovery._launch(
            ctx, command, ctx.artifact_dir / "battle-live-runner.log", cwd=REPO_ROOT,
            stdout=runner_log, stderr=subprocess.STDOUT, start_new_session=True)
        console = battle_recovery.FifoConsole(run_dir)
        battle = battle_recovery._runner_module()
        battle.watch_ready(run_dir, runner, timeout=180, label="new run directory")
        archive = battle_fixture.PublishedBattle(run_dir / "wal-archive")
        runtime.wait_port(port, 300, runner, log_path=run_dir / "server.log")
        for name in (HOLDER, VIEWER):
            client = battle_recovery.Horizon(ctx, inputs, run_dir, name, display)
            clients.append(client)
            client.start(address, "live")
        online = console.wait(rf"Battle player online: {HOLDER} entity=(\d+)", 0, timeout=900)
        holder_entity = int(online.group(1))
        battle.watch_ready(run_dir / "roster.ready", runner, timeout=600, label="full battle roster")
        # The runner validates this receipt against the exact staged UUIDs before
        # it places the holder and spectator.
        report["observations"] = {"recorder_roster": json.loads((run_dir / "roster.ready").read_text())}
        console.wait(rf"Battle spectator placed: {VIEWER} .*camera=({holder_entity})\b", 0,
                     timeout=600)
        console.wait(r"Battle started tick=", 0, timeout=900)
        fallback = scenario == RESPAWN_SCENE
        if fallback:
            _freeze(console)
        before = [client.capture("before-death") for client in clients]
        camera_before = (before[1]["state"].get("camera") or {}).get("entity_id")
        check(report, "clients_reached_play",
              before[0]["state"].get("screen") == "playing" and before[1]["state"].get("screen") == "playing",
              [data["state"].get("screen") for data in before])
        check(report, "holder_is_the_survival_front_rank",
              before[0]["state"].get("gamemode") == "survival",
              before[0]["state"].get("gamemode"))
        check(report, "spectator_camera_bound_before_death",
              camera_before == holder_entity, {"camera": camera_before, "holder": holder_entity})
        if fallback:
            report["observations"]["fallback_fixture"] = _prepare_respawn_fallback(console, archive, runner)
        else:
            strike, rows = _wait_for_fighting(battle, dashboard, report)
            (run_dir / "before-death-telemetry.jsonl").write_text("".join(json.dumps(row) + "\n" for row in rows))
            report["observations"]["fighting"] = (strike.get("battle") or {}).get("fighting")
            _freeze(console)
            archive.wait_after(0, runner)
        mark = console.mark()
        console.send(f"kill {HOLDER}")
        holder = clients[0]
        holder.driver("wait_for", condition="screen", value="dead", timeout=300)
        _step_fixture(console, archive, runner)
        died = console.wait(rf"Battle live died: {HOLDER}", mark, timeout=300)
        report["observations"]["died_line"] = died.group(0)
        # The client drives his own respawn: the server's live respawn answers that
        # action (battle_recovery's kit does the same on the real client).
        dead = holder.capture("dead")
        died_at = _point(dead["state"])
        death_eye = None
        if not fallback:
            _client_fence(console, clients, "BattleSpectatorDeathSent")
            viewer_dead = clients[1].capture("after-death-release")["state"]
            death_eye = _camera_eye(viewer_dead)
            check(report, "spectator_released_at_death",
                  death_eye is not None and (viewer_dead.get("camera") or {}).get("entity_id") is None,
                  {"eye": death_eye, "camera": viewer_dead.get("camera")})
        holder.driver("respawn")
        holder.driver("wait_for", condition="screen", value="playing", timeout=300)
        _step_fixture(console, archive, runner)
        respawned = console.wait(rf"Battle live respawned: {HOLDER}[^\n]*", mark, timeout=600)
        line = respawned.group(0)
        report["observations"]["respawn_line"] = line
        at = _parse_at(line)
        check(report, "holder_respawned", at is not None, line)
        check(report, "respawn_is_in_contact", CONTACT_TRUE.search(line) is not None, line)
        check(report, "respawn_is_not_the_side_centre", "rule=centre" not in line, line)
        # The holder first reaches Play at ordinary spawn, then receives the
        # battle correction. Fence on a later server event on both clients.
        if fallback:
            since = holder.last_event()
            console.send("say A11RespawnPlacementSent")
            holder.driver("wait_for", condition="chat", value="A11RespawnPlacementSent", since=since, timeout=30)
        else:
            _client_fence(console, clients, "A11RespawnPlacementSent")
        after = [client.capture("after-respawn") for client in clients]
        camera_after = (after[1]["state"].get("camera") or {})
        holder_after = after[0]["state"]
        report.setdefault("observations", {}).update(
            {"camera_before": camera_before, "camera_after": camera_after.get("entity_id"),
             "respawn_at": at, "died_at": died_at})
        check(report, "holder_back_in_play_after_respawn",
              holder_after.get("screen") == "playing", holder_after.get("screen"))
        if fallback:
            gap = _camera_gap(camera_after, holder_after)
            report["observations"]["camera_gap_blocks"] = gap
            check(report, CAMERA_RESPAWN, gap is not None and gap <= CAMERA_FOLLOW_BLOCKS,
                  {"gap": gap, "camera": camera_after.get("entity_id")})
        else:
            camera = _camera_witness(after[1]["state"], holder_after, holder_entity)
            report["observations"]["camera_gap_blocks"] = camera["gap"]
            check(report, CAMERA_RESPAWN, _follows(camera), {"respawn": camera})
        # The WAL witness measures placement independently of the rule strings.
        holder_at = _point(holder_after)
        if not fallback:
            check(report, "holder_received_battle_respawn_placement",
                  holder_at is not None and at is not None and dist(holder_at, at) <= 2.0,
                  {"server": at, "client": holder_at})
        witness = _respawn_enemy_witness(run_dir, holder_at)
        report["observations"]["respawn_enemy_witness"] = witness
        # The enemy-in-reach symptom is the RESPAWN row's proof; the spectator row's proof is the
        # camera gap above (its scene stages the same death but not a contact-zone respawn).
        if fallback:
            check(report, "holder_sees_an_enemy_after_respawn",
                  witness.get("min_enemy_distance") is not None
                  and witness["min_enemy_distance"] <= ENEMY_REACH_BLOCKS, witness)
        # Where he landed against where he fell: the row names a 230-block jump.
        if at is not None and died_at is not None:
            fall = sum((a - b) ** 2 for a, b in zip(at, died_at)) ** 0.5
            report["observations"]["fall_distance_blocks"] = fall
            check(report, "respawn_near_where_he_fell", fall <= FALL_TOLERANCE_BLOCKS, fall)
        else:
            report.setdefault("incomplete", []).append(
                "no client position or server at=: the fall distance cannot be measured")
        if not fallback and holder_at is not None:
            _spectator_continuation(console, clients, address, holder_entity, holder_at, death_eye, report)
        judge(report)
    finally:
        for client in clients:
            client.stop()
        if runner is not None:
            runtime.stop_process(runner)
            battle_recovery._record_exit(ctx, runner_index, runner)
        if runner_log is not None:
            runner_log.close()
        runtime.stop_process(display_process)
        display_log.close()
    return {"scenario": report}


def _wait_for_fighting(battle: Any, dashboard: int, report: dict[str, Any],
                       bound: int = BATTLE_TICKS_BOUND) -> tuple[dict[str, Any], list[dict[str, Any]]]:
    """Wait (event-driven, on the runner's telemetry) until the battle reports fighting."""
    after = None
    seen: list[dict[str, Any]] = []
    started_at = None
    while True:
        text = battle.telemetry_get(dashboard, after, 1)
        rows = [json.loads(line) for line in text.splitlines() if line]
        if not rows:
            raise RuntimeError("battle telemetry produced no rows")
        seen.extend(rows)
        after = rows[-1]["tick"]
        if started_at is None:
            started_at = after
        for row in rows:
            if (row.get("battle") or {}).get("fighting", 0) > 0:
                return row, seen
        if after - started_at > bound:
            report["passed"] = False
            raise RuntimeError(f"battle produced no fighting within {bound} ticks")
        if len(seen) > bound:
            seen = seen[-bound:]


def _point(state: dict[str, Any]) -> list[float] | None:
    """The client's own position, when its state exposes one."""
    player = state.get("player") or {}
    block_pos = player.get("block_pos")
    if isinstance(block_pos, list) and len(block_pos) == 3:
        return [float(value) for value in block_pos]
    if all(isinstance(player.get(key), (int, float)) for key in ("x", "y", "z")):
        return [float(player["x"]), float(player["y"]), float(player["z"])]
    return None


def _respawn_enemy_witness(run_dir: Path, holder_at: list[float] | None,
                          holder: str = HOLDER) -> dict[str, Any]:
    """The respawned holder's distance to the nearest soldier of another faction.

    Reads the runner's `wal-archive/` (enabled with `--crash-handoff`) and folds the battle images:
    the hold carries the holder's own position and regiment, the member anchors carry the line, and
    `regiments[i].spec.faction` separates the sides. That is the server's own truth about who stood
    within weapon reach of the respawn — no log string, no client feed (review wave2-13 M3).
    """
    archive = run_dir / "wal-archive"
    result: dict[str, Any] = {"archive_exists": archive.is_dir(), "images": 0,
                              "holder": None, "holder_at": None,
                              "enemy_fighters": 0, "min_enemy_distance": None}
    if not archive.is_dir():
        return result
    fold = None
    for path in sorted(archive.glob("batch-*.bin")):
        span = wal_frame.span(path.name)
        if span is None:
            continue
        try:
            frame = wal_frame.decode(path.read_bytes(), span)
        except wal_frame.TornFrame:
            continue
        for line in frame.payload.splitlines():
            if b'"Battle' not in line:
                continue
            for dimension, entry in battle_recovery._visit(json.loads(line)):
                if dimension != "minecraft:overworld":
                    continue
                folded = battle_recovery.fold_battle(fold, entry)
                if folded is not None:
                    fold = folded
                    result["images"] += 1
    if fold is None:
        return result
    battle = fold["battle"]
    hold = next((row for row in battle["live"]["holds"] if row.get("name") == holder), None)
    if hold is None or holder_at is None:
        return result
    # The hold's own `at` lags the respawn teleport, so where he stands comes from his client;
    # the server image supplies only the enemy side (measured, HANDOFF-20).
    at = [float(value) for value in holder_at]
    result["holder"], result["holder_at"] = hold.get("name"), at
    regiments = battle["formation"]["regiments"]
    own = regiments[hold["regiment"]]["spec"]["faction"]
    distances = []
    removed = set(fold.get("removed") or [])
    for member in battle["formation"]["members"]:
        if not _standing_enemy(member, own, regiments, removed):
            continue
        anchor = member["anchor"]
        distances.append((((anchor[0] - at[0]) ** 2 + (anchor[1] - at[2]) ** 2) ** 0.5, member["id"]))
    result["enemy_fighters"] = len(distances)
    # The last image is the freshest reading; a fighter row may vanish on death, so keep the min.
    result["min_enemy_distance"] = round(min(d[0] for d in distances), 2) if distances else None
    return result


def _standing_enemy(member: dict[str, Any], own: str, regiments: list[dict[str, Any]],
                    removed: set[Any]) -> bool:
    """A fighter the holder can actually see: hostile, anchored, not routed, not removed."""
    faction = regiments[member["regiment"]]["spec"]["faction"]
    if faction == own or not member.get("anchor"):
        return False
    # Routed and removed fighters are not standing enemies (RESPAWN row:15).
    return not member.get("routing") and member["id"] not in removed


def _player_eye(state: dict[str, Any]) -> list[float] | None:
    eye = (state.get("player") or {}).get("eye")
    if isinstance(eye, list) and len(eye) == 3:
        return eye
    point = _point(state)
    return None if point is None else [point[0], point[1] + 1.62, point[2]]


def _camera_eye(viewer: dict[str, Any]) -> list[float] | None:
    camera = viewer.get("camera") or {}
    if camera.get("entity_id") is None:
        return _player_eye(viewer)
    entity = camera.get("entity") or {}
    point = entity.get("position")
    if isinstance(point, list) and len(point) == 3:
        return [point[0], point[1] + entity.get("eye_height", 0.0), point[2]]
    return None


def _camera_witness(viewer, holder, holder_id, death_eye=None) -> dict[str, Any]:
    eye, target = _camera_eye(viewer), _player_eye(holder)
    return {
        "holder": holder_id,
        "camera": (viewer.get("camera") or {}).get("entity_id"),
        "gap": None if eye is None or target is None else dist(eye, target),
        "distance_from_death": None if eye is None or death_eye is None else dist(eye, death_eye),
    }


def _follows(witness: dict[str, Any]) -> bool:
    return (witness["camera"] == witness["holder"] and witness["gap"] is not None
            and witness["gap"] <= CAMERA_FOLLOW_BLOCKS)


def _camera_gap(camera: dict[str, Any], holder: dict[str, Any]) -> float | None:
    """Distance from the spectator's camera eye to the holder's own eye."""
    entity = camera.get("entity") or {}
    eye = entity.get("position")
    if not (isinstance(eye, list) and len(eye) == 3):
        return None
    target = (holder.get("player") or {}).get("eye")
    if not (isinstance(target, list) and len(target) == 3):
        point = _point(holder)
        if point is None:
            return None
        target = [point[0], point[1] + 1.62, point[2]]
    return sum((float(a) - float(b)) ** 2 for a, b in zip(eye, target)) ** 0.5
