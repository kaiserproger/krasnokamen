"""The startup assertion rejects missing or prolonged mapped-blank intervals."""
import unittest

from .backends.startup_map_observer import painted_promptly


class StartupMapObserverTests(unittest.TestCase):
    def test_painted_promptly_requires_bounded_measured_interval(self):
        self.assertTrue(painted_promptly({"first_painted_seconds": 0.16}))
        self.assertFalse(painted_promptly({"first_painted_seconds": 5.3}))
        self.assertFalse(painted_promptly({"first_painted_seconds": -1}))
        self.assertFalse(painted_promptly({}))
        self.assertFalse(painted_promptly({"first_painted_seconds": True}))


if __name__ == "__main__":
    unittest.main()
