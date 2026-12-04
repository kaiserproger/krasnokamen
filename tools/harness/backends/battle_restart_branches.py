"""Real-client first-recovered-tick probes with a rejected-target witness at the cut."""
from __future__ import annotations

from dataclasses import dataclass, replace
import hashlib
import json
from math import dist, floor, isfinite
import os
import re
from pathlib import Path
from typing import Any
from uuid import UUID

from .. import wal_frame
from . import battle_recovery as recovery
from .battle_fixture import PublishedBattle

PREFIX = "battle-resume-first-tick-"
BRANCHES = ("removed-target", "dead-target", "out-of-range-target")
# Only staged unmounted foot soldiers in advancing regiments are selected below.
# Their target selection (not weapon impact) uses MELEE_ENGAGEMENT_REACH.
MELEE_REACH = 6.0
RETARGET_TICKS = 10
OVERWORLD = "minecraft:overworld"


@dataclass(frozen=True)
class Body:
    id: int
    uuid: str
    faction: int
    pos: tuple[float, float, float]
    health: float

    @classmethod
    def from_row(cls, row):
        return cls(row["id"], str(UUID(row["uuid"])), row["state"].get("faction", 0),
                   tuple(row["pos"]), row["health"])


@dataclass(frozen=True)
class Pair:
    tick: int
    elapsed: int
    actor: Body
    target: Body


def select_pair(state: PublishedBattle) -> Pair | None:
    image = state.image
    if not image or not image["battle"]["running"]:
        return None
    battle = image["battle"]
    formation = battle["formation"]
    foot = {member["id"] for member in formation["members"]
            if (spec := formation["regiments"][member["regiment"]]["spec"])["frontage"] == 1.0
            and spec["order"] == "Advance"}
    # A spent archer can also have Advance orders. Require the actual staged
    # SpearSword kit of the actor; its selection reach is 6 even after swapping.
    combat = battle["combat"]
    melee = {actor for actor, fighter in zip(combat["ids"], combat["fighters"], strict=True)
             if (stowed := fighter["arms"]["stowed"]) and stowed[1] == "SpearSword"}
    elapsed = battle["elapsed_ticks"]
    retaliation = battle["retaliation"]
    answering = {int(actor) for actor in retaliation["grudges"]}
    answering.update(victim for victim, _ in retaliation["pending"])
    for actor, selected, _ in image["columns"]:
        if (selected is None or actor not in foot or actor not in melee or selected["id"] not in foot
                or actor in answering or actor % RETARGET_TICKS == elapsed % RETARGET_TICKS):
            continue
        a, t = state.entities.get(actor), state.entities.get(selected["id"])
        if not a or not t or not (a["alive"] and t["alive"] and a["health"] > 0 and t["health"] > 0):
            continue
        a, t = Body.from_row(a), Body.from_row(t)
        if {a.faction, t.faction} == {1, 2} and a.uuid != t.uuid and dist(a.pos, t.pos) <= MELEE_REACH:
            return Pair(state.tick, elapsed, a, t)
    return None


class Invalidation:
    """The post-selection WAL for two wire IDs, using the production replay's death semantics.

    Neither a client death animation nor an Entity postimage with alive=false
    proves a durable corpse: that postimage *removes* the entity during replay.
    """

    def __init__(self, selected: Pair):
        self.tick = selected.tick
        self.selected = selected
        self.bodies = {body.id: body for body in (selected.actor, selected.target)}
        self.events: dict[int, dict[str, Any]] = {}

    def advance(self, frame: wal_frame.Frame) -> None:
        if (frame.lo, frame.hi) != (self.tick + 1, self.tick + 1):
            raise recovery.Incomplete(f"post-selection WAL not contiguous at {self.tick}: {frame.lo}..{frame.hi}")
        for line in frame.payload.splitlines():
            if not any(marker in line for marker in (b'"Entity', b'"RemoveEntity"')):
                continue
            for dimension, entry in recovery._visit(json.loads(line)):
                if dimension == OVERWORLD:
                    self._apply(frame.hi, entry)
        self.tick = frame.hi

    def _apply(self, tick: int, entry: dict) -> None:
        kind, row = next(iter(entry.items()))
        if kind not in {"Entity", "EntityAppearance", "EntityVitals", "EntityMotion", "EntityState", "RemoveEntity"}:
            return
        ident = row["id"]
        if ident not in self.bodies:
            return
        body = self.bodies[ident]
        original = self.selected.actor if ident == self.selected.actor.id else self.selected.target
        if kind == "Entity" and row["uuid"] != original.uuid:
            raise recovery.Incomplete(f"selected wire ID {ident} reused by {row['uuid']}")
        if kind == "EntityAppearance" and row["alive"] is False:
            raise recovery.Incomplete("dead EntityAppearance is refused by native replay")
        if kind == "RemoveEntity" or row.get("alive") is False:
            if body is not None:
                self.events[ident] = {"tick": tick, "kind": kind, "state": "removed"}
                if kind == "Entity":
                    self.events[ident].update(uuid=row["uuid"], health=row["health"])
                self.bodies[ident] = None
            return
        if body is None:
            if kind == "Entity":
                raise recovery.Incomplete(f"selected entity {ident}/{original.uuid} returned after removal")
            return
        post = replace(body, pos=tuple(row.get("pos", body.pos)), health=row.get("health", body.health),
                       faction=row["state"].get("faction", 0) if "state" in row else body.faction)
        if post != body:
            self.events[ident] = {"tick": tick, "kind": kind, "state": "present"}
            self.bodies[ident] = post

    def witness(self, branch: str, image: dict | None, destination=None) -> dict | None:
        pair = self.selected
        actor, target = self.bodies[pair.actor.id], self.bodies[pair.target.id]
        event = self.events.get(pair.target.id)
        if (not event or actor is None or actor.health <= 0 or actor.faction != pair.actor.faction
                or not image or not image["battle"]["running"]
                or image["battle"]["elapsed_ticks"] != pair.elapsed
                or (pair.actor.id, pair.target.id) not in recovery._target_pairs(image)):
            return None
        distance = dist(actor.pos, target.pos) if target is not None else None
        if branch == "removed-target":
            valid = target is None and event["state"] == "removed"
        elif branch == "dead-target":
            valid = target is not None and isfinite(target.health) and target.health <= 0
        elif branch == "out-of-range-target":
            valid = (target is not None and target.health > 0 and target.faction == pair.target.faction
                     and target.pos == destination and distance > MELEE_REACH)
        else:
            raise ValueError(branch)
        return {**event, "cut_tick": self.tick, "distance": distance,
                "actor": vars(actor), "target": vars(target) if target is not None else None} if valid else None


def cut_tail(world: Path) -> tuple[int, wal_frame.Identity, dict[tuple[int, int], Path]]:
    marker = (world / "checkpoint.marker").read_bytes()
    if (len(marker), marker[:8]) not in ((64, b"KCMARK\x01\x00"), (72, b"KCMARK\x02\x00")) \
            or hashlib.sha256(marker[:-32]).digest() != marker[-32:]:
        raise recovery.Incomplete("invalid checkpoint.marker at cut")
    checkpoint = int.from_bytes(marker[-40:-32], "big")
    branch = marker[24:32] if len(marker) == 72 else bytes(8)
    tail = {span: path for span, path in recovery.read_batches([world / "journal"]).items() if span[1] > checkpoint}
    if not tail:
        raise recovery.Incomplete("no durable WAL tail after the cut checkpoint")
    identity = wal_frame.read(tail[min(tail)]).identity
    if identity[:2] != (marker[8:24], branch):
        raise recovery.Incomplete("checkpoint marker and stopped WAL have different identities")
    return checkpoint, identity, tail


def stopped_witness(world: Path, pair: Pair, branch: str, destination) -> tuple[int, wal_frame.Identity, dict]:
    checkpoint, identity, tail = cut_tail(world)
    if checkpoint >= pair.tick:
        raise recovery.Incomplete(f"checkpoint {checkpoint} crossed the selected-pair witness at {pair.tick}")
    track = Invalidation(pair)
    selected = (pair.actor.id, pair.target.id)
    checkpoint_backed = False
    joint_full_tick = None
    latest_full_tick = pre_teleport_full_tick = None
    image = None
    for index, ((lo, hi), path) in enumerate(sorted(tail.items()), checkpoint + 1):
        frame = wal_frame.read(path)
        if (lo, hi) != (index, index) or frame.identity != identity:
            raise recovery.Incomplete(f"stopped WAL gap or wrong world in {path.name}")
        entries = list(recovery._battle_entries(frame))
        for entry in entries:
            if "Battle" in entry:
                latest_full_tick = hi
            image = recovery.fold_battle(image, entry)
        if hi == pair.tick:
            # While frozen, the checkpoint can own the selection and publish
            # no battle record in the tail until the invalidation changes it.
            checkpoint_backed = image is None
            if branch == "out-of-range-target":
                # A pose-only teleport cannot establish the missing battle
                # baseline. It must already be present in this stopped tail.
                if latest_full_tick is None:
                    raise recovery.Incomplete("out-of-range-target: no pre-teleport full battle image after checkpoint")
                pre_teleport_full_tick = latest_full_tick
        if hi >= pair.tick and (entries or hi == pair.tick) and image is not None:
            if selected not in recovery._target_pairs(image):
                raise recovery.Incomplete(f"observed selected pair absent from the stopped WAL at tick {hi}")
        if hi > pair.tick:
            track.advance(frame)
            if checkpoint_backed and joint_full_tick is None and latest_full_tick == hi:
                joint = track.witness(branch, image, destination)
                # An ID-only tombstone cannot establish the exact lethal
                # postimage in the first full image of a checkpoint-backed cut.
                if (joint and joint["tick"] == hi
                        and (branch != "removed-target" or
                             joint.get("uuid") == pair.target.uuid and joint["health"] <= 0)):
                    joint_full_tick = hi
    witness = track.witness(branch, image, destination)
    if witness is None:
        raise recovery.Incomplete(f"{branch}: no invalidating event and stale pair in the same stopped WAL image")
    if checkpoint_backed:
        if joint_full_tick is None:
            raise recovery.Incomplete(f"{branch}: no full stopped WAL image at the checkpoint-backed invalidation tick")
        witness["joint_full_image_tick"] = joint_full_tick
    if pre_teleport_full_tick is not None:
        witness["pre_teleport_full_image_tick"] = pre_teleport_full_tick
    return track.tick, identity, {**witness, "checkpoint_tick": checkpoint}


def first_recovered_target(path: Path, last: int, identity: wal_frame.Identity, pair: Pair) -> int | None:
    frame = wal_frame.read(path)
    image = next((recovery.fold_battle(None, row) for row in recovery._battle_entries(frame) if "Battle" in row), None)
    if ((frame.lo, frame.hi) != (last + 1, last + 1) or frame.identity != identity or not image
            or not image["battle"]["running"] or image["battle"]["elapsed_ticks"] != pair.elapsed + 1):
        raise recovery.Incomplete("no matching full battle image on the first recovered simulation tick")
    actors = Invalidation(replace(pair, tick=last))
    actors.advance(frame)
    actor = actors.bodies[pair.actor.id]
    if actor is None or actor.health <= 0 or actor.faction != pair.actor.faction:
        raise recovery.Incomplete("selected actor no longer alive and on the same side on first recovery tick")
    matches = [target for actor, target, _ in image["columns"] if actor == pair.actor.id]
    if len(matches) != 1:
        raise recovery.Incomplete(f"first recovered tick has no unique column for actor {pair.actor.id}/{pair.actor.uuid}")
    return None if matches[0] is None else matches[0]["id"]


def freeze_pair(console, state, process, *, step_after_checkpoint: bool = False) -> Pair:
    state.wait(select_pair, timeout=300, process=process)
    mark = console.mark()
    console.send("tick freeze")
    console.wait(r"The game is frozen", mark)
    mark = console.mark()
    console.send("save-all")
    console.wait(r"Saved the game", mark, timeout=300)
    committed = re.findall(r"checkpoint committed tick=(\d+)", console.text_since(mark))
    if not committed:
        raise recovery.Incomplete("frozen checkpoint did not report its tick")
    checkpoint = int(committed[-1])
    frozen = state.wait(lambda view: select_pair(view) if view.tick > checkpoint else None, process=process)
    if not step_after_checkpoint:
        return frozen

    # Pose-only teleport changes no battle columns. Run one ordinary battle
    # tick under the freeze before choosing the pair so the checkpoint's
    # full-due image is emitted into WAL *before* the teleport, not pruned
    # by a second save. The elapsed witness also distinguishes that step
    # from another frozen tick with a still-cached battle image.
    console.send("tick step 1")
    image = state.wait_after(frozen.elapsed, process=process)
    if image["battle"]["elapsed_ticks"] != frozen.elapsed + 1:
        raise recovery.Incomplete("range fixture did not advance exactly one battle tick after checkpoint")
    selected = select_pair(state)
    if selected is None:
        raise recovery.Incomplete("range fixture lost its eligible foot pair on the pre-teleport step")
    return selected


def observe_invalidation(view, console, process, pair, branch):
    x, y, z = pair.target.pos
    # An exact absolute coordinate in the local field, far outside foot reach.
    destination = (floor(x) + 24.25, floor(y), floor(z) + 0.25) if branch == "out-of-range-target" else None
    command = (f"tp {pair.target.uuid} {' '.join(map(str, destination))}"
               if destination else f"kill {pair.target.uuid}")
    mark = console.mark()
    console.send(command)
    console.wait(r"Teleported " if destination else r"Killed ", mark)
    track = Invalidation(pair)

    def ready(state):
        for hi in range(track.tick + 1, state.tick + 1):
            path = state.archive / wal_frame.batch_name(hi, hi)
            if not path.is_file():
                raise recovery.Incomplete(f"published post-selection WAL gap at {hi}")
            track.advance(wal_frame.read(path))
        post = track.bodies[pair.target.id]
        if post is None or post.health <= 0 or (destination and post.pos == destination):
            return {"command": command, "target_after": vars(post) if post else None,
                    **track.events[pair.target.id], "witness": track.witness(branch, state.image, destination)}
        return None

    return destination, view.wait(ready, process=process)


def run(ctx, inputs, report, display):
    branch = ctx.scenario_id.removeprefix(PREFIX)
    root = ctx.artifact_dir / "battle"
    session = recovery.RunnerSession(ctx, inputs, root, display, console_fifo=True)
    try:
        session.start()
        session.battle.watch_ready(root / "roster.ready", session.runner, timeout=1200, label="battle roster")
        session.first_strike()
        fifo = recovery.FifoConsole(root)
        fifo.wait(rf"Battle spectator placed: {recovery.VIEWER} target={recovery.HOLDER}")
        pre = [client.capture("before-cut") for client in session.clients]
        recovery.roles(report, "roles_before_cut", *pre, recovery._holder_entity(fifo))
        observer = PublishedBattle(root / "wal-archive")
        pair = freeze_pair(fifo, observer, session.runner, step_after_checkpoint=branch == "out-of-range-target")
        destination, observed = observe_invalidation(observer, fifo, session.runner, pair, branch)
        details = {"dimension": OVERWORLD, "selected_at": pair.tick, "battle_elapsed": pair.elapsed,
                   "actor": vars(pair.actor), "target": vars(pair.target), "reach_blocks": MELEE_REACH,
                   "ingress": observed}
        evidence = root / "target-invalidation.json"
        evidence.write_text(json.dumps(details, indent=2) + "\n")
        if branch == "dead-target" and observed["state"] == "removed":
            raise recovery.Incomplete("dead-target: lethal ingress emitted a durable removal, not a dead-but-present body")
        if observed["witness"] is None:
            raise recovery.Incomplete(f"{branch}: invalidating event did not coexist with the stale frozen pair")
        session.sigkill(report, "crash_handoff_preserved")
        preserved = root / "crash-copy" / "world"
        last, identity, witness = stopped_witness(preserved, pair, branch, destination)
        details["durable_cut"] = witness
        evidence.write_text(json.dumps(details, indent=2) + "\n")

        control_value = f"{pair.elapsed}/{pair.actor.id}/{pair.target.id}"
        control_enabled = os.environ.get("KRASNOKAMEN_BATTLE_RESTART_RECHECK_CONTROL") == "1"
        server_env = dict(os.environ)
        server_env.pop("KRASNOKAMEN_BATTLE_RESTART_RECHECK_AT", None)
        if control_enabled:
            server_env["KRASNOKAMEN_BATTLE_RESTART_RECHECK_AT"] = control_value
        console = session.recover(archive=True, server_env=server_env)
        # Replay the retained spectator-first ordering without changing the canonical gate.
        for client in (session.viewer, session.holder):
            client.start(session.address, "after-crash")
        entity = recovery._holder_entity(console)
        console.wait(rf"Battle live rearmed: {recovery.HOLDER} side=1")
        console.wait(rf"Battle spectator placed: {recovery.VIEWER} target={recovery.HOLDER}")
        session.holder.wait_kit(tuple(pre[0]["inventory"]["counts"]))
        session.viewer.wait_camera(entity)
        post = [client.capture("after-reconnect") for client in session.clients]
        recovery.roles(report, "roles_after_cut", *post, entity, kit=pre[0]["inventory"]["counts"])
        session.stop_recovery(report, "recovery_stopped_cleanly")
        if control_enabled:
            marker = f"battle restart control skipped invalid pair: {control_value}"
            if (root / "recovery.log").read_text().count(marker) != 1:
                raise recovery.Incomplete("target recheck control did not intercept the selected invalid pair once")
        first = root / "wal-archive-recovery" / wal_frame.batch_name(last + 1, last + 1)
        if not first.is_file():
            raise recovery.Incomplete(f"missing first recovered WAL batch at {last + 1}")
        after = first_recovered_target(first, last, identity, pair)
        details.update(first_recovered_tick=last + 1, first_recovered_target=after)
        evidence.write_text(json.dumps(details, indent=2) + "\n")
        recovery.check(report, f"{branch.replace('-', '_')}_cleared_first_recovered_tick",
                       after != pair.target.id, details)
    finally:
        session.close()
