"""Device evidence and reset boundaries for graphical dry respawn."""
import unittest
from pathlib import Path
from tempfile import TemporaryDirectory
from types import SimpleNamespace

from tools.harness.backends import java_dry_respawn as scene
from tools.harness.runtime import horizon_renderer
from tools.harness.backends.probe_steps import ProbeSteps


class HorizonRendererTests(unittest.TestCase):
    def test_requires_the_client_device_not_compositor_or_other_log_lines(self):
        with TemporaryDirectory() as directory:
            log = Path(directory) / "client.log"
            log.write_text("Accelerated: yes\nOpenGL renderer string: AMD Radeon\n")
            with self.assertRaisesRegex(RuntimeError, "missing Horizon renderer"):
                horizon_renderer(log)
            device = "AMD Radeon RX 9060 XT (RADV GFX1200)"
            log.write_text(f"[INFO] Horizon renderer: {device}\nloaded\n")
            self.assertEqual(horizon_renderer(log), device)

    def test_rejects_missing_device_and_software_even_after_gpu_selection(self):
        with TemporaryDirectory() as directory:
            log = Path(directory) / "client.log"
            for device in ("", "unknown", "llvmpipe (LLVM 20)", "lavapipe", "softpipe",
                           "Intel CPU", "SwiftShader Device", "NVIDIA software rasterizer"):
                with self.subTest(device=device):
                    log.write_text(f"Horizon renderer: NVIDIA GeForce RTX\nHorizon renderer: {device}\nloaded\n")
                    with self.assertRaisesRegex(RuntimeError, "hardware Horizon renderer"):
                        horizon_renderer(log)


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
