"""Tests of the frame oracle; generated images are not gameplay evidence."""

import json
import tempfile
import unittest
from pathlib import Path

from PIL import Image, ImageDraw

from tools.harness.backends.test_instance_scene_checks import check_test_instance_box


class Probe:
    def __init__(self):
        self.report = {}

    def check(self, name, value):
        if not value:
            raise AssertionError(name)


def frames(root, *, wire=True, marker=True, indices=(0, 72, 108)):
    directory = root / "screenshots"
    directory.mkdir(exist_ok=True)
    names = ("test-instance-empty", "test-instance-box", "test-instance-marker")
    for i, name in enumerate(names):
        frame = {"gpu_completion": True, "camera_position": [1000.5, 161.62, 1002.0],
                 "yaw": 0, "pitch": 0, "entity_extraction": {
                     "block_entities": int(indices[i] > 0), "block_entity_indices": indices[i]}}
        (directory / f"{name}.json").write_text(json.dumps(frame))
        image = Image.new("RGB", (1280, 720), (40, 40, 40))
        draw = ImageDraw.Draw(image)
        if i >= 1 and wire:
            draw.line((400, 200, 500, 200), fill=(220, 220, 220), width=2)
        if i == 2 and marker:
            draw.rectangle((600, 300, 610, 310), fill=(220, 20, 20))
        image.save(directory / f"{name}.png")


class TestInstanceSceneChecks(unittest.TestCase):
    def test_requires_box_and_distinct_marker_in_captured_frame(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            frames(root)
            check_test_instance_box(Probe(), root)
            frames(root, wire=False)
            with self.assertRaisesRegex(AssertionError, "test_instance_box_visible"):
                check_test_instance_box(Probe(), root)
            frames(root, marker=False)
            with self.assertRaisesRegex(AssertionError, "test_instance_marker_visible"):
                check_test_instance_box(Probe(), root)
            frames(root, indices=(0, 0, 0))
            with self.assertRaisesRegex(AssertionError, "test_instance_box_submitted"):
                check_test_instance_box(Probe(), root)


if __name__ == "__main__":
    unittest.main()
