"""The potion observer records only valid received LevelEvent packets."""
import struct
import unittest

from .backends.potion_impact_wire import observe


class PotionImpactWireTests(unittest.TestCase):
    def test_records_potion_and_ignores_other_packets(self):
        events = []
        payload = struct.pack(">iqi?", 2002, 123, 0x123456, False)
        observe(events, 47, "configuration", 47, payload)
        observe(events, 47, "play", 48, payload)
        observe(events, 47, "play", 47, struct.pack(">iqi?", 2001, 123, 0, False))
        self.assertEqual(events, [])
        observe(events, 47, "play", 47, payload)
        self.assertEqual(events, [{"event": 2002, "position": 123, "data": 0x123456, "global": False}])

    def test_rejects_truncated_level_event(self):
        with self.assertRaisesRegex(ValueError, "payload length"):
            observe([], 47, "play", 47, b"bad")


if __name__ == "__main__":
    unittest.main()
