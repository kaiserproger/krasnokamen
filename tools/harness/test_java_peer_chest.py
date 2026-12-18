"""The consumer-visible chest oracle rejects frozen lids and silent playback."""
from unittest import TestCase

from PIL import Image, ImageDraw

from .backends.java_peer_chest import _difference, _sound_ok


class ChestEvidenceTests(TestCase):
    def test_frozen_or_ambiguous_lid_does_not_pass_as_open(self):
        closed = Image.new("RGB", (80, 80), "black")
        opened = closed.copy()
        ImageDraw.Draw(opened).rectangle((20, 20, 59, 59), fill="white")
        self.assertEqual(_difference(closed, opened, opened)["state"], "open")
        self.assertEqual(_difference(closed, opened, closed)["state"], "closed")
        middle = Image.blend(closed, opened, .5)
        self.assertEqual(_difference(closed, opened, middle)["state"], "ambiguous")
        with self.assertRaisesRegex(ValueError, "distinct lid"):
            _difference(closed, closed, closed)

    def test_packet_without_pcm_and_pcm_without_matching_packet_do_not_prove_sound(self):
        packet = [{"id": "minecraft:block.chest.open"}]
        quiet, audible = {"rms": 0.0}, {"rms": .01}
        self.assertTrue(_sound_ok(packet, audible, .001, "open"))
        self.assertFalse(_sound_ok(packet, quiet, .001, "open"))
        self.assertFalse(_sound_ok([], audible, .001, "open"))
        self.assertFalse(_sound_ok(packet, audible, .001, "close"))
        self.assertTrue(_sound_ok([], quiet, .001, None))
        self.assertFalse(_sound_ok(packet, quiet, .001, None))
        self.assertFalse(_sound_ok([], audible, .001, None))
