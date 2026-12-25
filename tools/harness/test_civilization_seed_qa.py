"""Evidence scanning must not turn generated/natural geometry into stage proof."""
import copy
import io
import math
import tempfile
import unittest
from pathlib import Path
from types import SimpleNamespace
from unittest.mock import Mock, call, patch

from . import ledger, regressions
from .backends import civilization_seed_qa as qa
from .backends import probe_steps
from .backends import civ_remaining_fixtures as focused
from .backends import civ_read_fixtures as fixture
from .backends import village_autonomy_qa as village


class CivilizationEvidenceTests(unittest.TestCase):
    def test_adoption_verdict_reaches_the_ledger_before_founding_stops(self):
        storage = "#4294967299 storage level 1 [130, 76, -218]-[132, 79, -216]"
        house = "#4294967297 house level 1 [125, 77, -234]-[131, 83, -228]"
        for buildings, error, expected in (
            (storage, "assertion failed: adopted_houses_at_claim", False),
            (f"{storage}, {house}", "stock transfer unavailable", True),
        ):
            with self.subTest(expected=expected):
                probe = qa.ProbeSteps(Mock(), None, 10.0, "civilization-seed-qa")
                receipt = {"status": "failed", "details": {"verdicts": {}}}
                detail = {"verdicts": receipt["details"]["verdicts"]}
                with patch.object(village, "_send", return_value={
                    "recent_chat": [f"Buildings: {buildings}."],
                }), patch.object(qa.item_merge, "_console",
                                 side_effect=RuntimeError("stock transfer unavailable")):
                    with self.assertRaisesRegex(RuntimeError, error):
                        qa.fund(probe, detail, Mock(), (132, 78, -217))
                self.assertIs(receipt["details"]["verdicts"].get("adopted_houses_certified"), expected)
                self.assertIs(ledger._failing_verdict(
                    receipt, "civilization-seed-qa", "adopted_houses_certified"), not expected)

    def test_birth_events_exclude_children_born_in_other_settlements(self):
        def member(uuid, birth_tick=None):
            runtime = {"settlement": 1, "household": "1-1"}
            if birth_tick is not None:
                runtime.update(birth_tick=birth_tick, birth_sequence=birth_tick * 65536 + 1,
                               birth_parents=["a", "b"])
            return {"uuid": uuid, "active": True, "payload": {
                "id": "minecraft:villager", "Health": 20,
                "krasnokamen:VillagerRuntime": runtime}}
        snapshot = {"read_only": True, "checkpoint_tick": 200, "globals": {
            "settlement/1": {"payload": {"value": {"id": 1, "name": "Test", "household_sequence": 3}}}},
            "entities": [member("a"), member("b"), member("baby", 150), member("child", 160)]}
        log = ("INFO settlement_audit: settlement_claim settlement=1 tick=100\n"
               "INFO settlement_audit: settlement_birth child=baby settlement=1 household=1-1 tick=150\n"
               "INFO settlement_audit: settlement_birth child=child settlement=1 household=1-1 tick=160\n")
        verify = lambda text, snap=snapshot, baby="baby": qa.verify_birth_snapshot(
            snap, "Test", 2, 4, baby, 120, text)
        self.assertTrue(verify(log)["verified"])
        self.assertFalse(verify(log.replace("child=child settlement=1", "child=child settlement=2"))["verified"])
        self.assertFalse(verify(log.replace("tick=160", "tick=100"))["verified"])
        self.assertFalse(verify(log, baby="unseen")["verified"])
        self.assertFalse(verify(log, {**snapshot, "entities": snapshot["entities"][:-1]})["verified"])
        self.assertFalse(verify(log.replace("settlement_claim", "missing_claim"))["verified"])
        self.assertFalse(qa.verify_birth_snapshot(snapshot, "Test", 2, 4, "baby", 155, log)["verified"])
        rebound = copy.deepcopy(snapshot)
        rebound["entities"][-1]["payload"]["krasnokamen:VillagerRuntime"]["settlement"] = 2
        self.assertFalse(verify(log, rebound)["verified"])
        # The event's household is the household at birth, and membership moves:
        # a child later split into 1-2 (D44) still proves its own birth.
        moved = copy.deepcopy(snapshot)
        moved["entities"][-1]["payload"]["krasnokamen:VillagerRuntime"]["household"] = "1-2"
        self.assertTrue(verify(log, moved)["verified"])
        # The id itself must be one this settlement allocated: a foreign
        # settlement's household, a sequence past the record's counter, a
        # non-canonical id, or a zero sequence proves nothing.
        for household in ("2-1", "1-4", "1-01", "1-0", "1-", "x-1"):
            with self.subTest(foreign_household=household):
                self.assertFalse(verify(log.replace("household=1-1", f"household={household}"))["verified"])

    def test_snapshot_birth_after_final_observation_needs_own_proof(self):
        def member(uuid, birth_tick=None):
            runtime = {"settlement": 1, "household": "1-1"}
            if birth_tick is not None:
                runtime.update(birth_tick=birth_tick, birth_sequence=birth_tick * 65536 + 1,
                               birth_parents=["a", "b"])
            return {"uuid": uuid, "active": True, "payload": {
                "id": "minecraft:villager", "Health": 20,
                "krasnokamen:VillagerRuntime": runtime}}
        snapshot = {"read_only": True, "checkpoint_tick": 200, "globals": {
            "settlement/1": {"payload": {"value": {"id": 1, "name": "Test", "household_sequence": 5}}}},
            "entities": [member("a"), member("b"), member("baby", 150), member("child", 155),
                         member("late", 160)]}
        log = ("INFO settlement_audit: settlement_claim settlement=1 tick=100\n"
               "INFO settlement_audit: settlement_birth child=baby settlement=1 household=1-1 tick=150\n"
               "INFO settlement_audit: settlement_birth child=child settlement=1 household=1-1 tick=155\n"
               "INFO settlement_audit: settlement_birth child=late settlement=1 household=1-1 tick=160\n")
        proof = qa.verify_birth_snapshot(snapshot, "Test", 2, 4, "baby", 120, log, observed_tick=155)
        self.assertTrue(proof["verified"], proof)
        self.assertEqual(proof["snapshot_members"], 5)
        self.assertEqual(proof["post_observation_births"], ["late"])
        # Without the final observation tick, the exact census remains required.
        self.assertFalse(qa.verify_birth_snapshot(snapshot, "Test", 2, 4, "baby", 120, log)["verified"])
        # An extra row already present at the final observation is not explained.
        self.assertFalse(qa.verify_birth_snapshot(snapshot, "Test", 2, 4, "baby", 120, log,
                                                  observed_tick=160)["verified"])
        self.assertFalse(qa.verify_birth_snapshot(snapshot, "Test", 2, 4, "baby", 120, log,
                                                  observed_tick=201)["verified"])
        # A post-observation row still needs its own matching, proven birth.
        self.assertFalse(qa.verify_birth_snapshot(
            snapshot, "Test", 2, 4, "baby", 120,
            log.replace("child=late settlement=1", "child=late settlement=2"),
            observed_tick=155)["verified"])
        extra = copy.deepcopy(snapshot)
        extra["entities"].append(member("stray"))
        self.assertFalse(qa.verify_birth_snapshot(extra, "Test", 2, 4, "baby", 120, log,
                                                  observed_tick=155)["verified"])

    def test_birth_provenance_survives_a_later_household_split(self):
        # Run 20261128T184023 (seed 24): the pictured baby was born into 1-1 at
        # tick 8704 and, as the member D44 split out of that household when it
        # had a child of its own at 57536, moved into 1-2. Comparing the event's
        # household with today's membership refused a run whose population grew
        # by two and whose audit log named both births.
        def member(uuid, household, birth_tick=None):
            runtime = {"settlement": 1, "household": household}
            if birth_tick is not None:
                runtime.update(birth_tick=birth_tick, birth_sequence=birth_tick * 65536 + 1,
                               birth_parents=["24360612", "63c408b1"])
            return {"uuid": uuid, "active": True, "payload": {
                "id": "minecraft:villager", "Health": 20,
                "krasnokamen:VillagerRuntime": runtime}}
        snapshot = {"read_only": True, "checkpoint_tick": 79846, "globals": {
            "settlement/1": {"payload": {"value": {"id": 1, "name": "village_00000001",
                                                   "household_sequence": 2}}}},
            "entities": [member("24360612", "1-1"), member("63c408b1", "1-1"),
                         member("baby", "1-2", 8704), member("grandchild", "1-2", 57536)]}
        log = ("INFO settlement_audit: settlement_claim settlement=1 tick=2907\n"
               "INFO settlement_audit: settlement_birth child=baby settlement=1 household=1-1 tick=8704\n"
               "INFO settlement_audit: settlement_birth child=grandchild settlement=1 household=1-2 tick=57536\n")
        proof = qa.verify_birth_snapshot(snapshot, "village_00000001", 2, 4, "baby", 3142, log)
        self.assertTrue(proof["verified"], proof)
        self.assertEqual(proof["births"], ["baby", "grandchild"])
        # The tick still binds the event: a household move cannot excuse a birth
        # record from another tick.
        self.assertFalse(qa.verify_birth_snapshot(
            snapshot, "village_00000001", 2, 4, "baby", 3142,
            log.replace("tick=8704", "tick=8705"))["verified"])

    HOUSE_BOUNDS = {"min": [3, 64, 6], "max": [8, 70, 10]}
    HOUSE_BED = (5.5, 65.5, 7.5)
    HOUSE_OBSERVER = {"x": 1.5, "y": 64.0, "z": 2.5}
    HOUSE_EGRESS = {"x": 4, "y": 64, "z": 3}

    def _house_capture_probe(self, *, already_open=False, egress_z=4.85, refused_leg=None):
        probe = Mock()
        probe.remaining.return_value = 300.0
        door = {"block_id": "minecraft:oak_door", "x": 4, "y": 65, "z": 6,
                "properties": {"half": "lower", "facing": "north",
                               "open": "true" if already_open else "false"}}
        player = dict(self.HOUSE_OBSERVER)
        observed = {}
        probe.observe.side_effect = lambda: {"player": dict(player), "target": observed}

        def navigate(name, args):
            if name == "minecraft_read_block":
                return door
            if name == "minecraft_scan_blocks":
                return {"blocks": [{"y": y, "collision_empty": y != 63, "fluid": {"empty": True}}
                                   for y in (63, 64, 65)]}
            if name == "minecraft_navigate_to_block":
                if all(args[axis] == self.HOUSE_EGRESS[axis] for axis in ("x", "y", "z")):
                    if refused_leg == "exit":
                        raise RuntimeError("target is unreachable")
                    player.update(x=4.5, y=64.0, z=egress_z)
                elif (args["x"], args["z"]) == (1, 2):
                    if refused_leg == "restore":
                        raise RuntimeError("target is unreachable")
                    if refused_leg != "false_restore_arrival":
                        player.update(self.HOUSE_OBSERVER)
                elif (args["x"], args["y"], args["z"]) == (5, 65, 7):
                    player.update(x=5.5, y=65.0, z=6.5)
                return {"arrived": True}
            if name == "minecraft_look" and player["z"] == 6.5:
                observed.update(type="block", x=5, y=65, z=7, block_id="minecraft:white_bed")
            return {}

        probe.call.side_effect = navigate
        return probe, door

    def test_house_capture_opens_both_halves_before_exact_bed_and_returns_outside(self):
        for already_open in (False, True):
            with self.subTest(already_open=already_open):
                probe, door = self._house_capture_probe(already_open=already_open)

                def capture(client, artifact, label):
                    waits = [call.args[1] for call in probe.call.call_args_list
                             if call.args[0] == "minecraft_wait_for_block_state"]
                    self.assertEqual(waits, [
                        {"x": 4, "y": 65 + offset, "z": 6, "block_id": "minecraft:oak_door",
                         "properties": {"half": half, "open": "true"}, "timeout_seconds": 10.0}
                        for offset, half in ((0, "lower"), (1, "upper"))])
                    self.assertEqual(probe.observe()["player"]["z"], 6.5)
                    return {"retained_path": "house.png"}

                with patch.object(qa.native_client, "capture", side_effect=capture):
                    shot = qa.capture_house(probe, "artifact", "house", self.HOUSE_BED, [door],
                                            building=self.HOUSE_BOUNDS)
                self.assertEqual(shot["retained_path"], "house.png")
                self.assertEqual(shot["observed_target"],
                                 {"type": "block", "x": 5, "y": 65, "z": 7, "block_id": "minecraft:white_bed"})
                self.assertLess(shot["observer_exterior"]["z"], self.HOUSE_BOUNDS["min"][2])
                uses = [call.args for call in probe.call.call_args_list
                        if call.args[0] == "minecraft_use_item_on"]
                self.assertEqual(uses, [] if already_open else [
                    ("minecraft_use_item_on", {"x": 4, "y": 65, "z": 6,
                                              "face": "south", "hand": "main_hand"})])
                self.assertEqual(probe.observe()["player"], self.HOUSE_OBSERVER)

    def test_house_capture_rejects_arrival_inside_the_certified_house(self):
        probe, door = self._house_capture_probe(egress_z=6.415)
        with patch.object(qa, "capture_target", return_value={"retained_path": "house.png"}):
            with self.assertRaisesRegex(RuntimeError, "observer did not cross exterior boundary z=6"):
                qa.capture_house(probe, "artifact", "house", self.HOUSE_BED, [door],
                                 building=self.HOUSE_BOUNDS)

    def test_house_capture_propagates_refused_walk_without_teleporting(self):
        for leg in ("exit", "restore"):
            with self.subTest(leg=leg):
                probe, door = self._house_capture_probe(refused_leg=leg)
                teleport = Mock()
                with patch.object(qa, "capture_target", return_value={"retained_path": "house.png"}):
                    with self.assertRaisesRegex(RuntimeError, "target is unreachable"):
                        qa.capture_house(probe, "artifact", "house", self.HOUSE_BED, [door],
                                         building=self.HOUSE_BOUNDS, teleport=teleport)
                teleport.assert_not_called()

    def test_house_capture_refuses_an_unobserved_walking_restore(self):
        probe, door = self._house_capture_probe(refused_leg="false_restore_arrival")
        with patch.object(qa, "capture_target", return_value={"retained_path": "house.png"}):
            with self.assertRaisesRegex(RuntimeError, "house observer did not return"):
                qa.capture_house(probe, "artifact", "house", self.HOUSE_BED, [door],
                                 building=self.HOUSE_BOUNDS)

    def test_house_capture_refuses_missing_or_changed_entrance_before_capture(self):
        probe = Mock()
        probe.remaining.return_value = 300.0
        probe.observe.return_value = {"player": {"x": 1.5, "y": 64.0, "z": 2.5}}
        door = {"block_id": "minecraft:oak_door", "x": 4, "y": 65, "z": 6,
                "properties": {"half": "lower"}}
        probe.call.return_value = {"block_id": "minecraft:air"}
        with patch.object(qa, "capture_target") as capture:
            with self.assertRaisesRegex(RuntimeError, "no received entrance door"):
                qa.capture_house(probe, "artifact", "house", self.HOUSE_BED, [],
                                 building=self.HOUSE_BOUNDS)
            with self.assertRaisesRegex(RuntimeError, "entrance changed"):
                qa.capture_house(probe, "artifact", "house", self.HOUSE_BED, [door],
                                 building=self.HOUSE_BOUNDS)
        capture.assert_not_called()

    def test_building_capture_uses_supported_exterior_not_sealed_volume_midpoint(self):
        building = {"id": 4294967302, "kind": "builder",
                    "min": [148, 75, -262], "max": [152, 78, -256]}
        # Received column from the failed seed-24 Builder capture: y77 has
        # air below it; y76 has the cobblestone floor and two clear cells.
        column = [{"x": 150, "y": y, "z": -259, "block_id": block,
                   "collision_empty": empty, "fluid": {"empty": True}}
                  for y, block, empty in (
                      (75, "minecraft:cobblestone", False),
                      (76, "minecraft:air", True),
                      (77, "minecraft:air", True),
                      (78, "minecraft:birch_slab", False))]
        # An exterior supported column is an observer-fixture input, not a
        # claim that the recorded interior is reachable through its closed door.
        exterior = [{**block, "z": -255} for block in column]
        blocks = column + exterior
        class NavigationRequested(Exception):
            pass
        probe = Mock()
        probe.remaining.return_value = 300.0
        probe.observe.return_value = {"player": {"x": 131.9, "y": 76.9375, "z": -215.5}}
        def call(name, arguments):
            if name == "minecraft_scan_blocks":
                return {"blocks": blocks, "truncated": False}
            if name == "minecraft_navigate_to_block":
                raise NavigationRequested(arguments)
            return {}
        probe.call.side_effect = call
        with self.assertRaises(NavigationRequested) as navigation:
            qa.capture_target(probe, "artifact", "builder", (150.5, 77.0, -258.5), building=building)
        self.assertEqual(navigation.exception.args[0],
                         {"x": 150, "y": 76, "z": -255, "timeout_seconds": 120.0})

    def test_building_capture_refuses_a_column_without_supported_standing_space(self):
        probe = Mock()
        probe.remaining.return_value = 300.0
        probe.observe.return_value = {"player": {"x": 131.9, "y": 76.9375, "z": -215.5}}
        probe.call.return_value = {"blocks": [
            {"x": 150, "y": y, "z": -255, "collision_empty": True, "fluid": {"empty": True}}
            for y in range(74, 81)], "truncated": False}
        with self.assertRaisesRegex(RuntimeError, "supported standing"):
            qa.capture_target(probe, "artifact", "builder", (150.5, 77.0, -258.5),
                              building={"min": [148, 75, -262], "max": [152, 78, -256]})
        self.assertNotIn("minecraft_navigate_to_block",
                         [call.args[0] for call in probe.call.call_args_list])

    def test_baby_aim_retries_while_a_wall_stands_between_observer_and_baby(self):
        probe = Mock()
        baby = {"entity_id": 17, "entity_uuid": "new", "entity_type": "minecraft:villager",
                "received_baby": True, "x": 0, "y": 65.12, "z": 4}
        probe.call.side_effect = lambda name, args=None: {
            "entities": [baby], "visible_count": 1, "truncated": False, "next_cursor": None
        } if name == "minecraft_list_entities" else {}
        wall = {"type": "block", "x": 1, "y": 65, "z": 2}
        hit = {"type": "entity", "entity_uuid": "new"}
        player = {"x": 0, "y": 64, "z": 0}
        probe.observe.side_effect = [
            {"player": player},                              # initial position
            {"player": player}, {"target": wall},            # attempt 1: occluded
            {"player": player}, {"target": wall},            # attempt 2: occluded
            {"player": player}, {"target": hit},             # attempt 3: seen
        ]
        with patch.object(qa.native_client, "capture", return_value={"retained_path": "baby.png"}):
            result = qa.capture_target(probe, "artifact", "baby", (0, 65.62, 4), entity=baby)
        self.assertEqual(result["observed_target"], hit)
        approaches = [c for c in probe.call.call_args_list if c.args[0] == "minecraft_approach_entity"]
        self.assertEqual(len(approaches), 3)

    def test_baby_beyond_the_walking_observer_gets_the_observer_teleported_and_returned(self):
        baby = {"entity_id": 17, "entity_uuid": "new", "entity_type": "minecraft:villager",
                "received_baby": True, "x": 160.5, "y": 75.0, "z": -280.5}
        replies = iter([{"in_reach": False}, {"in_reach": True}])

        def call(name, args=None):
            if name == "minecraft_list_entities":
                return {"entities": [baby], "visible_count": 1, "truncated": False, "next_cursor": None}
            if name == "minecraft_approach_entity":
                return next(replies)
            return {}

        probe = Mock()
        probe.call.side_effect = call
        player = {"x": 131.0, "y": 77.0, "z": -215.0}
        hit = {"type": "entity", "entity_uuid": "new"}
        probe.observe.side_effect = [{"player": player}, {"player": player}, {"target": hit}]
        teleport = Mock()
        with patch.object(qa.native_client, "capture", return_value={"retained_path": "baby.png"}):
            result = qa.capture_target(probe, "artifact", "baby", (160.5, 75.5, -280.5),
                                       entity=baby, teleport=teleport)
        self.assertTrue(result["observer_teleported"])
        # The capture stands beside the baby (first BABY_TELEPORT_SIDES entry,
        # +1.5 x): from the baby's own block the client sees its own body and the
        # report showed the wall. The return teleport goes back to the walker.
        self.assertEqual([c.args for c in teleport.call_args_list],
                         [(162.0, 75.0, -280.5), (131.0, 77.0, -215.0)])

    def test_occluded_baby_capture_leaves_the_founding_workstation_columns_readable(self):
        # Sprint 3000: the baby aim teleported five chunks away, then hit a wall.
        home = (131.5, 78.0, -217.5)
        player = home
        pending_return = None
        moves = []
        bank_chunks = {(7, -14), (8, -14)}
        loaded = bank_chunks.copy()
        baby = {"entity_id": 17, "entity_uuid": "new", "entity_type": "minecraft:villager",
                "received_baby": True, "x": 120.5, "y": 71.69, "z": -291.5}
        census = {"entities": [baby], "visible_count": 1, "truncated": False}
        wall = {"type": "block", "x": 119, "y": 71, "z": -292}
        furnace = {"x": 134, "y": 78, "z": -217, "block_id": "minecraft:furnace"}

        def console(_, command):
            nonlocal player, pending_return
            verb, username, *coords = command.split()
            self.assertEqual((verb, username), ("tp", qa.village.USERNAME))
            destination = tuple(map(float, coords))
            moves.append(destination)
            if destination == home:
                pending_return = destination
            else:
                player = destination
                loaded.clear()

        def mcp(name, args):
            nonlocal player
            if name == "minecraft_observe":
                return {"player": dict(zip(("x", "y", "z"), player)), "target": wall,
                        "state_version": 1 if player != home else 2, "in_play": True}
            if name == "minecraft_list_entities":
                return census
            if name == "minecraft_approach_entity":
                return {"in_reach": bool(moves)}
            if name == "minecraft_wait_for_state_change":
                self.assertEqual(args["observed_version"], 1)
                self.assertEqual(pending_return, home)
                player = pending_return
                return {}
            if name == "minecraft_wait_for_loaded_block":
                chunk = (args["x"] // 16, args["z"] // 16)
                self.assertEqual(player, home)
                self.assertIn(chunk, bank_chunks)
                loaded.add(chunk)
                return {}
            if name == "minecraft_scan_blocks":
                x, y, z = (args[f"min_{axis}"] for axis in ("x", "y", "z"))
                if (x // 16, z // 16) not in loaded:
                    raise RuntimeError(f"client chunk is not loaded at {x}, {y}, {z}")
                return {"blocks": [furnace] if (x, z) == (134, -217) else []}
            self.assertIn(name, {"minecraft_close_screen", "minecraft_look", "minecraft_wait_ticks"})
            return {}

        with tempfile.TemporaryDirectory() as tmp, patch.object(qa.item_merge, "_console", side_effect=console):
            root = Path(tmp)
            log = root / "server.log"
            log.write_text("settlement_audit: settlement_claim settlement=1 tick=100\n"
                           "settlement_audit: settlement_birth child=new settlement=1 household=1-1 tick=150\n")
            probe = qa.ProbeSteps(Mock(call_tool=Mock(side_effect=mcp)), root, 120.0, "civilization")
            detail = {"baseline_server_tick": 120}
            qa.observe_baby(probe, root, detail, census, 3000, Mock(), log)
            self.assertEqual(moves[0], (122.0, 71.69, -291.5))
            self.assertIn("baby occluded or out of reach", detail["baby_capture_misses"][0]["reason"])
            self.assertEqual(qa.workstation_blocks(probe, (132, 78, -217)), [furnace])
            self.assertEqual(player, home)

    def test_sparse_building_whose_centre_aim_misses_is_aimed_at_the_nearest_solid_block(self):
        # Seed-24 Lumber camp (runs 0yj9abeh, p1pmn34d): the centre-nearest solid
        # block gave {'type': 'none'} from the exterior stand; a solid block
        # nearer the observer is in reach and inside the certificate.
        building = {"id": 4294967303, "kind": "lumber_camp",
                    "min": [150, 75, -262], "max": [156, 79, -256]}
        floor = [{"x": 150, "y": y, "z": -255, "block_id": block,
                  "collision_empty": empty, "fluid": {"empty": True}}
                 for y, block, empty in ((75, "minecraft:cobblestone", False),
                                         (76, "minecraft:air", True),
                                         (77, "minecraft:air", True),
                                         (78, "minecraft:birch_slab", False))]
        solid = [{"x": 153, "y": 77, "z": -259}, {"x": 150, "y": 76, "z": -256}]
        looks = []
        probe = Mock()
        probe.remaining.return_value = 300.0
        def observe():
            seen = {"type": "none"}
            if len(looks) >= 2:
                seen = {"type": "block", "x": 150, "y": 76, "z": -256}
            return {"player": {"x": 150.5, "y": 76.0, "z": -254.5}, "target": seen}
        probe.observe.side_effect = observe
        def call(name, arguments):
            if name == "minecraft_scan_blocks":
                return {"blocks": floor, "truncated": False}
            if name == "minecraft_look":
                looks.append(arguments)
            return {}
        probe.call.side_effect = call
        with patch.object(qa.native_client, "capture", return_value={}):
            result = qa.capture_target(probe, "artifact", "building", (153.5, 77.5, -258.5),
                                       building=building, solid=solid)
        self.assertEqual(len(looks), 2, "the missed centre aim is followed by the nearest solid block")
        self.assertEqual(result["observed_target"], {"type": "block", "x": 150, "y": 76, "z": -256})

    def test_sparse_building_aim_waits_while_a_resident_stands_in_the_line_of_sight(self):
        # Seed-24 run chswt0i9: a villager walked through the aim at the Lumber
        # camp and the capture aborted on the occluder; it passes, so aim again.
        building = {"min": [150, 75, -262], "max": [156, 79, -256]}
        floor = [{"x": 150, "y": y, "z": -255, "block_id": block,
                  "collision_empty": empty, "fluid": {"empty": True}}
                 for y, block, empty in ((75, "minecraft:cobblestone", False),
                                         (76, "minecraft:air", True), (77, "minecraft:air", True),
                                         (78, "minecraft:birch_slab", False))]
        solid = [{"x": 153, "y": 77, "z": -259}]
        waits = []
        probe = Mock()
        probe.remaining.return_value = 300.0
        def observe():
            seen = {"type": "entity", "entity_uuid": "walker"}
            if len(waits) >= 2:
                seen = {"type": "block", "x": 153, "y": 77, "z": -259}
            return {"player": {"x": 150.5, "y": 76.0, "z": -254.5}, "target": seen}
        probe.observe.side_effect = observe
        def call(name, arguments):
            if name == "minecraft_scan_blocks":
                return {"blocks": floor, "truncated": False}
            if name == "minecraft_wait_ticks":
                waits.append(arguments)
            return {}
        probe.call.side_effect = call
        with patch.object(qa.native_client, "capture", return_value={}):
            result = qa.capture_target(probe, "artifact", "building", (153.5, 77.5, -258.5),
                                       building=building, solid=solid)
        self.assertEqual(len(waits), 2)
        self.assertEqual(result["observed_target"]["type"], "block")

    def test_building_the_walking_observer_cannot_reach_is_observed_from_a_teleport(self):
        # Seed-24 run m8v6480s: navigate_to_block answered "target is unreachable
        # from the current loaded client position" for the Lumber camp stand.
        building = {"min": [150, 75, -262], "max": [156, 79, -256]}
        floor = [{"x": 150, "y": y, "z": -255, "block_id": block,
                  "collision_empty": empty, "fluid": {"empty": True}}
                 for y, block, empty in ((75, "minecraft:cobblestone", False),
                                         (76, "minecraft:air", True), (77, "minecraft:air", True),
                                         (78, "minecraft:birch_slab", False))]
        player = {"x": 131.0, "y": 77.0, "z": -215.0}
        probe = Mock()
        probe.remaining.return_value = 300.0
        probe.observe.side_effect = lambda: {
            "player": player, "target": {"type": "block", "x": 153, "y": 77, "z": -259}}
        def call(name, arguments):
            if name == "minecraft_scan_blocks":
                return {"blocks": floor, "truncated": False}
            if name == "minecraft_navigate_to_block":
                raise RuntimeError("minecraft_navigate_to_block failed: target is unreachable")
            return {}
        probe.call.side_effect = call
        teleport = Mock()
        with patch.object(qa.native_client, "capture", return_value={}):
            result = qa.capture_target(probe, "artifact", "building", (153.5, 77.5, -258.5),
                                       building=building, solid=[{"x": 153, "y": 77, "z": -259}],
                                       teleport=teleport)
        self.assertTrue(result["observer_teleported"])
        self.assertEqual(teleport.call_args_list[-1].args, (131.0, 77.0, -215.0))

    def test_sparse_building_with_no_solid_block_in_reach_still_refuses_a_screenshot(self):
        building = {"min": [150, 75, -262], "max": [156, 79, -256]}
        probe = Mock()
        probe.remaining.return_value = 300.0
        probe.observe.return_value = {"player": {"x": 150.5, "y": 76.0, "z": -254.5},
                                      "target": {"type": "none"}}
        probe.call.return_value = {"blocks": [
            {"x": 150, "y": y, "z": -255, "block_id": block, "collision_empty": empty,
             "fluid": {"empty": True}}
            for y, block, empty in ((75, "minecraft:cobblestone", False),
                                    (76, "minecraft:air", True), (77, "minecraft:air", True),
                                    (78, "minecraft:birch_slab", False))], "truncated": False}
        with patch.object(qa.native_client, "capture") as capture:
            with self.assertRaisesRegex(RuntimeError, "occluded or out of reach"):
                qa.capture_target(probe, "artifact", "building", (153.5, 77.5, -258.5),
                                  building=building, solid=[{"x": 153, "y": 77, "z": -259}])
        capture.assert_not_called()

    def test_sparse_building_is_aimed_at_a_solid_block_not_its_air_centre(self):
        building = {"min": [113, 72, -226], "max": [119, 76, -220]}
        solid = [{"x": 113, "y": 72, "z": -226}, {"x": 116, "y": 73, "z": -223}, {"x": 119, "y": 76, "z": -220}]
        self.assertEqual(qa.building_aim_point(building, solid), (116.5, 73.5, -222.5))
        self.assertEqual(qa.building_aim_point(building, []), (116.5, 74.5, -222.5))

    def test_simulation_wait_uses_scenario_deadline_not_mcp_request_cap(self):
        with patch("tools.harness.backends.probe_steps.time.monotonic", return_value=100.0):
            probe = qa.ProbeSteps(Mock(), None, 7200.0, "sprint")
        with patch("tools.harness.backends.probe_steps.time.monotonic", return_value=300.0):
            self.assertEqual(probe.remaining(), 120.0)
            self.assertEqual(probe.remaining(limit=None), 7000.0)
        with patch("tools.harness.backends.probe_steps.time.monotonic", return_value=7300.0):
            with self.assertRaisesRegex(TimeoutError, "sprint deadline expired"):
                probe.remaining(limit=None)

    def empty_server_log(self) -> Path:
        path = Path(self.enterContext(tempfile.TemporaryDirectory())) / "server.log"
        path.touch()
        return path

    @staticmethod
    def _project_dialog_status(*paragraphs: str) -> dict:
        # Status dialog node order from 20261204T103507-civilization-seed-qa-3w29mn4x.
        nodes = [
            {"id": "screen/background", "role": "presentation", "label": ""},
            {"id": "dialog/title", "role": "text", "label": "Status"},
            {"id": "dialog/action/2", "role": "button", "label": "Close"},
            *({"id": f"dialog/body/{i}", "role": "text", "label": label}
              for i, label in enumerate(paragraphs)),
            {"id": "dialog/action/0", "role": "button", "label": "Storage"},
            {"id": "dialog/action/1", "role": "button", "label": "Back"},
        ]
        return {"buildings_now": [], "project_ui": nodes,
                "projects": village._project_progress({"ui_nodes": nodes}, clipped_ok=True)}

    def _retained_road_status(self, header: str, second_done: int = 0,
                              second_builder: str = "Елена") -> dict:
        # Road labels from the retained tick 1998 dialog, varied by the tests.
        return self._project_dialog_status(
            header,
            "Road L1 · Prepared\n0/16\n130 76 -229\nBuilder: Ирина",
            f"Road L1 · Prepared\n{second_done}/6\n130 76 -218\nBuilder: {second_builder}",
        )

    def observe(self, sprint, error="completion event awaited", workstations=(),
                read_container=None, wait=None, planner=None, *, server_log=None,
                census=None, building_scan=None, console=None, member_counts=None, game_time=None,
                workstation_scan=None):
        """Drive scenario() through its snapshots until the expected error."""
        if server_log is None:
            server_log = self.empty_server_log()
        player = {"player": {"x": 1.0, "y": 70.0, "z": 1.0}}
        with patch("tools.harness.backends.probe_steps.time.monotonic", return_value=100.0):
            probe = qa.ProbeSteps(Mock(), None, 7200.0, "sprint")
        probe.wait = Mock(side_effect=wait or (lambda *_, **__: player))
        probe.observe = Mock(return_value=player)
        probe.call = Mock(return_value={
            "entities": [], "visible_count": 0, "truncated": False, "next_cursor": None,
        })

        def empty_planner(probe, detail, chest, read_container, capture, **_kwargs):
            capture()
            return {"buildings_now": []}

        def send(probe, command):
            if command == "settlement list":
                return ["Settlements: Test."]
            if command == "settlement claim":
                return ["Claimed Test"]
            members = next(member_counts) if member_counts is not None and command.startswith("settlement info") else 5
            return [f"Test | owner=autonomous anchor=[1, 70, 1] members={members}"]

        stations = iter([[], *([list(workstations)] if workstations else [])])
        detail = {}
        with patch.object(qa.time, "monotonic", return_value=100.0), \
             patch.object(qa, "walk_to_village", return_value=player), \
             patch.object(qa.village, "_send", side_effect=send), \
             patch.object(qa.village, "_recent_chat", side_effect=lambda lines, _: lines), \
             patch.object(qa.village, "_founding_storage", return_value=(1, 70, 1)), \
             patch.object(qa.village, "_open_chest", return_value={}), \
             patch.object(qa, "fund", side_effect=lambda p, d, s, c: d.update(certified_buildings_before_stock=[])), \
             patch.object(qa.item_merge, "_console", side_effect=console), \
             patch.object(qa.native_client, "capture", return_value={"path": "frame.png"}), \
             patch.object(qa.village, "_planner_status", side_effect=planner or empty_planner), \
             patch.object(qa.village, "_probe_ecology", return_value={}), \
             patch.object(qa.village, "_gametime", return_value=0, side_effect=game_time), \
             patch.object(qa, "gated_census", side_effect=census or (
                 lambda _: {"entities": [], "truncated": False})), \
             patch.object(qa, "building_blocks", side_effect=building_scan or (lambda *_: [])), \
             patch.object(qa, "workstation_blocks", side_effect=workstation_scan or (lambda *_: next(stations, []))), \
             patch.object(qa, "baseline_server_tick", return_value=120), \
             patch.object(qa.item_merge, "_sprint", side_effect=sprint):
            with self.assertRaisesRegex(RuntimeError, error):
                qa.scenario(probe, detail, "artifact", Mock(), server_log, read_container or Mock())
        return detail

    def test_new_house_milestone_captures_exact_bed_through_closed_entrance(self):
        # Exercise the scenario's dispatch, not just the entrance helper. The
        # certificate follows a previously observed authored House L1 project.
        house = {"id": 4294967311, "kind": "house", "level": 1, "natural": False,
                 "min": [1, 70, 1], "max": [7, 74, 7]}
        project = {"blueprint": "house", "level": 1, "origin": [1, 70, 1],
                   "phase": "Building", "done": 260, "total": 261}
        closed_door = {"block_id": "minecraft:oak_door", "x": 4, "y": 71, "z": 7,
                       "properties": {"half": "lower", "facing": "north", "open": "false"}}
        bed = {"block_id": "minecraft:white_bed", "x": 2, "y": 71, "z": 2}
        bed_cell = (2, 71, 2)
        bed_hit = {"type": "block", "x": 2, "y": 71, "z": 2}
        outside = {"x": 4.5, "y": 71.0, "z": 9.5}
        received = {"player": outside, "target": {}}
        door_open = False
        open_halves = set()

        def client_call(method, args):
            nonlocal door_open
            if method == "minecraft_read_block":
                return closed_door
            if method == "minecraft_use_item_on" and (args["x"], args["y"], args["z"]) == (4, 71, 7):
                door_open = True
            if method == "minecraft_wait_for_block_state" and door_open:
                open_halves.add(args["properties"]["half"])
            if method == "minecraft_scan_blocks":
                # The south entrance faces inward; the supported exit is beyond max Z.
                if args["min_x"] == 4 and args["min_z"] > house["max"][2]:
                    return {"blocks": [{"y": y, "collision_empty": y != 70, "fluid": {"empty": True}}
                                       for y in (70, 71, 72)]}
                return {"blocks": []}
            if method == "minecraft_navigate_to_block":
                cell = tuple(args[axis] for axis in ("x", "y", "z"))
                if cell == bed_cell and open_halves != {"lower", "upper"}:
                    raise RuntimeError("bed route blocked by the closed entrance")
                received["player"] = {"x": cell[0] + 0.5, "y": float(cell[1]), "z": cell[2] + 0.5}
            if method == "minecraft_look":
                received["target"] = bed_hit
            return {}

        def planner(probe, detail, _chest, _reader, capture, **_kwargs):
            capture()
            if not detail["snapshots"]:
                return {"buildings_now": [], "projects": [project]}
            probe.call.side_effect = client_call
            probe.observe.side_effect = lambda: received
            return {"buildings_now": [], "projects": []}

        scans = iter([[], [{"building": house, "blocks": [closed_door, bed]}]])
        sprint = Mock(side_effect=["", RuntimeError("completion event awaited")])

        detail = self.observe(sprint, planner=planner, building_scan=lambda *_: next(scans))
        self.assertTrue(detail["verdicts"]["new_house"])
        shot = detail["milestones"]["new_house"]["screenshot"]
        self.assertEqual(shot["observed_target"], bed_hit)
        self.assertGreater(shot["observer_exterior"]["z"], house["max"][2] + 1)
        self.assertEqual(received["player"], outside)

    def test_canonical_farm_verdict_requires_a_full_day_from_the_material_card(self):
        observed_game_tick = 1000
        status = {
            "buildings_now": ["Buildings: #1 storage level 1 [1, 70, 1]-[3, 73, 3]"],
            "project_ui": [
                {"id": "dialog/body/0", "label": "Active projects: 0/8\nPending orders: 1/8\nHead: Farm L1"},
                {"id": "dialog/body/1", "label": "Pending #1: Farm L1 · not enough: minecraft:wheat_seeds x12"},
                {"id": "dialog/body/2", "label": "Missing:\nWheat Seeds ×12\n"},
            ],
            "storage_now": {},
        }

        def sprint(_server, _log, ticks, _timeout):
            nonlocal observed_game_tick
            observed_game_tick += ticks

        cases = [
            (None, "sustained unchanged project status and buildings", None),
            ("Wheat Seeds ×12\nneeds a farm",
             "assertion failed: first_farm_gets_seeds_from_cleared_ground", False),
            # The Status node's own text is not the material card: it must not
            # manufacture the Farm verdict (or any verdict) on its own.
            ("Missing:\nWheat Seeds ×12\n", "sustained unchanged project status and buildings", None),
        ]
        for card, failure, expected in cases:
            with self.subTest(card=card):
                observed_game_tick = 1000

                def planner(_probe, _detail, _chest, _reader, capture, *, observe_first_farm=False, **_kwargs):
                    capture()
                    return {**status, "farm_seed_card": card} if observe_first_farm else status

                detail = self.observe(sprint, failure, planner=planner, game_time=lambda _: observed_game_tick)
                self.assertIs(detail["verdicts"].get("first_farm_gets_seeds_from_cleared_ground"), expected)

    def test_canonical_farm_turns_green_only_after_funding_and_certification(self):
        """One canonical row-signal series: the exact material card is sampled while no
        Farm exists, the 12-seed funding peak is recorded, and only the certified
        authored Farm turns the original signal True."""
        observed_game_tick = 1000
        storage_line = "Buildings: #1 storage level 1 [1, 70, 1]-[3, 73, 3]"
        farmer_building = {"id": 2, "kind": "farmer", "level": 1,
                           "min": [1, 70, 1], "max": [7, 74, 10], "natural": False}
        farm_project = {"blueprint": "farm", "level": 1, "origin": [1, 70, 1]}
        stage = {"name": "pending"}
        sampled = []

        def planner(_probe, _detail, _chest, _reader, capture, *, observe_first_farm=False, **_kwargs):
            capture()
            sampled.append(observe_first_farm)
            if stage["name"] == "pending":
                stage["name"] = "funded"
                return {"buildings_now": [storage_line], "project_ui": [], "projects": [],
                        "storage_now": {}, "farm_seed_card": "Wheat Seeds ×12\ncollecting seeds by clearing grass"}
            if stage["name"] == "funded":
                stage["name"] = "certified"
                return {"buildings_now": [storage_line], "project_ui": [], "projects": [],
                        "storage_now": {"minecraft:wheat_seeds": 12}, "farm_seed_card": None}
            return {"buildings_now": [storage_line,
                                      "Buildings: #2 farmer level 1 [1, 70, 1]-[7, 74, 10]"],
                    "project_ui": [], "projects": [farm_project],
                    "storage_now": {"minecraft:wheat_seeds": 12}, "farm_seed_card": None}

        def sprint(_server, _log, ticks, _timeout):
            nonlocal observed_game_tick
            observed_game_tick += ticks

        def building_scan(_probe, lines, _server, _diagnostic):
            return ([{"building": farmer_building, "blocks": []}]
                    if any("farmer" in line for line in lines) else [])

        # The milestone screenshot of the completed Farm is not this signal's seam.
        with patch.object(qa, "capture_target", return_value={"path": "frame.png"}):
            detail = self.observe(sprint, "sustained unchanged project status and buildings",
                                  planner=planner, building_scan=building_scan,
                                  game_time=lambda _: observed_game_tick)
        self.assertTrue(sampled and all(sampled))
        self.assertIs(detail["verdicts"]["first_farm_gets_seeds_from_cleared_ground"], True)
        rows = detail["row_signals"]
        certified = next(i for i, row in enumerate(rows) if row["farm_certified"] is True)
        signal = qa.civ_row_signals.SIGNALS["first_farm_gets_seeds_from_cleared_ground"]
        self.assertIsNone(signal(rows[:certified]),
                          "funding without a certified Farm cannot turn the signal green")
        self.assertEqual(rows[0]["farm_seed_card"], "Wheat Seeds ×12\ncollecting seeds by clearing grass")
        self.assertTrue(any(row["storage"] == {"minecraft:wheat_seeds": 12} for row in rows[:certified]))
        self.assertIsNotNone(rows[certified]["authored_farm"])

    def test_empty_status_with_a_new_remote_store_keeps_the_snapshot(self):
        # Final native observation at sprint 96000, 20261129T104856.
        start = (132.28634217637835, 76.9375, -215.5)
        player = dict(zip(("x", "y", "z"), start))
        storage = [{"x": 30, "y": 69, "z": -166, "block_id": "minecraft:barrel"},
                   {"x": 33, "y": 69, "z": -166, "block_id": "minecraft:barrel"}]
        dialog = {"screen": {"class": village.DIALOG_CLASS, "open": True, "title": "Status"},
                  "ui_nodes": [
                      {"id": "dialog/title", "label": "Status"},
                      {"id": "dialog/body/0", "label": "Active projects: 0/8\nPending orders: 0/8\nHead: none"},
                      {"id": "dialog/body/1", "label": "No active project; no queued order."},
                      {"id": "dialog/action/0", "label": "Storage"},
                      {"id": "dialog/action/1", "label": "Back"},
                      {"id": "dialog/action/2", "label": "Close"},
                  ]}
        loaded = set()
        waited_for_storage = set()
        moves = []
        planner_status = village._planner_status

        def console(_server, command):
            if command.startswith("tp "):
                destination = tuple(map(float, command.split()[2:]))
                moves.append(destination)
                player.update(zip(("x", "y", "z"), destination))
                loaded.clear()

        def remote():
            return abs(player["x"] - 31) <= 16 and abs(player["z"] - (-166)) <= 16

        def client_call(name, arguments):
            if name == "minecraft_wait_for_loaded_block":
                cell = (arguments["x"], arguments["z"])
                if 28 <= cell[0] <= 34 and -168 <= cell[1] <= -164:
                    if not remote():
                        raise RuntimeError('minecraft_wait_for_loaded_block failed: {"code": "client '
                                           'block did not reach expected state at 28, 68, -168"}')
                    waited_for_storage.add(cell[0] // 16)
                loaded.add((cell[0] // 16, cell[1] // 16))
            if name == "minecraft_scan_blocks":
                if not remote() or not {(1, -11), (2, -11)} <= loaded:
                    raise RuntimeError('minecraft_scan_blocks failed: {"code": "client chunk is not '
                                       'loaded at 28, 68, -168"}')
                return {"blocks": storage, "truncated": False}
            return {}

        def read_container(pos):
            self.assertTrue(remote(), f"server read at {pos} requires the observer still at Storage")
            return {"minecraft:birch_log": {(30, 69, -166): 4, (33, 69, -166): 6}[pos]}

        def planner(probe, detail, _chest, reader, capture, **kwargs):
            pages = iter([
                {"screen": {"class": village.CONTAINER_CLASS}, "container": {"slots": [{"name": "House L1"}]}},
                {"screen": {"class": village.CONTAINER_CLASS}, "container": {"slots": [{"name": "Active projects: 0/8"}]}},
                dialog,
            ])

            def wait(predicate, label, **_kwargs):
                page = next(pages)
                self.assertTrue(predicate(page), label)
                return page

            def send(_probe, command):
                if command == "settlement building list":
                    return ["Buildings: #4294967313 storage level 1 [28, 68, -168]-[34, 71, -164]"]
                self.assertEqual(command, "settlement menu projects")
                return []

            with patch.object(probe, "call", side_effect=client_call), \
                 patch.object(probe, "wait", side_effect=wait), \
                 patch.object(probe, "observe", side_effect=lambda: {"player": dict(player)}), \
                 patch.object(village, "_send", side_effect=send), \
                 patch.object(village, "_open_chest", return_value={0: {"item_id": "minecraft:bread", "count": 2}}):
                return planner_status(probe, detail, (132, 78, -217), reader, capture, **kwargs)

        detail = self.observe(Mock(side_effect=RuntimeError("completion event awaited")),
                              read_container=read_container, planner=planner, console=console)
        status = detail["snapshots"][0]["planner"]
        self.assertEqual(status["projects"], [])
        self.assertEqual(status["storage_now"], {"minecraft:birch_log": 10, "minecraft:bread": 2})
        self.assertTrue(detail["storage_observation"]["complete"])
        self.assertEqual(waited_for_storage, {1, 2})
        self.assertEqual(len(moves), 2, "all remote containers are read on one observer visit")
        self.assertEqual(moves[-1], start)

    def test_birth_audit_recovers_a_baby_when_one_baseline_resident_was_not_received(self):
        # k7n76w9i: four of five starting residents were in the bell client's
        # census. Both later births arrived, but the incomplete baseline
        # suppressed any attempt to take the required screenshot.
        def villager(uuid, baby=False):
            return {"entity_type": "minecraft:villager", "entity_uuid": uuid, "received_baby": baby}

        residents = [villager("generated-baby", True), *(villager(str(i)) for i in range(3))]
        born = villager("audited-newborn", True)
        census = iter([{"entities": residents, "truncated": False}] * 2 + [
            {"entities": [*residents, villager("pre-baseline", True),
                          villager("other-town", True), born], "truncated": False},
        ])
        witness = []
        attempted_before_scan = []

        def capture(probe, artifact, baby, advanced, teleport):
            witness.append(baby["entity_uuid"])
            return {"entity": baby, "screenshot": {"retained_path": "newborn.png"}}, None

        def blocks(*args):
            attempted_before_scan.extend(witness)
            return []

        with tempfile.TemporaryDirectory() as tmp, patch.object(qa, "capture_baby", side_effect=capture):
            log = Path(tmp) / "server.log"
            log.write_text(
                "INFO settlement_audit: settlement_claim settlement=1 tick=100\n"
                "INFO settlement_audit: settlement_birth child=pre-baseline settlement=1 household=1-1 tick=120\n"
                "INFO settlement_audit: settlement_birth child=other-town settlement=2 household=2-1 tick=130\n"
                "INFO settlement_audit: settlement_birth child=audited-newborn settlement=1 household=1-1 tick=150\n"
            )
            detail = self.observe(Mock(side_effect=RuntimeError("completion event awaited")),
                                  server_log=log, census=lambda _: next(census), building_scan=blocks)
        self.assertEqual(witness, ["audited-newborn"])
        self.assertEqual(attempted_before_scan, witness)
        self.assertEqual(detail["baby_observation"]["entity"], born)

    def test_changing_dialog_header_does_not_hide_stalled_active_projects(self):
        # Retained native dialog at tick 1998: `dialog/body/0` is the aggregate
        # header and the two Prepared roads are `dialog/body/1`-`2`, already
        # parsed into `projects`. The header churns on every read below while
        # both roads stay at 0 progress, so the one-day stall must still fire
        # (seed-24 ufgbv77d showed the same symptom; its raw input is not
        # retained, so this extracted dialog is the faithful replacement).
        calls = [0]

        def planner(probe, detail, chest, read_container, capture, **_kwargs):
            capture()
            calls[0] += 1
            header = (f"Active projects: 2/8\nPending orders: {calls[0] % 3}/8\n"
                      f"Head: {('Road L1', 'none', 'Farm L1')[calls[0] % 3]}")
            return self._retained_road_status(header)

        with tempfile.TemporaryDirectory() as tmp:
            log = Path(tmp) / "server.log"
            log.write_text("")
            detail = self.observe(lambda *_: "", "one full game day", planner=planner, server_log=log)
        self.assertEqual(detail["stop"]["since_sprint_tick"], 0)
        self.assertEqual(detail["stop"]["at_sprint_tick"], qa.STALL_TICKS)
        self.assertIs(detail["verdicts"].get("new_house"), False)
        self.assertIs(detail["verdicts"].get("iron_smelted"), False)

    def test_second_active_project_progress_resets_the_stall_timer(self):
        # Genuine parsed progress on the second project (not just the slot
        # holder) is what resets the day: it advances 0/6 -> 6/6 on the first
        # six reads, then stops, so the stall is measured from that last
        # change even though the aggregate header keeps changing.
        calls = [0]

        def planner(probe, detail, chest, read_container, capture, **_kwargs):
            capture()
            done = min(calls[0], 6)
            calls[0] += 1
            header = (f"Active projects: 2/8\nPending orders: {calls[0] % 3}/8\n"
                      f"Head: {('Road L1', 'none', 'Farm L1')[calls[0] % 3]}")
            return self._retained_road_status(header, second_done=done)

        with tempfile.TemporaryDirectory() as tmp:
            log = Path(tmp) / "server.log"
            log.write_text("")
            detail = self.observe(lambda *_: "", "one full game day", planner=planner, server_log=log)
        # Reads land every 300 ticks before sprint 3000, so the last change is
        # the done=6 read at tick 1800; the first read at least a day later is
        # the 3000-tick-spaced read at 27000.
        self.assertEqual(detail["stop"]["since_sprint_tick"], 1800)
        self.assertEqual(detail["stop"]["at_sprint_tick"], 27000)

    def test_rebinding_a_stalled_active_project_builder_does_not_reset_the_day(self):
        # The server can release and replace a trapped builder separately from
        # placing blocks. Loss/rebind across shifts must not look like road work.
        def planner(probe, detail, chest, read_container, capture, **_kwargs):
            capture()
            builder = ("Елена", "unbound", "Ирина", "unbound")[len(detail["snapshots"]) // 4 % 4]
            return self._retained_road_status(
                "Active projects: 2/8\nPending orders: 0/8\nHead: none", second_builder=builder)

        detail = self.observe(lambda *_: "", "one full game day", planner=planner)
        self.assertEqual(detail["stop"]["since_sprint_tick"], 0)
        self.assertEqual(detail["stop"]["at_sprint_tick"], qa.STALL_TICKS)

    def test_waiting_project_materials_do_not_hide_a_stalled_active_project(self):
        # Seed-24 run ufgbv77d: Road 0/33 held the only project slot from sprint
        # 45000 to the 96000 limit while the waiting Farm's dirt rose 3 -> 16; the
        # whole dialog text changed, so the one-day stall oracle never fired.
        # Reconstruct that observation with today's native Status paragraphs.
        def planner(probe, detail, chest, read_container, capture, **_kwargs):
            capture()
            missing = max(1, 27 - len(detail["snapshots"]) // 2)
            return self._project_dialog_status(
                "Active projects: 1/8\nPending orders: 1/8\nHead: Farm L1",
                "Road L1 · Building\n0/33\n158 71 -257\nBuilder: Ирина",
                f"Pending #1: Farm L1 · not enough: minecraft:dirt x{missing}",
                f"Missing:\nDirt ×{missing}\n",
            )

        with tempfile.TemporaryDirectory() as tmp:
            log = Path(tmp) / "server.log"
            log.write_text("")
            detail = self.observe(lambda *_: "", "one full game day", planner=planner, server_log=log)
        self.assertEqual(detail["stop"]["since_sprint_tick"], 0)
        self.assertEqual(detail["stop"]["at_sprint_tick"], qa.STALL_TICKS)
        self.assertIs(detail["verdicts"].get("new_house"), False)
        self.assertIs(detail["verdicts"].get("iron_smelted"), False)

    def test_waiting_projects_count_as_progress_without_an_active_project(self):
        def planner(probe, detail, chest, read_container, capture, **_kwargs):
            capture()
            missing = max(1, 27 - len(detail["snapshots"]) // 2)
            return self._project_dialog_status(
                "Active projects: 0/8\nPending orders: 1/8\nHead: Farm L1",
                f"Pending #1: Farm L1 · not enough: minecraft:dirt x{missing}",
                f"Missing:\nDirt ×{missing}\n",
            )

        with tempfile.TemporaryDirectory() as tmp:
            log = Path(tmp) / "server.log"
            log.write_text("")
            with patch.object(qa, "MAX_TICKS", 4 * qa.STALL_TICKS):
                detail = self.observe(lambda *_: "", "bounded observation limit",
                                      planner=planner, server_log=log)
        self.assertEqual(detail["stop"]["at_sprint_tick"], 4 * qa.STALL_TICKS)

    def test_bounded_birth_diagnostic_distinguishes_birth_from_net_growth(self):
        dirt = iter(range(1000))

        def planner(probe, detail, chest, read_container, capture, **_kwargs):
            capture()
            return {"buildings_now": [], "projects": [], "project_ui": [
                {"id": "dialog/body/0", "label": f"Farm dirt {next(dirt)}/30"}]}

        with tempfile.TemporaryDirectory() as tmp:
            log = Path(tmp) / "server.log"
            log.write_text(
                "INFO settlement_audit: settlement_claim settlement=1 tick=100\n"
                "INFO settlement_audit: settlement_birth child=baby settlement=1 household=1-1 tick=150\n"
                "INFO settlement_audit: settlement_birth child=old settlement=1 household=1-1 tick=110\n"
                "INFO settlement_audit: settlement_birth child=other settlement=2 household=2-1 tick=150\n"
            )
            detail = self.observe(
                lambda *_: "", r"baseline population=5, maximum population=6, "
                r"observed post-baseline birth events=1, pictured baby=no; requires population >= 7",
                planner=planner, server_log=log, member_counts=iter([5, 5] + [6] * 1000))
        self.assertFalse(detail["verdicts"]["births"])
        self.assertFalse(detail["verdicts"]["all"])

    def test_a_visible_project_reaches_the_completion_match(self):
        # `_planner_status` reports `projects` (a list), never `project`; the loop
        # read the latter, so no project was ever recorded and `completed_project`
        # could not match a new building: new_house and second_building were
        # unreachable for any village behaviour (2026-11-24 review N1).
        house = {"blueprint": "house", "level": 1, "done": 3, "total": 9, "origin": [1, 70, 1]}
        lamp = {"blueprint": "lamp", "level": 1, "done": 0, "total": 3, "origin": [2, 70, 2]}

        def planner(probe, detail, chest, read_container, capture, **_kwargs):
            capture()
            return {"buildings_now": [], "projects": [house, lamp], "project_ui": []}

        detail = self.observe(lambda *_: "", "sustained unchanged project status and buildings "
                            "for one full game day", planner=planner)
        # Only authored blueprints can be matched to a certificate; the street
        # project is recorded as visible but never becomes a completion candidate.
        self.assertEqual(detail["projects_observed"], [house])
        # Every parsed active project is signed, not only the first in the dialog:
        # a completion may be any of them (review D123Civ6 note a).
        self.assertEqual(qa.stall_signature(
            {"projects": [house, lamp], "project_ui": [], "buildings_now": []})[0],
            (house, lamp))

    def test_civilization_sprint_wait_can_outlast_one_mcp_request(self):
        def sprint(server, log, ticks, timeout):
            self.assertEqual(ticks, 300)
            self.assertEqual(timeout, 7200.0)
            raise RuntimeError("completion event awaited")

        self.observe(sprint)

    def test_unloaded_observer_chunk_does_not_report_missing_milestones(self):
        # 46gack6b stopped on observer coverage, not on iron or house supply.
        def scan(_probe, _buildings, _server, diagnostic=None):
            if diagnostic and diagnostic["armed"]:
                raise RuntimeError("client chunk is not loaded")
            return []

        detail = self.observe(lambda *_: "", "client chunk is not loaded", building_scan=scan)
        self.assertEqual(len(detail["snapshots"]), 1)
        self.assertEqual((set(qa.STAGES) | {"all"}).intersection(detail["verdicts"]), set())

    def test_terminal_missing_iron_requires_observed_recipe_counters(self):
        pos = (134, 78, -217)
        furnace = dict(zip(("x", "y", "z"), pos, strict=True), block_id="minecraft:furnace")
        refused = RuntimeError("recipe read refused: position is not loaded")
        cases = (
            ("empty", False, [{}], False),
            ("both_refused", True, [refused], None),
            ("empty_output_only", False, [refused], None),
            ("recovered", True, [refused, {}], False),
            ("observed_smelting", True, [{qa.village.IRON_SMELT_RECIPE: 1}, refused], True),
        )
        with tempfile.TemporaryDirectory() as tmp:
            log = Path(tmp) / "server.log"
            log.write_text("")
            for name, items_refused, replies, expected in cases:
                with self.subTest(name=name):
                    scans = iter([[], *([furnace.copy()] for _ in replies)])
                    items = Mock(side_effect=RuntimeError("container read refused")) if items_refused else Mock(return_value={})
                    with patch.object(qa, "MAX_TICKS", 300 * (len(replies) - 1)), \
                         patch.object(qa.village, "read_recipes", side_effect=replies):
                        detail = self.observe(
                            lambda *_: "", "bounded observation limit", read_container=items,
                            server_log=log, workstation_scan=lambda *_: next(scans))
                    self.assertIs(detail["verdicts"].get("iron_smelted"), expected)
                    self.assertEqual("iron_smelted" in detail["stop"]["missing"], expected is False)
                    if expected is None:
                        self.assertEqual(detail["unobserved_iron_recipe_positions"], [pos])

    def test_furnace_output_collected_before_the_menu_does_not_abort_the_run(self):
        # Seed-24 run o31rlnkb: the console read saw one ingot, a resident took
        # it before the player's menu opened and the whole gate aborted on
        # furnace_iron_output_visible. The held re-read now finds it gone.
        reads = iter([{"minecraft:iron_ingot": 1}, {"minecraft:raw_iron": 1}])
        player = {"player": {"x": 1.0, "y": 70.0, "z": 1.0}}

        def wait(predicate, label, **kwargs):
            if label == "furnace_iron_output_visible":
                raise TimeoutError("civilization-seed-qa timed out waiting for furnace_iron_output_visible")
            return player

        def sprint(server, log, ticks, timeout):
            raise RuntimeError("completion event awaited")

        detail = self.observe(
            sprint, workstations=[{"x": 134, "y": 78, "z": -217, "block_id": "minecraft:furnace"}],
            read_container=lambda pos: next(reads), wait=wait)
        self.assertNotIn("iron_smelted", detail["milestones"])
        furnace = detail["snapshots"][0]["workstation_blocks"][0]
        self.assertEqual(furnace["iron_menu_skipped"], "output collected before the simulation hold")

    def test_last_sample_collection_keeps_the_same_furnaces_recipe_not_a_capture(self):
        town = {"x": 134, "y": 78, "z": -217, "block_id": "minecraft:furnace"}
        recipes = {qa.village.IRON_SMELT_RECIPE: 1}
        reads = Mock(side_effect=[{qa.IRON_INGOT: 1}, {}])
        with patch.object(qa, "MAX_TICKS", 0), patch.object(qa.village, "read_recipes", return_value=recipes):
            detail = self.observe(lambda *_: "", "bounded observation limit",
                                  workstations=[town], read_container=reads)
        self.assertTrue(detail["verdicts"]["iron_smelted"])
        self.assertNotIn("iron_output_captured", detail["verdicts"])
        milestone = detail["milestones"]["iron_smelted"]
        self.assertEqual(milestone["source"], "furnace_recipes")
        self.assertEqual(milestone["recipes_used"], recipes)
        self.assertNotIn("screenshot", milestone)
        self.assertEqual(town["iron_menu_skipped"], "output collected before the simulation hold")

    def test_later_furnace_output_upgrades_recipe_without_reopening_after_capture(self):
        baseline, town = (132, 78, -217), (134, 78, -217)

        def furnace(pos):
            return dict(zip(("x", "y", "z"), pos, strict=True), block_id="minecraft:furnace")

        scans = iter([[furnace(baseline)]] + [[furnace(baseline), furnace(town)] for _ in range(4)])
        recipe = {qa.village.IRON_SMELT_RECIPE: 1}
        observations = []
        held = False
        holds = []
        menu = {"container_id": 4, "menu_class": "net.minecraft.world.inventory.FurnaceMenu",
                "slots": [{"slot": 2, "item_id": "minecraft:iron_ingot", "count": 2}]}
        player = {"player": {"x": 1.0, "y": 70.0, "z": 1.0}}

        def planner(_probe, detail, _chest, _reader, capture, **_kwargs):
            observations.append((detail["milestones"].get("iron_smelted"), dict(detail["verdicts"])))
            capture()
            return {"buildings_now": []}

        def console(_server, command):
            nonlocal held
            if command in ("tick freeze", "tick unfreeze"):
                held = command == "tick freeze"
                holds.append((len(observations), held))

        def read(pos):
            if pos == baseline:
                return {"minecraft:iron_ingot": 8}
            self.assertEqual(pos, town)
            # Recipe only, then a resident wins before freeze, then two outputs
            # survive the hold, then a later output that must not reopen the menu.
            count = (0, 0 if held else 1, 2, 3)[len(observations) - 1]
            return {"minecraft:iron_ingot": count} if count else {}

        def wait(predicate, label, **_kwargs):
            if label != "furnace_iron_output_visible":
                return player
            state = {"container": menu}
            self.assertTrue(held)
            self.assertTrue(predicate(state))
            return state

        with patch.object(qa.village, "read_recipes", return_value=recipe):
            detail = self.observe(Mock(side_effect=["", "", "", RuntimeError("completion event awaited")]),
                                  read_container=read, wait=wait, planner=planner, console=console,
                                  workstation_scan=lambda *_: next(scans))

        milestone = detail["milestones"]["iron_smelted"]
        self.assertEqual(milestone["source"], "output_slot")
        self.assertEqual(milestone["furnace"], town)
        self.assertEqual(milestone["sprint_ticks"], 600)
        self.assertEqual(milestone["menu"], menu)
        self.assertEqual(milestone["screenshot"], {"path": "frame.png"})
        self.assertTrue(detail["verdicts"]["iron_output_captured"])
        self.assertEqual(holds, [(2, True), (2, False), (3, True), (3, False)])

        recipe_only, prior_verdicts = observations[2]
        self.assertEqual(recipe_only["source"], "furnace_recipes")
        self.assertEqual(recipe_only["sprint_ticks"], 0)
        self.assertEqual(recipe_only, observations[1][0])
        self.assertTrue(prior_verdicts["iron_smelted"])
        self.assertNotIn("iron_output_captured", prior_verdicts)
        self.assertEqual(detail["snapshots"][1]["workstation_blocks"][1]["iron_menu_skipped"],
                         "output collected before the simulation hold")

    def test_iron_capture_ref_does_not_accept_a_recipe_only_receipt(self):
        profile = "civilization-seed-qa"
        smelt_ref = f"harness:{profile}:iron_smelted"
        capture_ref = f"harness:{profile}:iron_output_captured"
        _, run_profile, verdict = regressions._parse_ref(capture_ref)
        command, is_profile = regressions._check_command(run_profile, verdict)
        self.assertTrue(is_profile)
        self.assertEqual(command, regressions._profile_command(profile, "iron_smelted"))
        self.assertIn("--windowed", command)
        self.assertNotIn("--scenario", command)

        details = {"verdicts": {"iron_smelted": True},
                   "milestones": {"iron_smelted": {"source": "furnace_recipes"}}}
        receipt = {"status": "passed", "profile": profile, "details": details}
        self.assertEqual(ledger._client_ref_states(receipt, [smelt_ref, capture_ref]),
                         {smelt_ref: ledger.GREEN, capture_ref: None})
        with self.assertRaisesRegex(regressions.VerdictNotMet, "iron_output_captured verdict is None"):
            regressions._profile_verdict(receipt, profile, verdict)

    def test_local_building_waits_for_its_chunks_before_the_scan(self):
        # HANDOFF-47 run 3 (20261125T220300-12zuxr8_): a scan of a house 13
        # blocks from the bell failed with "client chunk is not loaded" 122 s
        # into the run. Locality is the observer's distance, not whether the
        # client has streamed the chunk: a local scan asks for its chunks too.
        building = {"natural": False, "min": [144, 79, -224], "max": [150, 84, -218]}
        probe = Mock()
        probe.remaining.side_effect = lambda limit=None: min(120.0, limit or 120.0)
        probe.call.return_value = {"blocks": [], "truncated": False}
        probe.observe.return_value = {"player": {"x": 131.5, "y": 78.0, "z": -217.5}}
        with patch.object(qa.village, "_listed_buildings", return_value=[building]):
            evidence = qa.building_blocks(probe, [], Mock())
        calls = [call.args[0] for call in probe.call.call_args_list]
        self.assertEqual(calls[0], "minecraft_wait_for_loaded_block",
                         "the local scan must wait for its chunks, not scan blind")
        self.assertIn("minecraft_scan_blocks", calls)
        self.assertFalse(evidence[0]["observer_teleported"])

    def test_remote_building_loads_each_chunk_and_returns_observer(self):
        building = {"natural": False, "min": [234, 72, -213], "max": [240, 76, -207]}
        probe = Mock()
        probe.remaining.side_effect = lambda limit=None: min(120.0, limit or 120.0)
        probe.call.return_value = {"blocks": [{"block_id": "minecraft:red_bed"}], "truncated": False}
        server = Mock()
        moves: list[str] = []
        # The tp lands the observer outside the footprint (lo[0] - 4, review M1:
        # a creative observer inside the bounds tramples crops), so the mock
        # reports that stand after the first console move.
        probe.observe.side_effect = lambda: {"player":
            {"x": 230.0, "y": 79.0, "z": -210.0} if len(moves) == 1
            else {"x": 131.5, "y": 78.0, "z": -217.5}}
        with patch.object(qa.village, "_listed_buildings", return_value=[building]), \
             patch.object(qa.item_merge, "_console", side_effect=lambda _s, command: moves.append(command)) as console:
            evidence = qa.building_blocks(probe, [], server)
        self.assertEqual(evidence[0]["blocks"][0]["block_id"], "minecraft:red_bed")
        self.assertTrue(evidence[0]["observer_teleported"])
        self.assertTrue(evidence[0]["observer_moved"])
        # A remote menu holds the observer, so the scan closes it first, loads each
        # chunk of the 2x2 chunk footprint, scans, and returns the observer through
        # the console tp with a bounded horizontal wait (move_observer).
        self.assertEqual([call.args[0] for call in probe.call.call_args_list], [
            "minecraft_close_screen",
            "minecraft_wait_for_loaded_block", "minecraft_wait_for_loaded_block",
            "minecraft_wait_for_loaded_block", "minecraft_wait_for_loaded_block",
            "minecraft_scan_blocks", "minecraft_wait_for_loaded_block",
            "minecraft_close_screen"])
        self.assertEqual(console.call_count, 2)
        landed_x = float(moves[0].split()[2])
        self.assertLess(landed_x, 234, "the observer must land outside the scanned bounds")
        self.assertGreaterEqual(landed_x, 228.0)

    def test_iron_capture_opens_furnace_and_requires_visible_output(self):
        probe = Mock()
        empty = {"container": {"container_id": 4,
                               "menu_class": "net.minecraft.world.inventory.FurnaceMenu", "slots": []}}
        full = {"container": {"container_id": 4,
                              "menu_class": "net.minecraft.world.inventory.FurnaceMenu",
                              "slots": [{"slot": 2, "item_id": "minecraft:iron_ingot", "count": 2}]}}
        events = []

        def wait(predicate, label, **kwargs):
            self.assertFalse(predicate(empty))
            self.assertFalse(predicate({"container": {**full["container"],
                "slots": [{"slot": 0, "item_id": "minecraft:iron_ingot", "count": 2}]}}))
            self.assertTrue(predicate(full))
            events.append("menu")
            return full

        def read(pos):
            events.append(("read", pos))
            return {"minecraft:iron_ingot": 2}

        def frame(*_args):
            events.append("frame")
            return {"retained_path": "iron.png"}

        probe.wait.side_effect = wait
        with patch.object(qa.native_client, "capture", side_effect=frame) as capture, \
             patch.object(qa.item_merge, "_console", side_effect=lambda _, command: events.append(command)):
            result = qa.capture_iron_menu(probe, "server", read, "artifact", (1, 2, 3), 600)
        self.assertEqual(result["container"], full["container"])
        capture.assert_called_once_with(probe.client, "artifact", "civilization-iron-000600")
        self.assertEqual([call.args[0] for call in probe.call.call_args_list],
                         ["minecraft_close_screen", "minecraft_set_hotbar_slot",
                          "minecraft_use_item_on", "minecraft_close_screen"])
        self.assertEqual(events, ["tick freeze", ("read", (1, 2, 3)), "menu", "frame", "tick unfreeze"])

    def test_iron_collected_by_a_resident_before_the_hold_is_retried_not_fatal(self):
        # Seed-24 run o31rlnkb: the console read saw one ingot, a resident
        # took it before the player's menu opened, and the run aborted.
        probe = Mock()
        probe.wait.side_effect = TimeoutError("timed out waiting for furnace_iron_output_visible")
        events = []
        with patch.object(qa.item_merge, "_console", side_effect=lambda _, command: events.append(command)):
            result = qa.capture_iron_menu(probe, "server", lambda pos: {"minecraft:raw_iron": 1},
                                          "artifact", (1, 2, 3), 300)
        self.assertIsNone(result)
        probe.call.assert_not_called()
        self.assertEqual(events, ["tick freeze", "tick unfreeze"])

    def test_observer_is_safe_only_after_ordinary_claim_and_stock_transfer(self):
        probe = Mock()
        player = {"player": {"x": 1.0, "y": 70.0, "z": 1.0}}
        probe.wait.return_value = player
        probe.remaining.return_value = 30.0
        census = 0

        def call(name, args):
            nonlocal census
            if name == "minecraft_list_entities":
                census += 1
                if census == 3:
                    raise RuntimeError("observation begins")
                return {"entities": [], "visible_count": 0, "truncated": False, "next_cursor": None}
            return {}

        probe.call.side_effect = call
        detail = {"fixture_commands": []}
        probe.report = detail
        events = []
        with patch.object(qa, "walk_to_village", return_value=player), \
             patch.object(qa.village, "_send", side_effect=[
                 ["Settlements: Test."],
                 ["owner=autonomous anchor=[1, 70, 1]"],
                 ["Claimed Test"], ["Test | owner=VillageAuto members=5"]]), \
             patch.object(qa.village, "_recent_chat", side_effect=lambda lines, _: lines), \
             patch.object(qa.village, "_founding_storage", return_value=(1, 70, 1)), \
             patch.object(qa.village, "_open_chest", return_value={}), \
             patch.object(qa, "fund", side_effect=lambda *args: events.append("stock")), \
             patch.object(qa.item_merge, "_console",
                          side_effect=lambda _, command: events.append(command)), \
             patch.object(qa.native_client, "capture", return_value={}), \
             patch.object(qa, "baseline_server_tick", return_value=120):
            with self.assertRaisesRegex(RuntimeError, "observation begins"):
                qa.scenario(probe, detail, "artifact", Mock(), self.empty_server_log(), Mock())
        self.assertEqual(events, ["stock", f"gamemode creative {qa.village.USERNAME}"])
        self.assertEqual(detail["fixture_commands"],
                         [f"console: gamemode creative {qa.village.USERNAME}"])


class ApproachRetryTests(unittest.TestCase):
    """20261124T035536: a walking villager left the client's received set mid-approach
    and the client refused with a non-retryable error, aborting the whole gate."""

    def test_a_baby_that_leaves_the_received_set_mid_approach_is_approached_again(self):
        baby = {"entity_id": 7, "entity_uuid": "b7", "entity_type": "minecraft:villager",
                "received_baby": True, "x": 130.5, "y": 78.0, "z": -218.5}
        mover = {**baby, "x": 131.5}
        calls = {"approach": 0}

        def call(name, arguments):
            if name == "minecraft_approach_entity":
                calls["approach"] += 1
                if calls["approach"] == 1:
                    raise RuntimeError('minecraft_approach_entity failed: {"code": "entity identity '
                                       'left client-visible state while approaching", "retryable": false}')
                return {"in_reach": True}
            if name == "minecraft_list_entities":
                return {"entities": [mover], "visible_count": 1, "truncated": False,
                        "next_cursor": None}
            if name == "minecraft_wait_ticks":
                return {}
            return {}

        probe = Mock()
        probe.call.side_effect = call
        probe.observe.return_value = {"player": {"x": 130.0, "y": 78.0, "z": -215.0}}
        hit = {"type": "entity", "entity_uuid": "b7"}
        with patch.object(qa, "_aim", return_value=hit):
            observed, teleported = qa._aim_at_baby(probe, baby, None)
        self.assertEqual(calls["approach"], 2, "the lost identity is approached again")
        self.assertEqual(observed, hit)
        self.assertFalse(teleported)


    def test_a_not_client_visible_refusal_is_approached_again_not_fatal(self):
        # Run 20261125T040502: the same class of failure arrived in another wording,
        # "entity is not client-visible", and aborted the gate before verdicts.
        baby = {"entity_id": 7, "entity_uuid": "b7", "entity_type": "minecraft:villager",
                "received_baby": True, "x": 130.5, "y": 78.0, "z": -218.5}
        calls = {"approach": 0}

        def call(name, arguments):
            if name == "minecraft_approach_entity":
                calls["approach"] += 1
                if calls["approach"] == 1:
                    raise RuntimeError('minecraft_approach_entity failed: {"code": "entity is not '
                                       'client-visible", "retryable": false, "stage": "automation"}')
                return {"in_reach": True}
            if name == "minecraft_list_entities":
                return {"entities": [baby], "visible_count": 1, "truncated": False,
                        "next_cursor": None}
            return {}

        probe = Mock()
        probe.call.side_effect = call
        probe.observe.return_value = {"player": {"x": 130.0, "y": 78.0, "z": -215.0}}
        hit = {"type": "entity", "entity_uuid": "b7"}
        with patch.object(qa, "_aim", return_value=hit):
            observed, teleported = qa._aim_at_baby(probe, baby, None)
        self.assertEqual(calls["approach"], 2, "the not-visible refusal is retried, not fatal")
        self.assertEqual(observed, hit)
        self.assertFalse(teleported)

    def test_a_baby_inside_a_house_is_observed_from_beside_it(self):
        # 20261124T205323: the observer was teleported onto the baby's own cell
        # inside its house and the raycast hit cobblestone at 120,71,-274, which
        # aborted the whole gate before any other milestone was observed.
        baby = {"entity_id": 7, "entity_uuid": "b7", "entity_type": "minecraft:villager",
                "received_baby": True, "x": 120.5, "y": 71.0, "z": -274.5}
        approaches = []
        teleports = []

        def call(name, arguments):
            if name == "minecraft_approach_entity":
                approaches.append(1)
                return {"in_reach": len(approaches) > 1}
            if name == "minecraft_list_entities":
                return {"entities": [baby], "visible_count": 1, "truncated": False,
                        "next_cursor": None}
            return {}

        probe = Mock()
        probe.call.side_effect = call
        probe.observe.return_value = {"player": {"x": 120.0, "y": 71.0, "z": -272.0}}
        hit = {"type": "entity", "entity_uuid": "b7"}
        with patch.object(qa, "_aim", return_value=hit):
            observed, teleported = qa._aim_at_baby(
                probe, baby, lambda x, y, z: teleports.append((x, y, z)))
        self.assertTrue(teleported)
        self.assertEqual(observed, hit)
        self.assertTrue(teleports, "the unreachable baby still needs the observer beside it")
        for x, _y, z in teleports:
            self.assertGreaterEqual(
                abs(x - baby["x"]) + abs(z - baby["z"]), 1.0,
                f"the observer must stand beside the baby, never on its own cell: {teleports}")

    def test_an_occluded_baby_is_captured_from_the_next_side_with_the_same_uuid(self):
        baby = {"entity_id": 7, "entity_uuid": "b7", "entity_type": "minecraft:villager",
                "received_baby": True, "x": 120.5, "y": 71.0, "z": -274.5}
        player = {"x": baby["x"], "y": baby["y"], "z": -272.0}
        probe = Mock()
        probe.call.return_value = {"in_reach": True}
        probe.observe.side_effect = lambda: {"player": dict(player)}
        teleports = []
        aim_positions = []
        hit = {"type": "entity", "entity_uuid": "b7"}
        first_side = (baby["x"] + 1.5, baby["z"])
        second_side = (baby["x"] - 1.5, baby["z"])

        def teleport(x, y, z):
            teleports.append((x, y, z))
            player.update(x=x, y=y, z=z)

        def aim(_probe, _target):
            position = (player["x"], player["z"])
            aim_positions.append(position)
            if position == first_side:
                return {"type": "entity", "entity_uuid": "different-resident"}
            if position == second_side:
                return hit
            return {"type": "block", "block_id": "minecraft:cobblestone"}

        with patch.object(qa, "entity_census", return_value={"entities": [baby]}), \
                patch.object(qa, "_aim", side_effect=aim):
            try:
                observed, teleported = qa._aim_at_baby(probe, baby, teleport)
            except qa._BabyLeftView as error:
                self.fail(f"the observer never advanced beyond the occluded position: {error}")
        self.assertTrue(teleported)
        self.assertEqual(observed, hit)
        self.assertEqual(observed["entity_uuid"], baby["entity_uuid"])
        self.assertEqual(teleports, [(first_side[0], baby["y"], first_side[1]),
                                     (second_side[0], baby["y"], second_side[1])],
                         "the wrong resident on the first side must be rejected before moving again")
        self.assertEqual(aim_positions, [(baby["x"], -272.0), first_side, second_side])


class GatedCensusTests(unittest.TestCase):
    """Seed 24 (2026-11-24): the 128-block all-entity census never stabilised over a
    village that harvests into the world, so the gate refused before its milestones."""

    def test_items_that_churn_between_pages_no_longer_refuse_the_census(self):
        villager = {"entity_id": 1, "entity_uuid": "v1", "entity_type": "minecraft:villager",
                    "x": 130.5, "y": 78.0, "z": -216.5}
        sheep = {"entity_id": 2, "entity_uuid": "s1", "entity_type": "minecraft:sheep",
                 "x": 140.5, "y": 70.0, "z": -220.5}
        pages = 0

        def call(name, arguments):
            nonlocal pages
            if name != "minecraft_list_entities":
                return {}
            kind = arguments.get("entity_type")
            if kind is None:
                # Unfiltered: an item dropped between the two pages moves the count.
                pages += 1
                first = pages % 2 == 1
                row = {"entity_id": 900 + pages, "entity_uuid": f"i{pages}",
                       "entity_type": "minecraft:item", "x": 131.5, "y": 77.0, "z": -216.5}
                return {"entities": [row] if first else [row, {**row, "entity_id": 950}],
                        "visible_count": 100 if first else 101,
                        "truncated": first, "next_cursor": "1" if first else None}
            rows = [villager] if kind == "minecraft:villager" else [sheep]
            return {"entities": rows, "visible_count": len(rows),
                    "truncated": False, "next_cursor": None}

        probe = Mock()
        probe.call.side_effect = call
        with self.assertRaisesRegex(RuntimeError, "membership changed"):
            qa.entity_census(probe)
        census = qa.gated_census(probe)
        self.assertEqual([row["entity_type"] for row in census["entities"]],
                         ["minecraft:villager", "minecraft:sheep"])
        self.assertFalse(census["truncated"])
        self.assertEqual(census["census_types"], ["minecraft:villager", "minecraft:sheep"])


class ObserverMoveTests(unittest.TestCase):
    """20261124T170423: the observer's console teleport landed 1.5 blocks off the
    requested column and 6 below the requested height, the unbounded wait for that
    landing spent the last 1 h 45 min of the scenario, and the milestones the world
    completed meanwhile (house L1 at server tick 99 816) were never observed."""

    def _probe(self, states, *, clock=None):
        probe = Mock()
        probe.remaining.side_effect = lambda *, limit=120.0: min(1800.0, limit)
        probe.waits = []
        sequence = list(states)

        def observe():
            current = sequence.pop(0) if len(sequence) > 1 else sequence[0]
            return {"player": dict(current)}

        def wait(predicate, label, *, timeout_seconds=None, record=True, outside_play=False):
            probe.waits.append((label, timeout_seconds))
            state = {"player": dict(sequence[0])}
            if timeout_seconds is None:
                # The historical unbounded call is returned immediately by the
                # fixture so the negative control cannot itself hang the test.
                return state
            if predicate(state):
                return state
            raise TimeoutError(label)

        def call(name, arguments=None):
            if clock is not None:
                clock["t"] += 1.0
            return {"blocks": [], "truncated": False}

        probe.observe.side_effect = observe
        probe.wait.side_effect = wait
        probe.call.side_effect = call
        return probe

    def test_a_building_scan_is_refused_when_the_observer_never_arrives(self):
        clock = {"t": 0.0}
        # The outbound move never lands at the remote farm's exterior stand.
        probe = self._probe([{"x": 0.0, "y": 64.0, "z": 0.0},
                             {"x": 82.5, "y": 69.0, "z": -317.0}], clock=clock)
        lines = ["Buildings: #7 farm level 1 [78, 68, -320]-[84, 72, -311]"]
        with patch.object(qa, "time", SimpleNamespace(monotonic=lambda: clock["t"])), \
                self.assertRaisesRegex(RuntimeError, "remote building observer did not arrive"):
            qa.building_blocks(probe, lines, Mock())
        self.assertTrue(probe.waits, "the observer move must await its landing")
        self.assertTrue(all(timeout is not None and timeout <= qa.OBSERVER_MOVE_TIMEOUT
                            for _label, timeout in probe.waits),
                        f"every observer MCP wait must carry its bounded budget: {probe.waits}")
        calls = [call.args[0] for call in probe.call.call_args_list]
        load_calls = [call.args[1] for call in probe.call.call_args_list
                      if call.args[0] == "minecraft_wait_for_loaded_block"]
        self.assertTrue(load_calls, "the observer must be returned to its original loaded chunk")
        self.assertTrue(all(args["x"] == 0 and args["y"] == 64 and args["z"] == 0
                            for args in load_calls),
                        f"only the observer-return cell may be fenced after refusal: {load_calls}")
        self.assertNotIn("minecraft_scan_blocks", calls,
                         "a refused observer must not return a captured building scan")
        self.assertLessEqual(probe.call.call_count, 2 * int(qa.OBSERVER_MOVE_TIMEOUT) + 8,
                             "both observer moves are bounded by their own timeout")

    def test_first_post_sprint_failed_teleport_records_console_and_fence_evidence(self):
        player = {"x": 132.3, "y": 76.9375, "z": -215.5, "corrections": 8}
        probe = self._probe([player])
        detail = {}
        with tempfile.TemporaryDirectory() as tmp:
            log = Path(tmp) / "server.log"
            log.write_text("old console output\n")
            diagnostic = {"armed": True, "detail": detail, "server_log": log}
            with patch.object(qa.item_merge, "_console") as console, \
                    self.assertRaisesRegex(RuntimeError, "remote building observer did not arrive"):
                with qa._observe_building(probe, [114, 70, -268], [124, 79, -252], Mock(), diagnostic):
                    self.fail("a failed move must not scan")
        trace = detail["first_post_sprint_remote_observer"]
        self.assertEqual(trace["command"], "tp VillageAuto 128.0 82 -260.0")
        self.assertEqual(trace["server_log_offset"], len("old console output\n"))
        self.assertEqual(trace["submission"], "written and flushed")
        self.assertEqual(trace["console_responses"], [])
        self.assertEqual(trace["console_response_status"], "none observed by end of move wait")
        self.assertEqual(trace["player_after_wait"], player)
        self.assertEqual(trace["loaded_block_fence"], "skipped: observer has not arrived")
        self.assertFalse(diagnostic["armed"])
        self.assertEqual(console.call_args_list[0].args[1], trace["command"])

    def test_first_post_sprint_arrival_records_response_and_loaded_fence(self):
        player = {"x": 132.3, "y": 76.9375, "z": -215.5, "corrections": 8}
        probe = self._probe([player])
        detail = {}
        with tempfile.TemporaryDirectory() as tmp:
            log = Path(tmp) / "server.log"
            log.write_text("old console output\n")
            diagnostic = {"armed": True, "detail": detail, "server_log": log}

            def console(_server, command):
                if command.startswith("tp VillageAuto 128.0"):
                    with log.open("a") as stream:
                        stream.write("Teleported VillageAuto to 128, 82, -260\n")

            with patch.object(qa.item_merge, "_console", side_effect=console), \
                    patch.object(qa, "move_observer", return_value=True):
                with qa._observe_building(probe, [114, 70, -268], [124, 79, -252], Mock(), diagnostic):
                    pass
        trace = detail["first_post_sprint_remote_observer"]
        self.assertEqual(trace["arrival"], "observed")
        self.assertEqual(trace["console_responses"], ["Teleported VillageAuto to 128, 82, -260"])
        self.assertEqual(trace["loaded_block_fence"], "passed")

    def test_a_landing_below_the_requested_height_is_still_an_arrival(self):
        clock = {"t": 0.0}
        probe = self._probe([{"x": 82.5, "y": 69.0, "z": -316.0}], clock=clock)
        with patch.object(qa, "time", SimpleNamespace(monotonic=lambda: clock["t"])):
            self.assertTrue(qa.move_observer(probe, {"x": 82.0, "y": 75.0, "z": -316.0}))
        self.assertEqual(probe.call.call_count, 0)

    def test_observer_move_waits_through_a_transient_missing_play_state(self):
        destination = {"x": 82.0, "y": 75.0, "z": -316.0}
        state = {"ready": False, "version": 1}
        calls = []

        def call_tool(name, arguments):
            calls.append(name)
            if name == "minecraft_observe":
                if state["ready"]:
                    return {"in_play": True, "state_version": state["version"],
                            "phase": "play", "world_ready": True,
                            "player": {"x": 82.5, "y": 69.0, "z": -316.5}}
                return {"in_play": False, "state_version": state["version"],
                        "phase": "play", "world_ready": False}
            if name == "minecraft_wait_for_state_change":
                self.assertEqual(arguments["observed_version"], 1)
                state["ready"] = True
                state["version"] += 1
                return {}
            raise AssertionError(f"unexpected MCP call {name}")

        with tempfile.TemporaryDirectory() as directory:
            client = Mock(token="", call_tool=Mock(side_effect=call_tool))
            with qa.ProbeSteps(client, Path(directory), 60.0, "civilization-seed-qa") as probe:
                self.assertTrue(qa.move_observer(probe, destination))
        self.assertEqual(calls, ["minecraft_observe", "minecraft_wait_for_state_change",
                                 "minecraft_observe"])

    def test_observer_move_still_times_out_outside_play(self):
        destination = {"x": 82.0, "y": 75.0, "z": -316.0}
        clock = {"t": 0.0}
        version = {"n": 1}
        calls = []

        def call_tool(name, arguments):
            calls.append(name)
            if name == "minecraft_observe":
                return {"in_play": False, "state_version": version["n"],
                        "phase": "play", "world_ready": False}
            if name == "minecraft_wait_for_state_change":
                clock["t"] += 20.0
                version["n"] += 1
                return {}
            raise AssertionError(f"unexpected MCP call {name}")

        fake_time = SimpleNamespace(monotonic=lambda: clock["t"], time=qa.time.time)
        with tempfile.TemporaryDirectory() as directory, \
                patch.object(probe_steps, "time", fake_time):
            client = Mock(token="", call_tool=Mock(side_effect=call_tool))
            with qa.ProbeSteps(client, Path(directory), 600.0, "civilization-seed-qa") as probe:
                self.assertFalse(qa.move_observer(probe, destination))
            self.assertNotIn("observer_move_arrived", probe.report["assertions"])
        self.assertEqual(calls.count("minecraft_wait_for_state_change"), 2)

    def test_a_remote_building_is_observed_after_the_observer_moves_there(self):
        events = []
        loaded = []
        coverage = []
        scan_positions = []
        player = {"x": 131.0, "y": 78.0, "z": -217.0}
        landing = {}
        probe = Mock()
        probe.remaining.side_effect = lambda *, limit=120.0: min(600.0, limit)
        probe.observe.side_effect = lambda: {"player": dict(player)}

        stand = [{"x": 79, "y": 66, "z": -316, "collision_empty": False, "is_air": False},
                 {"x": 79, "y": 67, "z": -316, "collision_empty": True, "is_air": True, "fluid": {"empty": True}},
                 {"x": 79, "y": 68, "z": -316, "collision_empty": True, "is_air": True, "fluid": {"empty": True}}]

        def wait(predicate, label, *, timeout_seconds=None, record=True, outside_play=False):
            if label == "observer_move_arrived" and landing:
                player.update(landing)
            state = {"player": dict(player)}
            if not predicate(state):
                raise TimeoutError(label)
            return state

        def call(name, arguments=None):
            arguments = arguments or {}
            events.append(name)
            if name == "minecraft_wait_for_loaded_block":
                loaded.append(dict(arguments))
                coverage.append(("load", arguments["x"], arguments["z"]))
            if name == "minecraft_scan_blocks":
                scan_positions.append(dict(player))
                if len(scan_positions) == 2:
                    self.assertEqual(coverage[-1], ("load", 79, -320),
                                     "the retry must immediately follow its own chunk fence")
                coverage.append(("scan", len(scan_positions)))
                if len(scan_positions) == 1:
                    raise RuntimeError("client chunk is not loaded at 79, 66, -320")
                return {"blocks": stand, "truncated": False}
            return {}

        def teleport(x, y, z):
            events.append(("tp", round(x, 1), round(y, 1), round(z, 1)))
            landing.update(x=x, y=y, z=z)

        probe.call.side_effect = call
        probe.wait.side_effect = wait
        building = {"min": [80, 68, -320], "max": [86, 72, -311], "kind": "farm"}
        seen = {"type": "block", "x": 83, "y": 68, "z": -316}
        with patch.object(qa, "_aim", return_value=seen), \
             patch.object(qa.native_client, "capture", return_value={}):
            try:
                qa.capture_target(probe, Path("/tmp"), "civilization-building", (83.0, 68.0, -316.0),
                                  building=building, solid=[], teleport=teleport)
            except RuntimeError as error:
                self.fail(f"remote observer coverage did not reach the face scan: {error}")
        teleports = [index for index, event in enumerate(events) if isinstance(event, tuple)]
        scans = [index for index, event in enumerate(events) if event == "minecraft_scan_blocks"]
        self.assertTrue(teleports and scans and min(teleports) < min(scans),
                        f"the observer must move to the site before its faces are scanned: {events}")
        self.assertIn(("tp", 90.0, 75.0, -315.5), events,
                      "the remote stand must be outside the footprint, not above its centre")
        self.assertTrue(scan_positions, "the remote building's faces must be scanned")
        self.assertLess(math.hypot(scan_positions[0]["x"] - 90.0,
                                   scan_positions[0]["z"] + 315.5), 1.0,
                        f"the tp send alone is not arrival: {scan_positions[0]}")
        west_loads = [(row["x"], row["z"]) for row in loaded if row["x"] == 79]
        self.assertGreaterEqual(west_loads.count((79, -320)), 2,
                                f"the refused west face must fence x=79 before its retry: {loaded}")

    def test_a_remote_scan_is_refused_when_the_observer_never_arrives(self):
        probe = Mock()
        probe.remaining.side_effect = lambda *, limit=120.0: min(600.0, limit)
        probe.observe.return_value = {"player": {"x": 131.0, "y": 78.0, "z": -217.0}}
        probe.wait.side_effect = TimeoutError("observer did not land")
        stand = [{"x": 79, "y": 66, "z": -316, "collision_empty": False, "is_air": False},
                 {"x": 79, "y": 67, "z": -316, "collision_empty": True, "is_air": True,
                  "fluid": {"empty": True}},
                 {"x": 79, "y": 68, "z": -316, "collision_empty": True, "is_air": True,
                  "fluid": {"empty": True}}]
        probe.call.return_value = {"blocks": stand, "truncated": False}
        building = {"min": [80, 68, -320], "max": [86, 72, -311], "kind": "farm"}
        seen = {"type": "block", "x": 83, "y": 68, "z": -316}
        with patch.object(qa, "_aim", return_value=seen), \
                patch.object(qa.native_client, "capture", return_value={}), \
                self.assertRaisesRegex(RuntimeError, "observer did not arrive"):
            qa.capture_target(probe, Path("/tmp"), "civilization-building", (83.0, 68.0, -316.0),
                              building=building, solid=[], teleport=Mock())
        self.assertNotIn("minecraft_scan_blocks",
                         [call.args[0] for call in probe.call.call_args_list])

    def test_an_observer_that_never_lands_stops_at_its_own_timeout(self):
        clock = {"t": 0.0}
        probe = self._probe([{"x": 0.0, "y": 64.0, "z": 0.0}], clock=clock)
        with patch.object(qa, "time", SimpleNamespace(monotonic=lambda: clock["t"])):
            self.assertFalse(qa.move_observer(probe, {"x": 100.0, "y": 70.0, "z": 100.0}))
        self.assertLessEqual(probe.call.call_count, int(qa.OBSERVER_MOVE_TIMEOUT) + 1)
        self.assertEqual(probe.waits, [("observer_move_arrived", qa.OBSERVER_MOVE_TIMEOUT)])



class IronEvidenceTests(unittest.TestCase):
    """CIV-B2 (1) review: which observation proves the town smelted iron."""

    def test_a_town_furnace_counter_proves_a_smelt(self) -> None:
        furnace = {"container_totals": {}, "recipes_used": {"minecraft:iron_ingot_from_smelting_raw_iron": 2}}
        self.assertEqual(qa.iron_evidence(furnace, baseline=False), "furnace_recipes")

    def test_a_stored_ingot_is_the_stronger_evidence(self) -> None:
        furnace = {"container_totals": {"minecraft:iron_ingot": 1},
                   "recipes_used": {"minecraft:iron_ingot_from_smelting_raw_iron": 1}}
        self.assertEqual(qa.iron_evidence(furnace, baseline=False), "output_slot")

    def test_a_resident_inventory_delta_attributes_the_exact_furnace_output(self) -> None:
        def resident(iron: int, x: float) -> dict:
            return {"entity": {"x": x, "y": 64.0, "z": 0.5},
                    "inventory": {"minecraft:iron_ingot": iron} if iron else {}}

        before = {"a": resident(0, 0.5), "b": resident(0, 1.5)}
        after = {"a": resident(1, 0.5), "b": resident(0, 1.5)}
        direct = focused._direct_resident_collection(
            (0, 64, 0), {"minecraft:iron_ingot": 1}, {}, before, after)
        self.assertIsNotNone(direct)
        self.assertEqual(direct["entity_uuid"], "a")
        self.assertEqual(direct["iron_removed"], 1)

    def test_resident_custody_rejects_distant_or_ambiguous_growth(self) -> None:
        def resident(iron: int, x: float) -> dict:
            return {"entity": {"x": x, "y": 64.0, "z": 0.5},
                    "inventory": {"minecraft:iron_ingot": iron} if iron else {}}

        before = {"a": resident(0, 8.0), "b": resident(0, 0.5)}
        self.assertIsNone(focused._direct_resident_collection(
            (0, 64, 0), {"minecraft:iron_ingot": 1}, {},
            before, {"a": resident(1, 8.0), "b": resident(0, 0.5)}))
        self.assertIsNone(focused._direct_resident_collection(
            (0, 64, 0), {"minecraft:iron_ingot": 1}, {},
            {"a": resident(0, 0.5), "b": resident(0, 1.5)},
            {"a": resident(1, 0.5), "b": resident(1, 1.5)}))

    def test_resident_custody_uses_reach_before_atomic_take(self) -> None:
        before = {"a": {"entity": {"x": 0.5, "y": 64.0, "z": 0.5}, "inventory": {}}}
        after = {"a": {"entity": {"x": 8.0, "y": 64.0, "z": 0.5},
                       "inventory": {"minecraft:iron_ingot": 1}}}
        direct = focused._direct_resident_collection(
            (0, 64, 0), {"minecraft:iron_ingot": 1}, {}, before, after)
        self.assertIsNotNone(direct)
        self.assertEqual(direct["after"]["entity"]["x"], 8.0)

    def test_server_position_supports_vanilla_double_nbt(self) -> None:
        reply = "Villager has the following entity data: [86.38252277752586d, 64.0d, 15.523495450064573d]"
        self.assertEqual(focused._entity_position(reply),
                         (86.38252277752586, 64.0, 15.523495450064573))
        with self.assertRaises(ValueError):
            focused._entity_position("Villager has the following entity data: {Pos: [0d, 64d, 0d]}")

    def test_a_baseline_furnace_with_a_prewritten_counter_proves_nothing(self) -> None:
        # A furnace that stood before the fixture can carry a counter an earlier
        # world or a reviewer fixture wrote, so only the output slot would count.
        furnace = {"container_totals": {}, "recipes_used": {"minecraft:iron_ingot_from_smelting_raw_iron": 7}}
        self.assertIsNone(qa.iron_evidence(furnace, baseline=True))
        self.assertIsNone(qa.iron_evidence({"container_totals": {"minecraft:iron_ingot": 1}}, baseline=True))

    def test_empty_zero_and_blasting_only_counters_are_no_evidence(self) -> None:
        for furnace in ({}, {"container_totals": {}, "recipes_used": {}},
                        {"recipes_used": {"minecraft:iron_ingot_from_smelting_raw_iron": 0}},
                        {"recipes_used": {"minecraft:iron_ingot_from_blasting_raw_iron": 3}}):
            with self.subTest(furnace=furnace):
                self.assertIsNone(qa.iron_evidence(furnace, baseline=False))

    def test_a_fixture_command_that_writes_block_entity_nbt_fails_closed(self) -> None:
        qa.assert_no_evidence_writes(["console: gamemode creative VillageAuto",
                                      "console: time set day", "console: weather clear 24000"])
        for command in ("console: data merge block 132 78 -222 {RecipesUsed: {}}",
                        "console: setblock 132 78 -222 minecraft:furnace{RecipesUsed: {\"minecraft:iron_ingot_from_smelting_raw_iron\": 9}}",
                        "console: data modify block 132 78 -222 recipes_used set value 9"):
            with self.subTest(command=command):
                with self.assertRaisesRegex(RuntimeError, "NBT"):
                    qa.assert_no_evidence_writes([command])


class BabyCaptureRetryTests(unittest.TestCase):
    """Review wave2-10: run 20261124T232341 aborted after 947 s when the listed
    newborn left the client's view before its capture."""

    def test_a_baby_that_left_the_view_is_a_miss_not_an_abort(self) -> None:
        baby = {"entity_uuid": "new", "x": 160.5, "y": 75.0, "z": -280.5}
        with patch.object(qa, "capture_target",
                          side_effect=qa._BabyLeftView("baby left the client-visible set")):
            observation, miss = qa.capture_baby(Mock(), "artifact", baby, 600, Mock())
        self.assertIsNone(observation, "a vanished baby yields no observation")
        self.assertIn("left the client-visible set", miss)
        self.assertEqual(qa.BABY_CAPTURE_ATTEMPTS, 12)

    def test_the_next_snapshot_captures_the_same_baby(self) -> None:
        baby = {"entity_uuid": "new", "x": 160.5, "y": 75.0, "z": -280.5}
        shot = {"retained_path": "baby.png"}
        with patch.object(qa, "capture_target", side_effect=[qa._BabyLeftView("gone"), shot]):
            first, miss = qa.capture_baby(Mock(), "artifact", baby, 600, Mock())
            second, second_miss = qa.capture_baby(Mock(), "artifact", baby, 900, Mock())
        self.assertIsNone(first)
        self.assertIsNotNone(miss)
        self.assertEqual(second["screenshot"], shot)
        self.assertEqual(second["sprint_ticks"], 900)
        self.assertIsNone(second_miss)

    def test_an_occluded_baby_is_a_miss_not_an_abort(self) -> None:
        # Run 20261125T005852: the observer stood on the roof and the aim hit
        # dirt; _aim_at_baby now reports that as a miss for the next snapshot.
        baby = {"entity_uuid": "new", "entity_id": 17, "x": 114.5, "y": 70.0, "z": -278.5}
        probe = Mock()
        probe.call.return_value = {"in_reach": False}
        with patch.object(qa, "entity_census", return_value={"entities": [baby]}), \
             patch.object(qa, "_aim", return_value={"type": "block", "block_id": "minecraft:dirt"}):
            with self.assertRaises(qa._BabyLeftView):
                qa._aim_at_baby(probe, baby, lambda *_: None)
        self.assertEqual(qa.BABY_AIM_ATTEMPTS, 10)

    def test_a_hard_capture_error_still_aborts(self) -> None:
        # The old refusal: a RuntimeError other than _BabyLeftView is a real
        # gate failure and must still propagate.
        baby = {"entity_uuid": "new", "x": 160.5, "y": 75.0, "z": -280.5}
        with patch.object(qa, "capture_target",
                          side_effect=RuntimeError("baby no longer visible for milestone capture")):
            with self.assertRaisesRegex(RuntimeError, "baby no longer visible"):
                qa.capture_baby(Mock(), "artifact", baby, 600, Mock())

if __name__ == "__main__":
    unittest.main()


class RemoteHouseDoorTests(unittest.TestCase):
    """HARNESS-CIV-GATE-HOUSE-DOOR-UNLOADED: final-pin 20261126T092432 and candidate 20261126T190711."""

    DOOR = {"block_id": "minecraft:oak_door", "x": 96, "y": 64, "z": -297,
            "properties": {"half": "lower", "facing": "north", "open": "true"}}
    DOOR_XYZ = (96, 64, -297)
    HOUSE = {"min": [93, 63, -297], "max": [99, 67, -291]}
    BED = (98.5, 64.5, -292.5)
    EXTERIOR = (96, 64, -300)

    def _focused_door_with_failed_load(self, failure):
        artifact = Path(self.enterContext(tempfile.TemporaryDirectory()))
        client = Mock()
        client.call_tool_once.return_value = {
            "isError": True, "structuredContent": {"code": "client chunk is not loaded"},
        }
        fences = 0

        def call_tool(name, arguments):
            nonlocal fences
            if name == "minecraft_observe":
                return {"in_play": True, "player": {"x": 132.2, "y": 77.0, "z": -215.5}}
            if name == "minecraft_wait_for_loaded_block":
                fences += 1
                if fences == 2:
                    raise failure
            return {}

        client.call_tool.side_effect = call_tool
        probe = qa.ProbeSteps(client, artifact, 30.0, "house")
        detail = {"verdicts": {}}
        bed = {"x": 96, "y": 64, "z": -296}
        with (patch.object(focused, "_furnished_house", return_value=(self.HOUSE, {"solid": self._blocks()}, self.DOOR, bed)),
              patch.object(focused.item_merge, "_console"), patch.object(focused, "_move"),
              self.assertRaises((RuntimeError, TimeoutError)) as caught):
            focused.house_door(probe, detail, artifact, Mock())
        self.assertTrue(probe.report["assertions"]["remote_house_door_chunk_evicted"])
        return probe.report["assertions"], detail, caught.exception

    def test_mcp_read_timeout_does_not_fail_the_cold_door_oracle(self):
        failure = TimeoutError("timed out reading the MCP response")
        assertions, detail, caught = self._focused_door_with_failed_load(failure)
        self.assertNotIn(focused.HOUSE_DOOR, assertions)
        self.assertNotIn(focused.HOUSE_DOOR, detail["verdicts"])
        self.assertIs(caught, failure)
        self.assertFalse(hasattr(caught, "failure_phase"))

    def test_client_door_load_refusal_still_fails_the_cold_door_oracle(self):
        failure = RuntimeError("client chunk is not loaded")
        assertions, detail, caught = self._focused_door_with_failed_load(failure)
        self.assertFalse(assertions[focused.HOUSE_DOOR])
        self.assertFalse(detail["verdicts"][focused.HOUSE_DOOR])
        self.assertEqual(detail[focused.HOUSE_DOOR]["capture_error"], str(failure))
        self.assertIn(f"assertion failed: {focused.HOUSE_DOOR}", str(caught))

    def _blocks(self):
        """The house envelope plus one standable exterior column beside the door."""
        blocks = [{"x": 93, "y": 63, "z": -297, "block_id": "minecraft:cobblestone",
                   "collision_empty": False, "fluid": {"empty": True}},
                  {"x": 99, "y": 67, "z": -291, "block_id": "minecraft:cobblestone",
                   "collision_empty": False, "fluid": {"empty": True}}]
        for y, block, empty in ((63, "minecraft:cobblestone", False),
                                (64, "minecraft:air", True), (65, "minecraft:air", True)):
            blocks.append({"x": 96, "y": y, "z": -298, "block_id": block,
                           "collision_empty": empty, "fluid": {"empty": True}})
        blocks.append(self.DOOR)
        return blocks

    def _probe(self, player, walk):
        """`walk(name, arguments)` decides each navigation; returns the probe."""
        probe = Mock()
        probe.remaining.return_value = 300.0
        probe.observe.side_effect = lambda: {"player": dict(player)}

        def call(name, arguments):
            if name == "minecraft_navigate_to_block":
                rejected = walk(arguments)
                if rejected:
                    raise RuntimeError(rejected)
                if (arguments["x"], arguments["y"], arguments["z"]) != self.DOOR_XYZ:
                    player.update(x=float(arguments["x"]), y=float(arguments["y"]),
                                  z=float(arguments["z"]))
                return {"status": "ok"}
            if name == "minecraft_wait_for_loaded_block":
                return {"block_id": "minecraft:cobblestone"}
            if name == "minecraft_read_block":
                return self.DOOR
            if name == "minecraft_scan_blocks":
                return {"blocks": [{"y": y, "collision_empty": y != 63, "fluid": {"empty": True}}
                                   for y in (63, 64, 65)]}
            return {}
        probe.call.side_effect = call
        return probe

    def test_a_remote_door_loads_its_chunk_then_walks_straight_to_the_capture(self):
        player = {"x": 132.2, "y": 77.0, "z": -215.5}
        probe = self._probe(player, lambda arguments: None)
        with patch.object(qa, "capture_target", return_value={"retained_path": "house.png"}) as capture:
            shot = qa.capture_house(probe, "artifact", "house", self.BED, self._blocks(), building=self.HOUSE)
        self.assertEqual(shot["retained_path"], "house.png")
        self.assertFalse(shot["observer_teleported"])
        loaded = [call.args[1] for call in probe.call.call_args_list
                  if call.args[0] == "minecraft_wait_for_loaded_block"]
        self.assertTrue(loaded, "the door chunk must be covered before navigation or reading")
        self.assertEqual((loaded[0]["x"], loaded[0]["z"]), (96, -297))
        self.assertEqual(loaded[0]["timeout_seconds"], qa.DOOR_INITIAL_LOAD_TIMEOUT)
        calls = probe.call.call_args_list
        first_load = next(index for index, call in enumerate(calls)
                          if call.args[0] == "minecraft_wait_for_loaded_block")
        first_walk = next(index for index, call in enumerate(calls)
                          if call.args[0] == "minecraft_navigate_to_block")
        self.assertLess(first_load, first_walk, "the direct route must fence the door before navigating")
        walks = [call.args[1] for call in probe.call.call_args_list
                 if call.args[0] == "minecraft_navigate_to_block"]
        self.assertEqual((walks[0]["x"], walks[0]["z"]), (96, -297))
        self.assertLess(shot["observer_exterior"]["z"], self.HOUSE["min"][2])
        self.assertEqual((walks[-1]["x"], walks[-1]["z"]), (132, -216))
        capture.assert_called_once_with(probe, "artifact", "house", self.BED, return_to_start=False)

    def test_a_refused_straight_walk_takes_a_lateral_hop_then_the_door(self):
        player = {"x": 132.2, "y": 77.0, "z": -215.5}
        refused = {"ahead": 0}

        def walk(arguments):
            if (arguments["x"], arguments["y"], arguments["z"]) == self.DOOR_XYZ:
                # remote: the door's chunk is not held until the hops get close
                if math.dist((player["x"], player["z"]), (96, -297)) > 64:
                    return ('minecraft_navigate_to_block failed: {"code": "target chunk is not '
                            'client-loaded: 96, 64, -297", "retryable": false}')
                return None
            # the straight ahead candidate is unreachable; a lateral one is not
            if arguments["z"] == -253 and arguments["x"] == 115 and refused["ahead"] == 0:
                refused["ahead"] += 1
                return ('minecraft_navigate_to_block failed: {"code": "target is unreachable '
                        'from the current loaded client position: 115, 76, -253", "retryable": false}')
            return None
        probe = self._probe(player, walk)
        with patch.object(qa, "capture_target", return_value={"retained_path": "house.png"}) as capture:
            shot = qa.capture_house(probe, "artifact", "house", self.BED, self._blocks(), building=self.HOUSE)
        self.assertFalse(shot["observer_teleported"])
        walks = [call.args[1] for call in probe.call.call_args_list
                 if call.args[0] == "minecraft_navigate_to_block"]
        hops = [walk for walk in walks[:-2]          # the last two walks exit and restore the observer
                if (walk["x"], walk["y"], walk["z"]) != self.DOOR_XYZ]
        self.assertGreaterEqual(len(hops), 2)         # ahead refused, a lateral one walked
        start = (132, -216)
        for previous, following in zip([start] + [(hop["x"], hop["z"]) for hop in hops],
                                       [(hop["x"], hop["z"]) for hop in hops]):
            self.assertLessEqual(math.dist(previous, following), qa.DOOR_HOP_BLOCKS + qa.DOOR_SIDESTEP_BLOCKS)
        capture.assert_called_once()

    def test_house_round_trip_uses_supported_heights_when_both_endpoints_stream_out(self):
        player = {"x": 131.81, "y": 76.9375, "z": -215.5}
        plaza = (131, 76, -216)
        reached = []

        def walk(arguments):
            xyz = tuple(arguments[key] for key in "xyz")
            if xyz in (plaza, self.DOOR_XYZ):
                if math.hypot(xyz[0] - player["x"], xyz[2] - player["z"]) > 64:
                    return "target chunk is not client-loaded"
            elif xyz != self.EXTERIOR and xyz[1] != 70:
                return "target is unreachable from the current loaded client position"
            reached.append(xyz)
            return None

        probe = self._probe(player, walk)
        original = probe.call.side_effect

        def respond(method, args):
            if method == "minecraft_scan_blocks" and args["min_z"] != self.EXTERIOR[2]:
                # Only the lateral column has a dry landing. The other is open water.
                wet = args["min_x"] == 115
                return {"blocks": [{"y": y, "collision_empty": y > 69, "fluid": {"empty": not wet}}
                                   for y in (69, 70, 71)]}
            return original(method, args)

        probe.call.side_effect = respond
        with patch.object(qa, "capture_target", return_value={"retained_path": "house.png"}):
            shot = qa.capture_house(probe, "artifact", "house", self.BED, self._blocks(), building=self.HOUSE)
        self.assertFalse(shot["observer_teleported"])
        self.assertEqual(reached[:3], [(123, 70, -256), self.DOOR_XYZ, self.EXTERIOR])
        self.assertEqual(reached[-1], plaza)
        self.assertEqual(reached[-2][1], 70)

    def test_a_route_scan_transport_error_is_not_a_reason_to_teleport(self):
        player = {"x": 131.81, "y": 76.9375, "z": -215.5}
        probe = self._probe(player, lambda _: "target chunk is not client-loaded")
        original = probe.call.side_effect

        def respond(method, args):
            if method == "minecraft_scan_blocks":
                raise RuntimeError("MCP connection closed")
            return original(method, args)

        probe.call.side_effect = respond
        teleport = Mock()
        with self.assertRaisesRegex(RuntimeError, "MCP connection closed"):
            qa.capture_house(probe, "artifact", "house", self.BED, self._blocks(),
                             building=self.HOUSE, teleport=teleport)
        teleport.assert_not_called()

    def _cold_house_capture(self, *, restore_arrives):
        initial = {"x": 132.2, "y": 77.0, "z": -215.5}
        player = dict(initial)
        refusal = ('minecraft_navigate_to_block failed: {"code": "target is unreachable from '
                   'the current loaded client position", "retryable": false}')

        def walk(arguments):
            xyz = (arguments["x"], arguments["y"], arguments["z"])
            if xyz == self.EXTERIOR:
                return None
            return ('minecraft_navigate_to_block failed: {"code": "target chunk is not '
                    'client-loaded", "retryable": false}' if xyz == self.DOOR_XYZ else refusal)
        probe = self._probe(player, walk)
        order = []
        base_call = probe.call.side_effect

        def call(name, arguments):
            order.append((name, dict(arguments)))
            if name == "minecraft_wait_for_loaded_block" and \
                    (arguments["x"], arguments["z"]) != (96, -297) and not teleported:
                raise RuntimeError("waypoint chunk is not client-loaded")
            return base_call(name, arguments)

        teleported = []
        def teleport_to(*args):
            order.append(("teleport", args))
            teleported.append(args)
            if len(teleported) == 1 or restore_arrives:
                player.update(zip(("x", "y", "z"), args))

        def wait_for_arrival(predicate, label, **_):
            state = probe.observe()
            if not predicate(state):
                raise TimeoutError(label)
            return state

        probe.call.side_effect = call
        probe.wait.side_effect = wait_for_arrival
        return probe, Mock(side_effect=teleport_to), order

    def test_a_door_no_hop_can_reach_is_observed_from_the_console_teleport(self):
        probe, teleport, order = self._cold_house_capture(restore_arrives=True)
        with patch.object(qa, "DOOR_HOP_LIMIT", 2), \
                patch.object(qa, "capture_target", return_value={"retained_path": "house.png"}):
            shot = qa.capture_house(probe, "artifact", "house", self.BED, self._blocks(),
                                    building=self.HOUSE, teleport=teleport)
        self.assertTrue(shot["observer_teleported"])
        self.assertLess(shot["observer_exterior"]["z"], self.HOUSE["min"][2])
        # The pre-existing arrival fixture approaches the door's south face;
        # the ordinary egress instead crosses the north boundary of the house.
        self.assertEqual(teleport.call_args_list[0].args, (96.5, 64.0, -295.0))
        self.assertEqual(teleport.call_args_list[-1].args, (132.2, 77.0, -215.5))
        teleported = next(index for index, event in enumerate(order) if event[0] == "teleport")
        read = next(index for index, event in enumerate(order) if event[0] == "minecraft_read_block")
        post_teleport_loads = [index for index, event in enumerate(order)
                               if event[0] == "minecraft_wait_for_loaded_block"
                               and (event[1]["x"], event[1]["z"]) == (96, -297)
                               and teleported < index < read]
        self.assertTrue(post_teleport_loads,
                        f"the initial wait is not enough: teleport must precede a fresh door fence: {order}")
        self.assertEqual(probe.observe()["player"], {"x": 132.2, "y": 77.0, "z": -215.5})

    def test_a_teleport_restore_not_received_by_the_client_refuses_the_capture(self):
        probe, teleport, _ = self._cold_house_capture(restore_arrives=False)
        with patch.object(qa, "DOOR_HOP_LIMIT", 2), \
                patch.object(qa, "capture_target", return_value={"retained_path": "house.png"}):
            with self.assertRaisesRegex(TimeoutError, "house_capture_teleport_restored"):
                qa.capture_house(probe, "artifact", "house", self.BED, self._blocks(),
                                 building=self.HOUSE, teleport=teleport)

    def test_a_door_no_hop_can_reach_without_a_teleport_fails_with_a_named_error(self):
        player = {"x": 132.2, "y": 77.0, "z": -215.5}
        refusal = ('minecraft_navigate_to_block failed: {"code": "target is unreachable from '
                   'the current loaded client position", "retryable": false}')

        def walk(arguments):
            return ('minecraft_navigate_to_block failed: {"code": "target chunk is not '
                    'client-loaded", "retryable": false}'
                    if (arguments["x"], arguments["y"], arguments["z"]) == self.DOOR_XYZ else refusal)
        probe = self._probe(player, walk)
        with patch.object(qa, "DOOR_HOP_LIMIT", 2), patch.object(qa, "capture_target") as capture:
            with self.assertRaisesRegex(RuntimeError, "hop 1 was refused on every candidate"):
                qa.capture_house(probe, "artifact", "house", self.BED, self._blocks(), building=self.HOUSE)
        capture.assert_not_called()


class StorageReplyFixtureTests(unittest.TestCase):
    def test_only_the_first_live_reply_is_withheld_for_the_retry(self):
        first = b'98, 67, -155 has the following block data: {Items: []}\n'
        second = b'98, 67, -155 has the following block data: {Items: [{count: 50, id: "minecraft:cobblestone"}]}\n'
        relay = fixture.StorageReplyLog.__new__(fixture.StorageReplyLog)
        relay.reply = b""
        relay.withheld = []
        relay.error = None
        relay.drop_next_reply = True
        relay.arm((98, 67, -155))
        destination = io.BytesIO()

        relay._relay(io.BytesIO(first + second), destination)

        self.assertEqual(relay.withheld, [first], "the first real reply must fail to reach the reader")
        self.assertEqual(destination.getvalue(), fixture.PERF_FRAGMENT + second,
                         "the retry must relay a real embedded reply")
        self.assertFalse(relay.drop_next_reply)


class PlannerReadRecoveryTests(unittest.TestCase):
    """HARNESS-CIV-GATE-PLANNER-READ-BLOCKED-BY-STATUS-DIALOG and -STORAGE-READ-TIMEOUT."""

    DIALOG = "net.minecraft.client.gui.screens.dialog.MultiButtonDialogScreen"

    def _closing_window_probe(self):
        window = {"open": True}
        probe = Mock()
        probe.window = window
        probe.observe.side_effect = lambda: {
            "screen": {"class": self.DIALOG if window["open"] else "none", "open": window["open"]}}

        def call(name, arguments):
            if name == "minecraft_close_screen":
                window["open"] = False
            return {}

        probe.call.side_effect = call
        return probe

    def _status(self, probe, stock, projects=None, capture=None):
        def project_status(_probe, callback):
            if callback is not None:
                callback()
            return {"ui_nodes": [{"id": "dialog/title", "label": "Status"}]}

        probe.cover_storage = Mock()
        with patch.object(village, "_project_status", side_effect=project_status), \
                patch.object(village, "_project_progress", return_value=projects or []), \
                patch.object(village, "_recent_chat", return_value=[]), \
                patch.object(village, "_send", return_value=[]), \
                patch.object(village, "_settlement_stock", side_effect=stock) as stock_mock:
            probe.stock_mock = stock_mock
            return village._planner_status(
                probe, {}, (98, 67, -155), lambda pos: {}, capture,
                cover_storage=probe.cover_storage)

    def test_a_status_dialog_blocking_the_project_read_is_closed_retried_and_captured(self):
        probe = self._closing_window_probe()
        events = []

        def project_read(_probe, callback):
            events.append("read")
            if callback is not None:
                callback()
            label = "Status" if probe.window["open"] else "Construction"
            return {"ui_nodes": [{"id": "dialog/title", "label": label}]}

        def capture():
            events.append("capture")

        def project_rows(*_args, **_kwargs):
            if probe.window["open"]:
                raise RuntimeError("Status dialog blocks project rows while the window is open")
            return []

        with patch.object(village, "_project_status", side_effect=project_read) as read, \
                patch.object(village, "_project_progress", side_effect=project_rows), \
                patch.object(village, "_recent_chat", return_value=[]), \
                patch.object(village, "_send", return_value=[]), \
                patch.object(village, "_settlement_stock", return_value={}):
            status = village._planner_status(probe, {}, (98, 67, -155), lambda pos: {}, capture)
        self.assertFalse(probe.window["open"], "Close must really close the window, not just appear in the call log")
        self.assertEqual(read.call_count, 2)
        self.assertNotIn("projects_error", status)
        self.assertEqual(status["project_ui"], [{"id": "dialog/title", "label": "Construction"}])
        self.assertEqual(events, ["read", "capture", "read", "capture"],
                         "the successful retry must leave a fresh project screenshot")
        self.assertIn(call("minecraft_close_screen", {}), probe.call.call_args_list)

    def test_a_status_dialog_over_the_view_is_closed_and_the_read_retried(self):
        probe = self._closing_window_probe()
        projects = [{"blueprint": "house", "level": 1}, {"blueprint": "storage", "level": 1}]
        capture = Mock()

        def stock(*_args, **_kwargs):
            if probe.window["open"]:
                raise TimeoutError("storage read of block 98,67,-155 got no reply in 15.0s")
            return {"minecraft:cobblestone": 50}

        status = self._status(probe, stock, projects=projects, capture=capture)
        self.assertFalse(probe.window["open"], "storage succeeds only after Close really closes the window")
        self.assertEqual(status["projects"], projects)
        self.assertNotIn("storage_error", status)
        self.assertEqual(status["storage_now"], {"minecraft:cobblestone": 50})
        capture.assert_called_once_with()
        self.assertTrue(probe.stock_mock.call_args_list)
        self.assertTrue(all(call.kwargs.get("cover_storage") is probe.cover_storage
                            for call in probe.stock_mock.call_args_list),
                        "the recovery must preserve independent storage coverage on both sides")
        self.assertIn(call("minecraft_close_screen", {}), probe.call.call_args_list)

    def test_a_dialog_that_never_closes_names_itself_in_the_storage_error(self):
        dialog = {"screen": {"class": self.DIALOG, "open": True}}
        probe = Mock()
        probe.observe.side_effect = lambda: dict(dialog)
        with patch.object(village, "_settlement_stock", side_effect=TimeoutError("no reply")) as stock:
            with patch.object(village, "_project_status", return_value={"ui_nodes": []}), \
                    patch.object(village, "_project_progress", return_value=[]), \
                    patch.object(village, "_recent_chat", return_value=[]), \
                    patch.object(village, "_send", return_value=[]):
                status = village._planner_status(probe, {}, (98, 67, -155), lambda pos: {})
        self.assertEqual(stock.call_count, 2)
        self.assertIn("screen stayed open", status["storage_error"])
        self.assertIn(self.DIALOG, status["storage_error"])

    def test_a_console_reply_embedded_in_a_perf_line_is_accepted(self):
        payload = ('98, 67, -155 has the following block data: {Items: [{Slot: 0b, count: 50, '
                   'id: "minecraft:cobblestone"}], id: "minecraft:barrel", x: 98, y: 67, z: -155}')
        with tempfile.TemporaryDirectory() as directory:
            log = Path(directory) / "server.log"
            log.write_bytes(b"")

            class _Stdin:
                def write(self, data):
                    # The perf line has no trailing newline yet: the reply lands mid-line
                    # exactly as run 20261126T101004 logged it (`... post=0.0398, 67, -155 has`).
                    with log.open("ab") as stream:
                        stream.write(b"perf: tick outer ms: tick=141292 pre=0.02 run=1.91 post=0.03")
                        stream.write(payload.encode())

                def flush(self):
                    pass

            server = SimpleNamespace(stdin=_Stdin())
            try:
                totals = village._read_storage_container(server, log, (98, 67, -155), 2.0)
            except TimeoutError as error:
                self.fail(f"embedded console reply was not parsed: {error}")
        self.assertEqual(totals, {"minecraft:cobblestone": 50})


class RemoteStorageScanTests(unittest.TestCase):
    """The settlement's own Storage can stand beyond the observer's loaded radius."""

    LINE = "#3 storage level 1 [28, 66, -170]-[32, 70, -168]"

    def _probe(self, outcomes):
        probe = Mock()
        probe.remaining.return_value = 300.0
        scans = iter(outcomes)

        def call(name, arguments):
            if name == "minecraft_scan_blocks":
                outcome = next(scans)
                if isinstance(outcome, Exception):
                    raise outcome
                return outcome
            if name == "minecraft_wait_for_loaded_block":
                return {"block_id": "minecraft:cobblestone"}
            return {}
        probe.call.side_effect = call
        return probe

    def test_a_remote_storage_scan_waits_for_one_loaded_cell_then_reads(self):
        refusal = RuntimeError('minecraft_scan_blocks failed: {"code": "client chunk is not '
                               'loaded at 28, 68, -168", "retryable": false, "stage": "automation"}')
        chest = {"x": 30, "y": 66, "z": -169, "block_id": "minecraft:chest"}
        probe = self._probe([refusal, {"blocks": [chest], "truncated": False}])
        stock = village._settlement_stock(probe, {}, (30, 66, -169), [self.LINE],
                                         lambda pos: {"minecraft:birch_log": 128})
        self.assertEqual(stock, {"minecraft:birch_log": 128})
        waits = [call.args[1] for call in probe.call.call_args_list
                 if call.args[0] == "minecraft_wait_for_loaded_block"]
        self.assertEqual(len(waits), 1)
        self.assertEqual((waits[0]["x"], waits[0]["z"]), (28, -170))

    def test_a_storage_that_stays_unloaded_names_its_bounds(self):
        refusal = RuntimeError('minecraft_scan_blocks failed: {"code": "client chunk is not '
                               'loaded at 28, 68, -168", "retryable": false}')
        probe = self._probe([refusal, refusal])
        with self.assertRaisesRegex(RuntimeError, r"owned storage at \(28, 66, -170\)"):
            village._settlement_stock(probe, {}, (30, 66, -169), [self.LINE],
                                      lambda pos: {"minecraft:birch_log": 128})

    def test_a_non_chunk_refusal_is_not_retried(self):
        refusal = RuntimeError("minecraft_scan_blocks failed: server refused the read")
        probe = self._probe([refusal])
        with self.assertRaisesRegex(RuntimeError, "server refused the read"):
            village._settlement_stock(probe, {}, (30, 66, -169), [self.LINE],
                                      lambda pos: {"minecraft:birch_log": 128})
