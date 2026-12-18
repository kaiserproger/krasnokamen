"""Battle dismount gate: a rider whose horse is killed mid-charge must walk afterwards, not skate.

Row ``BATTLE-DISMOUNTED-RIDER-SKATES-TO-SWEEP-POINT`` (docs/bugs/rows): ``battle/cavalry.rs``'s
``sweep_drives`` used to write the raw sweep heading — a displacement in blocks — as the drive of every
untargeted steady member of a sweeping mounted regiment, so a rider whose horse died kept a charge-sized
drive on foot and his wire positions jumped up to 10.9 blocks per packet.

The battle's own planner opens a cavalry flank once the foot lines close. Select a live,
untargeted mounted member of that sweep from the published battle image, not from a speed
threshold (falls and ordinary charges also move a horse fast). Kill his horse and read his
own positions over 100 published ticks. The common exposure log must attest that the
dismounted member still had a live sweep drive opportunity.
"""
from __future__ import annotations

import json
import re
from typing import Any

from .. import runtime
from ..profiles import ProfileContext
from . import battle_fixture, battle_recovery

WALK_SPEED = 4.317          # vanilla walking speed, blocks per second
TICK_SPEED = WALK_SPEED / 20.0
TICKS_AFTER_KILL = 100
SAMPLE_TICKS = 10


def sweeping_rider(state: battle_fixture.PublishedBattle, horse_type: int) -> dict[str, Any] | None:
    if state.image is None:
        return None
    battle = state.image["battle"]
    formation = battle["formation"]
    regiments = formation["regiments"]
    if not battle["running"] or not battle["elapsed_ticks"]:
        return None
    # Match the opening (Flank) trigger in cavalry::plan_sweeps. A broken enemy
    # foot line can instead take precedence as a Chase: this opening fixture
    # chooses before either army routes.
    foot = [r for r in regiments if r["spec"]["frontage"] <= 1.0]
    if any(r["morale"]["broken"] for r in foot):
        return None
    closing = {r["spec"]["faction"] for r in foot
               if r["enemy"] is not None and r["gap"] is not None and r["gap"] <= 24.0}
    if not closing:
        return None
    members = {m["id"]: m for m in formation["members"]}
    combat = battle["combat"]
    actions = {i: f["action"] for i, f in zip(combat["ids"], combat["fighters"], strict=True)}
    untargeted = {i for i, target, _escape in state.image["columns"] if target is None}
    riders = {}
    for horse in state.entities.values():
        if horse["type_id"] == horse_type and horse["alive"]:
            for uuid in horse["state"]["entity_life"]["mount"]["riders"]:
                riders[uuid] = horse
    for entity_id in sorted(untargeted):
        member = members.get(entity_id)
        rider = state.entities.get(entity_id)
        if not member or not rider or not rider["alive"] or member["wounded"] or member["routing"]:
            continue
        spec = regiments[member["regiment"]]["spec"]
        action = actions.get(entity_id)
        if (spec["frontage"] <= 1.0 or spec["faction"] not in closing or action is None
                or action == "Wounded" or isinstance(action, dict) and "Wounded" in action):
            continue
        horse = riders.get(rider["uuid"])
        if horse is None:
            continue
        speed = (horse["vel"][0] ** 2 + horse["vel"][2] ** 2) ** 0.5
        if speed < 1.0:
            continue  # a riding sweep, not a horse newly pinned against terrain
        return {"id": entity_id, "mount_uuid": horse["uuid"], "mount_id": horse["id"],
                "regiment": spec["id"], "plan": "flank", "wal_tick": state.tick,
                "battle_elapsed": battle["elapsed_ticks"], "pos": rider["pos"],
                "horse_horizontal_speed": speed}
    return None


def run(ctx: ProfileContext) -> dict[str, Any]:
    scenario = ctx.scenario_id
    inputs = battle_recovery.resolve_inputs(ctx, scenario)
    report: dict[str, Any] = {"scenario": scenario, "assertions": {}}
    ctx.failure_scenario = report
    display_process, display, display_log = runtime.start_weston(ctx.artifact_dir)
    session = None
    try:
        registry = json.loads((inputs["cache"] / "reports" / "registries.json").read_text())
        horse_type = registry["minecraft:entity_type"]["entries"]["minecraft:horse"]["protocol_id"]
        root = ctx.artifact_dir / "battle-dismount"
        root.mkdir(parents=True, exist_ok=True)
        session = battle_recovery.RunnerSession(ctx, inputs, root / "run", display,
                                               paused_ticks=0, console_fifo=True)
        session.start()
        # The runner is driven through its console fifo (the same surface battle_live uses); the
        # stdin Console only exists for the recovery path.
        console = battle_recovery.FifoConsole(session.root)
        console.wait(r"Battle live placed: " + battle_recovery.HOLDER, 0, timeout=900)
        console.wait(r"Battle started tick=", 0, timeout=900)
        observer = battle_fixture.PublishedBattle(session.root / "wal-archive")
        target = observer.wait(lambda state: sweeping_rider(state, horse_type),
                               timeout=600, process=session.runner)
        report["observations"] = {"charging_rider": target}
        mark = console.mark()
        console.send(f"kill {target['mount_uuid']}")
        console.send("say A11DismountHorseKilled")
        console.wait(r"\[Server\] A11DismountHorseKilled", mark, timeout=120)
        kill_reply = console.text_since(mark)
        report["observations"]["kill_reply"] = kill_reply
        battle_recovery.check(report, "horse_killed_under_the_rider", "Killed " in kill_reply, kill_reply)
        # Keep the original roughly 10-published-tick position intervals, keyed
        # to WAL publication rather than scheduler sleeps or the kill request.
        rider_id, horse_id = target["id"], target["mount_id"]

        def dismounted(state):
            rider = state.entities.get(rider_id)
            horse = state.entities.get(horse_id)
            if rider and rider["alive"] and (horse is None or not horse["alive"]):
                return {"tick": state.tick, "pos": rider["pos"]}
            return None

        first = observer.wait(dismounted, process=session.runner)
        samples = [first]
        start_tick = first["tick"]
        for offset in range(SAMPLE_TICKS, TICKS_AFTER_KILL + 1, SAMPLE_TICKS):
            threshold = start_tick + offset
            _, sample = observer.wait(lambda state: (state.tick, dismounted(state))
                                      if state.tick >= threshold else None, process=session.runner)
            if sample is not None and sample["tick"] > samples[-1]["tick"]:
                samples.append(sample)
        mark = console.mark()
        console.send("battle pause")
        console.wait(r"Battle exposure summary:", mark)
        exposure = re.search(rf"Battle exposure: id={rider_id} .+", console.text_since(0))
        if exposure is None:
            report.setdefault("incomplete", []).append("dismounted rider never entered a sweep exposure")
        else:
            report["observations"]["sweep_exposure"] = exposure.group(0)
        # Entity records are published when the entity changes, not every tick, so speed is the
        # distance over the elapsed ticks (the row is blocks per tick, i.e. per wire packet).
        speeds = []
        for before, after in zip(samples, samples[1:]):
            ticks = after["tick"] - before["tick"]
            if ticks <= 0:
                continue
            distance = sum((b - a) ** 2 for a, b in zip(before["pos"], after["pos"])) ** 0.5
            speeds.append(distance / ticks)
        report["observations"].update({"samples": len(samples), "steps": len(speeds),
                                       "max_speed": max(speeds) if speeds else None,
                                       "max_blocks_per_second": (max(speeds) * 20.0) if speeds else None,
                                       "walk_blocks_per_second": WALK_SPEED})
        battle_recovery.check(report, "rider_sample_window_complete", len(speeds) >= 8,
                              {"samples": len(samples), "speeds": len(speeds),
                               "ticks": observer.tick - start_tick})
        battle_recovery.check(report, "dismounted_rider_keeps_walk_speed",
                              bool(speeds) and max(speeds) <= TICK_SPEED * 1.35,
                              {"max_blocks_per_second": report["observations"]["max_blocks_per_second"],
                               "walk_blocks_per_second": WALK_SPEED})
        battle_live_judge(report, scenario)
        return {"scenario": report}
    finally:
        if session is not None:
            session.close()
        runtime.stop_process(display_process)
        display_log.close()


def battle_live_judge(report: dict[str, Any], scenario: str) -> None:
    from . import battle_live
    battle_live.judge(report)
