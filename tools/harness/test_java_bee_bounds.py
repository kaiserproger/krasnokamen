"""False greens the Java bee fixture must reject before a real client is started."""
import io
import unittest

from PIL import Image, ImageDraw

from tools.harness.backends import java_bee_bounds as scene


class BeeBoundsEvidenceTests(unittest.TestCase):
    def test_feet_in_air_do_not_excuse_wall_roof_or_corner_penetration(self):
        solids = {(8, 145, 9): "bookshelf", (7, 146, 9): "glass"}
        self.assertEqual(scene._overlap(scene._box((7.725, 145.5, 9.5), "adult"), solids), [])
        cases = [((7.79, 145.5, 9.5), [(8, 145, 9)]),
                 ((7.6, 145.56, 9.5), [(7, 146, 9)]),
                 ((7.79, 145.56, 9.5), list(solids))]
        for pos, hits in cases:
            with self.subTest(pos=pos):
                self.assertCountEqual(scene._overlap(scene._box(pos, "adult"), solids), hits)

    def test_baby_wrongly_given_adult_box_or_vertical_offset_is_rejected(self):
        pos = (7.79, 145.56, 9.5)
        solids = {(8, 145, 9), (7, 146, 9)}
        baby = {"x": pos[0], "y": pos[1], "z": pos[2], "bounding_box": scene._box(pos, "baby")}
        self.assertTrue(scene._aligned(baby, "baby"))
        self.assertEqual(scene._overlap(baby["bounding_box"], solids), [])
        baby["bounding_box"] = scene._box(pos, "adult")
        self.assertFalse(scene._aligned(baby, "baby"))
        shifted = scene._box((pos[0], pos[1] + .125, pos[2]), "baby")
        self.assertFalse(scene._aligned({**baby, "bounding_box": shifted}, "baby"))

    def test_server_selector_boxes_bound_all_six_faces_not_the_center(self):
        for age in ("adult", "baby"):
            with self.subTest(age=age):
                bb = scene._box((13.5, 145.5, 9.8), age)
                probes = list(scene._face_probes(bb))
                self.assertEqual({face for face, _, _ in probes}, set(bb))
                for face, inside, origin in probes:
                    with self.subTest(face=face, inside=inside):
                        # /execute @e[dx=0] is a unit box with positive-volume overlap.
                        actual = all(bb["min_" + a] < o + 1 and bb["max_" + a] > o
                                     for a, o in zip("xyz", origin))
                        self.assertEqual(actual, inside)
                        if inside:
                            axis = face[-1]
                            other_face = ("max_" if face.startswith("min_") else "min_") + axis
                            self.assertFalse(origin["xyz".index(axis)] < bb[other_face] < origin["xyz".index(axis)] + 1)

    def test_horizontal_edge_aim_is_inside_for_each_age_not_the_middle(self):
        for age in ("adult", "baby"):
            with self.subTest(age=age):
                box = scene._box((13.5, 145.5, 9.8), age)
                eye = {"x": box["max_x"] + .025, "eye_y": 145.62, "z": 8.65, "yaw": 0}
                self.assertAlmostEqual(scene._edge_inset(eye, box), -.025)
                aimed = scene._edge_aim(eye, box)
                self.assertIsInstance(aimed["yaw_deg"], int)
                self.assertIsInstance(aimed["pitch_deg"], int)
                self.assertAlmostEqual(scene._edge_inset({**eye, "yaw": aimed["yaw_deg"]}, box), .025, delta=.009)

    def test_receding_bee_stays_in_edge_band_through_next_flight_step(self):
        for age in ("adult", "baby"):
            for z in (10.4, 10.55, 10.7, 10.85, 11.0, 11.15):
                with self.subTest(age=age, z=z):
                    box = scene._box((13.5, 145.5, z), age)
                    eye = {"x": box["max_x"] + .025, "eye_y": 145.62, "z": 8.65}
                    eye["yaw"] = scene._edge_aim(eye, box)["yaw_deg"]
                    for at in (box, scene._box((13.5, 145.5, z + .15), age)):
                        self.assertTrue(.01 < scene._edge_inset(eye, at) < .065)

    def test_picture_requires_changed_body_pixels_where_the_box_projects(self):
        def png(image):
            stream = io.BytesIO()
            image.save(stream, format="PNG")
            stream.seek(0)
            return stream

        player = {"x": 8.5, "eye_y": 145.62, "z": 4.5}
        rect = scene._project(scene._box((7.6, 145.49, 9.5), "adult"), player)
        self.assertGreater(rect[0], 640)  # A bee west of an observer facing south projects to the right.
        background = Image.new("RGB", (1280, 720), (30, 155, 155))
        image = background.copy()
        draw = ImageDraw.Draw(image)
        draw.rectangle(rect, outline=(255, 255, 255))  # hitbox alone is not a rendered bee
        draw.rectangle((540, 340, 600, 370), fill=(200, 150, 65))  # wrong side of the screen
        self.assertEqual(scene._body_pixels(png(background), png(image), rect)[0], 0)
        x, y = rect[:2]
        draw.rectangle((x + 4, y + 4, x + 12, y + 12), fill=(200, 150, 65))
        self.assertEqual(scene._body_pixels(png(background), png(image), rect)[0], 81)
