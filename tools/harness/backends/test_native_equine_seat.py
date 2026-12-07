"""The mounted witness must reject a different rider or an unchanged pose."""
import unittest

from .native_equine_seat import _rider_pose_checks


def box(x0, x1, y0, y1, z0, z1):
    return {"min_x": x0, "max_x": x1, "min_y": y0, "max_y": y1, "min_z": z0, "max_z": z1}


class EquineSeatChecks(unittest.TestCase):
    def setUp(self):
        self.mount = {"bounding_box": box(-0.7, 0.7, 10.0, 11.6, -0.7, 0.7)}
        self.seated = {"entity_uuid": "rider", "y": 11.0, "submitted_body_height": 1.5,
                       "bounding_box": box(-0.3, 0.3, 11.0, 12.8, -0.3, 0.3)}
        self.released = {"entity_uuid": "rider", "y": 10.0, "submitted_body_height": 1.8,
                         "bounding_box": box(1.0, 1.6, 10.0, 11.8, 0.0, 0.6)}

    def test_same_physical_dimensions_can_have_a_different_submitted_pose(self):
        self.assertTrue(all(_rider_pose_checks(self.mount, self.seated, self.released).values()))

    def test_replacement_rider_and_wrong_body_do_not_pass(self):
        self.released["entity_uuid"] = "other"
        self.released["y"] = 11.0
        checks = _rider_pose_checks(self.mount, self.seated, self.released)
        self.assertFalse(checks["same_rider_uuid"])
        self.assertFalse(checks["released_bounds_at_received_body"])

    def test_displaced_or_standing_mounted_rider_does_not_pass(self):
        self.seated["bounding_box"] = box(3.0, 3.6, 11.0, 12.8, 3.0, 3.6)
        self.seated["submitted_body_height"] = self.released["submitted_body_height"]
        checks = _rider_pose_checks(self.mount, self.seated, self.released)
        self.assertFalse(checks["rider_seated_over_mount"])
        self.assertFalse(checks["rider_pose_changes_after_dismount"])

    def test_submitted_height_roundoff_does_not_prove_a_pose_change(self):
        self.seated["submitted_body_height"] = self.released["submitted_body_height"] - 0.000001
        checks = _rider_pose_checks(self.mount, self.seated, self.released)
        self.assertFalse(checks["rider_pose_changes_after_dismount"])
