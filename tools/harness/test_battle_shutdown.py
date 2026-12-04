from __future__ import annotations

import json
from pathlib import Path
import tempfile
import unittest

from .battle_owner_acceptance import Run
from .battle_shutdown_witness import GOAL


class ShutdownAssertionTests(unittest.TestCase):
    def subject(self):
        run = Run.__new__(Run)
        run.named_stop = True
        run.shutdown_load = True
        run.assertions = {}
        return run

    def result(self, *, admitted=True, clean=False):
        return {
            'admission': {'admitted_to_play': admitted, 'client_screen': 'playing' if admitted else 'configuration'},
            'server': {'stop': {'graceful': clean}},
            'clients': {},
        }

    def pressure(self, root: Path, pending: int):
        (root / 'io-pressure.json').write_text(json.dumps({
            'same_device': True, 'goal_pending_ticks': GOAL,
            'before_console_stop': {'pending': pending},
            'all_workers_joined': True, 'scratch_removed': True,
            'workers': [{'error': None}],
        }))

    def test_missing_backlog_is_not_a_shutdown_red(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            self.pressure(root, GOAL - 1)
            run = self.subject()
            with self.assertRaisesRegex(ValueError, 'assertion failed: shutdown_backlog_observed'):
                run.stop_assertions('pack-timeout', self.result(), root)
            self.assertTrue(run.assertions['required_pack_survives_slow_download'])
            self.assertFalse(run.assertions['shutdown_backlog_observed'])
            self.assertNotIn('clean_shutdown', run.assertions)

    def test_valid_backlog_reaches_the_shutdown_oracle(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            self.pressure(root, GOAL)
            run = self.subject()
            with self.assertRaisesRegex(ValueError, 'assertion failed: clean_shutdown'):
                run.stop_assertions('pack-timeout', self.result(), root)
            self.assertEqual(run.assertions, {
                'required_pack_survives_slow_download': True,
                'shutdown_backlog_observed': True,
                'clean_shutdown': False,
            })

    def test_admission_failure_precedes_load_and_shutdown_oracles(self):
        with tempfile.TemporaryDirectory() as directory:
            run = self.subject()
            with self.assertRaisesRegex(ValueError, 'assertion failed: required_pack_survives_slow_download'):
                run.stop_assertions('pack-timeout', self.result(admitted=False), Path(directory))
            self.assertEqual(run.assertions, {'required_pack_survives_slow_download': False})


if __name__ == '__main__':
    unittest.main()
