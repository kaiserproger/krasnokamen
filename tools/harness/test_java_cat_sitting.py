"""False greens the wet-cat scene's visual observation must reject."""
from __future__ import annotations

import tempfile
import unittest
from pathlib import Path

from PIL import Image, ImageDraw

from tools.harness.backends import java_cat_sitting as scene


class CatVisibilityTests(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.addCleanup(self.tmp.cleanup)
        self.root = Path(self.tmp.name)
        self.water = (35, 90, 150)
        self.cat = (205, 125, 55)
        self.size = (1280, 720)

    def png(self, name, color=None, draw=None):
        path = self.root / name
        image = Image.new("RGB", self.size, color or self.water)
        if draw is not None:
            draw(ImageDraw.Draw(image))
        image.save(path, format="PNG")
        return path

    def test_changed_cat_in_the_central_roi_is_visible(self):
        cx, cy = self.size[0] // 2, self.size[1] // 2
        before = self.png("empty-before.png")
        frame = self.png("cat.png", draw=lambda d: d.rectangle((cx - 35, cy - 70, cx + 34, cy - 11),
                                                                fill=self.cat))
        after = self.png("empty-after.png")
        result = scene._subject_visibility(before, frame, after)
        self.assertTrue(result["visible"])
        self.assertGreaterEqual(result["changed_pixels"], 4200)
        self.assertGreaterEqual(result["largest_component"], 4200)
        self.assertEqual(result["background_pixels"], 0)
        left, top, right, bottom = result["bbox"]
        self.assertLessEqual(left, cx - 35)
        self.assertLessEqual(top, cy - 70)
        self.assertGreaterEqual(right, cx + 35)
        self.assertGreaterEqual(bottom, cy - 10)

    def test_missing_outside_frame_or_crosshair_only_cat_is_not_visible(self):
        before = self.png("empty-before.png")
        after = self.png("empty-after.png")
        empty = self.png("missing.png")
        outside = self.png("outside.png", draw=lambda d: d.rectangle((20, 240, 110, 330), fill=self.cat))
        center = self.png("crosshair.png", draw=lambda d: d.rectangle((638, 358, 642, 362), fill=(240, 240, 240)))
        for path in (empty, outside, center):
            with self.subTest(frame=path.name):
                self.assertFalse(scene._subject_visibility(before, path, after)["visible"])

    def test_scattered_water_changes_or_a_speck_do_not_form_a_cat(self):
        before = self.png("empty-before.png")
        after = self.png("empty-after.png")

        def speck(d):
            for x in range(560, 700, 3):
                d.point((x, 280), fill=(220, 80, 20))
            for x in range(570, 670, 3):
                d.point((x, 286), fill=(220, 80, 20))
            d.rectangle((600, 350, 606, 356), fill=(220, 80, 20))

        frame = self.png("speck.png", draw=speck)
        result = scene._subject_visibility(before, frame, after)
        self.assertGreaterEqual(result["changed_pixels"], scene.MIN_SUBJECT_PIXELS)
        self.assertLess(result["largest_component"], scene.MIN_SUBJECT_COMPONENT)
        self.assertFalse(result["visible"])

    def test_region_wide_change_is_not_a_bounded_visible_cat(self):
        before = self.png("empty-before.png")
        after = self.png("empty-after.png")

        def fill_roi(d):
            left, top, right, bottom = scene._roi(self.size)
            d.rectangle((left, top, right - 1, bottom - 1), fill=(220, 80, 20))

        frame = self.png("whole-roi.png", draw=fill_roi)
        result = scene._subject_visibility(before, frame, after)
        self.assertGreater(result["changed_pixels"], scene.MAX_SUBJECT_PIXELS)
        self.assertFalse(result["visible"])

    def test_cat_remains_visible_over_small_water_animation_changes(self):
        before = self.png("empty-before.png", color=(35, 90, 150), draw=lambda d: d.rectangle((500, 300, 780, 302),
                                                                                             fill=(50, 105, 165)))
        after = self.png("empty-after.png", color=(35, 90, 150), draw=lambda d: d.rectangle((500, 302, 780, 304),
                                                                                           fill=(50, 105, 165)))
        cx, cy = self.size[0] // 2, self.size[1] // 2
        frame = self.png("cat.png", color=(35, 90, 150), draw=lambda d: (
            d.rectangle((500, 301, 780, 303), fill=(50, 105, 165)),
            d.rectangle((cx - 35, cy - 70, cx + 34, cy - 11), fill=self.cat)))
        result = scene._subject_visibility(before, frame, after)
        self.assertTrue(result["visible"])
        self.assertGreaterEqual(result["changed_pixels"], 4200)


if __name__ == "__main__":
    unittest.main()
