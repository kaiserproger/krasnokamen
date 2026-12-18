"""Reject plausible false greens in Java dripstone evidence."""
import unittest

from tools.harness.backends import java_dripstone_ceiling as scene


class DripstoneEvidenceTests(unittest.TestCase):
    def test_ceiling_rejects_default_and_thick_base(self):
        expected = scene._tip("down")
        block = {"block_id": "minecraft:pointed_dripstone", "fluid": {"empty": True},
                 "properties": {"vertical_direction": "down", "thickness": "tip", "waterlogged": "false"}}
        self.assertTrue(scene._matches(block, expected))
        for direction, shape in (("up", "tip"), ("down", "base"), ("down", "frustum")):
            with self.subTest(direction=direction, shape=shape):
                block["properties"].update(vertical_direction=direction, thickness=shape)
                self.assertFalse(scene._matches(block, expected))

    def test_waterlogged_bit_alone_does_not_prove_preserved_source(self):
        block = {"block_id": "minecraft:pointed_dripstone",
                 "properties": {"vertical_direction": "up", "waterlogged": "true", "thickness": "tip"},
                 "fluid": {"fluid_id": "minecraft:water", "empty": False, "amount": 8, "source": True}}
        expected = scene._tip("up", wet=True)
        self.assertTrue(scene._matches(block, expected))
        block["fluid"].update(source=False, amount=7)
        self.assertFalse(scene._matches(block, expected))

    def test_stale_pre_extension_verdict_and_stack_do_not_mask_bad_break(self):
        stack = 'SceneShot has the following entity data: {Slot: 0b, count: 7, id: "minecraft:pointed_dripstone"}'
        lines = ["end", stack, "Test failed", "Test passed", "begin", stack, "Test passed", "Test passed"]
        self.assertEqual(scene._replies(lines, "begin", "end", 2), (["Test passed", "Test failed"], 7))
        for missing in (1, 2, 4):
            with self.subTest(missing=missing), self.assertRaises(RuntimeError):
                scene._replies(lines[:missing] + lines[missing + 1:], "begin", "end", 2)
