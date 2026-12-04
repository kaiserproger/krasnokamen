"""Deterministic predicate coverage; live evidence uses only server WAL."""
import hashlib
import json
from pathlib import Path
from tempfile import TemporaryDirectory
import unittest

from . import wal_frame
from .backends.battle_recovery import Incomplete
from .backends.battle_restart_branches import (
    Body, Invalidation, Pair, first_recovered_target, select_pair, stopped_witness,
)
from .backends.battle_fixture import PublishedBattle

ACTOR = Body(89, "797bdc6d-d746-47dc-9cde-ff5b37cd42d7", 1, (0.25, 72, 0.25), 20)
TARGET = Body(95, "0a1576fc-9c67-4e2e-9a2c-2f9b82a6cd86", 2, (2.25, 72, 0.25), 20)
PAIR = Pair(101, 41, ACTOR, TARGET)
DESTINATION = (24.25, 72, 0.25)
IDENTITY = (b"branch-fixture!!", b"copy1234", b"palette!")


def entity(body, tick=101):
    return {"id": body.id, "uuid": body.uuid, "health": body.health, "alive": True,
            "pos": list(body.pos), "state": {"faction": body.faction}, "tick": tick}


def battle(target=TARGET.id, elapsed=PAIR.elapsed):
    return {"battle": {"running": True, "elapsed_ticks": elapsed},
            "columns": [[ACTOR.id, None if target is None else {"id": target}, None]]}


def frame(tick, entries, identity=IDENTITY):
    payload = (json.dumps({"Dimension": {"dimension": "minecraft:overworld", "entries": entries}}) + "\n").encode()
    return wal_frame.encode(tick, tick, payload, identity)


def publish(journal, tick, *entries, identity=IDENTITY):
    path = journal / wal_frame.batch_name(tick, tick)
    path.write_bytes(frame(tick, entries, identity))
    return path


def stopped_journal(world, checkpoint):
    journal = world / "journal"
    journal.mkdir()
    marker = b"KCMARK\x02\x00" + b"".join(IDENTITY[:2]) + checkpoint.to_bytes(8, "big")
    (world / "checkpoint.marker").write_bytes(marker + hashlib.sha256(marker).digest())
    return journal


class RestartBranchTests(unittest.TestCase):
    def test_selected_pair_requires_two_live_hostile_foot_members(self):
        view = PublishedBattle(Path("unused"))
        view.tick = PAIR.tick
        view.image = battle()
        view.image["battle"]["formation"] = {
            "regiments": [{"spec": {"order": "Advance", "frontage": 1.0}}],
            "members": [{"id": ident, "regiment": 0} for ident in (ACTOR.id, TARGET.id)],
        }
        view.image["battle"]["combat"] = {"ids": [ACTOR.id],
                                            "fighters": [{"arms": {"stowed": [{}, "SpearSword"]}}]}
        view.image["battle"]["retaliation"] = {"grudges": {}, "pending": []}
        view.entities = {ACTOR.id: entity(ACTOR), TARGET.id: entity(TARGET)}
        self.assertEqual(select_pair(view), PAIR)
        view.entities[TARGET.id]["health"] = 0
        self.assertIsNone(select_pair(view))
        view.entities[TARGET.id]["health"] = 20
        view.entities[TARGET.id]["state"]["faction"] = ACTOR.faction
        self.assertIsNone(select_pair(view))
        view.entities[TARGET.id]["state"]["faction"] = TARGET.faction
        view.image["battle"]["elapsed_ticks"] = 49
        self.assertIsNone(select_pair(view), "on-slice search is not a retained-target test")
        view.image["battle"]["elapsed_ticks"] = PAIR.elapsed
        view.image["battle"]["combat"]["fighters"][0]["arms"]["stowed"][1] = "BowSword"
        self.assertIsNone(select_pair(view), "spent archers cannot witness the measured foot reach")
        view.image["battle"]["combat"]["fighters"][0]["arms"]["stowed"][1] = "SpearSword"
        view.image["battle"]["retaliation"]["pending"] = [[ACTOR.id, TARGET.id]]
        self.assertIsNone(select_pair(view), "retaliation could override the first recovered selection")

    def test_death_postimage_is_a_tombstone_not_a_durable_corpse(self):
        dead = {**entity(TARGET, 102), "health": 0, "alive": False}
        for record in ({"Entity": dead}, {"EntityVitals": dead}, {"RemoveEntity": {"id": TARGET.id, "tick": 102}}):
            with self.subTest(record=next(iter(record))):
                observed = Invalidation(PAIR)
                observed.advance(wal_frame.decode(frame(102, [record])))
                self.assertEqual(observed.witness("removed-target", battle())["tick"], 102)
                self.assertIsNone(observed.witness("dead-target", battle()))
        observed = Invalidation(PAIR)
        observed.advance(wal_frame.decode(frame(102, [{"Entity": {**dead, "alive": True}}])))
        self.assertEqual(observed.witness("dead-target", battle())["target"]["uuid"], TARGET.uuid)
        self.assertIsNone(observed.witness("removed-target", battle()))

    def test_checkpoint_backed_removal_requires_joint_full_image_and_stale_tail(self):
        # Retained real cut: checkpoint 5031, published selection 5045,
        # first full image and lethal postimage 5197, durable tail 5199.
        selected = Pair(5045, 700, ACTOR, TARGET)
        full = {"Battle": {"value": json.dumps(battle(elapsed=700))}}
        cleared = {"Battle": {"value": json.dumps(battle(target=None, elapsed=700))}}
        lethal = {"Entity": {**entity(TARGET, 5197), "alive": False, "health": -100}}
        with TemporaryDirectory() as tmp:
            world = Path(tmp)
            journal = stopped_journal(world, 5031)
            for tick in range(5032, 5200):
                publish(journal, tick)
            publish(journal, 5197, full, lethal)
            last, identity, witness = stopped_witness(world, selected, "removed-target", None)
            self.assertEqual((last, identity, witness["checkpoint_tick"]), (5199, IDENTITY, 5031))
            self.assertEqual((witness["tick"], witness["joint_full_image_tick"], witness["uuid"]),
                             (5197, 5197, TARGET.uuid))

            for tick in (5045, 5196, 5199):
                with self.subTest(pair_cleared_at=tick):
                    publish(journal, tick, cleared)
                    with self.assertRaisesRegex(Incomplete, f"selected pair absent.*tick {tick}"):
                        stopped_witness(world, selected, "removed-target", None)
                    publish(journal, tick)

            publish(journal, 5197, lethal)
            with self.assertRaisesRegex(Incomplete, "stopped WAL image"):
                stopped_witness(world, selected, "removed-target", None)
            publish(journal, 5198, full)
            with self.assertRaisesRegex(Incomplete, "no full stopped WAL image.*invalidation tick"):
                stopped_witness(world, selected, "removed-target", None)
            publish(journal, 5198)

            publish(journal, 5197, full, {"RemoveEntity": {"id": TARGET.id, "tick": 5197}})
            with self.assertRaisesRegex(Incomplete, "no full stopped WAL image.*invalidation tick"):
                stopped_witness(world, selected, "removed-target", None)
            alias = {"Entity": {**lethal["Entity"], "uuid": "be0cb2f8-5cff-4d06-9874-f5daa6265d5a"}}
            publish(journal, 5197, full, alias)
            with self.assertRaisesRegex(Incomplete, "reused"):
                stopped_witness(world, selected, "removed-target", None)

            advanced = {"Battle": {"value": json.dumps(battle(elapsed=701))}}
            publish(journal, 5197, advanced, lethal)
            with self.assertRaisesRegex(Incomplete, "same stopped WAL image"):
                stopped_witness(world, selected, "removed-target", None)

    def test_range_requires_pre_teleport_battle_image_after_checkpoint(self):
        # Retained range cut: checkpoint 4451, cached selection 4459, only
        # pose postimages at 4493. Its motion is real, but the pair is not in
        # that WAL tail. The fixed fixture steps once to publish the pair.
        frozen = Pair(4459, 692, ACTOR, TARGET)
        stepped = Pair(4460, 693, ACTOR, TARGET)
        full = {"Battle": {"value": json.dumps(battle(elapsed=stepped.elapsed))}}
        teleported = {"Entity": {**entity(TARGET, 4493), "pos": DESTINATION}}
        motion = {"EntityMotion": {"id": TARGET.id, "pos": DESTINATION}}
        with TemporaryDirectory() as tmp:
            world = Path(tmp)
            journal = stopped_journal(world, 4451)
            for tick in range(4452, 4493):
                publish(journal, tick)
            publish(journal, 4493, motion, teleported)
            with self.assertRaisesRegex(Incomplete, "no pre-teleport full battle image"):
                stopped_witness(world, frozen, "out-of-range-target", DESTINATION)
            publish(journal, 4493, full, motion, teleported)
            with self.assertRaisesRegex(Incomplete, "no pre-teleport full battle image"):
                stopped_witness(world, stepped, "out-of-range-target", DESTINATION)

            publish(journal, 4460, full)
            nearby = (4.25, 72, 0.25)
            publish(journal, 4493, {"EntityMotion": {"id": TARGET.id, "pos": nearby}})
            with self.assertRaisesRegex(Incomplete, "same stopped WAL image"):
                stopped_witness(world, stepped, "out-of-range-target", nearby)
            publish(journal, 4493, motion, teleported)
            last, identity, witness = stopped_witness(world, stepped, "out-of-range-target", DESTINATION)
            self.assertEqual((last, identity, witness["distance"]), (4493, IDENTITY, 24.0))
            self.assertEqual(witness["pre_teleport_full_image_tick"], 4460)
            self.assertEqual(witness["target"]["uuid"], TARGET.uuid)
            publish(journal, 4495)
            with self.assertRaisesRegex(Incomplete, "gap"):
                stopped_witness(world, stepped, "out-of-range-target", DESTINATION)

    def test_only_full_first_successor_can_prove_actor_cleared_or_kept_target(self):
        with TemporaryDirectory() as tmp:
            journal = Path(tmp)
            first = publish(journal, 103, {"Battle": {"value": json.dumps(battle(elapsed=42))}})
            self.assertEqual(first_recovered_target(first, 102, IDENTITY, PAIR), TARGET.id)
            first = publish(journal, 103, {"Battle": {"value": json.dumps(battle(target=None, elapsed=42))}})
            self.assertIsNone(first_recovered_target(first, 102, IDENTITY, PAIR))
            with self.assertRaisesRegex(Incomplete, "first recovered simulation tick"):
                first_recovered_target(first, 101, IDENTITY, PAIR)
            first = publish(journal, 103, {"BattlePatch": {"value": {}}})
            with self.assertRaisesRegex(Incomplete, "full battle image"):
                first_recovered_target(first, 102, IDENTITY, PAIR)

    def test_recovered_dead_actor_does_not_prove_target_invalidation(self):
        with TemporaryDirectory() as tmp:
            first = publish(Path(tmp), 103, {"Battle": {"value": json.dumps(battle(target=None, elapsed=42))}},
                            {"EntityVitals": {"id": ACTOR.id, "alive": False, "health": 0}})
            with self.assertRaisesRegex(Incomplete, "actor no longer alive"):
                first_recovered_target(first, 102, IDENTITY, PAIR)
