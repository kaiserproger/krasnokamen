import unittest

from tools.harness.backends.java_hidden_pursuit import _measure


def _walk(mob_x, head, *, vertical=False):
    player_x = (36.5, 40.5, 44.7, 40.5, 36.3, 40.5, 44.7, 40.5, 36.3)
    return [{'player': [px, 170, 2.5], 'mob': [mx, 175 if vertical else 170, 2.5 if vertical else 7.5],
             'head': yaw, 'rotations': i}
            for i, (px, mx, yaw) in enumerate(zip(player_x, mob_x, head, strict=True))]


class HiddenPursuitTests(unittest.TestCase):
    def test_wanderer_crosses_the_same_lane_without_mirroring_turns(self):
        walk = _walk([38, 40, 42, 43, 44, 43, 42, 40, 38], [-90] * 5 + [90] * 4)
        self.assertFalse(_measure(walk)['tracked'])

    def test_motion_alone_betrays_chase_when_yaw_is_undefined_overhead(self):
        walk = _walk([40, 41, 44, 41, 37, 40, 44, 41, 37], [0] * 9, vertical=True)
        result = _measure(walk)
        self.assertTrue(result['tracked'])
        self.assertFalse(result['visible_pursuit'])

    def test_stationary_mob_tracks_every_turn_across_yaw_wrap(self):
        walk = _walk([40.5] * 9, [140, 180, -140, 180, 140, 180, -140, 180, 140])
        result = _measure(walk)
        self.assertTrue(result['tracked'])
        self.assertFalse(result['visible_pursuit'])

    def test_opposed_approaches_need_fresh_head_evidence_not_body_yaw(self):
        walk = _walk([40, 41, 43, 41, 38, 40, 43, 42, 42],
                     [160, 180, 200, 180, 160, 180, 200, 180, 140])
        self.assertTrue(_measure(walk)['visible_pursuit'])
        for sample in walk:
            sample['body'] = sample['head']
            sample['head'] = 180
            sample['rotations'] = 0
        self.assertFalse(_measure(walk)['tracked'])
        self.assertFalse(_measure(walk)['visible_pursuit'])
