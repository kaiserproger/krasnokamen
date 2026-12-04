from unittest import TestCase

from .backends.battle_foot_wire import FootWitness


def recorded_trace(positions, goals=None, *, gap=(0.0, 0.0), terrain=None):
    terrain = gap if terrain is None else terrain
    if goals is None:
        goals = [(1.0, 2.0)] * len(positions)
    for tick, ((x, z), (gx, gz)) in enumerate(zip(positions, goals), 10):
        yield (f'TRACE mc_core::battle_foot_steering: foot steering step '
               f'tick={tick} actor=540 x={x} z={z} goal_x={gx} goal_z={gz} '
               f'raw_x=1.0 raw_z=0.0 gap_x={gap[0]} gap_z={gap[1]} '
               f'terrain_x={terrain[0]} terrain_z={terrain[1]} final_x={terrain[0]} final_z={terrain[1]}')


def feed(witness, positions):
    for tick, (x, z) in enumerate(positions, 10):
        witness.sample(tick, 540, round(x * 4096), round(z * 4096))
    return witness.report()


class BattleFootWireTests(TestCase):
    def test_sustained_reversal_is_counted_in_every_observed_cohort(self):
        positions = [(0, 0), (0, 0.079), (0, 0), (0, 0.079), (0, 0), (0, 0.079)]
        goals = [(3, 2 + tick * .01) for tick in range(len(positions))]
        result = feed(FootWitness(recorded_trace(positions, goals, gap=(0.0, 1.58))), positions)
        self.assertEqual(result['repeating_windows'], 1)
        self.assertEqual(result['unjoined_pairs'], 0)
        self.assertEqual(result['reversals'], dict.fromkeys(result['coverage'], 4))
        self.assertEqual(result['first_reversing_stage'], {'resolved_motion': 4})
        self.assertEqual(result['reachable_progress'], 0)

    def test_wrong_clock_does_not_prove_coverage(self):
        positions = [(0, 0), (0, 0.079), (0, 0), (0, 0.079), (0, 0), (0, 0.079)]
        result = feed(FootWitness(recorded_trace(positions[1:] + positions[:1])), positions)
        self.assertEqual(result['unjoined_pairs'], 4)
        self.assertEqual(result['repeating_windows'], 1)
        self.assertFalse(any(result['coverage'].values()))

    def test_reachable_static_slot_has_positive_progress(self):
        positions = [(0.0, 0), (0.100, 0), (0.14, 0)]
        goals = [(0.14, 0)] * 3
        result = feed(FootWitness(recorded_trace(positions, goals, gap=(2.0, 0.0))), positions)
        self.assertGreater(result['reachable_progress'], 0)
        self.assertEqual(result['repeating_windows'], 0)

    def test_first_gap_is_distinguished_from_unchanged_terrain(self):
        positions = [(0, 0), (0, 0.079), (0, 0), (0, 0.079), (0, 0), (0, 0.079)]
        trace = list(recorded_trace(positions, gap=(0, 1.58)))
        for i in (1, 3):
            trace[i] = trace[i].replace('_z=1.58', '_z=-1.58')
        result = feed(FootWitness(trace), positions)
        self.assertEqual(result['first_reversing_stage'], {'first_gap': 4})
        self.assertEqual(result['coverage']['clear_way'], 4)
