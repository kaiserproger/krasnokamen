"""False-green guards for the Java 26.3 Efficiency evidence rules."""
import unittest

from tools.harness import wire
from tools.harness.backends import java_efficiency as scene


class EfficiencyEvidenceTests(unittest.TestCase):
    def test_solid_and_air_bracket_mutation_not_client_stop(self):
        # START happened from 100..103; the world was still solid at 279,
        # and was first confirmed air at 287. No client STOP is a time oracle.
        self.assertEqual(scene._bounds(100, 103, 279, 287), [176, 187])
        with self.assertRaisesRegex(RuntimeError, "non-monotone"):
            scene._bounds(100, 103, 288, 287)

    def test_overlapping_speed_windows_do_not_prove_acceleration(self):
        self.assertFalse(scene._faster({"plain": [176, 187], "efficiency_v": [170, 176]}))
        self.assertTrue(scene._faster({"plain": [176, 187], "efficiency_v": [49, 61]}))

    def test_speedup_alone_does_not_establish_stock_parity(self):
        stock = {"plain": [176, 187], "efficiency_v": [49, 61]}
        candidate = {"plain": [177, 188], "efficiency_v": [73, 83]}
        self.assertTrue(scene._faster(candidate))
        self.assertFalse(scene._agree(stock, candidate))

    def test_air_update_for_another_cell_cannot_complete_the_hold(self):
        target_x, target_y, target_z = scene.TARGET
        air = wire.write_varint(0)
        adjacent = wire.pack_block_position((target_x, target_y - 1, target_z)) + air
        self.assertIsNone(scene.MiningWire._event("block_update", adjacent))
        self.assertEqual(scene.MiningWire._event("block_update", scene.PACKED_TARGET + air), {"state": 0})

    def test_hotbar_components_are_not_taken_from_another_slot(self):
        raw = '{Slot: %db, count: 1, id: "minecraft:diamond_pickaxe", components: {' \
              '"minecraft:enchantments": {"minecraft:efficiency": 5}}}'
        self.assertEqual(scene._stack_patch(raw % 0), {
            "minecraft:enchantments": '{"minecraft:efficiency": 5}',
        })
        with self.assertRaisesRegex(RuntimeError, "hotbar.0"):
            scene._stack_patch(raw % 1)
