import unittest

from tools.harness.backends.battle_holder_cave import ENTRY, _fell_in_shaft


class CaveRouteTest(unittest.TestCase):
    def test_a_death_is_only_evidence_after_the_same_holder_falls_in_the_shaft(self):
        approach = {'entity_id': 4, 'health': 20, 'on_ground': True, 'position': ENTRY}
        falling = {'entity_id': 4, 'health': 20, 'on_ground': False, 'position': [-194, 43, 24.5]}
        dead = {'entity_id': 4, 'health': 0, 'on_ground': True, 'position': [-197.6, 8, 22.7]}
        self.assertTrue(_fell_in_shaft([approach, falling, dead], 4))
        traces = (
            [approach, dead],  # a deep endpoint does not prove the route
            [approach, {**falling, 'position': [-194, 43, 28]}, dead],  # wrong hollow
            [approach, falling, {**dead, 'entity_id': 7}],  # another body
            [approach, falling, {**dead, 'position': [-194, 68, 24.5]}],  # surface death
            [approach, falling, {**dead, 'health': 1}],  # fall without death
        )
        for trace in traces:
            with self.subTest(trace=trace):
                self.assertFalse(_fell_in_shaft(trace, 4))
