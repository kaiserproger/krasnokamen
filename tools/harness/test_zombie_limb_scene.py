import unittest
from pathlib import Path
from unittest.mock import patch

from tools.harness.backends import scene_shot


class Probe:
    def __init__(self):
        self.report = {}

    def check(self, name, condition):
        if not condition:
            raise AssertionError(name)


class ZombieLimbSceneTest(unittest.TestCase):
    def test_rejects_wrong_uv_or_missing_cpu_path(self):
        record = {"entity_type": "minecraft:zombie", "texture_layer": 5,
                  "texture": "minecraft:textures/entity/zombie/zombie.png"}
        layer = {"material": "EntityCutout", "layer": 5, "indices": 216,
                 "uv_digest": 14977400266946880582}
        extraction = {"entities": [record], "entity_layer_geometry": [layer],
                      "crowd_fallback": {"minecraft:zombie": {"invisible or glowing": 1}}}
        shots = {"empty": ({"entity_extraction": {"entities": []}}, None),
                 "zombie": ({"entity_extraction": extraction}, None)}
        with patch("tools.harness.backends.scene_shot._load_shots", return_value=shots):
            scene_shot.check_zombie_limb_uv(Probe(), Path("."))
            layer["uv_digest"] ^= 1
            with self.assertRaisesRegex(AssertionError, "zombie_limb_authored_uv_digest"):
                scene_shot.check_zombie_limb_uv(Probe(), Path("."))
            layer["uv_digest"] ^= 1
            extraction["crowd_fallback"] = {}
            with self.assertRaisesRegex(AssertionError, "zombie_limb_cpu_path"):
                scene_shot.check_zombie_limb_uv(Probe(), Path("."))


if __name__ == "__main__":
    unittest.main()
