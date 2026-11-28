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
        husk = {"entity_type": "minecraft:husk", "texture_layer": 5,
                "texture": "minecraft:textures/entity/zombie/husk.png"}
        layer = {"material": "EntityCutout", "layer": 5, "indices": 432,
                 "uv_digest": 1456096035503584901}
        reference = {"material": "EntityCutout", "layer": 5, "indices": 216,
                     "uv_digest": 1040946790008290406}
        extraction = {"entities": [record, husk], "entity_layer_geometry": [layer],
                      "crowd_fallback": {kind: {"invisible or glowing": 1}
                                         for kind in ("minecraft:zombie", "minecraft:husk")}}
        shots = {"empty": ({"entity_extraction": {"entities": []}}, None),
                 "zombie": ({"entity_extraction": extraction}, None),
                 "husk": ({"entity_extraction": {"entities": [husk],
                                                  "entity_layer_geometry": [reference]}}, None)}
        with patch("tools.harness.backends.scene_shot._load_shots", return_value=shots):
            scene_shot.check_zombie_limb_uv(Probe(), Path("."))
            layer["uv_digest"] ^= 1
            with self.assertRaisesRegex(AssertionError, "zombie_left_arm_leg_uv_digest"):
                scene_shot.check_zombie_limb_uv(Probe(), Path("."))
            layer["uv_digest"] ^= 1
            reference["uv_digest"] ^= 1
            with self.assertRaisesRegex(AssertionError, "husk_reference_uv_digest"):
                scene_shot.check_zombie_limb_uv(Probe(), Path("."))
            reference["uv_digest"] ^= 1
            extraction["crowd_fallback"] = {}
            with self.assertRaisesRegex(AssertionError, "zombie_husk_cpu_path"):
                scene_shot.check_zombie_limb_uv(Probe(), Path("."))


class GiantLimbSceneTest(unittest.TestCase):
    def test_rejects_wrong_uv_or_missing_single_subject(self):
        record = {"entity_type": "minecraft:giant", "rig": "minecraft:giant#renderer_main", "texture_layer": 7,
                  "texture": "minecraft:textures/entity/zombie/zombie.png"}
        layer = {"material": "EntityCutout", "layer": 7, "indices": 216,
                 "uv_digest": 14977400266946880582}
        extraction = {"entities": [record], "entity_layer_geometry": [layer]}
        shots = {"empty": ({"entity_extraction": {"entities": []}}, None),
                 "giant": ({"entity_extraction": extraction}, None)}
        with patch("tools.harness.backends.scene_shot._load_shots", return_value=shots):
            scene_shot.check_giant_limb_uv(Probe(), Path("."))
            layer["uv_digest"] ^= 1
            with self.assertRaisesRegex(AssertionError, "giant_left_arm_leg_uv_digest"):
                scene_shot.check_giant_limb_uv(Probe(), Path("."))
            layer["uv_digest"] ^= 1
            record["rig"] = "zombie"
            with self.assertRaisesRegex(AssertionError, "giant_single_subject"):
                scene_shot.check_giant_limb_uv(Probe(), Path("."))


if __name__ == "__main__":
    unittest.main()
