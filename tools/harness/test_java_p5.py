"""Cheap prerequisite checks for the focused P5 graphical runner."""
from __future__ import annotations

import unittest
import tempfile
from pathlib import Path
from unittest import mock

from .backends import client_probes, java_p5, java_parrot, native_p5


class JavaP5Tests(unittest.TestCase):
    def test_parrot_gate_refuses_absent_or_unknown_observation(self) -> None:
        for expected in (False, True):
            self.assertFalse(java_parrot._dance_is(None, expected))
            self.assertFalse(java_parrot._dance_is({}, expected))
            self.assertTrue(java_parrot._dance_is({"parrot_dancing": expected}, expected))
            self.assertFalse(java_parrot._dance_is({"parrot_dancing": not expected}, expected))

    def test_towns_fixture_disables_spawn_protection(self) -> None:
        with tempfile.TemporaryDirectory() as root:
            artifact = Path(root)
            ctx = mock.Mock(scenario_id="java-v2-p5-towns", client="java", windowed=False,
                            extra_args=[], platform=None, timeout_seconds=450, artifact_dir=artifact)
            with (mock.patch.object(client_probes, "plugin_directory", return_value=artifact),
                  mock.patch.object(client_probes, "_server_binary", return_value=artifact / "server"),
                  mock.patch.object(client_probes.runtime, "REPO_ROOT", artifact),
                  mock.patch.object(client_probes, "prepare_operator_fixture", side_effect=RuntimeError("stop"))):
                try:
                    with self.assertRaisesRegex(RuntimeError, "stop"):
                        client_probes.run(ctx, "entities")
                except FileNotFoundError as error:
                    self.fail(f"towns configuration read unrelated backend source: {error}")
            self.assertIn("spawn_protection = 0", (artifact / "server.toml").read_text())

    def test_town_readback_rejects_a_stale_pre_command_reply(self) -> None:
        reply = "p5qa: 1 members, 1 claims."
        history = [reply]
        steps = mock.Mock(transcript=[], report={})

        def call(name: str, arguments: dict) -> dict:
            if not arguments["command"]:
                history.insert(0, arguments["message"])
            return {}

        def wait(predicate: object, label: str) -> dict:
            if label.endswith("_reply"):
                self.assertFalse(predicate({"recent_chat": list(history)}))
                history.insert(0, reply)
            state = {"recent_chat": list(history)}
            self.assertTrue(predicate(state))
            return state

        steps.call.side_effect = call
        steps.wait.side_effect = wait
        java_p5._command(steps, "town info p5qa", reply)
        self.assertEqual(len(steps.report["ordinary_commands"]), 1)

    def test_cursor_total_includes_carried_but_not_result_preview(self) -> None:
        state = {"container": {"slots": [
            {"slot": 0, "item_id": "minecraft:apple", "count": 64},
            {"slot": 1, "item_id": "minecraft:apple", "count": 1},
            {"slot": 10, "item_id": "minecraft:apple", "count": 6},
        ], "carried": {"item_id": "minecraft:apple", "count": 1}}}
        self.assertEqual(java_p5._menu_item_total(state, "minecraft:apple"), 8)
        self.assertEqual(java_p5._menu_item_total(state, "minecraft:diamond"), 0)

    def test_native_dyed_component_black_is_not_absence(self) -> None:
        steps = mock.Mock(report={})
        steps.call.return_value = {"components": {"minecraft:dyed_color": 0}}
        native_p5._component_receipt(steps, "black", 0)
        steps.call.assert_called_once_with("minecraft_read_item_components", {"source": "selected"})
        steps.check.assert_called_once_with("black_received_color", True)

    def test_native_dyed_component_must_match_received_numeric_color(self) -> None:
        for received in ({}, {"minecraft:dyed_color": 1_481_884}):
            steps = mock.Mock(report={})
            steps.call.return_value = {"components": received}
            native_p5._component_receipt(steps, "magenta", 16_711_935)
            steps.check.assert_called_once_with("magenta_received_color", False)
