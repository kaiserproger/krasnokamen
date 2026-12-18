import unittest

from PIL import Image

from .backends.java_construction import _matches, separate_rows
from .backends.java_construction_materials import (
    LOG, NO_CAMP, NO_WORKER, PLANKS, WORKING, _check_samples, _detail_matches, _shortages, _window,
)


class ClockInkTests(unittest.TestCase):
    def test_real_ink_must_be_unique_complete_and_on_distinct_rows(self):
        words = [Image.frombytes('L', (3, 2), bytes(255 * int(c) for c in bits))
                 for bits in ('111101', '101111', '110011')]

        def visible(points):
            band = Image.new('L', (18, 12))
            for word, pos in points:
                band.paste(words[word], pos)
            return separate_rows([_matches(band, word, 24) for word in words])

        rows = [(0, (1, 0)), (1, (1, 4)), (2, (1, 8))]
        self.assertTrue(visible(rows))
        self.assertFalse(visible([(0, (1, 0)), (1, (6, 0)), (2, (11, 0))]))
        self.assertFalse(visible(rows[:-1]))
        self.assertFalse(visible(rows + [(2, (7, 8))]))
        self.assertFalse(visible([(0, (1, 0)), (2, (1, 4)), (1, (1, 8))]))


class MaterialTests(unittest.TestCase):
    def test_partial_stock_requires_current_shortage_and_actual_leaf(self):
        required = {PLANKS: 26, LOG: 8}
        body = [{'translate': 'block.minecraft.oak_planks', 'extra': [{'text': ' ×23'}]}, 'needs a lumber camp',
                'Native production input, for example:', {'translate': 'block.minecraft.oak_log'}]
        partial = _shortages(required, {PLANKS: 3}, NO_CAMP)
        self.assertTrue(_detail_matches(body, PLANKS, partial))
        self.assertFalse(_detail_matches(body[:2], PLANKS, partial))
        self.assertFalse(_detail_matches(body[:3] + [{'translate': 'block.minecraft.acacia_log'}], PLANKS, partial))
        self.assertFalse(_detail_matches(body, PLANKS, _shortages(required, {}, NO_CAMP)))
        self.assertFalse(_detail_matches(body, PLANKS, _shortages(required, {PLANKS: 26}, NO_CAMP)))
        self.assertFalse(_detail_matches(body, PLANKS, _shortages(required, {PLANKS: 3}, NO_WORKER)))
        working = [body[0], 'awaiting production']
        self.assertFalse(_detail_matches(working, PLANKS, partial))
        self.assertTrue(_detail_matches(working, PLANKS, _shortages(required, {PLANKS: 3}, WORKING)))
        self.assertTrue(_detail_matches(working, PLANKS, _shortages(required, {PLANKS: 3, LOG: 6}, NO_CAMP)))


class TimingTests(unittest.TestCase):
    def setUp(self):
        self.samples = [{'tick': i, 'wall_start_unix_ns': i * 50_000_000,
                         'wall_us': 2000, 'phase_us': {'input_us': 31 + i}} for i in range(5)]
        self.initial = {'instance_started_unix_ns': 1, 'source_skipped_ticks_total': 0,
                        'overrun': False, 'wait_timed_out': False, 'samples': self.samples[:1]}
        self.current = dict(self.initial, samples=self.samples[1:])

    def test_window_includes_overlapping_ticks_not_client_render_or_network_time(self):
        rows = _check_samples(self.initial, self.current)
        self.assertEqual(_window(rows, 101_000_000, 152_500_000), {'ticks': [2, 3], 'input_us': [33, 34]})
        with self.assertRaisesRegex(RuntimeError, 'no server tick'):
            _window(rows, 104_000_000, 120_000_000)
        with self.assertRaisesRegex(RuntimeError, 'outside'):
            _window(rows, 1, 95_000_000)
        with self.assertRaisesRegex(RuntimeError, 'outside'):
            _window(rows, 105_000_000, 104_000_000)

    def test_discontinuous_clock_or_tick_stream_cannot_prove_input_cost(self):
        for change in [{'source_skipped_ticks_total': 1}, {'instance_started_unix_ns': 2}, {'overrun': True},
                       {'wait_timed_out': True}, {'samples': []}, {'samples': self.samples[2:]},
                       {'samples': [self.samples[1], self.samples[3]]},
                       {'samples': [self.samples[1], dict(self.samples[2], wall_start_unix_ns=10)]}]:
            with self.subTest(change=change), self.assertRaises(RuntimeError):
                _check_samples(self.initial, dict(self.current, **change))
