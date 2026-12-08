"""Reset-boundary regression for the graphical dry-respawn assertion."""
import unittest
from pathlib import Path
from types import SimpleNamespace

from tools.harness.backends import java_dry_respawn as scene
from tools.harness.backends.probe_steps import ProbeSteps


class DryRespawnEpochTests(unittest.TestCase):
    def epochs(self, java_metadata):
        wire = scene.RespawnWire.__new__(scene.RespawnWire)
        wire.lifecycle = [
            {"ns": 10, "role": "horizon", "kind": "respawn"},
            {"ns": 11, "role": "java", "kind": "add_entity", "entity": 7, "uuid": "actor"},
        ]
        wire.swim = SimpleNamespace(rows={
            "horizon": [{"ns": 9, "packet": "set_entity_data", "entity": 3, "flags": 8}],
            "java": java_metadata,
        })
        return wire.epochs(5, 30, "actor")

    def test_omitted_fresh_flags_are_unknown_and_transient_sprint_fails(self):
        epochs = self.epochs([
            {"ns": 12, "packet": "set_entity_data", "entity": 7, "pose": 0},
            {"ns": 13, "packet": "set_entity_data", "entity": 7, "flags": 8},
            {"ns": 14, "packet": "set_entity_data", "entity": 7, "flags": 0},
        ])
        self.assertIsNone(epochs["horizon"]["first_flags"])
        self.assertEqual(epochs["java"]["first_flags"], 8)
        steps = ProbeSteps(None, Path("."), 30, scene.SCENARIO)
        with self.assertRaisesRegex(RuntimeError, scene.PROVING_ASSERTION):
            scene._judge(steps, epochs, None, None, "")
        self.assertFalse(steps.report["assertions"][scene.PROVING_ASSERTION])

    def test_absent_flags_remain_unknown_after_reset(self):
        epochs = self.epochs([{"ns": 12, "packet": "set_entity_data", "entity": 7, "pose": 0}])
        self.assertIsNone(epochs["java"]["first_flags"])
        self.assertEqual(epochs["java"]["first_pose"], 0)
        self.assertEqual(epochs["horizon"]["metadata"], [])


if __name__ == "__main__":
    unittest.main()
