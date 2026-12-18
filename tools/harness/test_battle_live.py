"""Tests for battle-live evidence and process teardown."""

from __future__ import annotations

import io
import os
import sys
import unittest
from pathlib import Path
from tempfile import TemporaryDirectory
from types import SimpleNamespace
from unittest.mock import patch

from tools.harness import ledger
from tools.harness.backends import battle_live
from tools.harness.profiles import PROFILES, ProfileContext


def context(scenario: str, *extra: str) -> ProfileContext:
    return ProfileContext(artifact_dir=Path("/tmp/unused"), scenario_id=scenario, extra_args=list(extra))


LINE = ("2026-11-24T21:00:00.000000Z INFO mc_core::battle::live_players: Battle live respawned: PovRed "
        "side=red regiment=4 file=29 rank=0 at=30.73,94.00,37.83 yaw=12.5 kit_slots=4 kit_from=durable "
        "deaths=1 contact=true changed=true reason=none rule=contact")


class MarkerTest(unittest.TestCase):
    def test_respawn_coordinates_and_contact_flag(self) -> None:
        self.assertEqual(battle_live._parse_at(LINE), [30.73, 94.0, 37.83])
        self.assertIsNotNone(battle_live.CONTACT_TRUE.search(LINE))
        self.assertFalse(bool(battle_live.CONTACT_TRUE.search(LINE.replace("contact=true", "contact=false"))))
        self.assertIsNone(battle_live._parse_at("Battle live respawned: PovRed at=none"))

    def test_camera_witness_distinguishes_the_death_point_from_the_rejoined_holder(self) -> None:
        death = [4.0, 65.62, 6.0]
        viewer = {"player": {"eye": death}, "camera": {"entity_id": None}}
        holder = {"player": {"eye": [28.0, 65.62, 6.0]}}
        stale = battle_live._camera_witness(viewer, holder, 7, death)
        self.assertEqual((stale["gap"], stale["distance_from_death"]), (24.0, 0.0))
        self.assertFalse(battle_live._follows(stale))
        viewer["camera"] = {"entity_id": 6, "entity": {"position": [28.0, 64.0, 6.0], "eye_height": 1.62}}
        wrong_id = battle_live._camera_witness(viewer, holder, 7)
        self.assertAlmostEqual(wrong_id["gap"], 0.0)
        self.assertFalse(battle_live._follows(wrong_id))
        viewer["camera"]["entity_id"] = 7
        self.assertTrue(battle_live._follows(battle_live._camera_witness(viewer, holder, 7)))

    def test_point_prefers_the_block_position(self) -> None:
        self.assertEqual(battle_live._point({"player": {"block_pos": [1, 2, 3], "x": 9.0}}), [1.0, 2.0, 3.0])
        self.assertEqual(battle_live._point({"player": {"x": 1.0, "y": 64.0, "z": 2.0}}), [1.0, 64.0, 2.0])
        self.assertIsNone(battle_live._point({"player": {"health": 20.0}}))

    def test_judge_fails_the_step_on_any_failed_assertion(self) -> None:
        good = {"assertions": {"a": True, "b": True}, "passed": True}
        battle_live.judge(good)
        self.assertTrue(good["passed"])
        for bad in ({"assertions": {"a": True, "b": False}},
                    {"assertions": {"a": True}, "incomplete": ["no position"]},
                    {"assertions": {}}):
            with self.assertRaisesRegex(RuntimeError, "assertions failed"):
                battle_live.judge(dict(bad))

    def test_the_respawn_witness_reads_the_wal_archive(self) -> None:
        source = Path(battle_live.__file__).read_text()
        self.assertIn('"--crash-handoff"', source)
        self.assertIn("_respawn_enemy_witness", source)
        self.assertIn("holder_sees_an_enemy_after_respawn", source)
        missing = battle_live._respawn_enemy_witness(Path("/nonexistent-run"), [0.0, 64.0, 0.0])
        self.assertFalse(missing["archive_exists"])
        self.assertIsNone(missing["min_enemy_distance"])

    def test_the_profile_and_scenarios_are_registered(self) -> None:
        self.assertIn("battle-live", PROFILES)
        self.assertEqual(battle_live.scenario_ids(),
                         ("battle-live-respawn-line-contact", "battle-live-spectator-follows-respawn"))

    def test_only_its_named_scenarios_run(self) -> None:
        with self.assertRaisesRegex(ValueError, "battle-live runs only"):
            battle_live.run(context("battle-kit-census"))
        with self.assertRaisesRegex(ValueError, "battle-live runs only"):
            battle_live.run(context("battle-live-respawn-line-contact", "--extra"))

    @unittest.skipUnless(hasattr(os, "killpg"), "battle-live uses POSIX process groups")
    def test_failed_scene_reaps_its_runner_and_records_the_exit(self) -> None:
        recovery = battle_live.battle_recovery
        launch = recovery._launch
        child = None

        def start_runner(ctx, argv, log, **kwargs):
            nonlocal child
            child, index = launch(ctx, [sys.executable, "-c", "import signal; signal.pause()"], log, **kwargs)
            return child, index

        def fail_ready(*args, **kwargs):
            raise RuntimeError("scene runner did not become ready")

        with TemporaryDirectory() as directory:
            root = Path(directory)
            inputs = dict.fromkeys(("server", "recorder", "recorder_data", "cache", "world"), root)
            inputs["world_seed"] = 935
            ctx = ProfileContext(artifact_dir=root, scenario_id="battle-live-spectator-follows-respawn")
            try:
                with patch.object(recovery, "resolve_inputs", return_value=inputs), \
                        patch.object(recovery, "_launch", side_effect=start_runner), \
                        patch.object(recovery, "_runner_module", return_value=SimpleNamespace(watch_ready=fail_ready)), \
                        patch.object(battle_live.runtime, "start_weston", return_value=(None, ":99", io.StringIO())):
                    with self.assertRaisesRegex(RuntimeError, "scene runner did not become ready"):
                        battle_live.run(ctx)
                self.assertIsNotNone(child.poll(), "failed scene left its runner alive")
                self.assertEqual(ctx.exits, [child.returncode])
            finally:
                if child is not None and child.poll() is None:
                    child.kill()
                    child.wait(timeout=5)

    def test_a_report_only_passes_with_every_assertion(self) -> None:
        report: dict = {"assertions": {}}
        battle_live.check(report, "a", True)
        self.assertTrue(all(report["assertions"].values()))
        battle_live.check(report, "b", False, detail=3)
        self.assertFalse(all(report["assertions"].values()))
        self.assertEqual(report["observations"]["b"], 3)


    def test_a_measured_respawn_witness_is_named_singularly(self) -> None:
        report = {"assertions": {"holder_sees_an_enemy_after_respawn": False,
                                 "holder_back_in_play_after_respawn": True,
                                 "respawn_is_in_contact": True},
                  "observations": {"respawn_enemy_witness": {"min_enemy_distance": 71.53}}}
        with self.assertRaises(RuntimeError) as caught:
            battle_live.judge(report)
        self.assertIn("assertion failed: holder_sees_an_enemy_after_respawn", str(caught.exception))
        self.assertEqual(ledger._assertion_failure(
            {"error": str(caught.exception), "details": {}}), "holder_sees_an_enemy_after_respawn")

    def test_an_incomplete_report_never_takes_the_singular_path(self) -> None:
        report = {"assertions": {"holder_sees_an_enemy_after_respawn": False},
                  "incomplete": ["no client position"],
                  "observations": {"respawn_enemy_witness": {"min_enemy_distance": 71.53}}}
        with self.assertRaises(RuntimeError) as caught:
            battle_live.judge(report)
        self.assertIn("assertions failed:", str(caught.exception))
        self.assertIsNone(ledger._assertion_failure(
            {"error": str(caught.exception), "details": {}}))

    def test_a_holder_not_back_in_play_cannot_prove_the_witness(self) -> None:
        report = {"assertions": {"holder_sees_an_enemy_after_respawn": False,
                                 "holder_back_in_play_after_respawn": False},
                  "observations": {"respawn_enemy_witness": {"min_enemy_distance": 71.53}}}
        with self.assertRaises(RuntimeError) as caught:
            battle_live.judge(report)
        self.assertIn("assertions failed:", str(caught.exception))
        self.assertIsNone(ledger._assertion_failure(
            {"error": str(caught.exception), "details": {}}))

    def test_only_a_measured_stranded_camera_proves_the_spectator_row(self) -> None:
        respawn, rejoin = battle_live.CAMERA_RESPAWN, battle_live.CAMERA_REJOIN
        displaced = {"camera": None, "gap": 24.0, "distance_from_death": 0.0}
        report = {
            "scenario": "battle-live-spectator-follows-respawn",
            "assertions": {respawn: False, rejoin: False, "holder_rejoined_as_a_new_entity": True},
            "observations": {respawn: {"respawn": {"camera": None}, "displaced": displaced}},
        }
        for gap, verdict in [(24.0, respawn), (None, None)]:
            with self.subTest(gap=gap):
                displaced["gap"] = gap
                with self.assertRaises(RuntimeError) as caught:
                    battle_live.judge(report)
                self.assertEqual(ledger._assertion_failure({"error": str(caught.exception)}), verdict)


    def test_routed_and_removed_fighters_are_not_standing_enemies(self) -> None:
        regiments = [{"spec": {"faction": "red"}}, {"spec": {"faction": "blue"}}]
        member = {"regiment": 1, "id": "e1", "anchor": [1.0, 2.0, 3.0]}
        self.assertTrue(battle_live._standing_enemy(member, "red", regiments, set()))
        self.assertFalse(battle_live._standing_enemy(member, "blue", regiments, set()))
        self.assertFalse(battle_live._standing_enemy(member, "red", regiments, {"e1"}))
        self.assertFalse(battle_live._standing_enemy({**member, "routing": "retreat"},
                                                     "red", regiments, set()))
        self.assertFalse(battle_live._standing_enemy({**member, "anchor": None},
                                                     "red", regiments, set()))


if __name__ == "__main__":
    unittest.main()
