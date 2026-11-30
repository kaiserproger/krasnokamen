import copy
from pathlib import Path
import tempfile
import unittest

from .backends import village_baby_water as scene
from .backends.probe_steps import ProbeSteps


class BabyWaterWitnessTests(unittest.TestCase):
    def test_departure_requires_fresh_eviction_of_the_right_chunk(self):
        def line(kind, dimension, x, z, tick):
            return (f'2026-11-30T19:56:23Z DEBUG chunk_residency: chunk {kind} '
                    f'dimension={dimension} chunk_x={x} chunk_z={z} tick={tick}\n')

        with tempfile.TemporaryDirectory() as tmp:
            log = Path(tmp) / "server.log"
            log.write_text(line("evicted", 0, 63, 62, 35))
            departure = log.stat().st_size
            with log.open("a") as output:
                output.write(line("admitted", 0, 63, 62, 40))
                output.write(line("evicted", 1, 63, 62, 41))
                output.write(line("evicted", 0, 62, 62, 42))
                output.write(line("evicted", 0, 63, 62, 34))
                output.write(line("evicted", 0, 63, 62, 43).rstrip("\n"))
            red = ProbeSteps(None, Path(tmp), 0.05, "control")
            with self.assertRaisesRegex(RuntimeError, "assertion failed: eviction"):
                scene._wait_residency(red, log, departure, "evicted", (63, 62), "eviction", 39)
            with log.open("a") as output:
                output.write("\n")
            green = ProbeSteps(None, Path(tmp), 1, "restore")
            event = scene._wait_residency(green, log, departure, "evicted", (63, 62), "eviction", 39)
            self.assertEqual(event["tick"], 43)

    def test_stopped_witness_requires_same_live_baby_at_the_wet_floor(self):
        uuid = "09090909-0909-0909-0909-090909090909"
        baby = {"uuid": uuid, "dimension": scene.OVERWORLD, "entity_type": scene.VILLAGER,
                "position": list(scene.SUBMERGED), "health": 20, "alive": True, "villager_age": -20000}
        water = [{**dict(zip("xyz", cell)), "block": "minecraft:water", "dimension": scene.OVERWORLD}
                 for cell in (scene.POND_FLOOR, scene.POND_UPPER)]
        receipt = {"status": "PASS", "read_only": True, "source_unchanged": True, "checkpoint_tick": 703,
                   "selected_entities": [baby], "blocks": water}
        self.assertTrue(scene._submerged_checkpoint(receipt, uuid))
        for changes in ({"position": [1017.5, 200.0, 1002.5]}, {"uuid": "other"}, {"villager_age": 0},
                        {"health": 0}, {"dimension": "minecraft:the_nether"}):
            with self.subTest(changes=changes):
                wrong_baby = {**receipt, "selected_entities": [{**baby, **changes}]}
                self.assertFalse(scene._submerged_checkpoint(wrong_baby, uuid))
        self.assertFalse(scene._submerged_checkpoint({**receipt, "blocks": water[:1]}, uuid))

    def test_frame_needs_saved_pose_and_matching_gpu_completed_baby_rig(self):
        baby = {"entity_uuid": "saved", "entity_id": 42}
        pose = {"entity_type": scene.VILLAGER, "entity_uuid": "saved", "position": list(scene.SUBMERGED)}
        mesh = {"entity_type": scene.VILLAGER, "entity_id": 42, "rig": "minecraft:villager_baby#main"}
        frame = {"gait_frame": [pose], "entity_extraction": {"entities": [mesh]},
                 "entity_geometry": {"gpu_completed_indices": 768}}
        self.assertTrue(scene._drawn_baby(frame, baby, scene.SUBMERGED))
        for path, wrong in ((('gait_frame', 0, 'entity_uuid'), 'different'),
                            (('gait_frame', 0, 'position'), [1012.5, 201, 1002.5]),
                            (('entity_extraction', 'entities', 0, 'entity_id'), 43),
                            (('entity_extraction', 'entities', 0, 'rig'), 'minecraft:villager#main'),
                            (('entity_geometry', 'gpu_completed_indices'), 0)):
            with self.subTest(path=path):
                red = copy.deepcopy(frame)
                node = red
                for key in path[:-1]:
                    node = node[key]
                node[path[-1]] = wrong
                self.assertFalse(scene._drawn_baby(red, baby, scene.SUBMERGED))

    def test_water_without_a_distinct_head_patch_has_no_visibility_witness(self):
        from PIL import Image

        with tempfile.TemporaryDirectory() as tmp:
            path = Path(tmp) / "frame.png"
            image = Image.new("RGB", (1280, 720), (50, 70, 110))
            image.save(path)
            self.assertLess(scene._baby_pixel_contrast(path), 6)
            image.paste((64, 73, 107), (620, 304, 661, 329))
            image.save(path)
            self.assertGreaterEqual(scene._baby_pixel_contrast(path), 6)
