import json
import hashlib
import errno
import fcntl
import os
import re
import shutil
import subprocess
import tempfile
import threading
import tomllib
import unittest
from pathlib import Path
from unittest.mock import patch

from tools.harness import ledger, profiles, regressions, scenarios


class RegressionLedgerTests(unittest.TestCase):
    def setUp(self):
        # Scratch ledgers below are `fixed` without promotion receipts: grandfather them.
        patcher = patch.object(regressions, 'BASE_FIXED', frozenset({'DOOR', 'SLEEP', 'EXAMPLE', 'GAMEPLAY', 'OWNER', 'CLIENT', 'VISIBLE'}))
        patcher.start()
        self.addCleanup(patcher.stop)

    def test_profile_verdict_validation(self):
        for profile, verdict in [('unknown-profile', 'all'), ('village-qa', 'unknown'),
                                 ('loader-live', 'all')]:
            with self.subTest(profile=profile, verdict=verdict):
                with self.assertRaises(ValueError):
                    regressions._profile_command(profile, verdict)

    def test_chisel_optional_admission_routes_only_that_verdict_to_java(self):
        command = regressions._profile_command('chisel', 'vanilla_optional_admission')
        self.assertEqual(command[-3:], ['--client', 'java', '--windowed'])
        self.assertEqual(regressions._profile_command('chisel', 'all')[-3:],
                         ['--client', 'native', '--windowed'])
        self.assertEqual(regressions._profile_command('village-qa', 'all')[-3:],
                         ['--client', 'native', '--windowed'])
        for value in (None, False, 'true'):
            with self.assertRaises(RuntimeError):
                regressions._profile_verdict(
                    {'details': {'verdicts': {'vanilla_optional_admission': value}}},
                    'chisel', 'vanilla_optional_admission')
        regressions._profile_verdict(
            {'details': {'verdicts': {'vanilla_optional_admission': True}}},
            'chisel', 'vanilla_optional_admission')

    def test_autonomy_profile_uses_named_verdict(self):
        regressions._profile_command('village-autonomy-qa', 'walk_to_village')
        regressions._profile_command('village-autonomy-qa', 'all')
        receipt = {'details': {'scenario': {'autonomy_acceptance': {
            'behaviour': {'walk_to_village': 'PASS'}}}}}
        regressions._profile_verdict(receipt, 'village-autonomy-qa', 'walk_to_village')
        ref = 'harness:village-autonomy-qa:all'
        unrelated = {'status': 'passed', 'profile': 'village-autonomy-qa',
                     'details': {'named_scenario': {'id': 'native-v2-craft-drag'},
                                 'verdicts': {'all': True}}}
        self.assertIsNone(ledger._client_ref_states(unrelated, [ref])[ref])
        wrong_profile = {'status': 'passed', 'profile': 'entities', 'details': {}}
        self.assertIsNone(ledger._client_ref_states(wrong_profile, [ref])[ref])
        boolean_ref = 'harness:civilization-seed-qa:new_house'
        for status in ('prepared', 'passed'):
            not_failed = {'status': status, 'profile': 'civilization-seed-qa',
                          'details': {'verdicts': {'new_house': False}}}
            self.assertIsNone(ledger._client_ref_states(not_failed, [boolean_ref])[boolean_ref])
        failed = {'status': 'failed', 'profile': 'village-autonomy-qa', 'details': {},
                  'error': 'walk_to_village assertion failed: arrival'}
        self.assertEqual(ledger._client_ref_states(failed, [ref])[ref], ledger.RED)
        for profile in ('civilization-seed-qa', 'village-owner-order-qa'):
            regressions._profile_command(profile, 'all')
            with self.assertRaises(ValueError):
                regressions._profile_command(profile, 'walk_to_village')

    def test_civilization_ref_runs_the_default_seed_with_the_long_timeout(self):
        command = regressions._profile_command('civilization-seed-qa', 'new_house')
        self.assertEqual(command[-2:], ['--timeout-seconds', '7200'])
        for name in ('VILLAGE_AUTONOMY_SEED', 'VILLAGE_AUTONOMY_CENTER'):
            with patch.dict('os.environ', {name: '100'}):
                with self.assertRaisesRegex(ValueError, name):
                    regressions._profile_command('civilization-seed-qa', 'new_house')

    def test_storage_worksite_replay_uses_focused_scenario_and_boolean(self):
        command = regressions._profile_command('civilization-seed-qa', 'storage_worksite_replay')
        self.assertEqual(command[-3:], ['--', '--scenario', 'storage_worksite_replay'])
        receipt = {'details': {'verdicts': {'storage_worksite_replay': False}}}
        with self.assertRaisesRegex(RuntimeError, 'storage_worksite_replay'):
            regressions._profile_verdict(receipt, 'civilization-seed-qa', 'storage_worksite_replay')
        receipt['details']['verdicts']['storage_worksite_replay'] = True
        regressions._profile_verdict(receipt, 'civilization-seed-qa', 'storage_worksite_replay')

    def test_civilization_focused_fixtures_use_their_named_native_scenarios(self):
        for verdict in ('observer_move_bounded_landing', 'remote_house_door_load_fenced',
                        'iron_recipe_outlives_collected_output', 'birth_capture_beside_baby'):
            with self.subTest(verdict=verdict):
                command = regressions._profile_command('civilization-seed-qa', verdict)
                self.assertEqual(command[-3:], ['--', '--scenario', verdict])
                self.assertIn('--windowed', command)
                self.assertIn('native', command)

    def test_building_verdict_is_keyed_by_blueprint(self):
        command = regressions._profile_command('buildings-qa', 'wall.L1_built')
        # Only the wall is built and checked; the other blueprints neither run nor decide this verdict.
        self.assertEqual(command[:2], ['env', 'BUILDINGS_QA_SELECT=wall'])
        self.assertIn('--timeout-seconds', command)
        self.assertNotIn('BUILDINGS_QA_SELECT', ' '.join(regressions._profile_command('buildings-qa', 'all')))
        with self.assertRaises(ValueError):
            regressions._profile_command('buildings-qa', 'unknown.L1_built')
        receipt = {'details': {'scenario': {'buildings_acceptance': {'blueprints': {
            'wall': {'behaviour': {'L1_built': 'PASS'}}}}}}}
        regressions._profile_verdict(receipt, 'buildings-qa', 'wall.L1_built')

    def test_profile_rejects_partial_building_run(self):
        with patch.dict('os.environ', {'BUILDINGS_QA_STOP_AFTER_ORDER': '1'}):
            with self.assertRaisesRegex(ValueError, 'BUILDINGS_QA_STOP_AFTER_ORDER'):
                regressions._profile_command('buildings-qa', 'wall.L1_built')

    def test_boolean_profile_verdicts_fail_closed(self):
        regressions._profile_command('civilization-seed-qa', 'new_house')
        receipt = {'status': 'passed', 'details': {'verdicts': {'new_house': False}}}
        with self.assertRaisesRegex(RuntimeError, 'new_house'):
            regressions._profile_verdict(receipt, 'civilization-seed-qa', 'new_house')
        receipt['details']['verdicts']['new_house'] = True
        regressions._profile_verdict(receipt, 'civilization-seed-qa', 'new_house')
        with self.assertRaisesRegex(RuntimeError, 'all'):
            regressions._profile_verdict(receipt, 'civilization-seed-qa', 'all')
        receipt['details']['verdicts']['all'] = True
        regressions._profile_verdict(receipt, 'civilization-seed-qa', 'all')

    def test_stock_java_rejoin_ref_requires_one_authenticated_frozen_cell(self):
        from tools.harness.backends.java_matrix import STOCK_REJOIN_CELL, frozen_matrix_sha

        self.assertEqual(regressions._parse_ref(f'harness:java-matrix:{STOCK_REJOIN_CELL}'),
                         ('harness', 'java-matrix', STOCK_REJOIN_CELL))
        with self.assertRaisesRegex(ValueError, 'unknown verdict'):
            regressions._parse_ref('harness:java-matrix:all')
        checks = [{'name': f'rejoin.{field}', 'passed': True} for field in (
            'Inventory', 'Health', 'foodLevel', 'XpLevel', 'XpTotal', 'XpP', 'active_effects',
            'playerGameType', 'Pos', 'Rotation', 'diamond_custody',
        )]
        cell = {'id': STOCK_REJOIN_CELL, 'status': 'pass', 'run_dir': 'cell',
                'enabled_plugins': ['krasnokamen-auth'], 'checks': checks}
        summary = {'verdict': 'pass', 'selected': 1, 'executed': 1, 'matrix_sha': frozen_matrix_sha(), 'cell': cell}
        receipt = {'profile': 'java-matrix', 'client': 'java', 'status': 'passed',
                   'details': {'java_matrix': summary}}
        ref = f'harness:java-matrix:{STOCK_REJOIN_CELL}'
        self.assertEqual(ledger._client_ref_states(receipt, [ref]), {ref: ledger.GREEN})
        for wrong in ({'matrix_sha': 'foreign'}, {'selected': 2}, {'executed': 0},
                      {'cell': {**cell, 'id': 'other'}}, {'cell': {**cell, 'enabled_plugins': []}},
                      {'cell': {**cell, 'checks': checks[:-1]}}):
            with self.subTest(wrong=wrong):
                discarded = {**receipt, 'details': {'java_matrix': {**summary, **wrong}}}
                self.assertEqual(ledger._client_ref_states(discarded, [ref]), {ref: None})
        receipt['status'] = 'failed'
        summary.update(verdict='changes')
        cell['status'] = 'fail'
        checks[-1]['passed'] = False
        self.assertEqual(ledger._client_ref_states(receipt, [ref]), {ref: ledger.RED})
        cell['checks'] = []  # A failed startup records no gameplay verdict.
        self.assertFalse(ledger._failing_verdict(receipt, 'java-matrix', STOCK_REJOIN_CELL))
        self.assertEqual(ledger._client_ref_states(receipt, [ref]), {ref: None})

    def test_stock_torch_control_distinguishes_supported_click_from_other_failure(self):
        from tools.harness.backends.java_matrix import STOCK_TORCH_CELL, frozen_matrix_sha

        checks = [{'name': name, 'passed': True} for name in (
            'block:(1, 144, 0):torch', 'block:(1, 144, 0):wall_torch[facing=east]',
            'torch_supported:torch', 'torch_unsupported:torch',
            'block:(1, 144, 0):soul_torch', 'block:(1, 144, 0):soul_wall_torch[facing=east]',
            'torch_supported:soul_torch', 'torch_unsupported:soul_torch',
            'block:(1, 144, 0):redstone_torch', 'block:(1, 144, 0):redstone_wall_torch[facing=east]',
            'torch_supported:redstone_torch', 'torch_unsupported:redstone_torch',
        )]
        cell = {'id': STOCK_TORCH_CELL, 'status': 'pass', 'run_dir': 'cell',
                'enabled_plugins': ['krasnokamen-auth'], 'checks': checks}
        summary = {'verdict': 'pass', 'selected': 1, 'executed': 1, 'matrix_sha': frozen_matrix_sha(), 'cell': cell}
        receipt = {'profile': 'java-matrix', 'client': 'java', 'status': 'passed',
                   'details': {'java_matrix': summary}}
        ref = f'harness:java-matrix:{STOCK_TORCH_CELL}'
        self.assertEqual(regressions._check_command('java-matrix', STOCK_TORCH_CELL)[0][-2:],
                         ['--id', STOCK_TORCH_CELL])
        self.assertEqual(ledger._client_ref_states(receipt, [ref]), {ref: ledger.GREEN})
        receipt['status'] = 'failed'
        summary['verdict'] = 'changes'
        cell['status'] = 'fail'
        checks[3]['passed'] = False
        self.assertEqual(ledger._client_ref_states(receipt, [ref]), {ref: None})
        checks[2]['passed'] = False
        self.assertEqual(ledger._client_ref_states(receipt, [ref]), {ref: ledger.RED})
        cell['checks'] = checks[:-1]
        self.assertEqual(ledger._client_ref_states(receipt, [ref]), {ref: None})

    def test_native_matrix_rejects_unknown_verdict(self):
        from tools.harness.backends.native_matrix import frozen_native_rows, verdict_key
        rows = frozen_native_rows()
        command = regressions._profile_command('native-matrix', verdict_key(rows[0]['id']))
        self.assertEqual(command[-2:], ['--only-id', rows[0]['id']])
        with self.assertRaises(ValueError):
            regressions._profile_command('native-matrix', '26.3.not-a-frozen-scenario')

    def test_native_matrix_refuses_override_for_regressions(self):
        for name in ('KRASNOKAMEN_MATRIX_PATH', 'KRASNOKAMEN_MATRIX_LEDGER', 'KRASNOKAMEN_MATRIX_RUN_ROOT'):
            with self.subTest(name=name), patch.dict(os.environ, {name: '/override'}):
                with self.assertRaisesRegex(ValueError, name):
                    regressions._profile_command('native-matrix', 'all')

    def test_native_matrix_requires_selected_row_evidence_for_partial_verdict(self):
        receipt = {'status': 'passed', 'details': {
            'matrix_full_run': False, 'verdicts': {'26.3.example': True}}}
        with self.assertRaisesRegex(regressions.VerdictNotMet, 'selected passing matrix row'):
            regressions._profile_verdict(receipt, 'native-matrix', '26.3.example')
        receipt['details']['matrix'] = {
            'rows': [{'id': 'example', 'status': 'pass', 'run_dir': '/evidence/example'}]
        }
        regressions._profile_verdict(receipt, 'native-matrix', '26.3.example')
        receipt['details']['matrix']['rows'][0]['status'] = 'fail'
        with self.assertRaisesRegex(regressions.VerdictNotMet, 'selected passing matrix row'):
            regressions._profile_verdict(receipt, 'native-matrix', '26.3.example')
        with self.assertRaisesRegex(regressions.VerdictNotMet, 'full frozen matrix'):
            regressions._profile_verdict(receipt, 'native-matrix', 'all')
        receipt['details']['matrix_full_run'] = True
        receipt['details']['verdicts']['all'] = True
        regressions._profile_verdict(receipt, 'native-matrix', 'all')

    @staticmethod
    def _named_matrix_receipt():
        row_id = ('tr.dupe.kill9_between_click_and_checkpoint:containers.chest/native_linux/survival/'
                  'overworld/normal/1/normal/crash_kill9_wal_replay/non_op_0')
        return {
            'profile': 'native-matrix', 'status': 'failed',
            'error': 'native matrix incomplete: {"pass": 0, "fail": 1, "blocked": 0, "skipped": 0}',
            'details': {
                'matrix_full_run': False,
                'matrix': {'rows': [{'id': row_id, 'status': 'fail', 'run_dir': '/evidence/chest'}]},
                'verdicts': {'26.3.' + row_id: False, 'all': False},
                'failed_rows': [{'id': row_id, 'reason':
                    f'RuntimeError: {row_id} assertion failed: server_no_error_or_panic; evidence=/evidence/chest'}],
                'failure': {'phase': 'unknown'},
                'scenario': {
                    'id': row_id, 'passed': False,
                    'assertions': {'in_play': True, 'grounded': True,
                                   'server_no_error_or_panic': False},
                    'error': f'RuntimeError: {row_id} assertion failed: server_no_error_or_panic',
                },
            },
        }

    def test_native_matrix_named_cell_red_uses_selected_scenario_assertion(self):
        row_id = self._named_matrix_receipt()['details']['matrix']['rows'][0]['id']
        verdict = '26.3.' + row_id
        red = self._named_matrix_receipt()
        with self.assertRaises(regressions.VerdictNotMet) as caught:
            regressions._profile_verdict(red, 'native-matrix', verdict)
        self.assertIs(caught.exception.value, False)
        self.assertTrue(ledger._failing_verdict(red, 'native-matrix', verdict))

        green = self._named_matrix_receipt()
        green.update(status='passed', error=None)
        green['details']['matrix']['rows'][0]['status'] = 'pass'
        green['details']['verdicts'][verdict] = True
        green['details']['failed_rows'] = []
        green['details']['failure'] = None
        regressions._profile_verdict(green, 'native-matrix', verdict)
        self.assertFalse(ledger._failing_verdict(green, 'native-matrix', verdict))

    def test_native_matrix_named_cell_red_rejects_non_scenario_failures(self):
        row_id = self._named_matrix_receipt()['details']['matrix']['rows'][0]['id']
        verdict = '26.3.' + row_id
        reasons = (
            'RuntimeError: always_oracle:tick_mspt_at_least_50:354:616408',
            'RuntimeError: timed out waiting for the native client',
            f'RuntimeError: {row_id} assertion failed: in_play',
        )
        for reason in reasons:
            with self.subTest(reason=reason):
                receipt = self._named_matrix_receipt()
                receipt['details']['failed_rows'][0]['reason'] = reason
                del receipt['details']['scenario']
                self.assertFalse(ledger._failing_verdict(receipt, 'native-matrix', verdict))

        setup = self._named_matrix_receipt()
        setup['details']['failure']['phase'] = 'client_start'
        self.assertFalse(ledger._failing_verdict(setup, 'native-matrix', verdict))
        wrong_row = self._named_matrix_receipt()
        wrong_row['details']['matrix']['rows'][0]['id'] = 'another-cell'
        wrong_row['details']['failed_rows'][0]['id'] = 'another-cell'
        self.assertFalse(ledger._failing_verdict(wrong_row, 'native-matrix', verdict))
        no_evidence = self._named_matrix_receipt()
        no_evidence['details']['matrix']['rows'][0]['run_dir'] = None
        self.assertFalse(ledger._failing_verdict(no_evidence, 'native-matrix', verdict))
        self.assertFalse(ledger._failing_verdict(self._named_matrix_receipt(), 'native-matrix', 'all'))
        full = self._named_matrix_receipt()
        full['details']['matrix_full_run'] = True
        self.assertTrue(ledger._failing_verdict(full, 'native-matrix', 'all'))

    def test_native_matrix_red_requires_selected_structured_scenario_assertion(self):
        row_id = self._named_matrix_receipt()['details']['matrix']['rows'][0]['id']
        verdict = '26.3.' + row_id
        for name in ('server_mspt_below_50', 'grounded', 'in_play'):
            with self.subTest(infrastructure_assertion=name):
                receipt = self._named_matrix_receipt()
                receipt['details']['failed_rows'][0]['reason'] = (
                    f'RuntimeError: {row_id} assertion failed: {name}')
                receipt['details']['scenario']['assertions'] = {name: False}
                receipt['details']['scenario']['error'] = (
                    f'RuntimeError: {row_id} assertion failed: {name}')
                self.assertFalse(ledger._failing_verdict(receipt, 'native-matrix', verdict))

        timeout = self._named_matrix_receipt()
        timeout['details']['failed_rows'][0]['reason'] = (
            f'TimeoutError: {row_id} assertion failed: server_no_error_or_panic')
        timeout['details']['scenario']['error'] = timeout['details']['failed_rows'][0]['reason']
        self.assertFalse(ledger._failing_verdict(timeout, 'native-matrix', verdict))

        wrong_scenario = self._named_matrix_receipt()
        wrong_scenario['details']['scenario']['id'] = 'another-scenario'
        self.assertFalse(ledger._failing_verdict(wrong_scenario, 'native-matrix', verdict))

        wrong_check = self._named_matrix_receipt()
        wrong_check['details']['scenario']['error'] = (
            f'RuntimeError: {row_id} assertion failed: grounded')
        self.assertFalse(ledger._failing_verdict(wrong_check, 'native-matrix', verdict))

        missing_structure = self._named_matrix_receipt()
        del missing_structure['details']['scenario']
        self.assertFalse(ledger._failing_verdict(missing_structure, 'native-matrix', verdict))

    def test_attach_failed_native_matrix_scenario_uses_selected_structured_probe(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            receipt = self._named_matrix_receipt()
            report = receipt['details']['scenario']
            row = receipt['details']['matrix']['rows'][0]
            probe = root / 'selected' / 'probe'
            probe.mkdir(parents=True)
            (probe / 'scenario.json').write_text(json.dumps(report))
            row['run_dir'] = str(probe.parent)
            del receipt['details']['scenario']
            regressions._attach_failed_scenario(receipt, root)
            self.assertEqual(receipt['details']['scenario']['id'], row['id'])

            del receipt['details']['scenario']
            row['run_dir'] = '/removed/control/probe'
            retained = root / 'retained' / 'matrix-runs' / 'run' / 'hash' / 'probe'
            retained.mkdir(parents=True)
            (retained / 'scenario.json').write_text(json.dumps(report))
            regressions._attach_failed_scenario(receipt, root / 'retained')
            self.assertEqual(receipt['details']['scenario']['assertions'],
                             {'in_play': True, 'grounded': True, 'server_no_error_or_panic': False})

    def test_native_matrix_true_verdict_still_requires_passing_receipt(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            child = root / 'child'
            child.mkdir()
            (child / 'result.json').write_text(json.dumps({
                'profile': 'native-matrix', 'status': 'failed',
                'details': {'verdicts': {'26.3.example': True}, 'failed_rows': [],
                            'blocked_rows': [{'id': 'windows', 'reason': 'unsupported'}]}}))
            ctx = profiles.ProfileContext(root)
            ctx.client_evidence['regressions_server'] = {'sha256': 'expected'}
            def run_child(argv, ctx, name, **kwargs):
                (root / name).write_text(f'[harness] artifact={child}\n')
                raise RuntimeError('matrix incomplete')
            with patch.object(profiles, '_run_command', run_child):
                with self.assertRaises(regressions.ReceiptNotPassed):
                    regressions._client_receipt(ctx, profiles, [], {}, 'native-matrix',
                                                '26.3.example', True)

    def test_passed_receipt_with_unmet_verdict_is_unrunnable_not_red(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            ctx = profiles.ProfileContext(root)
            ctx.client_evidence['regressions_server'] = {'sha256': 'abc'}
            receipt_path = root / 'result.json'
            receipt = {'status': 'passed', 'profile': 'village-autonomy-qa',
                       'details': {'named_scenario': {'id': 'native-v2-craft-drag'},
                                   'verdicts': {'all': True}}}
            ref = 'harness:village-autonomy-qa:all'
            with patch.object(regressions, '_release_server', return_value=root / 'server'), \
                    patch.object(ledger, '_register_server'), \
                    patch.object(ledger, 'tree_fingerprint', return_value={'head': '0' * 40, 'sha256': '1' * 64}), \
                    patch.object(regressions, '_client_receipt', return_value=(receipt, receipt_path)):
                result = ledger._run_harness(ctx, [ref], root)
            self.assertEqual(result[ref][0], ledger.UNRUNNABLE)

    def test_profile_verdicts_fail_closed_and_share_one_run(self):
        import json
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            (root / 'docs/bugs').mkdir(parents=True)
            ledger.write_rows(root, ''.join(
                f'''[[bug]]
id = "{ident}"
title = "visible"
area = "client"
repro = "client"
severity = "major"
status = "fixed"
source = "example"
regression = ["harness:village-qa:{verdict}"]
'''
                for ident, verdict in [('DOOR', 'door_walk'), ('SLEEP', 'sleep_return')]))
            receipt = root / 'child'
            receipt.mkdir()
            calls = []
            def run_child(argv, ctx, name, **kwargs):
                calls.append(argv)
                (root / name).write_text(f'[harness] artifact={receipt}\n')
            result = {'status': 'passed', 'details': {'server_binary_sha256': 'expected',
                      'scenario': {'settlement_acceptance': {'behaviour': {
                          'door_walk': 'PASS', 'sleep_return': 'FAIL'}}}}}
            (receipt / 'result.json').write_text(json.dumps(result))
            ctx = profiles.ProfileContext(root, include_regression_client=True)
            ctx.client_evidence['regressions_server'] = {'sha256': 'expected'}
            with patch.object(regressions, 'REPO_ROOT', root), patch.object(profiles, '_run_command', run_child), patch.object(regressions, '_release_server', return_value=root / 'server'):
                with self.assertRaisesRegex(RuntimeError, 'SLEEP.*sleep_return'):
                    regressions.run(ctx)
                self.assertEqual(len(calls), 1)
                calls.clear()
                result['details']['scenario']['settlement_acceptance']['behaviour']['sleep_return'] = 'PASS'
                (receipt / 'result.json').write_text(json.dumps(result))
                self.assertEqual(regressions.run(ctx)['fixed'], 2)
                self.assertEqual(len(calls), 1)
                result['details']['unrelated'] = result['details'].pop('server_binary_sha256')
                (receipt / 'result.json').write_text(json.dumps(result))
                with self.assertRaisesRegex(RuntimeError, 'release server'):
                    regressions.run(ctx)

    def test_unknown_exact_test_fails(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            (root / 'docs/bugs').mkdir(parents=True)
            ledger.write_rows(root, '''[[bug]]
id = "EXAMPLE"
title = "missing test"
area = "harness"
repro = "cargo"
severity = "major"
status = "fixed"
source = "example"
regression = ["cargo:mc-core:missing::test"]
''')
            ctx = profiles.ProfileContext(root)
            def list_empty(argv, ctx, name):
                (root / name).write_text('{"rust-suites": {}}')
            with patch.object(regressions, 'REPO_ROOT', root), patch.object(profiles, '_run_command', list_empty):
                with self.assertRaisesRegex(RuntimeError, 'EXAMPLE.*unknown'):
                    regressions.run(ctx)
            ledger.write_rows(root, ledger.document(root).replace('status = "fixed"', 'status = "open"'))
            with patch.object(regressions, 'REPO_ROOT', root), patch.object(regressions, 'BASE_FIXED', frozenset()), patch.object(profiles, '_run_command', list_empty):
                with self.assertRaisesRegex(RuntimeError, 'EXAMPLE.*unknown'):
                    regressions.run(ctx)

    def test_gameplay_fix_can_use_cargo_check(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            (root / 'docs/bugs').mkdir(parents=True)
            ledger.write_rows(root, '''[[bug]]
id = "GAMEPLAY"
title = "gameplay"
area = "gameplay"
repro = "source"
severity = "major"
status = "fixed"
source = "example"
regression = ["cargo:mc-core:some_test"]
''')
            def run_command(argv, ctx, name):
                if name.endswith('-list.log'):
                    (root / name).write_text('{"rust-suites":{"lib":{"package-name":"mc-core","testcases":{"some_test":{"filter-match":{"status":"matches"},"ignored":false}}}}}')
            with patch.object(regressions, 'REPO_ROOT', root), patch.object(profiles, '_run_command', run_command):
                self.assertEqual(regressions.run(profiles.ProfileContext(root))['fixed'], 1)

    def test_manual_gameplay_fix_needs_client_check(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            (root / 'docs/bugs').mkdir(parents=True)
            ledger.write_rows(root, '''[[bug]]
id = "OWNER"
title = "manual repro"
area = "gameplay"
repro = "manual"
severity = "major"
status = "fixed"
source = "example"
regression = ["cargo:mc-core:some_test"]
''')
            with patch.object(regressions, 'REPO_ROOT', root), patch.object(profiles, '_run_command', side_effect=AssertionError("must reject before executing")):
                with self.assertRaisesRegex(ValueError, 'OWNER.*real-client'):
                    regressions.run(profiles.ProfileContext(root))

    def test_manual_repro_rejects_tcp_scenario(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            (root / 'docs/bugs').mkdir(parents=True)
            ledger.write_rows(root, '''[[bug]]
id = "OWNER"
title = "manual repro"
area = "gameplay"
repro = "manual"
severity = "major"
status = "fixed"
source = "example"
regression = ["harness:inventory:inventory-client"]
''')
            with patch.object(regressions, 'REPO_ROOT', root), patch.object(profiles, '_run_command', side_effect=AssertionError("must reject before executing")):
                with self.assertRaisesRegex(ValueError, 'OWNER.*real-client'):
                    regressions.run(profiles.ProfileContext(root))

    def test_command_repro_fix_needs_cargo_check(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            (root / 'docs/bugs').mkdir(parents=True)
            ledger.write_rows(root, '''[[bug]]
id = "PRUNE"
title = "offline command"
area = "gameplay"
repro = "command"
severity = "major"
status = "fixed"
source = "example"
regression = ["python:tools.harness.test_example:Example.test_case"]
''')
            with patch.object(regressions, 'REPO_ROOT', root), patch.object(profiles, '_run_command', side_effect=AssertionError("must reject before executing")):
                with self.assertRaisesRegex(ValueError, 'PRUNE.*cargo check'):
                    regressions.run(profiles.ProfileContext(root))

    def test_script_repro_runs_exact_python_check_without_client_or_cargo(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            (root / 'docs/bugs').mkdir(parents=True)
            ref = "python:tools.dev.test_scene_slot:ExclusiveWindowSceneSlot.test_exclusive_window_refuses_new_slot"
            example = f'''[[bug]]
id = "SCRIPT"
title = "exclusive-window scene admission must refuse rather than wait"
area = "harness"
repro = "script"
severity = "major"
status = "fixed"
source = "tools/dev/scene-slot.sh admitted nested slots inside an exclusive window"
regression = ["{ref}"]
'''
            ledger.write_rows(root, example)
            ctx = profiles.ProfileContext(root)
            source = Path(__file__).resolve().parents[2] / 'tools/dev'
            candidate_tools = root / 'tools'
            candidate_dev = candidate_tools / 'dev'
            candidate_dev.mkdir(parents=True)
            (candidate_tools / '__init__.py').write_text('')
            (candidate_dev / '__init__.py').write_text('')
            for name in ('test_scene_slot.py', 'test_build_tokens.py', 'scene-slot.sh', 'mem-run.sh',
                         'slot-select.sh', 'slot-gc', 'heavy-watchdog.py', 'mem-run-guard.py',
                         'slot-lock.py', 'sccache.sh', 'release-build-policy.sh',
                         'measurement-window.py', 'measurement-windows', 'reserved_cpus.py'):
                shutil.copy2(source / name, candidate_dev / name)
            selector = ref.removeprefix('python:').replace(':', '.')
            run_command = profiles._run_command

            def run_python_only(argv, *args, **kwargs):
                self.assertEqual(argv[1:], ['-m', 'unittest', selector])
                return run_command(argv, *args, **kwargs)

            with patch.object(regressions, 'REPO_ROOT', root), \
                 patch.object(regressions, 'BASE_FIXED', frozenset({'SCRIPT'})), \
                 patch.object(profiles, '_run_command', side_effect=run_python_only) as command:
                try:
                    result = regressions.run(ctx)
                except ValueError as error:
                    self.fail(str(error))
                self.assertEqual(result['fixed'], 1)
                command.assert_called_once()
                for area, check, diagnostic in (
                    ('client', ref, 'only for harness'),
                    ('gameplay', ref, 'only for harness'),
                    ('harness', 'cargo:mc-core:some_test', 'needs only exact Python checks'),
                ):
                    with self.subTest(area=area, check=check):
                        ledger.write_rows(root, example.replace('area = "harness"', f'area = "{area}"')
                                          .replace(ref, check))
                        with self.assertRaisesRegex(ValueError, diagnostic):
                            regressions.run(ctx)

    def test_player_visible_fix_requires_real_client_check(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            (root / 'docs/bugs').mkdir(parents=True)
            ledger.write_rows(root, '''[[bug]]
id = "CLIENT"
title = "visible"
area = "client"
repro = "source"
severity = "major"
status = "fixed"
source = "example"
regression = ["cargo:mc-core:some_test"]
''')
            with patch.object(regressions, 'REPO_ROOT', root):
                with self.assertRaisesRegex(ValueError, 'CLIENT.*real-client'):
                    regressions.run(profiles.ProfileContext(root))

    def test_client_prepared_is_not_a_pass(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            (root / 'docs/bugs').mkdir(parents=True)
            ledger.write_rows(root, '''[[bug]]
id = "VISIBLE"
title = "visible"
area = "client"
repro = "client"
severity = "major"
status = "fixed"
source = "example"
regression = ["harness:entities:native-v2-craft-drag"]
''')
            receipt = root / 'child'
            receipt.mkdir()
            (receipt / 'result.json').write_text('{"status":"prepared"}')
            def run_child(argv, ctx, name, **kwargs):
                self.assertNotIn('KRASNOKAMEN_FIRST_START_RECOVERY_BINARY', kwargs['env'])
                (root / name).write_text(f'[harness] artifact={receipt}\n')
            ctx = profiles.ProfileContext(root, include_regression_client=True)
            with patch.dict('os.environ', {'KRASNOKAMEN_FIRST_START_RECOVERY_BINARY': '/mutation'}), patch.object(regressions, 'REPO_ROOT', root), patch.object(profiles, '_run_command', run_child), patch.object(regressions, '_release_server', return_value=root / 'server'):
                with self.assertRaisesRegex(RuntimeError, 'VISIBLE.*prepared'):
                    regressions.run(ctx)
            (receipt / 'result.json').write_text('{"status":"passed","details":{"server_binary_sha256":"wrong"}}')
            ctx.client_evidence['regressions_server'] = {'sha256': 'expected'}
            with patch.object(regressions, 'REPO_ROOT', root), patch.object(profiles, '_run_command', run_child), patch.object(regressions, '_release_server', return_value=root / 'server'):
                with self.assertRaisesRegex(RuntimeError, 'VISIBLE.*release server'):
                    regressions.run(ctx)

    def test_invalid_ledgers_fail_closed(self):
        valid = '''[[bug]]
id = "B"
title = "bug"
area = "gameplay"
repro = "source"
severity = "major"
status = "open"
source = "report"
regression = []
'''
        cases = [
            '', '[[bugs]]\nid = "typo"\n', 'bug = []\n',
            valid.replace('area = "gameplay"', 'area = "unknown"'),
            valid.replace('repro = "source"', 'repro = "unknown"'),
            valid.replace('severity = "major"', 'severity = "unknown"'),
            valid.replace('status = "open"', 'status = "unknown"'),
            valid + 'unexpected = "value"\n',
            valid.replace('regression = []', 'regression = ["harness:scene-shot"]'),
        ]
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            (root / 'docs/bugs/rows').mkdir(parents=True)
            for text in cases:
                with self.subTest(text=text):
                    # Written raw: the point is what the loader and the gate say about a bad row file.
                    shutil.rmtree(root / 'docs/bugs/rows')
                    (root / 'docs/bugs/rows').mkdir(parents=True)
                    (root / 'docs/bugs/rows/B.toml').write_text(text)
                    with patch.object(regressions, 'REPO_ROOT', root):
                        with self.assertRaises(ValueError):
                            regressions.run(profiles.ProfileContext(root))

    def test_unknown_client_scenario_is_rejected(self):
        with self.assertRaises(ValueError):
            regressions._client_command('entities', 'no-such-scenario')

    def test_a_scene_declaring_the_native_client_runs_native(self):
        """ISSUE-1-19: the ledger derived the client from the id, so a native-fixture `issue1-*` scene
        ran as Java and refused its own fixture in 0.1 s."""
        self.assertEqual(regressions._client_command('scene-shot', 'issue1-19-hostile-motion')[-3:],
                         ['--client', 'native', '--windowed'])
        # An undeclared Java scene keeps the id convention.
        self.assertEqual(regressions._client_command('scene-shot', 'java-gait-sidecar')[-3:],
                         ['--client', 'java', '--windowed'])
        with self.assertRaisesRegex(ValueError, 'unknown client'):
            scenarios._entry(id='x', summary='x', owner='x', evidence='graphical', profile='scene-shot',
                             client='horizon')


    def test_loader_live_ref_parse_and_command(self):
        ref = 'harness:loader-live:loader-fabric-screen-admission'
        self.assertEqual(regressions._parse_ref(ref), ('harness', 'loader-live', 'loader-fabric-screen-admission'))
        argv = regressions._client_command('loader-live', 'loader-fabric-screen-admission')
        self.assertEqual(argv[5], 'loader-fabric-screen-admission')
        self.assertEqual(argv[6:], ['--platform', 'fabric', '--server-bin', '{server_bin}',
                                    '--plugins-dir', '{plugins_dir}', '--timeout-seconds', '420'])

    def test_battle_recovery_refs_are_graphical_and_take_only_the_env_server(self):
        for scenario in ('battle-kit-census', 'battle-crash-handoff', 'battle-auth-hydration'):
            ref = f'harness:battle-crash-recovery:{scenario}'
            with self.subTest(ref=ref):
                self.assertTrue(regressions.is_graphical_ref(ref))
                argv = regressions._client_command('battle-crash-recovery', scenario)
                self.assertEqual(argv[1:], ['-m', 'tools.harness', 'run', 'scenario', scenario])

    def test_loader_live_ref_fails_closed(self):
        for bad in ('harness:loader-live:', 'harness:loader-live:no-such-scenario',
                    'harness:loader-live:native-low-roof-house', 'harness:dh-gate:all',
                    'harness:loader-live:loader-fabric-screen-admission:extra'):
            with self.subTest(bad=bad):
                with self.assertRaises(ValueError):
                    regressions._parse_ref(bad)

    def test_scenario_ref_red_only_on_assertion_failure(self):
        scene_receipt = {'status': 'failed', 'error': 'scene-shot assertion failed: house-certification_contains_0',
                         'details': {'named_scenario': {'id': 'native-low-roof-house'}}}
        self.assertTrue(ledger._scenario_assertion_failed(scene_receipt, 'native-low-roof-house'))
        loader_receipt = {'status': 'failed',
                          'error': 'loader-fabric-screen-admission assertion failed: fabric_screen_service_admitted',
                          'details': {'named_scenario': {'id': 'loader-fabric-screen-admission'},
                                      'failure': {'phase': 'assertion'}}}
        self.assertTrue(ledger._scenario_assertion_failed(loader_receipt, 'loader-fabric-screen-admission'))
        flake = {'status': 'failed', 'error': 'real fabric client did not reach Play',
                 'details': {'named_scenario': {'id': 'loader-fabric-screen-admission'}}}
        self.assertFalse(ledger._scenario_assertion_failed(flake, 'loader-fabric-screen-admission'))
        wrong = {'status': 'failed', 'error': 'scene-shot assertion failed: x', 'details': {'named_scenario': {'id': 'other'}}}
        self.assertFalse(ledger._scenario_assertion_failed(wrong, 'native-low-roof-house'))
        # No structured scenario id: free text never decides (no `check in text` fallback).
        self.assertFalse(ledger._scenario_assertion_failed(
            {'status': 'failed', 'error': 'native-low-roof-house assertion failed: x', 'details': {}}, 'native-low-roof-house'))


    def test_a_harness_red_outside_the_rows_assertion_is_not_the_control(self):
        """REVIEW-wave2-12 M4: the scenario records the assertion it failed, and a row that names its
        own assertion cannot be carried by another one's flake."""
        row = {'id': 'R', 'proving_assertions': {'harness:scene-shot:x': 'chase_speed_zombie'}}
        right = {'harness:scene-shot:x': {'state': ledger.RED, 'detail': '',
                                          'assertion': {'name': 'chase_speed_zombie'}}}
        self.assertEqual(ledger._classify_control('R', right, row, Path('.'))['harness:scene-shot:x']['state'],
                         ledger.RED)
        flake = {'harness:scene-shot:x': {'state': ledger.RED, 'detail': '',
                                          'assertion': {'name': 'in_play'}}}
        downgraded = ledger._classify_control('R', flake, row, Path('.'))['harness:scene-shot:x']
        self.assertEqual(downgraded['state'], ledger.UNRUNNABLE)
        self.assertIn("not the row's 'chase_speed_zombie'", downgraded['detail'])
        # A row that names nothing keeps the previous behaviour (any recorded assertion failure).
        unnamed = ledger._classify_control('R', flake, {'id': 'R'}, Path('.'))['harness:scene-shot:x']
        self.assertEqual(unnamed['state'], ledger.RED)

    def test_namespaced_scenario_assertion_proves_only_its_exact_control(self):
        scenario = 'native-v2-survival-path'
        ref = f'harness:entities:{scenario}'
        expected = 'path_from_minecraft:grass_block'
        row = {'proving_assertions': {ref: expected}}
        receipt = {'status': 'failed', 'error': f'{scenario} assertion failed: {expected}',
                   'details': {'named_scenario': {'id': scenario}, 'failure': {'phase': 'assertion'}}}

        def classify(result):
            name = ledger._scenario_assertion_failed(result, scenario)
            if name is None:
                return ledger.UNRUNNABLE
            entry = {ref: {'state': ledger.RED, 'detail': '', 'assertion': {'name': name}}}
            return ledger._classify_control('R', entry, row, Path('.'))[ref]['state']

        self.assertEqual(classify(receipt), ledger.RED)
        self.assertEqual(classify({**receipt, 'error': receipt['error'] + ': {"observed": "dirt"}'}),
                         ledger.RED)
        for wrong in ('path_from_minecraft', 'path_from_minecraft:dirt'):
            self.assertEqual(classify({**receipt, 'error': f'{scenario} assertion failed: {wrong}'}),
                             ledger.UNRUNNABLE)
        self.assertEqual(classify({**receipt, 'details': {**receipt['details'],
                                                         'failure': {'phase': 'join'}}}),
                         ledger.UNRUNNABLE)
        self.assertEqual(classify({**receipt, 'error': f'{scenario} assertion failed: client_joined'}),
                         ledger.UNRUNNABLE)
        for name in ('in_play:server', 'client_joined:peer'):
            self.assertIsNone(ledger._scenario_assertion_failed(
                {**receipt, 'error': f'{scenario} assertion failed: {name}'}, scenario))

    def test_profile_all_and_blueprint_verdicts_are_red_on_their_own_assertion(self):
        failed = lambda name, **more: {'status': 'failed', 'error': f'autocraft-qa-settlements assertion failed: {name}', **more}
        # `all` of a profile that reports no verdict map: its own assertion failing is the red.
        self.assertTrue(ledger._failing_verdict(failed('raw_material_refused'), 'autocraft-qa', 'all'))
        # settlement-map-qa publishes a boolean verdict map: red is an explicit false, never a bare assertion text.
        mapped = lambda value: failed('viewer_drawn', details={'verdicts': {'all': value}})
        self.assertTrue(ledger._failing_verdict(mapped(False), 'settlement-map-qa', 'all'))
        self.assertFalse(ledger._failing_verdict(mapped(None), 'settlement-map-qa', 'all'))
        self.assertFalse(ledger._failing_verdict(failed('viewer_drawn'), 'settlement-map-qa', 'all'))
        # A connection assertion, a failure before the scenario body and a missing receipt error are not.
        self.assertFalse(ledger._failing_verdict(failed('in_play'), 'autocraft-qa', 'all'))
        self.assertFalse(ledger._failing_verdict(failed('x', details={'failure': {'phase': 'client_start'}}), 'autocraft-qa', 'all'))
        self.assertFalse(ledger._failing_verdict({'status': 'failed', 'error': 'timed out'}, 'autocraft-qa', 'all'))
        # Only explicit behavioural steps for this blueprint and level are red.
        for step in ('project', 'built', 'blocks', 'order_available', 'upgrade_available'):
            with self.subTest(step=step):
                self.assertTrue(ledger._failing_verdict(
                    failed(f'buildings_wall_L3_{step}'), 'buildings-qa', 'wall.L3_upgrade'))
        for step in ('funded', 'planner_fenced', 'fence_waiting', 'not_overtaken',
                     'level_exists', 'camera_space', 'unknown_future_step'):
            with self.subTest(step=step):
                self.assertFalse(ledger._failing_verdict(
                    failed(f'buildings_wall_L3_{step}'), 'buildings-qa', 'wall.L3_upgrade'))
        self.assertFalse(ledger._failing_verdict(failed('buildings_gate_L3_blocks'), 'buildings-qa', 'wall.L3_upgrade'))
        self.assertFalse(ledger._failing_verdict(failed('buildings_wall_L1_project'), 'buildings-qa', 'wall.L3_upgrade'))
        self.assertFalse(ledger._failing_verdict(failed('buildings_house_L1_built'), 'buildings-qa', 'wall.L1_built'))
        self.assertFalse(ledger._failing_verdict(failed('in_play'), 'buildings-qa', 'wall.L1_built'))
        self.assertTrue(ledger._failing_verdict(failed('buildings_house_L1_broken_cell_repaired'),
                                               'buildings-qa', 'house.L1_broken_cell_repaired'))
        self.assertFalse(ledger._failing_verdict(failed('buildings_house_L1_funded'),
                                                'buildings-qa', 'house.L1_broken_cell_repaired'))

    def test_failed_profile_run_is_red_for_the_verdict_its_scenario_report_records(self):
        # village-qa records its six verdicts, then fails the aggregate `all_behaviours_pass`: the failed
        # result.json has no `details.scenario`, the probe's scenario.json beside it does.
        failed = {'status': 'failed', 'error': 'village-qa-settlements assertion failed: all_behaviours_pass',
                  'details': {'artifact_dir': '/client/artifacts'}}
        report = {'id': 'village-qa-settlements', 'passed': False,
                  'settlement_acceptance': {'behaviour': {'door_walk': 'PASS', 'miner_deposit': 'FAIL',
                                                          'lumberjack': 'FAIL'}}}
        with tempfile.TemporaryDirectory() as directory:
            probe = Path(directory) / 'village-qa'
            probe.mkdir()
            (probe / 'scenario.json').write_text(json.dumps(report))
            regressions._attach_failed_scenario(failed, Path(directory))
        self.assertTrue(ledger._failing_verdict(failed, 'village-qa', 'miner_deposit'))
        self.assertTrue(ledger._failing_verdict(failed, 'village-qa', 'lumberjack'))
        # A verdict that passed, or that was never recorded, is not red for an unrelated failure.
        self.assertFalse(ledger._failing_verdict(failed, 'village-qa', 'door_walk'))
        self.assertFalse(ledger._failing_verdict(failed, 'village-qa', 'night_door'))
        # No report, or two of them, attaches nothing: the failure stays unrunnable.
        bare = {'status': 'failed', 'error': failed['error'], 'details': {}}
        with tempfile.TemporaryDirectory() as directory:
            for name in ('village-qa', 'other'):
                (Path(directory) / name).mkdir()
                (Path(directory) / name / 'scenario.json').write_text(json.dumps(report))
            regressions._attach_failed_scenario(bare, Path(directory))
        self.assertNotIn('scenario', bare['details'])
        self.assertFalse(ledger._failing_verdict(bare, 'village-qa', 'miner_deposit'))

    def test_scenario_ref_connection_assertions_and_argv_text_are_not_red(self):
        for name in ('in_play', 'restart_client_entered_play', 'reconnect_entered_play', 'client_joined'):
            receipt = {'status': 'failed', 'error': f'native-v2-craft-drag assertion failed: {name}',
                       'details': {'named_scenario': {'id': 'native-v2-craft-drag'}}}
            with self.subTest(name=name):
                self.assertFalse(ledger._scenario_assertion_failed(receipt, 'native-v2-craft-drag'))
        joined = {'status': 'failed', 'error': 'native-v2-craft-drag assertion failed: crafted',
                  'details': {'named_scenario': {'id': 'native-v2-craft-drag'}, 'failure': {'phase': 'join'}}}
        self.assertFalse(ledger._scenario_assertion_failed(joined, 'native-v2-craft-drag'))
        # The command line (argv) of a failed child is not receipt evidence.
        argv_only = {'status': 'failed', 'error': 'child exited 1: python -m tools.harness run scenario native-v2-craft-drag',
                     'details': {'named_scenario': {'id': 'native-v2-craft-drag'}}}
        self.assertFalse(ledger._scenario_assertion_failed(argv_only, 'native-v2-craft-drag'))

    def test_open_checks_are_run(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            (root / 'docs/bugs').mkdir(parents=True)
            ledger.write_rows(root, '''[[bug]]
id = "OPEN"
title = "partial"
area = "gameplay"
repro = "source"
severity = "major"
status = "open"
source = "report"
regression = ["cargo:mc-core:some_test"]
''')
            calls = []
            def run_command(argv, ctx, name):
                calls.append(argv)
                if name.endswith('-list.log'):
                    (root / name).write_text('{"rust-suites":{"lib":{"package-name":"mc-core","testcases":{"some_test":{"filter-match":{"status":"matches"},"ignored":false}}}}}')
            with patch.object(regressions, 'REPO_ROOT', root), patch.object(profiles, '_run_command', run_command):
                regressions.run(profiles.ProfileContext(root))
            self.assertEqual([call[2] for call in calls], ['list', 'run'])

    def test_failing_assertion_reports_only_matching_bug(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            (root / 'docs/bugs').mkdir(parents=True)
            ledger.write_rows(root, '''[[bug]]
id = "BROKEN"
title = "broken"
area = "gameplay"
repro = "source"
severity = "major"
status = "open"
source = "report"
regression = ["cargo:mc-core:module::broken"]
[[bug]]
id = "OTHER"
title = "other"
area = "gameplay"
repro = "source"
severity = "major"
status = "open"
source = "report"
regression = ["cargo:mc-core:module::other"]
''')
            def run_command(argv, ctx, name):
                if name.endswith('-list.log'):
                    (root / name).write_text('{"rust-suites":{"lib":{"package-name":"mc-core","testcases":{"module::broken":{"filter-match":{"status":"matches"}},"module::other":{"filter-match":{"status":"matches"}}}}}}')
                else:
                    (root / name).write_text('        FAIL [   0.120s] (1/2) mc-core module::broken\n')
                    raise RuntimeError('assertion failed')
            with patch.object(regressions, 'REPO_ROOT', root), patch.object(profiles, '_run_command', run_command):
                with self.assertRaises(RuntimeError) as error:
                    regressions.run(profiles.ProfileContext(root))
            self.assertIn('BROKEN', str(error.exception))
            self.assertNotIn('OTHER', str(error.exception))

    def test_red_repro_is_not_run_as_a_gate(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            (root / 'docs/bugs').mkdir(parents=True)
            ledger.write_rows(root, '''[[bug]]
id = "RED"
title = "known red"
area = "gameplay"
repro = "cargo"
severity = "major"
status = "open"
source = "report"
regression = []
repro_check = "cargo:mc-core:known_red"
''')
            with patch.object(regressions, 'REPO_ROOT', root), patch.object(profiles, '_run_command') as command:
                regressions.run(profiles.ProfileContext(root))
                command.assert_not_called()


GIT_ENV = {'GIT_AUTHOR_NAME': 't', 'GIT_AUTHOR_EMAIL': 't@t', 'GIT_COMMITTER_NAME': 't', 'GIT_COMMITTER_EMAIL': 't@t', 'GIT_CONFIG_GLOBAL': '/dev/null'}
ROW = '''[[bug]]
id = "BUG"
title = "t"
area = "{area}"
repro = "source"
severity = "major"
status = "open"
source = "x"
regression = ["{ref}"]
{extra}'''


def no_tests(tree, packages):
    """The D128 guard's test lister for scratch repositories, which have no Cargo workspace to list."""
    return {}


class TestOnlyFixTests(unittest.TestCase):
    """A fix whose every hunk is a corrected test oracle (docs/bugs/README.md, `test_only_fix`).

    The control runs twice: the pre-fix test hunks restored must go red on current code (A), and a
    committed defect-injection patch must turn the corrected test red (B), so the guard's direction is
    proven and not merely 'the old assertion was red'. Both reds must be assertion failures inside
    the changed test file, and the same test must flip in both."""

    OLD = 'class ExampleTests:\n    def test_guard(self):\n        assert value == "old"\n'
    NEW = 'class ExampleTests:\n    def test_guard(self):\n        assert value == "ok"\n'
    OTHER = 'class OtherTests:\n    def test_other(self):\n        assert True\n'
    OTHER_NEW = 'class OtherTests:\n    def test_other(self):\n        assert True  # corrected\n'
    REF = 'python:tools.harness.test_example:ExampleTests.test_guard'
    REF_OTHER = 'python:tools.harness.test_other:OtherTests.test_other'

    def git(self, root, *args):
        return subprocess.run(['git', '-C', str(root), *args], check=True, capture_output=True, text=True,
                              env={**os.environ, **GIT_ENV}).stdout.strip()

    def defect_diff(self, root, write):
        """Make `write`'s change, return its diff, then put the tree back."""
        write()
        diff = subprocess.run(['git', '-C', str(root), 'diff', '--no-color'], check=True, capture_output=True,
                              text=True, env={**os.environ, **GIT_ENV}).stdout
        self.git(root, 'checkout', '--', '.')
        return diff

    def scratch(self, production_hunk=False, covered=True, defect_text=None, proving='auto',
                defect_path='docs/bugs/test-only/BUG-defect.patch', write_patch=True,
                defect=None, later_edit=False, sha_override=None, two_files=False,
                refs=None, control_a_files=None):
        """Repo whose fix commit changes only the test oracle, plus a committed defect patch.

        `defect` is a callable(root) -> diff for a case's own mutation (a test-file hunk, docs, a
        build file); `later_edit` commits another edit to the test file after the fix, so the fix's
        test hunks no longer reverse onto the candidate (control A cannot run at head)."""
        directory = tempfile.TemporaryDirectory()
        self.addCleanup(directory.cleanup)
        root = Path(directory.name) / 'repo'
        for part in ('src', 'tools/harness', 'docs/bugs/test-only', 'docs/playable', 'docs/real-client-regression'):
            (root / part).mkdir(parents=True)
        self.git(root, 'init', '-q')
        (root / 'src/engine.rs').write_text('value = ok\n')
        # Tracked harness inputs and build files: a case may try to inject its defect there.
        (root / 'Cargo.toml').write_text('[package]\nname = "example"\n')
        (root / 'docs/playable/real-client-playable-loop.json').write_text('{"steps": []}\n')
        (root / 'docs/bugs/README.md').write_text('# bugs\n')
        (root / 'tools/harness/test_example.py').write_text(self.OLD)
        (root / 'tools/harness/test_other.py').write_text(self.OTHER)
        self.git(root, 'add', '-A')
        self.git(root, 'commit', '-qm', 'base')
        if covered:
            (root / 'tools/harness/test_example.py').write_text(self.NEW)
            if two_files:
                (root / 'tools/harness/test_other.py').write_text(self.OTHER_NEW)
        else:
            # The fix corrects a test in another file than the row's ref names.
            (root / 'tools/harness/test_other.py').write_text(self.OTHER_NEW)
        if production_hunk:
            (root / 'src/engine.rs').write_text('value = ok # touched\n')
        self.git(root, 'add', '-A')
        self.git(root, 'commit', '-qm', 'fix')
        self.fix = self.git(root, 'rev-parse', 'HEAD')
        if later_edit:
            (root / 'tools/harness/test_example.py').write_text(self.NEW + '\n# later\n')
            self.git(root, 'add', '-A')
            self.git(root, 'commit', '-qm', 'later edit of the same test file')
        # The defect the corrected oracle claims to catch: a production behavioural mutation.
        default = self.defect_diff(root, lambda: (root / 'src/engine.rs').write_text('value = defect\n'))
        text = defect(root) if defect is not None else default
        if write_patch:
            (root / defect_path).write_text(defect_text if defect_text is not None else text)
        defect_sha = hashlib.sha256((root / defect_path).read_bytes()).hexdigest() if write_patch else None
        self.git(root, 'add', '-A') if write_patch else None
        self.git(root, 'commit', '-qm', 'defect patch') if write_patch else None
        selected_refs = refs or [self.REF, self.REF_OTHER]
        a_locations = {ref: ('tools/harness/test_other.py:3' if ref == self.REF_OTHER
                             else 'tools/harness/test_example.py:3') for ref in selected_refs}
        a_table = ', '.join(f'{json.dumps(ref)} = {json.dumps(path)}' for ref, path in a_locations.items())
        ledger.write_rows(root, f'''[[bug]]
id = "BUG"
title = "t"
area = "harness"
repro = "source"
severity = "major"
status = "open"
source = "x"
regression = {json.dumps(selected_refs)}
{"proving_refs = " + json.dumps([self.REF] if proving == "auto" else proving) if proving is not None else ""}
fix_commit = "{self.fix}"
repro_check = "old oracle asserted value == old; vanilla 26.3 data says ok"
test_only_fix = true
control_a_assertions = {{ {a_table} }}
control_b_patch = "{defect_path}"
{("control_a_files = " + json.dumps(control_a_files)) if control_a_files else ""}
{"" if sha_override else f'control_b_sha256 = "{defect_sha}"' if defect_sha else ""}
''')
        if sha_override:
            ledger.edit(root, 'BUG', [f'control_b_sha256 = "{sha_override}"'])
        self.git(root, 'add', '-A')
        self.git(root, 'commit', '-qm', 'ledger')
        self.artifacts = Path(directory.name) / 'artifacts'
        self.artifacts.mkdir()
        return root

    def runner(self, control_a_red=True, defect_red=True, a_assertion=None, b_assertion=None,
               a_red_refs=(REF,), b_red_refs=(REF,), b_state=ledger.RED, b_line=3):
        """The four steps in order: A (old oracle restored), B (defect injected), restore."""
        seen = []

        def entry(tree, red, assertion_file=None, line=3):
            if not red:
                return {'state': ledger.GREEN, 'detail': ''}
            return {'state': ledger.RED, 'detail': 'test assertion failed',
                    'assertion': {'file': assertion_file or str(tree / 'tools/harness/test_example.py'),
                                  'line': line, 'error': 'AssertionError'}}

        def run(_ctx, refs, tree, _client):
            test = (tree / 'tools/harness/test_example.py').read_text()
            other = (tree / 'tools/harness/test_other.py').read_text()
            defect = 'defect' in (tree / 'src/engine.rs').read_text()
            seen.append({'test': test, 'other': other, 'defect': defect, 'red': defect or '"old"' in test})
            old_oracle = '"old"' in test
            out = {}
            for ref in refs:
                if not defect:
                    out[ref] = entry(tree, old_oracle and control_a_red and ref in a_red_refs, a_assertion)
                elif b_state != ledger.RED:
                    out[ref] = {'state': b_state, 'detail': 'build error'}
                else:
                    red = defect_red and ref in b_red_refs
                    out[ref] = entry(tree, red, b_assertion, b_line)
            return out

        run.seen = seen
        return run

    def promote(self, root, runner, **options):
        return ledger.promote('BUG', root=root, ctx=profiles.ProfileContext(self.artifacts),
                              runner=runner, **{'test_lister': no_tests, **options})

    def test_promotion_runs_the_old_oracle_control_and_the_defect_injection(self):
        root = self.scratch()
        runner = self.runner()
        receipt = self.promote(root, runner)
        self.assertEqual(receipt['control'], 'test_hunks')
        self.assertEqual(receipt['control_tree'], 'head')
        self.assertEqual(receipt['control_b']['patch'], 'docs/bugs/test-only/BUG-defect.patch')
        self.assertEqual(len(receipt['control_b']['sha256']), 64)
        self.assertEqual(receipt['control_b']['proving'], [self.REF])
        self.assertEqual(receipt['control_b']['negative_control'][self.REF]['state'], ledger.RED)
        self.assertEqual(receipt['negative_control'][self.REF]['state'], ledger.RED)
        self.assertEqual(receipt['control_a_assertions'], {self.REF: 'tools/harness/test_example.py:3'})
        self.assertEqual(receipt['restored'][self.REF]['state'], ledger.GREEN)
        # A gone: the old oracle, B: the injected defect, restore: the corrected test on current code.
        self.assertEqual([entry['red'] for entry in runner.seen], [True, True, False])
        # B ran on the CORRECTED test: the defect injection changes production code, never the test.
        self.assertEqual(runner.seen[1]['test'], self.NEW)
        self.assertTrue(runner.seen[1]['defect'])
        written = next(row for row in ledger.load_rows(root) if row['id'] == 'BUG')
        self.assertEqual(written['status'], 'fixed')

    def test_test_only_promotion_requires_a_binding_before_control_worktrees(self):
        root = self.scratch()
        path = ledger.row_path(root, 'BUG')
        path.write_text('\n'.join(line for line in path.read_text().splitlines()
                                  if not line.startswith('control_a_assertions = ')) + '\n')
        runner = self.runner()
        with patch.object(ledger, '_worktree') as worktree:
            with self.assertRaisesRegex(ledger.Refused, 'control_a_assertions'):
                self.promote(root, runner)
        worktree.assert_not_called()
        self.assertEqual(runner.seen, [])

    def test_test_only_promotion_rejects_a_different_assertion(self):
        root = self.scratch()
        ledger.edit(root, 'BUG', [f'control_a_assertions = {{ "{self.REF}" = "tools/harness/test_example.py:2", '
                                  f'"{self.REF_OTHER}" = "tools/harness/test_other.py:3" }}'])
        runner = self.runner()
        with self.assertRaisesRegex(ledger.Refused, 'did not go red at an assertion'):
            self.promote(root, runner)

    def test_a_fix_commit_with_production_hunks_is_refused(self):
        root = self.scratch(production_hunk=True)
        runner = self.runner()
        with self.assertRaisesRegex(ledger.Refused, 'src/engine.rs is production code'):
            self.promote(root, runner)
        self.assertEqual(runner.seen, [])

    def test_patch_mode_and_the_flag_are_refused(self):
        root = self.scratch()
        ledger.edit(root, 'BUG', [f'fix_commit = "patch:{"0" * 64}"'])
        self.git(root, 'add', '-A')
        self.git(root, 'commit', '-qm', 'patch-mode fix')
        with self.assertRaisesRegex(ledger.Refused, 'test_only_fix is only for a committed fix_commit'):
            self.promote(root, self.runner(), fix_patch='docs/bugs/test-only/BUG-defect.patch')

    def test_an_old_oracle_that_is_green_on_current_code_is_refused(self):
        root = self.scratch()
        runner = self.runner(control_a_red=False)
        with self.assertRaisesRegex(ledger.Refused, 'did not go red at an assertion'):
            self.promote(root, runner)

    def test_a_defect_red_outside_the_reversed_hunk_is_refused(self):
        # ReviewD123Harness1 (BIOME): a red at another assert in the same file proves nothing about
        # the corrected assertion, so control B's line must lie inside a hunk the fix reversed.
        root = self.scratch()
        runner = self.runner(b_line=40)
        with self.assertRaisesRegex(ledger.Refused, 'inside a hunk the fix reversed'):
            self.promote(root, runner)
        self.assertEqual([entry['red'] for entry in runner.seen], [True, True],
                         'control A ran, then B was judged out of range')

    def test_a_defect_control_that_stays_green_is_refused(self):
        root = self.scratch()
        runner = self.runner(defect_red=False)
        with self.assertRaisesRegex(ledger.Refused, 'defect-injection control.*did not go red at an assertion'):
            self.promote(root, runner)
        # Control A still ran and went red at its assertion: the refusal is about B, not about A.
        self.assertEqual(len(runner.seen), 2)
        self.assertTrue(runner.seen[0]['red'], 'control A ran with the old oracle')
        self.assertTrue(runner.seen[1]['defect'], 'control B ran with the defect injected')

    def test_a_missing_defect_patch_is_refused(self):
        root = self.scratch(write_patch=False)
        runner = self.runner()
        with self.assertRaisesRegex(ledger.Refused, 'is not committed at HEAD'):
            self.promote(root, runner)
        self.assertEqual(runner.seen, [])

    def test_an_uncommitted_defect_patch_is_refused(self):
        root = self.scratch()
        (root / 'docs/bugs/test-only/BUG-defect.patch').write_text('uncommitted change\n')
        runner = self.runner()
        with self.assertRaisesRegex(ledger.Refused, 'worktree copy .* differs from HEAD'):
            self.promote(root, runner)
        self.assertEqual(runner.seen, [])

    def test_a_recorded_hash_mismatch_is_refused(self):
        root = self.scratch(sha_override='0' * 64)
        runner = self.runner()
        with self.assertRaisesRegex(ledger.Refused, 'control_b_sha256 is'):
            self.promote(root, runner)
        self.assertEqual(runner.seen, [])

    def test_a_defect_patch_that_does_not_apply_is_refused(self):
        text = ('diff --git a/src/engine.rs b/src/engine.rs\n--- a/src/engine.rs\n+++ b/src/engine.rs\n'
                '@@ -1,1 +1,1 @@\n-value = not this tree\n+value = defect\n')
        root = self.scratch(defect_text=text)
        runner = self.runner()
        with self.assertRaisesRegex(ledger.Refused, 'does not apply on the tree being promoted'):
            self.promote(root, runner)

    def test_refs_that_do_not_run_the_changed_test_file_are_refused(self):
        root = self.scratch(covered=False)
        # The fix corrected tools/harness/test_other.py; the row names only the other file's test.
        ledger.edit(root, 'BUG', [f'regression = ["{self.REF}"]',
                                  f'control_a_assertions = {{ "{self.REF}" = "tools/harness/test_example.py:3" }}'])
        self.git(root, 'add', '-A')
        self.git(root, 'commit', '-qm', 'row names one file')
        runner = self.runner()
        with self.assertRaisesRegex(ledger.Refused, 'no ref whose test is defined in tools/harness/test_other.py'):
            self.promote(root, runner)
        self.assertEqual(runner.seen, [])

    def test_a_defect_that_edits_the_test_file_is_refused(self):
        def defect(root):
            return self.defect_diff(root, lambda: (root / 'tools/harness/test_example.py').write_text(
                self.NEW + '\n# injected\n'))
        root = self.scratch(defect=defect)
        runner = self.runner()
        with self.assertRaisesRegex(ledger.Refused, 'changes test files'):
            self.promote(root, runner)
        self.assertEqual(runner.seen, [])

    def test_a_defect_under_docs_bugs_is_left_out_and_refused(self):
        def defect(root):
            return self.defect_diff(root, lambda: (root / 'docs/bugs/README.md').write_text('# injected\n'))
        root = self.scratch(defect=defect)
        runner = self.runner()
        with self.assertRaisesRegex(ledger.Refused, 'leaves part of itself out'):
            self.promote(root, runner)

    def test_a_defect_that_edits_a_harness_input_under_docs_is_refused(self):
        def defect(root):
            return self.defect_diff(root, lambda: (root / 'docs/playable/real-client-playable-loop.json').write_text('{}\n'))
        root = self.scratch(defect=defect)
        runner = self.runner()
        with self.assertRaisesRegex(ledger.Refused, 'harness input under docs/'):
            self.promote(root, runner)

    def test_a_defect_that_edits_build_configuration_is_refused(self):
        def defect(root):
            return self.defect_diff(root, lambda: (root / 'Cargo.toml').write_text('[package]\nname = "defect"\n'))
        root = self.scratch(defect=defect)
        runner = self.runner()
        with self.assertRaisesRegex(ledger.Refused, 'changes build configuration'):
            self.promote(root, runner)

    def test_a_red_panic_outside_the_changed_test_file_is_not_control_a(self):
        root = self.scratch()
        runner = self.runner(a_assertion=lambda tree: str(tree / 'src/engine.rs'))
        with self.assertRaisesRegex(ledger.Refused, 'did not go red at an assertion.*not control A'):
            self.promote(root, runner)

    def test_a_defect_red_on_an_unrelated_ref_is_not_proving(self):
        root = self.scratch(proving=None)
        runner = self.runner(b_red_refs={self.REF_OTHER})
        # Under LEDGER-CONTROL-COVERS-ONE-REF the row must be refused even earlier: a ref that stays
        # green on control A is proving by default, so the uncovered proving set is the refusal.
        with self.assertRaisesRegex(ledger.Refused, 'did not go red at an assertion|bare name|do not overlap'):
            self.promote(root, runner)

    def test_a_defect_red_on_no_changed_test_does_not_overlap_control_a(self):
        root = self.scratch()
        runner = self.runner(b_red_refs=set())
        with self.assertRaisesRegex(ledger.Refused, 'did not go red at an assertion'):
            self.promote(root, runner)

    def test_a_defect_that_breaks_the_build_is_unrunnable_not_red(self):
        root = self.scratch()
        runner = self.runner(b_state=ledger.UNRUNNABLE)
        with self.assertRaisesRegex(ledger.Refused, 'did not go red at an assertion'):
            self.promote(root, runner)

    def test_a_fix_that_cannot_reverse_at_head_refuses_a_fix_commit_control(self):
        root = self.scratch(later_edit=True)
        runner = self.runner()
        with self.assertRaisesRegex(ledger.Refused, 'control A cannot run against current code'):
            self.promote(root, runner)
        self.assertEqual(runner.seen, [])

    def test_control_a_files_narrows_the_reversal_to_the_row_s_own_file(self):
        root = self.scratch(two_files=True, refs=[self.REF],
                            control_a_files=['tools/harness/test_example.py'])
        runner = self.runner()
        receipt = self.promote(root, runner)
        self.assertEqual(receipt['reversed_files'], ['tools/harness/test_example.py'])
        # Control A restored only the row's file: the other corrected oracle stayed corrected.
        self.assertIn('"old"', runner.seen[0]['test'])
        self.assertEqual(runner.seen[0]['other'], self.OTHER_NEW)
        self.assertEqual(receipt['control_b']['proving'], [self.REF])

    def test_control_a_files_naming_an_unchanged_file_is_refused(self):
        root = self.scratch(control_a_files=['tools/harness/test_absent.py'])
        with self.assertRaisesRegex(ledger.Refused, 'which the fix commit does not change'):
            self.promote(root, self.runner())

    def test_a_production_file_in_the_fix_commit_is_refused_even_with_control_a_files(self):
        # The narrowing chooses what control A reverses; it must never hide a production file from
        # the "a test_only_fix commit changes only test files" refusal (ReviewD123Harness2 item 1).
        root = self.scratch(production_hunk=True, control_a_files=['tools/harness/test_example.py'])
        runner = self.runner()
        with self.assertRaisesRegex(ledger.Refused, 'src/engine.rs is production code'):
            self.promote(root, runner)
        self.assertEqual(runner.seen, [])

    def test_promote_refuses_an_oracle_correction_without_repro_evidence(self):
        root = self.scratch()
        path = ledger.row_path(root, 'BUG')
        original = path.read_text()
        runner = self.runner()
        for repl, error in [('', 'test_only_fix needs repro_check'),
                            ('repro_check = ["   "]\n', 'invalid repro_check')]:
            with self.subTest(evidence=repl):
                path.write_text(re.sub(r'^repro_check = .*\n', repl, original, flags=re.MULTILINE))
                with self.assertRaisesRegex(ledger.Refused, error):
                    self.promote(root, runner)
        self.assertEqual(runner.seen, [])

    def test_the_row_flag_needs_its_evidence(self):
        base = '''[[bug]]
id = "B"
title = "bug"
area = "harness"
repro = "source"
severity = "major"
status = "open"
source = "report"
regression = []
repro_check = "old oracle wrote the wrong value"
'''
        cases = [
            base + 'test_only_fix = "yes"\n',
            base.replace('repro_check = "old oracle wrote the wrong value"\n', '') + 'test_only_fix = true\n',
            base + 'test_only_fix = true\ncontrol_b_patch = "/tmp/absolute.patch"\n',
            base + 'test_only_fix = true\n',
            base + 'control_b_patch = "docs/bugs/test-only/defect.patch"\n',
            base + 'test_only_fix = true\ncontrol_b_patch = "docs/bugs/test-only/defect.patch"\n',
            base + 'test_only_fix = true\ncontrol_b_patch = "docs/bugs/test-only/defect.patch"\n'
                   'control_b_sha256 = "not-a-hash"\n',
            base + 'test_only_fix = true\ncontrol_b_patch = "docs/bugs/test-only/defect.patch"\n'
                   'control_b_sha256 = "' + '0' * 64 + '"\n',
            base + 'test_only_fix = true\ncontrol_b_patch = "docs/bugs/test-only/defect.patch"\n'
                   'control_b_sha256 = "' + '0' * 64 + '"\nfix_commit = "client:' + '0' * 40 + '"\n',
            base + 'control_a_files = ["crates/mc-core/src/plants_tests.rs"]\n',
            base + 'test_only_fix = true\ncontrol_a_files = []\n',
            base + 'test_only_fix = true\ncontrol_a_files = ["/etc/passwd.rs"]\n',
            base + 'test_only_fix = true\ncontrol_a_files = ["docs/bugs/x.rs"]\n',
        ]
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            (root / 'docs/bugs/rows').mkdir(parents=True)
            for text in cases:
                with self.subTest(text=text):
                    shutil.rmtree(root / 'docs/bugs/rows')
                    (root / 'docs/bugs/rows').mkdir(parents=True)
                    (root / 'docs/bugs/rows/B.toml').write_text(text)
                    with patch.object(regressions, 'REPO_ROOT', root), \
                         patch.object(regressions, 'BASE_FIXED', frozenset()):
                        with self.assertRaises(ValueError):
                            regressions.run(profiles.ProfileContext(root))

    def promotion_root(self, test_only, control='test_hunks', control_b_sha=None, fix='a' * 40):
        """A repo with one row and its promotion receipt, for `_promotion_errors` alone."""
        directory = tempfile.TemporaryDirectory()
        self.addCleanup(directory.cleanup)
        root = Path(directory.name)
        (root / 'docs/bugs/rows').mkdir(parents=True)
        (root / 'docs/bugs/promotions').mkdir(parents=True)
        fields = ['test_only_fix = true'] if test_only else []
        if control_b_sha:
            fields += [f'control_b_sha256 = "{control_b_sha}"',
                       'control_b_patch = "docs/bugs/test-only/X-defect.patch"']
        (root / 'docs/bugs/rows/X.toml').write_text(f'''[[bug]]
id = "X"
title = "t"
area = "harness"
repro = "source"
severity = "minor"
status = "fixed"
source = "x"
regression = ["python:tools.harness.test_example:ExampleTests.test_guard"]
fix_commit = "{fix}"
{chr(10).join(fields)}
promotion = "docs/bugs/promotions/X.json"
''')
        (root / 'docs/bugs/promotions/X.json').write_text(json.dumps({
            'id': 'X', 'verdict': 'promoted', 'fix_commit': fix, 'control': control,
            'control_b': {'sha256': control_b_sha} if control_b_sha else None}))
        return root

    def test_a_narrowed_row_needs_its_receipt_to_reverse_the_named_files(self):
        root = self.promotion_root(test_only=True, control='test_hunks', control_b_sha='0' * 64)
        row_path = root / 'docs/bugs/rows/X.toml'
        row_path.write_text(row_path.read_text() + 'control_a_files = ["tools/harness/test_example.py"]\n')
        receipt_path = root / 'docs/bugs/promotions/X.json'
        receipt = json.loads(receipt_path.read_text())
        receipt['reversed_files'] = ['tools/harness/test_other.py']
        receipt_path.write_text(json.dumps(receipt))
        with patch.object(regressions, 'REPO_ROOT', root):
            row = next(row for row in ledger.load_rows(root) if row['id'] == 'X')
            errors = regressions._promotion_errors('X', row)
        self.assertTrue(any('control_a_files' in error for error in errors), errors)
        receipt['reversed_files'] = ['tools/harness/test_example.py']
        receipt_path.write_text(json.dumps(receipt))
        with patch.object(regressions, 'REPO_ROOT', root):
            row = next(row for row in ledger.load_rows(root) if row['id'] == 'X')
            self.assertEqual(regressions._promotion_errors('X', row), [])

    def test_a_receipt_may_not_claim_a_test_only_control_without_the_flag(self):
        root = self.promotion_root(test_only=False, control='test_hunks')
        with patch.object(regressions, 'REPO_ROOT', root):
            row = next(row for row in ledger.load_rows(root) if row['id'] == 'X')
            errors = regressions._promotion_errors('X', row)
        self.assertTrue(any('without test_only_fix' in error for error in errors), errors)

    def test_a_test_only_receipt_needs_its_control_and_defect_hash(self):
        root = self.promotion_root(test_only=True, control='reversed_fix_hunks')
        with patch.object(regressions, 'REPO_ROOT', root):
            row = next(row for row in ledger.load_rows(root) if row['id'] == 'X')
            self.assertTrue(any('must record control = test_hunks' in error
                                for error in regressions._promotion_errors('X', row)))
        root = self.promotion_root(test_only=True, control='test_hunks', control_b_sha='0' * 64)
        with patch.object(regressions, 'REPO_ROOT', root):
            row = next(row for row in ledger.load_rows(root) if row['id'] == 'X')
            self.assertEqual(regressions._promotion_errors('X', row), [])


class StalePatchTests(unittest.TestCase):
    """A patch-mode receipt whose patch no longer reverses is a report in L2, strict at promote.

    ReviewD123Harness3 N1 / Main X1/B1: an ordinary edit of a historical fix must never turn L2 red, so
    `_promotion_errors` is silent about a missing or stale patch (run() reports the backlog) but fatal
    when the committed patch's non-test hunks differ from the row's digest. `ledger promote`/`--dry-run`
    refuses when the patch does not reverse."""

    def root(self, with_patch=True):
        import tempfile, hashlib
        directory = tempfile.TemporaryDirectory()
        self.addCleanup(directory.cleanup)
        root = Path(directory.name)
        (root / 'docs/bugs/rows').mkdir(parents=True)
        (root / 'docs/bugs/fix-patches').mkdir(parents=True)
        text = 'diff --git a/nope.rs b/nope.rs\n--- a/nope.rs\n+++ b/nope.rs\n@@ -1 +1 @@\n-a\n+b\n'
        digest = hashlib.sha256(text.encode()).hexdigest()
        (root / 'docs/bugs/rows/X.toml').write_text(f'''[[bug]]
id = "X"
title = "t"
area = "harness"
repro = "source"
severity = "minor"
status = "fixed"
source = "x"
regression = []
fix_commit = "patch:{digest}"
promotion = "docs/bugs/promotions/X.json"
''')
        (root / 'docs/bugs/promotions').mkdir(parents=True)
        (root / 'docs/bugs/promotions/X.json').write_text(
            '{"id": "X", "verdict": "promoted", "fix_commit": "patch:%s", "control": "reversed_fix_hunks"}'
            % digest)
        if with_patch:
            (root / 'docs/bugs/fix-patches/X.patch').write_text(text)
        return root

    def test_a_missing_patch_file_is_reported_not_fatal(self):
        # Main B1: seven historical rows carry only promotions/<ID>.json; they must not turn L2 red.
        root = self.root(with_patch=False)
        with patch.object(regressions, 'REPO_ROOT', root):
            row = next(row for row in ledger.load_rows(root) if row['id'] == 'X')
            errors = regressions._promotion_errors('X', row)
            stale = regressions._stale_rows([row])
        self.assertEqual(errors, [])
        self.assertEqual(stale, [('X', 'no committed patch')])

    def test_the_digest_is_the_non_test_hunks_like_promote(self):
        # X1: a curated --fix-patch may carry a test hunk; promote hashes only its non-test hunks, so
        # regressions must compute the same digest or it fails rows promote accepted.
        import hashlib
        root = self.root()
        rows = root / 'docs/bugs/rows/X.toml'
        text = ('diff --git a/src/engine.rs b/src/engine.rs\n--- a/src/engine.rs\n+++ b/src/engine.rs\n'
                '@@ -1 +1 @@\n-a\n+b\n'
                'diff --git a/tests/new_case.rs b/tests/new_case.rs\n--- a/tests/new_case.rs\n+++ b/tests/new_case.rs\n'
                '@@ -1 +1 @@\n-a\n+b\n')
        (root / 'docs/bugs/fix-patches/X.patch').write_text(text)
        hunks = ('diff --git a/src/engine.rs b/src/engine.rs\n--- a/src/engine.rs\n+++ b/src/engine.rs\n'
                 '@@ -1 +1 @@\n-a\n+b\n')
        digest = hashlib.sha256(hunks.encode()).hexdigest()
        old = rows.read_text().split('fix_commit = "')[1].split('"')[0]
        body = rows.read_text().replace(old, 'patch:' + digest)
        rows.write_text(body)
        receipt = json.loads((root / 'docs/bugs/promotions/X.json').read_text())
        receipt['fix_commit'] = 'patch:' + digest
        (root / 'docs/bugs/promotions/X.json').write_text(json.dumps(receipt))
        with patch.object(regressions, 'REPO_ROOT', root):
            row = next(row for row in ledger.load_rows(root) if row['id'] == 'X')
            errors = regressions._promotion_errors('X', row)
        self.assertEqual(errors, [], 'a test hunk in the file must not change the digest')

    def test_a_stale_patch_is_a_report_not_an_error(self):
        root = self.root()
        with patch.object(regressions, 'REPO_ROOT', root):
            row = next(row for row in ledger.load_rows(root) if row['id'] == 'X')
            errors = regressions._promotion_errors('X', row)
            stale = regressions._stale_rows([row])
        self.assertEqual(errors, [], 'staleness must not fail the L2 gate')
        self.assertEqual(stale, [('X', 'does not reverse')], 'it is still reported as the backlog')

    def test_the_patch_matching_the_digest_wins_over_an_older_one_of_the_other_location(self):
        # Both docs/bugs/fix-patches/ and docs/bugs/promotions/ may hold a patch for one row (a re-promotion
        # on a real pre-image left the first, invented-side file behind). The row names one digest: the file
        # that hashes to it is the row's patch, so the older file must not fail L2.
        root = self.root()
        (root / 'nope.rs').write_text('b\n')  # the post-change text the hunk classifier reads
        (root / 'docs/bugs/promotions/X.patch').write_text((root / 'docs/bugs/fix-patches/X.patch').read_text())
        (root / 'docs/bugs/fix-patches/X.patch').write_text(
            'diff --git a/nope.rs b/nope.rs\n--- a/nope.rs\n+++ b/nope.rs\n@@ -1 +1 @@\n-a\n+invented\n')
        with patch.object(regressions, 'REPO_ROOT', root):
            row = next(row for row in ledger.load_rows(root) if row['id'] == 'X')
            errors = regressions._promotion_errors('X', row)
        self.assertEqual(errors, [])
        (root / 'docs/bugs/promotions/X.patch').write_text(
            'diff --git a/nope.rs b/nope.rs\n--- a/nope.rs\n+++ b/nope.rs\n@@ -1 +1 @@\n-a\n+other\n')
        with patch.object(regressions, 'REPO_ROOT', root):
            errors = regressions._promotion_errors('X', row)
        self.assertEqual(len(errors), 1, 'with no file matching the digest the mismatch is still fatal')

class FixturePanicTests(unittest.TestCase):
    """A control red must be an assertion, not a fixture that panicked before the test body ran.

    ReviewD123Harness (Mechanics rows TOTEM, DEATH-PROTECTION-COMPONENT, SPECIAL-001 were promoted on
    a `Registry("invalid map color registry")` panic at tick_tests.rs:91). The rule has three classes:
    (a) a confirmed fixture/setup panic refuses; (b) an assert macro, including one in a shared helper
    inside a `*_tests.rs` file, is a red; (c) any other panic must be named by the row as its proving
    assertion file:line, or it refuses."""

    def tree(self):
        import tempfile
        directory = tempfile.TemporaryDirectory()
        self.addCleanup(directory.cleanup)
        root = Path(directory.name)
        (root / 'crates/mc-core/src').mkdir(parents=True)
        (root / 'crates/mc-core/src/tick_tests.rs').write_text(
            'fn registry() -> Registry {\n'
            '    load().expect("registry loads")\n'
            '}\n'
            '\n'
            '#[test]\n'
            'fn tick() {\n'
            '    let registry = registry();\n'
            '    assert_eq!(1, 1);\n'
            '}\n')
        (root / 'crates/mc-core/src/core_journal_backpressure_tests.rs').write_text(
            '// helper asserted by tests at 295/319/345\n' * 20 +
            'fn pressure_is_within_budget(state: &State) {\n'
            '    assert!(state.queued <= 32, "backpressure");\n'
            '}\n')
        return root

    def test_a_fixture_panic_is_classified_fixture(self):
        root = self.tree()
        self.assertEqual(ledger._panic_class(root, ('crates/mc-core/src/tick_tests.rs', 2),
                                             'registry loads'), 'fixture')
        self.assertEqual(ledger._panic_class(root, ('crates/mc-core/src/tick_tests.rs', 2),
                                             'Registry("invalid map color registry")'), 'fixture')
        self.assertEqual(ledger._panic_class(root, ('crates/mc-core/src/tick_tests.rs', 8),
                                             'called `Option::unwrap()` on a `None` value'), 'fixture')

    def test_an_assert_macro_outside_test_paths_is_not_an_assertion(self):
        # ReviewD123Harness3 N3b: production code and test-support modules outside _TEST_PATH panic
        # through assert! too; that is class (c), not evidence about the oracle.
        root = self.tree()
        (root / 'crates/mc-core/src/test_support.rs').write_text(
            'fn fixture() {\n    assert!(true);\n}\n')
        self.assertEqual(ledger._panic_class(root, ('crates/mc-core/src/test_support.rs', 2),
                                             'assertion failed'), 'unknown')

    def test_an_inline_test_module_in_a_production_file_is_an_assertion(self):
        # Review wave 2 minor 6: SETTLEMENT-LAYOUT-PROJECT-SHOWS-UNKNOWN-BLUEPRINT's control red is
        # an `assert_ne!` inside `#[cfg(test)] mod tests` of settlements/ui_text.rs, a production
        # path. The reversed patch removes three arms above it, so the control tree's line (1021)
        # is not HEAD's (1024): the class is read from the tree the panic came from.
        root = self.tree()
        file = root / 'crates/mc-core/src/ui_text.rs'
        file.write_text(
            'pub(crate) fn blueprint(id: &str) -> &\'static str {\n'
            '    id\n'
            '}\n'
            '\n'
            '#[cfg(test)]\n'
            'mod tests {\n'
            '    #[test]\n'
            '    fn every_layout_project_has_a_name() {\n'
            '        assert_ne!(super::blueprint("perimeter"), "Unknown blueprint");\n'
            '    }\n'
            '}\n')
        self.assertEqual(
            ledger._panic_class(root, ('crates/mc-core/src/ui_text.rs', 9),
                                'assertion `left != right` failed'), 'assertion')
        self.assertEqual(
            ledger._panic_class(root, ('crates/mc-core/src/ui_text.rs', 2),
                                'assertion `left != right` failed'), 'unknown')

    def test_a_cargo_red_without_a_panic_location_is_never_proving(self):
        ref = 'cargo:mc-core:x::t'
        for assertion in (None, {}):
            for named in ({}, {ref: 'crates/mc-core/src/x_tests.rs:1'}, {ref: 'invented'}):
                with self.subTest(assertion=assertion, named=named):
                    entry = {'state': ledger.RED, 'detail': 'FAIL', 'assertion': assertion}
                    result = ledger._classify_control('B', {ref: entry},
                                                      {'proving_assertions': named}, Path('/nonexistent'))
                    self.assertEqual(result[ref]['state'], ledger.UNPROVEN_PANIC)

    def test_an_assert_macro_is_a_red_even_in_a_shared_helper(self):
        root = self.tree()
        self.assertEqual(ledger._panic_class(root, ('crates/mc-core/src/tick_tests.rs', 8),
                                             'assertion failed'), 'assertion')
        self.assertEqual(
            ledger._panic_class(root, ('crates/mc-core/src/core_journal_backpressure_tests.rs', 22),
                                'assertion failed: backpressure'), 'assertion')

    def test_an_assert_macro_with_a_custom_message_is_an_assertion(self):
        # Wave-2 review N2: `assert!(cond, "msg")` panics with exactly "msg"; the source line decides.
        root = self.tree()
        self.assertEqual(ledger._panic_class(root, ('crates/mc-core/src/tick_tests.rs', 8),
                                             'the tick keeps its registry'), 'assertion')
        self.assertEqual(
            ledger._panic_class(root, ('crates/mc-core/src/core_journal_backpressure_tests.rs', 22),
                                'queued batches must stay within the budget'), 'assertion')

    def test_the_unwrap_line_rule_pins_both_directions(self):
        # Wave-2 review N6: an `.expect`/`.unwrap` line is not evidence unless its message is an
        # assertion, while an assert macro wrapping an unwrap is the assertion itself.
        root = self.tree()
        (root / 'crates/mc-core/src/native_chunk_tests.rs').write_text(
            'fn present(state: &State) {\n'
            '    let chunk = state.chunk(0, 0).expect("chunk present");\n'
            '}\n'
            '\n'
            '#[test]\n'
            'fn counts() {\n'
            '    assert_eq!(state().len().unwrap(), 1);\n'
            '}\n')
        self.assertEqual(ledger._panic_class(root, ('crates/mc-core/src/native_chunk_tests.rs', 2),
                                             'chunk present'), 'unknown')
        self.assertEqual(
            ledger._panic_class(root, ('crates/mc-core/src/native_chunk_tests.rs', 7),
                                'assertion `left == right` failed\n  left: 2\n right: 1'),
            'assertion')

    def test_an_unknown_helper_panic_needs_the_row_to_name_it(self):
        root = self.tree()
        location = ('crates/mc-core/src/core_journal_backpressure_tests.rs', 21)
        self.assertEqual(ledger._panic_class(root, location, 'some helper failure'), 'unknown')
        entry = {'state': ledger.RED, 'detail': 'FAIL',
                 'assertion': {'file': location[0], 'line': location[1], 'error': 'panic', 'class': 'unknown'}}
        unproven = ledger._classify_control('B', {'r': entry}, {}, root)['r']
        self.assertEqual(unproven['state'], ledger.UNPROVEN_PANIC)
        named = {'proving_assertions': {'r': f'{location[0]}:{location[1]}'}}
        self.assertEqual(ledger._classify_control('B', {'r': entry}, named, root)['r']['state'], ledger.RED)
        mismatch = {'proving_assertions': {'r': f'{location[0]}:999'}}
        self.assertEqual(ledger._classify_control('B', {'r': entry}, mismatch, root)['r']['state'],
                         ledger.UNPROVEN_PANIC)

    def test_a_fixture_panic_entry_refuses_at_the_promote_boundary(self):
        root = self.tree()
        entry = {'state': ledger.RED, 'detail': 'FAIL',
                 'assertion': {'file': 'crates/mc-core/src/tick_tests.rs', 'line': 2, 'error': 'panic',
                               'class': 'fixture'}}
        self.assertEqual(ledger._classify_control('B', {'r': entry}, {}, root)['r']['state'],
                         ledger.FIXTURE_FAILURE)
        named = {'proving_assertions': {'r': 'crates/mc-core/src/tick_tests.rs:2'}}
        self.assertEqual(ledger._classify_control('B', {'r': entry}, named, root)['r']['state'],
                         ledger.FIXTURE_FAILURE)

    def test_an_assert_with_a_custom_message_is_an_assertion(self):
        # REVIEW-wave2-10 minor 4: `assert!(cond, "custom text")` panics with its own message, so
        # the message alone must not demote the red to unproven-panic.
        root = self.tree()
        (root / 'crates/mc-core/src/tick_tests.rs').write_text(
            'fn tick() {\n'
            '    assert!(false, "a normal connection end is not an abnormal close");\n'
            '}\n')
        self.assertEqual(
            ledger._panic_class(root, ('crates/mc-core/src/tick_tests.rs', 2),
                                'a normal connection end is not an abnormal close'),
            'assertion')

    def test_a_setup_panic_on_its_own_line_stays_unknown(self):
        # REVIEW-wave2-11 minor-6: only assert*! may be line-start evidence. A `panic!("…")` in a
        # let-else body is a fixture/setup death, so it still needs the row to name it.
        root = self.tree()
        (root / 'crates/mc-core/src/tick_tests.rs').write_text(
            'fn tick() {\n'
            '    panic!("world fixture missing");\n'
            '}\n')
        self.assertEqual(
            ledger._panic_class(root, ('crates/mc-core/src/tick_tests.rs', 2),
                                'world fixture missing'),
            'unknown')

class TestOnlyEvidenceTests(unittest.TestCase):
    """The evidence a test-only promotion parses out of a run."""

    def test_cargo_panics_are_keyed_by_test_and_file(self):
        text = ('        FAIL [   0.123s] mc-edge host_telemetry_tests::bad\n'
                "thread 'host_telemetry_tests::bad' panicked at crates/mc-edge/src/host_telemetry_tests.rs:120:5:\n"
                'assertion `left == right` failed\n')
        # Preserve the full module path: a leaf name collides within a crate.
        self.assertEqual(ledger._panic_locations(text),
                         {('mc-edge', 'host_telemetry_tests::bad'): ('crates/mc-edge/src/host_telemetry_tests.rs', 120,
                                                                    'assertion `left == right` failed', 5)})
        two_modules = ('        FAIL [   0.123s] mc-edge tests::shared\n'
                       "thread 'tests::shared' panicked at crates/mc-edge/src/tests.rs:10:1:\n"
                       'assertion failed\n'
                       '        FAIL [   0.123s] mc-core other::shared\n'
                       "thread 'other::shared' panicked at crates/mc-core/src/other.rs:20:1:\n"
                       'assertion failed\n')
        self.assertEqual(ledger._panic_locations(two_modules), {
            ('mc-edge', 'tests::shared'): ('crates/mc-edge/src/tests.rs', 10, 'assertion failed', 1),
            ('mc-core', 'other::shared'): ('crates/mc-core/src/other.rs', 20, 'assertion failed', 1)})

    def test_cargo_panics_preserve_identical_leaf_names_and_repeated_lines(self):
        same_leaf = (
            '        FAIL [   0.123s] mc-core first::shared\n'
            "thread 'first::shared' panicked at crates/mc-core/src/tick_tests.rs:2:9:\n"
            'registry loads\n'
            '        FAIL [   0.123s] mc-core second::shared\n'
            "thread 'second::shared' panicked at crates/mc-core/src/tick_tests.rs:8:9:\n"
            'assertion failed\n')
        locations = ledger._panic_locations(same_leaf)
        self.assertEqual(locations[('mc-core', 'first::shared')][1:], (2, 'registry loads', 9))
        self.assertEqual(locations[('mc-core', 'second::shared')][1:], (8, 'assertion failed', 9))

        repeated_line = (
            '        FAIL [   0.123s] mc-core tests::shared\n'
            "thread 'tests::shared' panicked at crates/mc-core/src/tick_tests.rs:8:9:\n"
            'assertion failed\n'
            '        FAIL [   0.123s] mc-edge tests::shared\n'
            "thread 'tests::shared' panicked at crates/mc-core/src/tick_tests.rs:8:9:\n"
            'registry loads\n')
        locations = ledger._panic_locations(repeated_line)
        self.assertEqual(locations[('mc-core', 'tests::shared')][2], 'assertion failed')
        self.assertEqual(locations[('mc-edge', 'tests::shared')][2], 'registry loads')

    def test_cargo_control_keeps_fixture_and_assertion_failures_separate(self):
        directory = tempfile.TemporaryDirectory()
        self.addCleanup(directory.cleanup)
        root = Path(directory.name)
        source = root / 'crates/mc-core/src/tick_tests.rs'
        source.parent.mkdir(parents=True)
        source.write_text('fn registry() {\n    load().expect("registry loads");\n}\n\n'
                          '#[test]\nfn tick() {\n    registry();\n    assert_eq!(1, 1);\n}\n')
        names = ('first::shared', 'second::shared')
        listing = {'rust-suites': {'lib': {'package-name': 'mc-core', 'testcases': {
            name: {'filter-match': {'status': 'matches'}} for name in names}}}}
        output = (
            '        FAIL [   0.123s] mc-core first::shared\n'
            "thread 'first::shared' panicked at crates/mc-core/src/tick_tests.rs:2:9:\n"
            'registry loads\n'
            '        FAIL [   0.123s] mc-core second::shared\n'
            "thread 'second::shared' panicked at crates/mc-core/src/tick_tests.rs:8:9:\n"
            'assertion failed\n')
        with patch.object(ledger, '_exec', side_effect=[(True, json.dumps(listing)), (False, output)]):
            results = ledger._run_cargo(None, {('mc-core', name) for name in names}, root)
        self.assertEqual(results[('mc-core', 'first::shared')][2]['class'], 'fixture')
        self.assertEqual(results[('mc-core', 'second::shared')][2]['class'], 'assertion')
        entries = {f'cargo:mc-core:{name}': {'state': results[('mc-core', name)][0],
                   'assertion': results[('mc-core', name)][2]} for name in names}
        classified = ledger._classify_control('B', entries, {}, root)
        self.assertEqual(classified['cargo:mc-core:first::shared']['state'], ledger.FIXTURE_FAILURE)
        self.assertEqual(classified['cargo:mc-core:second::shared']['state'], ledger.RED)

    def test_cargo_rejects_identical_test_names_in_multiple_targets(self):
        shared, unique = ('mc-core', 'tests::shared'), ('mc-core', 'tests::unique')
        match = {'filter-match': {'status': 'matches'}}
        for statuses in (('PASS', 'FAIL'), ('FAIL', 'PASS')):
            with self.subTest(statuses=statuses):
                listing = {'rust-suites': {
                    'lib': {'package-name': 'mc-core', 'testcases': {'tests::shared': match, 'tests::unique': match}},
                    'bin': {'package-name': 'mc-core', 'testcases': {'tests::shared': match}},
                }}
                commands = []
                def execute(_ctx, argv, _name, _tree, _env):
                    commands.append(argv)
                    if 'list' in argv:
                        return True, json.dumps(listing)
                    text = '        PASS [   0.010s] mc-core tests::unique\n'
                    if 'test(=tests::shared)' in ' '.join(argv):
                        text += ''.join(f'        {status} [   0.010s] mc-core tests::shared\n'
                                        for status in statuses)
                    return False, text
                with patch.object(ledger, '_exec', side_effect=execute):
                    results = ledger._run_cargo(None, {shared, unique}, Path('.'))
                self.assertEqual(results[shared][0], ledger.UNRUNNABLE)
                self.assertIn('multiple targets', results[shared][1])
                self.assertEqual(results[unique][0], ledger.GREEN)
                self.assertNotIn('test(=tests::shared)', ' '.join(commands[-1]))

    def test_cargo_ambiguity_checks_only_runnable_targets(self):
        ref = ('mc-core', 'tests::shared')
        listing = {'rust-suites': {
            'lib': {'package-name': 'mc-core', 'testcases': {
                'tests::shared': {'filter-match': {'status': 'matches'}}}},
            'bin': {'package-name': 'mc-core', 'testcases': {
                'tests::shared': {'filter-match': {'status': 'matches'}, 'ignored': True}}},
        }}
        with patch.object(ledger, '_exec', side_effect=[
                (True, json.dumps(listing)), (True, '        PASS [   0.010s] mc-core tests::shared\n')]):
            self.assertEqual(ledger._run_cargo(None, {ref}, Path('.'))[ref][0], ledger.GREEN)

    def test_only_ambiguous_cargo_refs_do_not_run(self):
        ref = ('mc-core', 'tests::shared')
        suite = {'package-name': 'mc-core', 'testcases': {
            'tests::shared': {'filter-match': {'status': 'matches'}}}}
        listing = {'rust-suites': {'lib': suite, 'bin': suite}}
        with patch.object(ledger, '_exec', return_value=(True, json.dumps(listing))) as execute:
            self.assertEqual(ledger._run_cargo(None, {ref}, Path('.'))[ref][0], ledger.UNRUNNABLE)
        self.assertEqual(execute.call_count, 1)

    def test_multiple_distinct_panics_for_one_test_have_no_proving_location(self):
        output = (
            '        FAIL [   0.123s] mc-core tests::shared\n'
            "thread 'tests::shared' panicked at crates/mc-core/src/tick_tests.rs:2:9:\n"
            'registry loads\n'
            "thread 'worker' panicked at crates/mc-core/src/tick_tests.rs:8:9:\n"
            'assertion failed\n')
        self.assertNotIn(('mc-core', 'tests::shared'), ledger._panic_locations(output))

    def test_changed_lines_exclude_context_and_operators_span_calls(self):
        # ReviewD123Harness3 N8: only lines the reversal actually changed count (11 here), while an
        # operator starting at the red line may span a changed line further down.
        diff = ('diff --git a/x.rs b/x.rs\n--- a/x.rs\n+++ b/x.rs\n'
                '@@ -10,3 +10,3 @@ fn f() {\n ctx\n-old\n+new\n ctx\n')
        self.assertEqual(ledger._changed_old_lines(diff), {'x.rs': {11}})
        self.assertEqual(ledger._changed_old_lines(''), {})
        import tempfile
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            (root / 'x.rs').write_text('fn f() {\n    assert!(matches!(\n        a, 1 | 2\n    ));\n}\n')
            self.assertEqual(ledger._operator_span(root, 'x.rs', 2), (2, 4))

    def test_a_setup_unwrap_panic_is_not_an_assertion(self):
        # `#[track_caller]` puts `.unwrap()` at the test's own line; the class is what refuses it.
        text = ('        FAIL [   0.123s] mc-edge tests::setup\n'
                "thread 'tests::setup' panicked at crates/mc-edge/src/tests.rs:44:9:\n"
                'called `Option::unwrap()` on a `None` value\n')
        locations = ledger._panic_locations(text)
        self.assertEqual(list(locations), [('mc-edge', 'tests::setup')])
        self.assertEqual(ledger._panic_class(Path('/nonexistent'), locations[('mc-edge', 'tests::setup')][:2],
                                             locations[('mc-edge', 'tests::setup')][2]), 'fixture')

    def test_a_python_assertion_ignores_a_mentions_elsewhere(self):
        # Only the failing block's own exception counts (ReviewD123Harness1 9c).
        text = ('FAIL: test_guard (tools.harness.test_example.ExampleTests.test_guard)\n'
                'Traceback (most recent call last):\n'
                '  File "/repo/tools/harness/test_example.py", line 3, in test_guard\n'
                'RuntimeError: AssertionError mentioned in a message\n')
        self.assertIsNone(ledger._python_assertion(text))
        text = ('Traceback (most recent call last):\n'
                '  File "/repo/tools/harness/test_example.py", line 7, in test_a\n'
                'KeyError: 1\n'
                'Traceback (most recent call last):\n'
                '  File "/repo/tools/harness/test_example.py", line 12, in test_b\n'
                'AssertionError: 1 != 2\n')
        self.assertEqual(ledger._python_assertion(text),
                         {'file': '/repo/tools/harness/test_example.py', 'line': 12, 'error': 'AssertionError'})

    def test_a_python_assertion_uses_the_innermost_frame(self):
        text = ('FAIL: test_guard (tools.harness.test_example.ExampleTests.test_guard)\n'
                'Traceback (most recent call last):\n'
                '  File "/repo/tools/harness/test_example.py", line 3, in test_guard\n'
                'AssertionError: 1 != 2\n')
        self.assertEqual(ledger._python_assertion(text),
                         {'file': '/repo/tools/harness/test_example.py', 'line': 3, 'error': 'AssertionError'})
        self.assertIsNone(ledger._python_assertion('RuntimeError: boom\n'))

    def test_a_ref_maps_to_its_own_changed_file_through_mod_declarations(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            for path, text in {
                'crates/mc-core/src/lib.rs': '#[cfg(test)]\nmod farming_tests;\n#[cfg(test)]\nmod fluids_tests;\n',
                'crates/mc-core/src/farming_tests.rs': '#[path = "plants_tests.rs"]\nmod plants_tests;\n',
                'crates/mc-core/src/plants_tests.rs': 'fn test() {}\n',
                'crates/mc-core/src/fluids_tests.rs': '#[path = "fluid_parity_tests.rs"]\nmod parity;\n',
                'crates/mc-core/src/fluid_parity_tests.rs': 'fn test() {}\n',
                'crates/mc-edge/src/lib.rs': 'mod host_telemetry;\n',
                'crates/mc-edge/src/host_telemetry.rs':
                    '#[cfg(test)]\n#[path = "host_telemetry_tests.rs"]\nmod host_telemetry_tests;\n',
                'crates/mc-edge/src/host_telemetry_tests.rs': 'fn test() {}\n',
            }.items():
                (root / path).parent.mkdir(parents=True, exist_ok=True)
                (root / path).write_text(text)
            plants = ['crates/mc-core/src/plants_tests.rs']
            self.assertEqual(ledger._ref_test_file(
                root, 'cargo:mc-core:farming_tests::plants_tests::native_random_sampler_grows_chorus_flowers',
                plants), 'crates/mc-core/src/plants_tests.rs')
            self.assertIsNone(ledger._ref_test_file(root, 'cargo:mc-core:fluids_tests::parity::x', plants))
            self.assertEqual(ledger._ref_test_file(
                root, 'cargo:mc-core:fluids_tests::parity::physics_water_selects_nearest_descent',
                ['crates/mc-core/src/fluid_parity_tests.rs']), 'crates/mc-core/src/fluid_parity_tests.rs')
            self.assertEqual(ledger._ref_test_file(
                root, 'cargo:mc-edge:host_telemetry::host_telemetry_tests::'
                      'sampler_reads_the_throttle_counters_from_the_cgroup_fixture',
                ['crates/mc-edge/src/host_telemetry_tests.rs']), 'crates/mc-edge/src/host_telemetry_tests.rs')
            self.assertIsNone(ledger._ref_test_file(
                root, 'cargo:mc-core:falling::tests::x', plants))
            self.assertEqual(ledger._ref_test_file(
                root, 'python:tools.other.test_x:ExampleTests.test_guard', ['tools/other/test_x.py']),
                'tools/other/test_x.py')
            self.assertIsNone(ledger._ref_test_file(
                root, 'python:tools.harness.test_other:ExampleTests.test_guard', plants))

    def test_inline_cfg_test_module_owns_its_changed_test_file(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            src = root / 'crates/oracle_fixture/src'
            src.mkdir(parents=True)
            (src / 'lib.rs').write_text('#[cfg(test)] mod guard_tests;\n')
            test_file = src / 'guard_tests.rs'
            test_file.write_text('#[test]\nfn proof() {}\n')
            relative = test_file.relative_to(root).as_posix()
            self.assertEqual(ledger._ref_test_file(
                root, 'cargo:oracle_fixture:guard_tests::proof', [relative]), relative)

    def test_conditional_path_never_credits_the_default_test_file(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            src = root / 'crates/oracle_fixture/src'
            src.mkdir(parents=True)
            (src / 'lib.rs').write_text(
                '#[cfg_attr(\n    test,\n    path = "renamed_tests.rs"\n)]\n'
                '#[cfg(test)]\nmod guard_tests;\n')
            default = src / 'guard_tests.rs'
            renamed = src / 'renamed_tests.rs'
            default.write_text('#[test]\nfn proof() { panic!("wrong file"); }\n')
            renamed.write_text('#[test]\nfn proof() {}\n')
            self.assertIn(ledger._ref_test_file(
                root, 'cargo:oracle_fixture:guard_tests::proof',
                [path.relative_to(root).as_posix() for path in (default, renamed)]),
                (None, renamed.relative_to(root).as_posix()))

    def test_exclusive_module_declarations_never_credit_the_inactive_file(self):
        for inline in (False, True):
            for inactive_first in (False, True):
                with self.subTest(inline=inline, inactive_first=inactive_first), \
                        tempfile.TemporaryDirectory() as directory:
                    root = Path(directory)
                    src = root / 'crates/oracle_fixture/src'
                    src.mkdir(parents=True)
                    separator = ' ' if inline else '\n'
                    declarations = [
                        separator.join(('#[cfg(not(test))]', '#[path = "wrong_tests.rs"]',
                                        'mod guard_tests;')),
                        separator.join(('#[cfg(test)]', '#[path = "actual_tests.rs"]',
                                        'mod guard_tests;')),
                    ]
                    if not inactive_first:
                        declarations.reverse()
                    (src / 'lib.rs').write_text('\n'.join(declarations) + '\n')
                    wrong = src / 'wrong_tests.rs'
                    actual = src / 'actual_tests.rs'
                    wrong.write_text('#[test]\nfn proof() { panic!("inactive file"); }\n')
                    actual.write_text('#[test]\nfn proof() {}\n')
                    wrong_path, actual_path = (path.relative_to(root).as_posix()
                                               for path in (wrong, actual))
                    ref = 'cargo:oracle_fixture:guard_tests::proof'
                    self.assertEqual(ledger._uncovered_test_files(root, [wrong_path], [ref]),
                                     [wrong_path])
                    self.assertIn(ledger._ref_test_file(root, ref, [wrong_path, actual_path]),
                                  (None, actual_path))
                    (src / 'lib.rs').write_text(declarations[1 if inactive_first else 0] + '\n')
                    self.assertEqual(ledger._uncovered_test_files(root, [actual_path], [ref]), [])

    def test_nested_module_declaration_does_not_claim_an_unrelated_test_file(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            src = root / 'crates/oracle_fixture/src'
            (src / 'other').mkdir(parents=True)
            (src / 'lib.rs').write_text(
                'mod other {\n    mod guard_tests;\n}\n'
                'mod guard_tests {\n    #[test] fn proof() { println!("ACTUAL_INLINE"); }\n}\n')
            (src / 'other/guard_tests.rs').write_text('')
            wrong = src / 'guard_tests.rs'
            wrong.write_text('#[test] fn proof() { panic!("WRONG_FILE"); }\n')
            binary = root / 'oracle'
            subprocess.run(['rustc', '--test', str(src / 'lib.rs'), '-o', str(binary)],
                           check=True, capture_output=True, text=True)
            run = subprocess.run([str(binary), '--exact', 'guard_tests::proof', '--nocapture'],
                                 check=True, capture_output=True, text=True)
            self.assertIn('ACTUAL_INLINE', run.stdout)
            self.assertIn('1 passed', run.stdout)
            path = wrong.relative_to(root).as_posix()
            ref = 'cargo:oracle_fixture:guard_tests::proof'
            self.assertEqual(ledger._uncovered_test_files(root, [path], [ref]), [path])

            (src / 'lib.rs').write_text(
                'mod other {\n    mod guard_tests;\n}\nmod guard_tests;\n')
            wrong.write_text('#[test] fn proof() { println!("ACTUAL_EXTERNAL"); }\n')
            subprocess.run(['rustc', '--test', str(src / 'lib.rs'), '-o', str(binary)],
                           check=True, capture_output=True, text=True)
            run = subprocess.run([str(binary), '--exact', 'guard_tests::proof', '--nocapture'],
                                 check=True, capture_output=True, text=True)
            self.assertIn('ACTUAL_EXTERNAL', run.stdout)
            self.assertIn('1 passed', run.stdout)
            self.assertEqual(ledger._uncovered_test_files(root, [path], [ref]), [])

    def test_macro_payload_declaration_does_not_claim_an_unrelated_test_file(self):
        for opening, closing in [('(', ')'), ('[', ']')]:
            with self.subTest(delimiter=opening), tempfile.TemporaryDirectory() as directory:
                root = Path(directory)
                src = root / 'crates/oracle_fixture/src'
                src.mkdir(parents=True)
                payload = ('macro_rules! discard { ($($t:tt)*) => {} }\n'
                           f'discard!{opening}\nmod guard_tests;\n{closing};\n')
                lib = src / 'lib.rs'
                lib.write_text(payload + 'mod guard_tests {\n'
                               '    #[test] fn proof() { println!("ACTUAL_INLINE"); }\n}\n')
                test_file = src / 'guard_tests.rs'
                test_file.write_text('#[test] fn proof() { panic!("WRONG_FILE"); }\n')
                binary = root / 'oracle'
                subprocess.run(['rustc', '--test', str(lib), '-o', str(binary)],
                               check=True, capture_output=True, text=True)
                run = subprocess.run([str(binary), '--exact', 'guard_tests::proof', '--nocapture'],
                                     check=True, capture_output=True, text=True)
                self.assertIn('ACTUAL_INLINE', run.stdout)
                self.assertIn('1 passed', run.stdout)
                path = test_file.relative_to(root).as_posix()
                ref = 'cargo:oracle_fixture:guard_tests::proof'
                self.assertEqual(ledger._uncovered_test_files(root, [path], [ref]), [path])

                lib.write_text(payload + 'mod guard_tests;\n')
                test_file.write_text('#[test] fn proof() { println!("ACTUAL_EXTERNAL"); }\n')
                subprocess.run(['rustc', '--test', str(lib), '-o', str(binary)],
                               check=True, capture_output=True, text=True)
                run = subprocess.run([str(binary), '--exact', 'guard_tests::proof', '--nocapture'],
                                     check=True, capture_output=True, text=True)
                self.assertIn('ACTUAL_EXTERNAL', run.stdout)
                self.assertIn('1 passed', run.stdout)
                self.assertEqual(ledger._uncovered_test_files(root, [path], [ref]), [])



class ClientRefTests(unittest.TestCase):
    """A client fix's test runs in the client checkout, so a client row can register a real ref."""

    def test_a_client_ref_parses_and_names_crate_and_test(self):
        ref = 'client:krasnokamen-client:session::actions::fast_click_tests::press_released_before_the_next_tick_still_starts_the_attack'
        self.assertEqual(regressions._parse_ref(ref),
                         ('client', 'krasnokamen-client',
                          'session::actions::fast_click_tests::press_released_before_the_next_tick_still_starts_the_attack'))
        with self.assertRaises(ValueError):
            regressions._parse_ref('client:krasnokamen-client')          # no test named
        with self.assertRaises(ValueError):
            regressions._parse_ref('client:../evil:crate::test')         # not a crate name

    def test_a_client_ref_is_unrunnable_without_a_client_checkout(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            ctx = profiles.ProfileContext(Path(directory) / 'artifacts')
            (Path(directory) / 'artifacts').mkdir()
            ref = 'client:krasnokamen-client:session::actions::fast_click_tests::x'
            with patch.dict(os.environ, {'KRASNOKAMEN_CLIENT_ROOT': str(root / 'absent')}):
                out = ledger.run_refs(ctx, [ref], root, False)
            self.assertEqual(out[ref]['state'], ledger.UNRUNNABLE)
            self.assertIn('no client checkout', out[ref]['detail'])

    def run_client_packages(self, packages, refs, summary='test result: ok. 1 passed; 0 failed'):
        calls = []
        def execute(ctx, argv, tag, repo, env):
            calls.append(argv)
            if argv[1] == 'metadata':
                return True, 'mem-run: scope\n' + json.dumps({'packages': packages}) + '\n'
            return True, summary
        with tempfile.TemporaryDirectory() as directory, \
                patch.object(ledger, 'client_repo', return_value=Path(directory)), \
                patch.object(regressions, 'tree_build_command', side_effect=lambda repo, argv: (argv, None)), \
                patch.object(ledger, '_exec', side_effect=execute):
            result = ledger._run_client(None, set(refs), Path(directory))
        return result, calls

    def test_client_lib_package_uses_library_target(self):
        package = {'name': 'client', 'targets': [
            {'name': 'client', 'kind': ['lib']}, {'name': 'ui', 'kind': ['bin']}]}
        result, calls = self.run_client_packages([package], [('client', 'unit::test')])
        self.assertEqual(result[('client', 'unit::test')], (ledger.GREEN, '', None))
        self.assertEqual(calls[-1], ['cargo', 'test', '-p', 'client', '--lib', '--', 'unit::test'])

    def test_client_bin_only_package_uses_named_binary_target(self):
        package = {'name': 'krasnokamen-launcher', 'targets': [
            {'name': 'krasnokamen-launcher', 'kind': ['bin']}]}
        result, calls = self.run_client_packages([package], [('krasnokamen-launcher', 'bootstrap::tests')])
        self.assertEqual(result[('krasnokamen-launcher', 'bootstrap::tests')], (ledger.GREEN, '', None))
        self.assertEqual(calls[-1], ['cargo', 'test', '-p', 'krasnokamen-launcher',
                                     '--bin', 'krasnokamen-launcher', '--', 'bootstrap::tests'])
        self.assertEqual(sum(argv[1] == 'metadata' for argv in calls), 1)

    def test_client_unknown_or_ambiguous_target_fails_closed(self):
        for packages in ([], [{'name': 'launcher', 'targets': []}],
                         [{'name': 'launcher', 'targets': [
                             {'name': 'one', 'kind': ['bin']}, {'name': 'two', 'kind': ['bin']}]}],
                         [{'name': 'launcher', 'targets': [
                             {'name': 'disabled', 'kind': ['bin'], 'test': False}]}]):
            with self.subTest(packages=packages):
                result, calls = self.run_client_packages(packages, [('launcher', 'test')])
                state, detail, _assertion = result[('launcher', 'test')]
                self.assertEqual(state, ledger.UNRUNNABLE)
                self.assertIn('launcher', detail)
                self.assertEqual(len(calls), 1)  # metadata only, never guessed cargo test

    def test_client_bin_ref_cannot_pass_by_selecting_no_test(self):
        package = {'name': 'launcher', 'targets': [{'name': 'launcher', 'kind': ['bin']}]}
        result, _ = self.run_client_packages([package], [('launcher', 'missing')],
                                             summary='test result: ok. 0 passed; 0 failed')
        self.assertEqual(result[('launcher', 'missing')], (ledger.UNRUNNABLE, 'ran no matching test', None))


class LedgerRefContractTests(unittest.TestCase):
    """Every ref in the real ledger resolves: a ref nobody can run is not a regression guard."""

    def test_every_ledger_ref_parses(self):
        from pathlib import Path

        rows = ledger.load_rows(Path(__file__).resolve().parents[2])
        broken = []
        for row in rows:
            for ref in row['regression']:
                try:
                    regressions._parse_ref(ref)
                except ValueError as error:
                    broken.append(f"{row['id']}: {ref}: {error}")
        self.assertEqual(broken, [], "unresolvable ledger refs: " + '; '.join(broken))

    def test_screens_voice_qa_is_a_runnable_profile_with_its_recorded_verdicts(self):
        # The profile and its backend always existed; the resolver tables did not, so all 17
        # harness:screens-voice-qa:* refs in the ledger were unrunnable.
        from pathlib import Path

        self.assertIn('screens-voice-qa', regressions._WINDOWED_PROFILES)
        verdicts = regressions._PROFILE_VERDICTS['screens-voice-qa'][1]
        source = (Path(__file__).parent / 'backends' / 'screens_voice_qa.py').read_text()
        recorded = set(re.findall(r'verdicts\["([a-z0-9_]+)"\]', source))
        self.assertTrue(recorded)
        self.assertEqual(recorded - verdicts, set(), "verdicts the backend records but the resolver rejects")
        for verdict in sorted(recorded):
            regressions._profile_command('screens-voice-qa', verdict)


class LedgerToolTests(unittest.TestCase):
    def git(self, root, *args):
        done = subprocess.run(['git', '-C', str(root), *args], check=True, capture_output=True, text=True, env={**os.environ, **GIT_ENV})
        return done.stdout.strip()

    def scratch(self, area='gameplay', ref='cargo:mc-core:mod::t', with_fix_commit=True, under_wt=False):
        """Tiny repo: base (buggy), fix (fixes engine.rs, adds a test file), ledger (row naming the fix)."""
        directory = tempfile.TemporaryDirectory()
        self.addCleanup(directory.cleanup)
        root = Path(directory.name) / ('wt/repo' if under_wt else 'repo')
        (root / 'src').mkdir(parents=True)
        (root / 'docs/bugs').mkdir(parents=True)
        self.git(root, 'init', '-q')
        (root / 'src/engine.rs').write_text('value = buggy\n')
        (root / 'src/util.rs').write_text('u1\n')
        self.git(root, 'add', '-A')
        self.git(root, 'commit', '-qm', 'base')
        self.base = self.git(root, 'rev-parse', 'HEAD')
        (root / 'src/engine.rs').write_text('value = fixed\n')
        (root / 'tests').mkdir()
        (root / 'tests/new_case.rs').write_text('check\n')
        self.git(root, 'add', '-A')
        self.git(root, 'commit', '-qm', 'fix')
        self.fix = self.git(root, 'rev-parse', 'HEAD')
        extra = f'fix_commit = "{self.fix}"\n' if with_fix_commit else ''
        ledger.write_rows(root, ROW.format(area=area, ref=ref, extra=extra))
        self.git(root, 'add', '-A')
        self.git(root, 'commit', '-qm', 'ledger')
        self.head = self.git(root, 'rev-parse', 'HEAD')
        self.artifacts = Path(directory.name) / 'artifacts'
        self.artifacts.mkdir()
        return root

    def runner(self, red_when_buggy=True):
        seen = []
        def run(ctx, refs, tree, client):
            seen.append(((tree / 'src/engine.rs').read_text(), (tree / 'tests/new_case.rs').exists()))
            buggy = 'buggy' in (tree / 'src/engine.rs').read_text()
            state = ledger.RED if buggy and red_when_buggy else ledger.GREEN
            # A red names its assertion like a real runner does; a bare FAIL on a cargo ref is class (c).
            assertion = {'file': 'crates/mc-core/src/tests.rs', 'line': 1, 'error': 'panic', 'class': 'assertion'}
            return {ref: ({'state': state, 'detail': '', 'assertion': assertion} if state == ledger.RED
                          else {'state': state, 'detail': ''}) for ref in refs}
        run.seen = seen
        return run

    def promote(self, root, runner, **kwargs):
        return ledger.promote('BUG', root=root, ctx=profiles.ProfileContext(self.artifacts), runner=runner,
                              **{'test_lister': no_tests, **kwargs})

    def hold_sets(self, root, *indexes):
        """Hold the given promotion sets from this process (a separate open file description, so the
        flock really excludes the pool's own fds) and release them at test end."""
        held = {}
        for index in indexes:
            fd = ledger._open_set_lock(root.parent, index)
            fcntl.flock(fd, fcntl.LOCK_EX)
            held[index] = fd
        def release():
            for fd in held.values():
                fcntl.flock(fd, fcntl.LOCK_UN)
                os.close(fd)
        self.addCleanup(release)
        return held

    def test_missing_fix_commit_is_refused(self):
        root = self.scratch(with_fix_commit=False)
        runner = self.runner()
        with self.assertRaisesRegex(ledger.Refused, 'no fix_commit'):
            self.promote(root, runner)
        self.assertEqual(runner.seen, [])

    def test_the_guard_lists_the_candidate_and_the_candidate_without_the_whole_fix(self):
        """D131 P1-1: measured on the tree being promoted (untracked file included) and on that tree with
        the fix reversed, test hunks too; the variant whose fix also deletes a test is refused before any
        control runs (its negative control)."""
        for drop in (False, True):
            directory = tempfile.TemporaryDirectory()
            self.addCleanup(directory.cleanup)
            root = Path(directory.name) / 'repo'
            src = root / 'crates/demo/src'
            src.mkdir(parents=True)
            (root / 'docs/bugs').mkdir(parents=True)
            self.git(root, 'init', '-q')
            (root / 'crates/demo/Cargo.toml').write_text('[package]\nname = "demo"\n')
            (src / 'lib.rs').write_text('value = buggy\n')
            (src / 'old_tests.rs').write_text('fn kept() {}\nfn dropped() {}\n')
            self.git(root, 'add', '-A')
            self.git(root, 'commit', '-qm', 'base')
            (src / 'lib.rs').write_text('value = fixed\n')
            (src / 'new_tests.rs').write_text('fn added() {}\n')
            if drop:
                (src / 'old_tests.rs').write_text('fn kept() {}\n')
            self.git(root, 'add', '-A')
            self.git(root, 'commit', '-qm', 'fix')
            fix = self.git(root, 'rev-parse', 'HEAD')
            ledger.write_rows(root, ROW.format(area='gameplay', ref='cargo:demo:t', extra=f'fix_commit = "{fix}"\n'))
            self.git(root, 'add', '-A')
            self.git(root, 'commit', '-qm', 'ledger')
            (src / 'extra.rs').write_text('untracked, part of the candidate\n')
            self.artifacts = Path(directory.name) / 'artifacts'
            self.artifacts.mkdir()
            seen, ran = [], []

            def lister(tree, packages):
                here = tree / 'crates/demo/src'
                seen.append(((here / 'lib.rs').read_text(), (here / 'new_tests.rs').exists(),
                             (here / 'extra.rs').exists(), packages))
                return {f'demo::{line[3:].split("(")[0]}': False for path in sorted(here.glob('*_tests.rs'))
                        for line in path.read_text().splitlines()}

            def runner(ctx, refs, tree, client):
                ran.append(tree)
                buggy = 'buggy' in (tree / 'crates/demo/src/lib.rs').read_text()
                assertion = {'file': 'crates/demo/src/lib.rs', 'line': 1, 'error': 'panic', 'class': 'assertion'}
                return {ref: ({'state': ledger.RED, 'detail': '', 'assertion': assertion} if buggy
                              else {'state': ledger.GREEN, 'detail': ''}) for ref in refs}

            if drop:
                with self.assertRaisesRegex(ledger.Refused, r"drops 1 test.*demo::dropped"):
                    self.promote(root, runner, test_lister=lister, dry_run=True)
                self.assertEqual(ran, [])
            else:
                receipt = self.promote(root, runner, test_lister=lister, dry_run=True)
                self.assertEqual(receipt['test_guard']['tests']['added'], ['demo::added'])
            self.assertEqual(seen, [('value = fixed\n', True, True, ['demo']), ('value = buggy\n', False, True, ['demo'])])

    def test_client_row_needs_a_real_client_receipt_of_the_tree_being_promoted(self):
        root = self.scratch(area='client', ref='harness:entities:native-v2-craft-drag')
        runner = self.runner()
        with self.assertRaisesRegex(ledger.Refused, 'real-client receipt'):
            self.promote(root, runner)
        def receipt(tree, status='passed'):
            path = root / '.analysis/validation/20261107T000000-x/result.json'
            path.parent.mkdir(parents=True, exist_ok=True)
            body = {'status': status, 'profile': 'entities', 'ended_at': '2999-01-01T00:00:00+00:00',
                    'details': {'named_scenario': {'id': 'native-v2-craft-drag'}, 'server_binary_sha256': 'abc'}}
            if tree is not None:
                body['tree'] = tree
            path.write_text(json.dumps(body))
            return path
        now = ledger.tree_fingerprint(root)
        with self.assertRaisesRegex(ledger.Refused, 'not a passed result.json'):
            self.promote(root, runner, client_receipt=receipt(now, status='failed'))
        # A receipt without the fingerprint the harness records at run start proves nothing, whatever
        # the tree that now holds the file or its timestamp say.
        with self.assertRaisesRegex(ledger.Refused, 'records no tree fingerprint'):
            self.promote(root, runner, client_receipt=receipt(None))
        with self.assertRaisesRegex(ledger.Refused, 'records no tree fingerprint'):
            self.promote(root, runner, client_receipt=receipt({'head': self.head, 'dirty': False}))
        # A run on another revision (before the fix, or before later commits) is not the candidate.
        for other in (self.base, self.fix):
            with self.assertRaisesRegex(ledger.Refused, 'not at the tree being promoted'):
                self.promote(root, runner, client_receipt=receipt({**now, 'head': other}))
        # Nor is a run with other uncommitted changes.
        with self.assertRaisesRegex(ledger.Refused, 'different uncommitted changes'):
            self.promote(root, runner, client_receipt=receipt({**now, 'sha256': '0' * 64}))
        def register(tree):
            registry = root / '.analysis/ledger-builds'
            registry.mkdir(parents=True, exist_ok=True)
            (registry / 'abc.json').write_text(json.dumps({'sha256': 'abc', 'tree': {'head': tree['head'], 'sha256': tree['sha256']}}))
        # The scenarios run whatever KRASNOKAMEN_SERVER_BINARY names: a binary the tooling did not build from
        # the candidate (pinned or foreign), or built from an older HEAD, proves nothing about this source.
        with self.assertRaisesRegex(ledger.Refused, 'names no server binary built from the candidate'):
            self.promote(root, runner, client_receipt=receipt(now))
        register({**now, 'head': self.base})
        with self.assertRaisesRegex(ledger.Refused, 'built from a different tree'):
            self.promote(root, runner, client_receipt=receipt(now))
        register({**now, 'sha256': '1' * 64})
        with self.assertRaisesRegex(ledger.Refused, 'built from a different tree'):
            self.promote(root, runner, client_receipt=receipt(now))
        self.assertEqual(runner.seen, [])
        register(now)
        candidate_receipt = receipt(now)
        body = json.loads(candidate_receipt.read_text())
        body['client_binary'] = {'sha256': 'same-client'}
        candidate_receipt.write_text(json.dumps(body))
        control_receipt = root / '.analysis/validation/control/result.json'
        control_receipt.parent.mkdir(parents=True, exist_ok=True)
        control_receipt.write_text(json.dumps({'client_binary': {'sha256': 'same-client'}}))
        def controlled(ctx, refs, tree, client):
            results = runner(ctx, refs, tree, client)
            for entry in results.values():
                if entry['state'] == ledger.RED:
                    entry['receipt'] = str(control_receipt)
            return results
        promoted = self.promote(root, controlled, client_receipt=candidate_receipt, dry_run=True)
        # The exact-tree candidate receipt is the restore even though this ref carried the red control.
        self.assertEqual(len(runner.seen), 1)
        self.assertEqual(promoted['restored'], {})
        self.assertEqual(promoted['client_receipt']['covers'], ['harness:entities:native-v2-craft-drag'])
        body['client_binary']['sha256'] = 'different-client'
        candidate_receipt.write_text(json.dumps(body))
        with self.assertRaisesRegex(ledger.Refused, 'different client binaries'):
            self.promote(root, controlled, client_receipt=candidate_receipt, dry_run=True)
        body['client'] = 'native'
        body['client_binary'] = {}
        candidate_receipt.write_text(json.dumps(body))
        with self.assertRaisesRegex(ledger.Refused, 'missing native client_binary.sha256'):
            self.promote(root, controlled, client_receipt=candidate_receipt, dry_run=True)
        # Java receipts intentionally have no native hash; do not manufacture one for them.
        body['client'] = 'java'
        body['client_binary'] = None
        candidate_receipt.write_text(json.dumps(body))
        control_receipt.write_text(json.dumps({'client': 'java', 'client_binary': None}))
        ledger._require_same_client_binary(
            'JAVA', {'harness:java-matrix:all': {'receipt': str(control_receipt)}},
            {'harness:java-matrix:all': {'receipt': str(candidate_receipt)}})
        body['profile'] = 'java-matrix'
        candidate_receipt.write_text(json.dumps(body))
        with self.assertRaisesRegex(ledger.Refused, 'does not pass any'):
            self.promote(root, controlled, client_receipt=candidate_receipt, dry_run=True)

    def test_reused_candidate_receipt_requires_native_client_identity(self):
        root = self.scratch(area='client', ref='harness:entities:native-v2-craft-drag')
        now = ledger.tree_fingerprint(root)
        registry = root / '.analysis/ledger-builds'
        registry.mkdir(parents=True, exist_ok=True)
        (registry / 'abc.json').write_text(json.dumps({'sha256': 'abc', 'tree': {
            'head': now['head'], 'sha256': now['sha256']}}))
        candidate_receipt = root / '.analysis/validation/candidate/result.json'
        candidate_receipt.parent.mkdir(parents=True, exist_ok=True)
        candidate_receipt.write_text(json.dumps({
            'status': 'passed', 'profile': 'entities', 'client': 'native', 'client_binary': {}, 'tree': now,
            'details': {'named_scenario': {'id': 'native-v2-craft-drag'}, 'server_binary_sha256': 'abc'}}))
        control_receipt = root / '.analysis/validation/control/result.json'
        control_receipt.parent.mkdir(parents=True, exist_ok=True)
        control_receipt.write_text(json.dumps({
            'client': 'native', 'client_binary': {'sha256': 'control-client'}}))
        runner = self.runner()
        def controlled(ctx, refs, tree, client):
            results = runner(ctx, refs, tree, client)
            for entry in results.values():
                if entry['state'] == ledger.RED:
                    entry['receipt'] = str(control_receipt)
            return results
        with self.assertRaisesRegex(ledger.Refused, 'missing native client_binary.sha256'):
            self.promote(root, controlled, client_receipt=candidate_receipt, dry_run=True)

    def test_multiple_candidate_receipts_cover_their_own_graphical_refs(self):
        refs = ['harness:entities:native-v2-craft-drag', 'harness:entities:native-v2-summon-nbt']
        root = self.scratch(area='client', ref=refs[0])
        text = ledger.document(root)
        text = re.sub(r'^regression = .*$', 'regression = ' + json.dumps(refs), text, count=1, flags=re.M)
        ledger.write_rows(root, text)
        self.git(root, 'commit', '-qam', 'two graphical refs')
        now = ledger.tree_fingerprint(root)
        registry = root / '.analysis/ledger-builds'
        registry.mkdir(parents=True, exist_ok=True)
        (registry / 'abc.json').write_text(json.dumps({'sha256': 'abc', 'tree': {
            'head': now['head'], 'sha256': now['sha256']}}))
        receipts = []
        for index, ref in enumerate(refs):
            path = root / f'.analysis/validation/receipt-{index}/result.json'
            path.parent.mkdir(parents=True, exist_ok=True)
            path.write_text(json.dumps({'status': 'passed', 'profile': 'entities', 'tree': now,
                                        'details': {'named_scenario': {'id': ref.rsplit(':', 1)[1]},
                                                    'server_binary_sha256': 'abc'}}))
            receipts.append(path)
        original_second = receipts[1].read_text()
        foreign = json.loads(original_second)
        foreign['tree']['head'] = self.base
        receipts[1].write_text(json.dumps(foreign))
        with self.assertRaisesRegex(ledger.Refused, 'not at the tree being promoted'):
            self.promote(root, self.runner(), client_receipt=receipts, dry_run=True)
        receipts[1].write_text(original_second)
        runner = self.runner()
        promoted = self.promote(root, runner, client_receipt=receipts, dry_run=True)
        self.assertEqual(len(runner.seen), 1)  # only the reversed control; both restores are already proven
        self.assertEqual(promoted['restored'], {})
        self.assertEqual(promoted['client_receipt']['covers'], refs)
        self.assertEqual([entry['path'] for entry in promoted['client_receipt']['receipts']],
                         [str(path.resolve()) for path in receipts])

    def client_repo(self):
        """A second repository beside the server one: the client the `client:<sha>` fix lives in."""
        directory = tempfile.TemporaryDirectory()
        self.addCleanup(directory.cleanup)
        root = Path(directory.name) / 'solaris-client'
        root.mkdir(parents=True)
        self.git(root, 'init', '-q')
        (root / 'Client.java').write_text('v1\n')
        self.git(root, 'add', '-A')
        self.git(root, 'commit', '-qm', 'client base')
        self.client_base = self.git(root, 'rev-parse', 'HEAD')
        (root / 'Client.java').write_text('v2\n')
        self.git(root, 'commit', '-qam', 'client fix')
        self.client_fix = self.git(root, 'rev-parse', 'HEAD')
        self.client_root = patch.dict(os.environ, {'KRASNOKAMEN_CLIENT_ROOT': str(root)})
        self.client_root.start()
        self.addCleanup(self.client_root.stop)
        return root

    def client_row(self, client_sha=None, ref='harness:entities:native-v2-craft-drag', extra=None,
                   refs=None, replace_assertions=None):
        root = self.scratch(area='client', ref=ref)
        fix = f'client:{client_sha}' if client_sha else ''
        text = ledger.document(root).replace(
            f'fix_commit = "{self.fix}"', f'fix_commit = "{fix}"')
        if ref == 'harness:entities:native-v2-craft-drag':
            text += '\nproving_assertions = { "harness:entities:native-v2-craft-drag" = "initial_drag_keeps_server_cursor" }\n'
        if replace_assertions is not None:
            import re as _re
            inline = '{ ' + ', '.join(f'"{k}" = "{v}"' for k, v in replace_assertions.items()) + ' }'
            text = _re.sub(r'^proving_assertions = .*$', 'proving_assertions = ' + inline, text, count=1, flags=_re.M)
        if refs is not None:
            import re as _re
            text = _re.sub(r'^regression = .*$', 'regression = ' + json.dumps(refs), text, count=1, flags=_re.M)
        if extra:
            text += '\n' + extra + '\n'
        ledger.write_rows(root, text)
        self.git(root, 'commit', '-qam', 'client row')
        return root

    def client_receipt(self, root, client_head, *, verdict=True, status=None, register=True, server_tree=None,
                       pin_binary_sha='d' * 64, pin_head=None, dirty=False, manifest=True,
                       assertions=None, client_binary=True, pin_override=None,
                       profile='entities', scenario='native-v2-craft-drag'):
        """A real-client result.json: its client binary bound to its own pin manifest with `client_head`."""
        tree = server_tree or ledger.tree_fingerprint(root)
        stamp = abs(hash((client_head, verdict, status, dirty, pin_binary_sha, profile, scenario)))
        pin_dir = root.parent / f'pin-{stamp}'
        path = root / f'.analysis/validation/{stamp}-x/result.json'
        path.parent.mkdir(parents=True, exist_ok=True)
        details = {'named_scenario': {'id': scenario},
                   'verdicts': {scenario: verdict}, 'server_binary_sha256': 'abc'}
        if assertions is not None:
            details['scenario'] = {'scenario': {'id': scenario, 'assertions': assertions}}
        body = {'status': status or ('passed' if verdict else 'failed'), 'profile': profile,
                'ended_at': '2999-01-01T00:00:00+00:00', 'details': details, 'tree': tree}
        if client_binary:
            body['client_binary'] = {'path': str(pin_dir / 'solaris-client'), 'sha256': pin_binary_sha,
                                     'manifest_path': str(pin_dir / 'manifest.json'),
                                     'head': pin_head or client_head, 'dirty': dirty}
        path.write_text(json.dumps(body))
        if manifest:
            pin = pin_override or {'repo': 'client', 'kind': 'client', 'head': client_head, 'dirty': dirty,
                                   'diff_sha256': 'e' * 64, 'binary': str(pin_dir / 'solaris-client'),
                                   'binary_sha256': pin_binary_sha}
            pin_dir.mkdir(exist_ok=True)
            (pin_dir / 'manifest.json').write_text(json.dumps(pin))
        if register:
            registry = root / '.analysis/ledger-builds'
            registry.mkdir(parents=True, exist_ok=True)
            (registry / 'abc.json').write_text(json.dumps(
                {'sha256': 'abc', 'tree': {'head': tree['head'], 'sha256': tree['sha256']}}))
        return path

    def test_a_python_test_ref_is_a_registered_check(self):
        # A tools/** fix has no cargo check: its own unittest is the guard, and promote has to run it.
        ref = 'python:tools.harness.test_plan:InnovationTests.test_new_workspace_dependency_is_innovation'
        self.assertEqual(regressions._parse_ref(ref),
                         ('python', 'tools.harness.test_plan', 'InnovationTests.test_new_workspace_dependency_is_innovation'))
        with self.assertRaises(ValueError):
            regressions._parse_ref('python:tools.harness.test_plan')          # no test named
        with self.assertRaises(ValueError):
            regressions._parse_ref('python:../etc:passwd.test')               # not a module

    def test_a_failing_python_ref_goes_red_and_a_missing_one_is_unrunnable(self):
        root = self.scratch(ref='python:tools.harness.test_plan:InnovationTests.test_new_workspace_dependency_is_innovation')
        # The scratch repo has no tools/ tree, so the ref cannot run there: unrunnable, never green.
        ctx = profiles.ProfileContext(self.artifacts)
        out = ledger.run_refs(ctx, ['python:tools.harness.test_plan:InnovationTests.test_new_workspace_dependency_is_innovation'], root, False)
        state = out['python:tools.harness.test_plan:InnovationTests.test_new_workspace_dependency_is_innovation']['state']
        self.assertIn(state, (ledger.UNRUNNABLE, ledger.RED))

    def test_python_ref_never_imports_from_inherited_pythonpath(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            candidate, foreign = root / 'candidate', root / 'foreign'
            candidate.mkdir()
            foreign_package = foreign / 'oracleproof'
            foreign_package.mkdir(parents=True)
            (foreign_package / '__init__.py').write_text('')
            (foreign_package / 'test_guard.py').write_text(
                'import unittest\nclass Guard(unittest.TestCase):\n'
                '    def test_value(self):\n        self.assertTrue(True)\n')
            ref = 'python:oracleproof.test_guard:Guard.test_value'
            artifacts = root / 'artifacts'
            artifacts.mkdir()
            ctx = profiles.ProfileContext(artifacts)
            with patch.dict(os.environ, {'PYTHONPATH': str(foreign)}):
                missing = ledger.run_refs(ctx, [ref], candidate, False)
                self.assertEqual(missing[ref]['state'], ledger.UNRUNNABLE)
                package = candidate / 'oracleproof'
                package.mkdir()
                (package / '__init__.py').write_text('')
                (package / 'value.py').write_text('SOURCE = "candidate"\n')
                test_file = package / 'test_guard.py'
                test_file.write_text(
                    'import unittest\nfrom .value import SOURCE\n'
                    'class Guard(unittest.TestCase):\n'
                    '    def test_value(self):\n        self.assertEqual(SOURCE, "foreign")\n')
                red = ledger.run_refs(ctx, [ref], candidate, False)
                self.assertEqual(red[ref]['state'], ledger.RED)
                test_file.write_text(test_file.read_text().replace('"foreign"', '"candidate"'))
                green = ledger.run_refs(ctx, [ref], candidate, False)
                self.assertEqual(green[ref]['state'], ledger.GREEN)

    def test_client_fix_rejects_unrelated_assertion_and_accepts_proving_assertion(self):
        self.client_repo()
        root = self.client_row(client_sha=self.client_fix[:12])
        wrong = self.client_receipt(root, self.client_base, verdict=False,
                                    assertions={'native-v2-ledger-painting': False})
        restore = self.client_receipt(root, self.client_fix, verdict=True)
        with self.assertRaisesRegex(ledger.Refused, 'not red on any of the row'):
            self.promote(root, self.runner(), client_control_receipt=wrong, client_receipt=restore, dry_run=True)
        control = self.client_receipt(root, self.client_base, verdict=False,
                                      assertions={'initial_drag_keeps_server_cursor': False})
        restore = self.client_receipt(root, self.client_fix, verdict=True)
        receipt = self.promote(root, self.runner(), client_control_receipt=control,
                              client_receipt=restore, dry_run=True)
        self.assertTrue(receipt['client_fix'])
        self.assertEqual(receipt['control_tree'], 'client')
        self.assertEqual(receipt['negative_control']['client_head'], self.client_base)
        self.assertEqual(receipt['restored']['client_head'], self.client_fix)
        self.assertIn('harness:entities:native-v2-craft-drag', receipt['negative_control']['red'])
        # The runner is never invoked: receipts are the evidence for a client fix.
        self.assertEqual(self.runner().seen, [])
        self.promote(root, self.runner(), client_control_receipt=control, client_receipt=restore)
        self.assertIn('status = "fixed"', ledger.document(root))

    def test_client_control_is_candidate_with_only_fix_reversed(self):
        client = self.client_repo()
        root = self.client_row(client_sha=self.client_fix[:12])
        (client / 'later.txt').write_text('later change\n')
        self.git(client, 'add', 'later.txt')
        self.git(client, 'commit', '-qm', 'later candidate')
        candidate = self.git(client, 'rev-parse', 'HEAD')
        self.git(client, 'revert', '--no-edit', self.client_fix)
        exact_control = self.git(client, 'rev-parse', 'HEAD')
        restore = self.client_receipt(root, candidate)
        def promote_with(control_head):
            control = self.client_receipt(root, control_head, verdict=False,
                                          assertions={'initial_drag_keeps_server_cursor': False})
            return self.promote(root, self.runner(), client_control_receipt=control,
                                client_receipt=restore, dry_run=True)
        receipt = promote_with(exact_control)
        self.assertEqual(receipt['negative_control']['client_head'], exact_control)
        self.assertTrue(receipt['client_control_delta']['fix_patch_id'])
        with self.assertRaisesRegex(ledger.Refused, 'extra paths: later.txt'):
            promote_with(self.client_base)
        (client / 'unrelated.txt').write_text('unrelated\n')
        self.git(client, 'add', 'unrelated.txt')
        self.git(client, 'commit', '-qm', 'unrelated control change')
        unrelated = self.git(client, 'rev-parse', 'HEAD')
        with self.assertRaisesRegex(ledger.Refused, 'extra paths: unrelated.txt'):
            promote_with(unrelated)

    def test_client_control_that_stays_green_is_refused(self):
        self.client_repo()
        root = self.client_row(client_sha=self.client_fix[:12])
        with self.assertRaisesRegex(ledger.Refused, 'not red on any of the row'):
            self.promote(root, self.runner(), client_control_receipt=self.client_receipt(root, self.client_base),
                         client_receipt=self.client_receipt(root, self.client_fix), dry_run=True)

    def test_a_client_row_cannot_shrink_its_proving_refs_to_a_cargo_ref(self):
        """R4 client half: the pair path refuses a `proving_refs` that drops the real-client ref.

        Deleting the `_check_proving_choice` call from `_promote_client_fix` turns this test red: the
        promotion would then succeed on a control that only ever proved a cargo ref."""
        self.client_repo()
        root = self.client_row(client_sha=self.client_fix[:12],
                               refs=['cargo:mc-core:t::flip', 'harness:entities:native-v2-craft-drag'],
                               extra='proving_refs = ["cargo:mc-core:t::flip"]')
        with self.assertRaisesRegex(ledger.Refused, 'keeps no real-client ref'):
            self.promote(root, self.runner(),
                         client_control_receipt=self.client_receipt(root, self.client_base, verdict=False,
                                                                    assertions={'initial_drag_keeps_server_cursor': False}),
                         client_receipt=self.client_receipt(root, self.client_fix), dry_run=True)

    def test_a_client_row_may_exclude_a_green_graphical_ref(self):
        """R3 client half: with two real-client refs, an excluded one is legal only while it is GREEN on
        the control and another real-client ref stays proving (REVIEW-wave2-14 N1)."""
        self.client_repo()
        drag = 'harness:entities:native-v2-craft-drag'
        scene = 'harness:scene-shot:command-selector-permission'
        root = self.client_row(client_sha=self.client_fix[:12])
        row = {'id': 'BUG', 'area': 'client', 'repro': 'client', 'regression': [drag, scene],
               'proving_refs': [scene],
               'proving_assertions': {drag: 'initial_drag_keeps_server_cursor',
                                      scene: 'op-permission'}}
        chosen = ledger._check_proving_choice('BUG', row, {drag: {'state': ledger.GREEN},
                                                           scene: {'state': ledger.RED}},
                                              control_refs=[drag, scene])
        self.assertEqual(chosen, {scene})
        with self.assertRaisesRegex(ledger.Refused, 'excluded ref must be green'):
            ledger._check_proving_choice('BUG', row, {drag: {'state': ledger.RED},
                                                      scene: {'state': ledger.RED}},
                                         control_refs=[drag, scene])
        del root

    def test_a_two_profile_control_receipt_cannot_prove_both_refs(self):
        """A receipt is bound to its profile; an entities run cannot prove settlement-map dashboard green."""
        self.client_repo()
        drag = 'harness:entities:native-v2-craft-drag'
        dash = 'harness:settlement-map-qa:dashboard'
        root = self.client_row(client_sha=self.client_fix[:12], refs=[drag, dash],
                               extra='proving_refs = ["' + drag + '"]',
                               replace_assertions={drag: 'initial_drag_keeps_server_cursor'})
        control = self.client_receipt(root, self.client_base, verdict=False,
                                      assertions={'initial_drag_keeps_server_cursor': False})
        body = json.loads(control.read_text())
        body['details'].setdefault('verdicts', {})['dashboard'] = True
        control.write_text(json.dumps(body))
        with self.assertRaisesRegex(ledger.Refused, 'excluded ref must be green'):
            self.promote(root, self.runner(), client_control_receipt=control,
                         client_receipt=self.client_receipt(root, self.client_fix), dry_run=True)

    def test_multiple_client_receipt_pairs_cover_all_proving_refs_with_one_delta(self):
        client = self.client_repo()
        drag = 'harness:entities:native-v2-craft-drag'
        dash = 'harness:settlement-map-qa:dashboard'
        root = self.client_row(client_sha=self.client_fix[:12], refs=[drag, dash],
                               replace_assertions={drag: 'initial_drag_keeps_server_cursor'})
        controls = [
            self.client_receipt(root, self.client_base, verdict=False,
                                assertions={'initial_drag_keeps_server_cursor': False}),
            self.client_receipt(root, self.client_base, verdict=False,
                                profile='settlement-map-qa', scenario='dashboard'),
        ]
        restores = [
            self.client_receipt(root, self.client_fix),
            self.client_receipt(root, self.client_fix,
                                profile='settlement-map-qa', scenario='dashboard'),
        ]
        runner = self.runner()
        receipt = self.promote(root, runner, client_control_receipt=controls,
                               client_receipt=restores, dry_run=True)
        self.assertEqual(set(receipt['negative_control']['red']), {drag, dash})
        self.assertEqual(set(receipt['restored']['green']), {drag, dash})
        self.assertEqual(receipt['negative_control']['client_head'], self.client_base)
        self.assertEqual(receipt['restored']['client_head'], self.client_fix)
        self.assertEqual(len(receipt['negative_control']['receipts']), 2)
        self.assertEqual(len(receipt['restored']['receipts']), 2)
        self.assertEqual(runner.seen, [])
        with self.assertRaisesRegex(ledger.Refused, 'restore is not green on every proving'):
            self.promote(root, self.runner(), client_control_receipt=controls,
                         client_receipt=restores[:1], dry_run=True)
        wrong_head = self.client_receipt(root, self.client_fix, verdict=False,
                                         profile='settlement-map-qa', scenario='dashboard')
        with self.assertRaisesRegex(ledger.Refused, 'pre-fix control receipts must run one client head'):
            self.promote(root, self.runner(), client_control_receipt=[controls[0], wrong_head],
                         client_receipt=restores, dry_run=True)
        (client / 'later.txt').write_text('later candidate change\n')
        self.git(client, 'add', 'later.txt')
        self.git(client, 'commit', '-qm', 'later fixed candidate')
        later = self.git(client, 'rev-parse', 'HEAD')
        later_restore = self.client_receipt(root, later, profile='settlement-map-qa', scenario='dashboard')
        with self.assertRaisesRegex(ledger.Refused, 'fixed restore receipts must run one client head'):
            self.promote(root, self.runner(), client_control_receipt=controls,
                         client_receipt=[restores[0], later_restore], dry_run=True)

    def test_client_pair_accepts_green_only_control_for_nonproving_ref(self):
        self.client_repo()
        drag = 'harness:entities:native-v2-craft-drag'
        dash = 'harness:settlement-map-qa:dashboard'
        root = self.client_row(client_sha=self.client_fix[:12], refs=[drag, dash],
                               extra='proving_refs = ["' + drag + '"]',
                               replace_assertions={drag: 'initial_drag_keeps_server_cursor'})
        controls = [
            self.client_receipt(root, self.client_base, verdict=False,
                                assertions={'initial_drag_keeps_server_cursor': False}),
            self.client_receipt(root, self.client_base, verdict=True,
                                profile='settlement-map-qa', scenario='dashboard'),
        ]
        runner = self.runner()
        receipt = self.promote(root, runner, client_control_receipt=controls,
                               client_receipt=self.client_receipt(root, self.client_fix), dry_run=True)
        self.assertEqual(receipt['negative_control']['states'][dash], ledger.GREEN)
        self.assertEqual(receipt['restored']['green'], [drag])
        self.assertEqual(receipt['candidate_refs'][dash]['state'], ledger.GREEN)
        self.assertEqual(len(runner.seen), 1)

    def test_a_pair_that_names_a_cargo_ref_as_proving_is_refused(self):
        """N1(2): the pair can only prove what its receipt observes (N1: `cannot observe`)."""
        self.client_repo()
        drag = 'harness:entities:native-v2-craft-drag'
        root = self.client_row(client_sha=self.client_fix[:12], refs=['cargo:mc-core:t::flip', drag],
                               extra='proving_refs = ["cargo:mc-core:t::flip", "' + drag + '"]',
                               replace_assertions={drag: 'initial_drag_keeps_server_cursor'})
        control = self.client_receipt(root, self.client_base, verdict=False,
                                      assertions={'initial_drag_keeps_server_cursor': False})
        with self.assertRaisesRegex(ledger.Refused, 'cannot observe|cannot be observed'):
            self.promote(root, self.runner(), client_control_receipt=control,
                         client_receipt=self.client_receipt(root, self.client_fix), dry_run=True)

    def test_client_control_that_already_has_the_fix_is_refused(self):
        self.client_repo()
        root = self.client_row(client_sha=self.client_fix[:12])
        with self.assertRaisesRegex(ledger.Refused, 'more than the fix non-test hunks'):
            self.promote(root, self.runner(),
                         client_control_receipt=self.client_receipt(root, self.client_fix, verdict=False, assertions={'initial_drag_keeps_server_cursor': False}),
                         client_receipt=self.client_receipt(root, self.client_fix), dry_run=True)

    def test_client_restore_on_the_pre_fix_client_is_refused(self):
        self.client_repo()
        root = self.client_row(client_sha=self.client_fix[:12])
        with self.assertRaisesRegex(ledger.Refused, 'does not contain the fix'):
            self.promote(root, self.runner(),
                         client_control_receipt=self.client_receipt(root, self.client_base, verdict=False, assertions={'initial_drag_keeps_server_cursor': False}),
                         client_receipt=self.client_receipt(root, self.client_base), dry_run=True)

    def test_unknown_client_commit_is_refused(self):
        self.client_repo()
        root = self.client_row(client_sha='0' * 12)
        with self.assertRaisesRegex(ledger.Refused, 'not a commit of the client repository'):
            self.promote(root, self.runner(), dry_run=True)

    def test_receipt_without_a_client_binary_is_refused(self):
        self.client_repo()
        root = self.client_row(client_sha=self.client_fix[:12])
        control = self.client_receipt(root, self.client_base, verdict=False,
                                      assertions={'initial_drag_keeps_server_cursor': False})
        body = json.loads(control.read_text())
        body.pop('client_binary')
        control.write_text(json.dumps(body))
        with self.assertRaisesRegex(ledger.Refused, 'records no client binary'):
            self.promote(root, self.runner(), client_control_receipt=control,
                         client_receipt=self.client_receipt(root, self.client_fix), dry_run=True)

    def test_receipt_without_a_pin_manifest_is_refused(self):
        self.client_repo()
        root = self.client_row(client_sha=self.client_fix[:12])
        control = self.client_receipt(root, self.client_base, verdict=False, manifest=False,
                                      assertions={'initial_drag_keeps_server_cursor': False})
        with self.assertRaisesRegex(ledger.Refused, r'records no client pin manifest|pin manifest .* unreadable'):
            self.promote(root, self.runner(), client_control_receipt=control,
                         client_receipt=self.client_receipt(root, self.client_fix), dry_run=True)

    def test_client_binary_that_the_pin_does_not_describe_is_refused(self):
        self.client_repo()
        root = self.client_row(client_sha=self.client_fix[:12])
        # The receipt ran one binary; its pin manifest describes another (a stale or hand-edited pin).
        control = self.client_receipt(root, self.client_base, verdict=False, pin_binary_sha='a' * 64,
                                      assertions={'initial_drag_keeps_server_cursor': False},
                                      pin_override={'repo': 'client', 'kind': 'client', 'head': self.client_base,
                                                    'dirty': False, 'binary_sha256': 'b' * 64})
        with self.assertRaisesRegex(ledger.Refused, 'does not describe the client that ran'):
            self.promote(root, self.runner(), client_control_receipt=control,
                         client_receipt=self.client_receipt(root, self.client_fix), dry_run=True)

    def test_dirty_client_pin_is_refused(self):
        self.client_repo()
        root = self.client_row(client_sha=self.client_fix[:12])
        control = self.client_receipt(root, self.client_base, verdict=False, dirty=True,
                                      assertions={'initial_drag_keeps_server_cursor': False})
        with self.assertRaisesRegex(ledger.Refused, 'is dirty'):
            self.promote(root, self.runner(), client_control_receipt=control,
                         client_receipt=self.client_receipt(root, self.client_fix), dry_run=True)

    def test_a_timed_out_control_is_not_a_red_observation(self):
        self.client_repo()
        root = self.client_row(client_sha=self.client_fix[:12])
        # status=timeout never observed the bug: only a failed run with a failed assertion is red.
        control = self.client_receipt(root, self.client_base, status='timeout',
                                      assertions={'native-v2-ledger-painting': False})
        with self.assertRaisesRegex(ledger.Refused, 'not red on any of the row'):
            self.promote(root, self.runner(), client_control_receipt=control,
                         client_receipt=self.client_receipt(root, self.client_fix), dry_run=True)

    def test_a_failed_run_without_a_failed_assertion_is_not_red(self):
        self.client_repo()
        root = self.client_row(client_sha=self.client_fix[:12])
        control = self.client_receipt(root, self.client_base, verdict=False,
                                      assertions={'native-v2-ledger-painting': True})
        with self.assertRaisesRegex(ledger.Refused, 'not red on any of the row'):
            self.promote(root, self.runner(), client_control_receipt=control,
                         client_receipt=self.client_receipt(root, self.client_fix), dry_run=True)

    def test_client_fix_commit_needs_both_receipts_and_a_graphical_ref(self):
        self.client_repo()
        root = self.client_row(client_sha=self.client_fix[:12])
        with self.assertRaisesRegex(ledger.Refused, 'needs the negative control'):
            self.promote(root, self.runner(), client_receipt=self.client_receipt(root, self.client_fix), dry_run=True)
        with self.assertRaisesRegex(ledger.Refused, 'needs the restore'):
            self.promote(root, self.runner(),
                         client_control_receipt=self.client_receipt(root, self.client_base, verdict=False, assertions={'native-v2-ledger-painting': False}), dry_run=True)
        plain = self.client_row(client_sha=self.client_fix[:12], ref='cargo:mc-core:mod::t')
        with self.assertRaisesRegex(ledger.Refused, 'real-client harness ref'):
            self.promote(plain, self.runner(), client_control_receipt=self.client_receipt(root, self.client_base, verdict=False, assertions={'native-v2-ledger-painting': False}),
                         client_receipt=self.client_receipt(root, self.client_fix), dry_run=True)

    def test_client_control_supplied_to_a_server_fix_commit_is_refused(self):
        root = self.scratch(area='client', ref='harness:entities:native-v2-craft-drag')
        with self.assertRaisesRegex(ledger.Refused, 'only for a fix_commit of the form client'):
            self.promote(root, self.runner(), client_control_receipt=Path('/nonexistent.json'), dry_run=True)

    def test_a_later_regression_on_head_refuses_promotion(self):
        root = self.scratch()
        (root / 'src/engine.rs').write_text('value = buggy again\n')
        self.git(root, 'commit', '-qam', 'regress')
        # The regression rewrites the fix's own line, so the fix no longer reverses on the tree being
        # promoted: refused before any control (no historical fix_commit stands in, D131 P1-1).
        with self.assertRaisesRegex(ledger.Refused, 'fix no longer reverses on the candidate'):
            self.promote(root, self.runner())
        self.assertEqual(self.git(root, 'worktree', 'list').count('\n'), 0)

    def test_a_fix_whose_hunks_do_not_apply_at_head_is_refused(self):
        """D131 P1-1: no control or guard at the historical fix_commit; re-record the fix as a patch."""
        root = self.scratch()
        (root / 'src/engine.rs').write_text('value = fixed and refactored\n')
        self.git(root, 'commit', '-qam', 'refactor')
        runner = self.runner()
        with self.assertRaisesRegex(ledger.Refused, 'fix no longer reverses on the candidate; use patch: mode'):
            self.promote(root, runner, dry_run=True)
        self.assertEqual(runner.seen, [])

    def test_dirty_test_files_and_inline_test_edits_refuse_promotion(self):
        root = self.scratch()
        inline = root / 'src/util.rs'
        inline.write_text('#[cfg(test)]\nmod tests {\n    #[test]\n    fn kept() {}\n}\n')
        platform = root / 'src/platform.rs'
        platform.write_text('#[cfg(all(\n    test, target_os = "linux"\n))]\nmod persistence_crash_tests;\n')
        tracked = root / 'src/other_tests.rs'
        tracked.write_text('#[test]\nfn other() {}\n')
        (root / 'tests/unrelated.rs').write_text('another check\n')
        self.git(root, 'add', '-A')
        self.git(root, 'commit', '-qm', 'tests unrelated to the fix')
        inline.write_text(inline.read_text().replace('    #[test]', '    #[test]\n    #[ignore]'))
        platform.write_text('')
        (root / 'tests/unrelated.rs').unlink()
        tracked.write_text('#[test]\n#[ignore]\nfn other() {}\n')
        self.git(root, 'add', str(tracked))
        (root / 'tests/untracked.rs').write_text('#[test]\nfn new_test() {}\n')
        runner = self.runner()
        with self.assertRaisesRegex(ledger.Refused, 'uncommitted test changes before promotion .*: '
                                    'src/other_tests.rs, src/platform.rs, src/util.rs, tests/unrelated.rs, tests/untracked.rs'):
            self.promote(root, runner, dry_run=True)
        self.assertEqual(runner.seen, [])

    def test_failed_nextest_listing_is_not_an_empty_baseline(self):
        root = self.scratch()
        ctx = profiles.ProfileContext(self.artifacts)
        listing = '{"rust-suites": {}}'
        with patch.object(ledger, '_exec', return_value=(True, listing)):
            self.assertEqual(ledger._test_listing(ctx, root, None), {})
        with patch.object(ledger, '_exec', return_value=(False, listing)):
            with self.assertRaisesRegex(ledger.oracle_guard.GuardRefused, 'nextest list failed'):
                ledger._test_listing(ctx, root, None)

    def test_dirty_build_inputs_refuse_promotion_even_without_test_source_edits(self):
        root = self.scratch(ref='cargo:mc-core:tests::t')
        (root / 'Cargo.toml').write_text('[workspace]\nmembers = ["crates/*"]\nresolver = "2"\n')
        (root / '.gitignore').write_text('target/\n')
        for name, source in [('mc-core', '#[cfg(test)]\nmod tests { #[test] fn t() {} }\n'),
                             ('independent', '')]:
            package = root / 'crates' / name
            (package / 'src').mkdir(parents=True)
            (package / 'Cargo.toml').write_text(f'[package]\nname = "{name}"\nversion = "0.1.0"\n')
            (package / 'src/lib.rs').write_text(source)
        independent = root / 'crates/independent'
        (independent / 'tests').mkdir()
        (independent / 'tests/auto_target.rs').write_text('#[test]\nfn discovered() {}\n')
        ctx = profiles.ProfileContext(self.artifacts)
        target, proving = 'independent::auto_target::discovered', 'mc-core::tests::t'
        listing = ledger._test_listing(ctx, root, None)
        self.assertIs(listing[target], False)
        self.assertIs(listing[proving], False)
        self.git(root, 'add', '-A')
        self.git(root, 'commit', '-qm', 'workspace and separately discovered integration target')
        manifest = independent / 'Cargo.toml'
        manifest.write_text(manifest.read_text() + 'autotests = false\n')
        listing = ledger._test_listing(ctx, root, None)
        self.assertNotIn(target, listing)
        self.assertIs(listing[proving], False)
        (independent / 'build.rs').write_text('fn main() {}\n')
        (root / '.cargo').mkdir()
        (root / '.cargo/config.toml').write_text('[build]\nrustflags = []\n')
        runner = self.runner()
        with self.assertRaisesRegex(ledger.Refused, r'including build inputs\): '
                                    r'\.cargo/config\.toml, crates/independent/Cargo\.toml, crates/independent/build\.rs'):
            self.promote(root, runner, dry_run=True)
        self.assertEqual(runner.seen, [])

    def test_cfg_not_test_body_remains_eligible_for_patch_promotion(self):
        root = self.scratch(with_fix_commit=False)
        path = root / 'src/engine.rs'
        before = "#[cfg(not(test))]\nfn locate_worker() -> &'static str {\n    \"buggy\"\n}\n"
        after = before.replace('buggy', 'fixed')
        path.write_text(before)
        self.git(root, 'commit', '-qam', 'production-only function before the fix')
        path.write_text(after)
        fix_file = self.artifacts / 'fix.patch'
        production_patch = self.git(root, 'diff', 'HEAD', '--', 'src/engine.rs') + '\n'
        fix_file.write_text(production_patch)
        self.record(root, 'patch:' + hashlib.sha256(production_patch.encode()).hexdigest())
        runner = self.runner()
        try:
            receipt = self.promote(root, runner, fix_patch=fix_file, dry_run=True)
        except ledger.Refused as error:
            self.fail(str(error))
        self.assertEqual(receipt['control_tree'], 'head')
        self.assertEqual(runner.seen, [(before, True), (after, True)])

    def test_index_only_test_edits_refuse_promotion(self):
        root = self.scratch()
        test_file = root / 'tests/new_case.rs'
        original = test_file.read_text()
        test_file.write_text('#[ignore]\n' + original)
        self.git(root, 'add', str(test_file))
        test_file.write_text(original)
        self.assertFalse(ledger.tree_fingerprint(root)['dirty'])
        runner = self.runner()
        with self.assertRaisesRegex(ledger.Refused, r'uncommitted test changes.*tests/new_case\.rs'):
            self.promote(root, runner, dry_run=True)
        self.assertEqual(runner.seen, [])

    def test_uncommitted_candidate_is_checked_exactly_without_a_commit(self):
        root = self.scratch()
        (root / 'src/util.rs').write_text('u2\n')
        (root / 'src/new.rs').write_text('n1\n')
        (root / 'docs/bugs/note.md').write_text('docs/bugs edits are not part of the candidate\n')
        seen = []
        def runner(ctx, refs, tree, client):
            buggy = 'buggy' in (tree / 'src/engine.rs').read_text()
            seen.append(((tree / 'src/util.rs').read_text(), (tree / 'src/new.rs').read_text(), buggy))
            return {ref: ({'state': state, 'detail': '', 'assertion': {'file': 'crates/mc-core/src/tests.rs', 'line': 1, 'error': 'panic', 'class': 'assertion'}} if state == ledger.RED else {'state': state, 'detail': ''}) for ref in refs for state in [ledger.RED if buggy else ledger.GREEN]}
        receipt = self.promote(root, runner)
        # Control and restore both run on HEAD + the uncommitted diff + the untracked file.
        self.assertEqual(seen, [('u2\n', 'n1\n', True), ('u2\n', 'n1\n', False)])
        self.assertTrue(receipt['tree_dirty'])
        self.assertEqual(receipt['tree_sha256'], ledger.tree_fingerprint(root)['sha256'])
        self.assertIn('status = "fixed"', ledger.document(root))
        self.assertEqual(self.git(root, 'rev-parse', 'HEAD'), self.head)

    def test_uncommitted_regression_in_the_candidate_refuses_promotion(self):
        root = self.scratch()
        (root / 'src/engine.rs').write_text('value = buggy locally\n')
        with self.assertRaisesRegex(ledger.Refused, 'fix no longer reverses on the candidate'):
            self.promote(root, self.runner())

    def test_a_tree_that_moves_during_the_promotion_is_refused(self):
        """A commit landing in the promoted checkout mid-run must not be stamped by a stale receipt.

        The control worktree is reset to the captured head, so a clean HEAD move reproduces the
        captured fingerprint and used to pass; the row then said `fixed` for a tree the repository's
        HEAD no longer was (LEDGER-PROMOTE-STAMPS-A-ROW-WHILE-MAIN-MOVES)."""
        root = self.scratch()
        moved = []

        def runner(ctx, refs, tree, client):
            if not moved:
                moved.append(True)
                (root / 'docs/note.md').write_text('a commit landed while the control ran\n')
                self.git(root, 'add', '-A')
                self.git(root, 'commit', '-qm', 'docs commit during the promote')
            buggy = 'buggy' in (tree / 'src/engine.rs').read_text()
            assertion = {'file': 'crates/mc-core/src/tests.rs', 'line': 1, 'error': 'panic', 'class': 'assertion'}
            return {ref: ({'state': ledger.RED, 'detail': '', 'assertion': assertion} if buggy
                          else {'state': ledger.GREEN, 'detail': ''}) for ref in refs}

        try:
            self.promote(root, runner)
        except ledger.Refused as error:
            self.assertIn('changed while its control ran', str(error))
        else:
            self.fail('a promotion must not stamp a row for a tree that moved under it')
        self.assertIn('status = "open"', ledger.document(root))
        self.assertNotEqual(self.head, self.git(root, 'rev-parse', 'HEAD'))

    def test_a_tree_that_stays_frozen_still_promotes(self):
        """The final fingerprint check refuses movement, not the ordinary unchanged candidate."""
        root = self.scratch()
        receipt = self.promote(root, self.runner())
        self.assertEqual(receipt['tree_head'], self.head)
        self.assertEqual(receipt['tree_sha256'], ledger.tree_fingerprint(root)['sha256'])
        self.assertIn('status = "fixed"', ledger.document(root))

    def test_negative_control_that_stays_green_is_refused(self):
        root = self.scratch()
        before = ledger.document(root)
        with self.assertRaisesRegex(ledger.Refused, 'negative control .* did not go red'):
            self.promote(root, self.runner(red_when_buggy=False))
        self.assertEqual(ledger.document(root), before)

    def test_a_partial_red_control_does_not_carry_a_second_ref(self):
        """LEDGER-CONTROL-COVERS-ONE-REF R4: {cargo red, harness unrunnable} is a refusal.

        Deleting the `_require_control_red` call from the reversed-hunk path turns this red."""
        root = self.scratch()
        refs = ['cargo:mc-core:t::flip', 'harness:scene-shot:issue1-19-hostile-motion']
        ledger.edit(root, 'BUG', [f'regression = {json.dumps(refs)}',
                                  f'proving_assertions = {toml_assertion(refs[1])}'])
        def runner(ctx, given, tree, client):
            buggy = 'buggy' in (tree / 'src/engine.rs').read_text()
            out = {}
            for ref in given:
                if not buggy:
                    out[ref] = {'state': ledger.GREEN, 'detail': ''}
                elif ref.startswith('cargo:'):
                    out[ref] = {'state': ledger.RED, 'detail': 'FAIL',
                                'assertion': {'file': 'crates/mc-core/src/tests.rs', 'line': 1,
                                              'error': 'panic', 'class': 'assertion'}}
                else:
                    out[ref] = {'state': ledger.UNRUNNABLE, 'detail': 'launch failed'}
            return out
        with self.assertRaisesRegex(ledger.Refused, 'not red on every proving ref'):
            self.promote(root, runner)

    def test_the_split_refusals_are_explained_once_a_ref_is_named(self):
        """An excluded ref must be green on the control; a flipping one must stay proving (R2/R3)."""
        root = self.scratch()
        scene = 'harness:scene-shot:issue1-19-hostile-motion'
        ledger.edit(root, 'BUG', [f'regression = {json.dumps(["cargo:mc-core:t::flip", scene])}',
                                  f'proving_assertions = {toml_assertion(scene)}'])
        row = next(bug for bug in ledger.load_rows(root) if bug['id'] == 'BUG')
        control = {ref: {'state': ledger.RED} for ref in row['regression']}
        green = {ref: {'state': ledger.GREEN} for ref in row['regression']}
        named = {**row, 'proving_refs': [scene],
                 'proving_assertions': {scene: 'chase_speed_zombie'}}
        with self.assertRaisesRegex(ledger.Refused, 'excluded ref must be green'):
            ledger._check_proving_choice('BUG', named, control)
        self.assertEqual(ledger._check_proving_choice('BUG', named, green), {scene})

    def test_restored_check_that_is_not_green_is_refused(self):
        root = self.scratch()
        def always_red(ctx, refs, tree, client):
            return {ref: {'state': ledger.RED, 'detail': 'boom', 'assertion': {'file': 'crates/mc-core/src/tests.rs', 'line': 1, 'error': 'panic', 'class': 'assertion'}} for ref in refs}
        with self.assertRaisesRegex(ledger.Refused, 'not green on the tree being promoted'):
            self.promote(root, always_red)

    def test_promotion_succeeds_and_dry_run_writes_nothing(self):
        root = self.scratch()
        before = ledger.document(root)
        runner = self.runner()
        receipt = self.promote(root, runner, dry_run=True)
        self.assertEqual(receipt['reversed_files'], ['src/engine.rs'])
        self.assertEqual(receipt['kept_test_files'], ['tests/new_case.rs'])
        # Control: only the non-test hunks reversed (test file kept); restore: the fix itself.
        self.assertEqual(runner.seen, [('value = buggy\n', True), ('value = fixed\n', True)])
        self.assertEqual((receipt['control_tree'], receipt['tree_head']), ('head', self.head))
        self.assertEqual(ledger.document(root), before)
        self.assertFalse((root / 'docs/bugs/promotions').exists())
        self.assertEqual(self.git(root, 'status', '--porcelain'), '')
        self.assertEqual(self.git(root, 'worktree', 'list').count('\n'), 0)
        self.promote(root, self.runner())
        text = ledger.document(root)
        self.assertIn('status = "fixed"', text)
        self.assertIn('promotion = "docs/bugs/promotions/BUG.json"', text)
        bug = tomllib.loads(text)['bug'][0]
        with patch.object(regressions, 'REPO_ROOT', root):
            self.assertEqual(regressions._promotion_errors('BUG', bug), [])
        with self.assertRaisesRegex(ledger.Refused, 'already fixed'):
            self.promote(root, self.runner())

    def test_inline_test_module_hunks_are_not_reversed(self):
        root = self.scratch()
        filler = ''.join(f'// filler {n}\n' for n in range(12))
        source = f'fn value() -> u8 {{\n    1\n}}\n{filler}\n#[cfg(test)]\nmod tests {{\n    #[test]\n    fn it() {{}}\n}}\n'
        (root / 'src/lib.rs').write_text(source)
        self.git(root, 'add', '-A')
        self.git(root, 'commit', '-qm', 'lib')
        (root / 'src/lib.rs').write_text(source.replace('    1\n', '    2\n').replace('fn it() {}', 'fn it() { assert_eq!(value(), 2); }'))
        self.git(root, 'commit', '-qam', 'fix lib')
        patch_text, reversed_files, test_files = ledger.non_test_patch(root, self.git(root, 'rev-parse', 'HEAD'))
        self.assertEqual(reversed_files, ['src/lib.rs'])
        self.assertIn('-    1\n+    2\n', patch_text)
        self.assertNotIn('assert_eq', patch_text)

    def test_inline_test_module_before_later_production(self):
        root = self.scratch()
        filler = ''.join(f'// filler {n}\n' for n in range(12))
        source = ('#[cfg(test)]\nmod tests {\n'
                  '    const BRACES: &str = r#"} { /*"#;\n'
                  '    /* { nested /* } */ { */\n'
                  '    fn test_it() { assert!(true); }\n}\n'
                  + filler + 'fn later() -> u8 {\n    1\n}\n')
        (root / 'src/lib.rs').write_text(source)
        self.git(root, 'add', '-A')
        self.git(root, 'commit', '-qm', 'test module before production')
        changed = source.replace('assert!(true)', 'assert!(false)').replace('    1\n', '    2\n')
        (root / 'src/lib.rs').write_text(changed)
        self.git(root, 'commit', '-qam', 'change test and production')
        patch_text, reversed_files, _ = ledger.non_test_patch(root, self.git(root, 'rev-parse', 'HEAD'))
        self.assertEqual(reversed_files, ['src/lib.rs'])
        self.assertIn('-    1\n+    2\n', patch_text)
        self.assertNotIn('assert!(false)', patch_text)

    def test_deletion_before_test_module_refuses_ambiguous_boundary(self):
        root = self.scratch()
        source = 'fn removed_production() {}\n#[cfg(test)]\nmod tests {\n    fn it() {}\n}\n'
        (root / 'src/lib.rs').write_text(source)
        self.git(root, 'add', '-A')
        self.git(root, 'commit', '-qm', 'production before test')
        (root / 'src/lib.rs').write_text(source.replace('fn removed_production() {}\n', ''))
        self.git(root, 'commit', '-qam', 'delete production')
        with self.assertRaisesRegex(ledger.Refused, 'deletion.*module boundary'):
            ledger.non_test_patch(root, self.git(root, 'rev-parse', 'HEAD'))

    def test_hunk_straddling_the_test_module_is_refused(self):
        root = self.scratch()
        source = 'fn value() -> u8 {\n    1\n}\n#[cfg(test)]\nmod tests {\n    fn it() {}\n}\n'
        (root / 'src/lib.rs').write_text(source)
        self.git(root, 'add', '-A')
        self.git(root, 'commit', '-qm', 'lib')
        (root / 'src/lib.rs').write_text(source.replace('    1\n', '    2\n').replace('fn it() {}', 'fn it() { value(); }'))
        self.git(root, 'commit', '-qam', 'fix lib')
        with self.assertRaisesRegex(ledger.Refused, 'straddles'):
            ledger.non_test_patch(root, self.git(root, 'rev-parse', 'HEAD'))

    def test_added_file_with_inline_test_module_is_reversed_whole(self):
        root = self.scratch()
        (root / 'src/other.rs').write_text('fn other() {}\n')
        self.git(root, 'add', '-A')
        self.git(root, 'commit', '-qm', 'base')
        (root / 'src/fresh.rs').write_text('pub fn value() -> u8 {\n    2\n}\n#[cfg(test)]\nmod tests {\n    fn it() {}\n}\n')
        self.git(root, 'add', '-A')
        self.git(root, 'commit', '-qm', 'add fresh')
        patch_text, reversed_files, _ = ledger.non_test_patch(root, self.git(root, 'rev-parse', 'HEAD'))
        self.assertEqual(reversed_files, ['src/fresh.rs'])
        self.assertIn('+mod tests', patch_text)

    def test_fixed_row_needs_a_matching_promotion_receipt(self):
        root = self.scratch()
        bug = {'id': 'BUG', 'status': 'fixed', 'fix_commit': self.fix}
        with patch.object(regressions, 'REPO_ROOT', root):
            self.assertRegex(regressions._promotion_errors('BUG', bug)[0], 'fixed without a promotion receipt')
            with patch.object(regressions, 'BASE_FIXED', frozenset({'BUG'})):
                self.assertEqual(regressions._promotion_errors('BUG', bug), [])
            bug['promotion'] = 'docs/bugs/promotions/BUG.json'
            self.assertRegex(regressions._promotion_errors('BUG', bug)[0], 'missing or not JSON')
            (root / 'docs/bugs/promotions').mkdir()
            (root / bug['promotion']).write_text(json.dumps({'id': 'BUG', 'verdict': 'promoted', 'fix_commit': 'deadbeef'}))
            self.assertRegex(regressions._promotion_errors('BUG', bug)[0], 'does not match')
            (root / bug['promotion']).write_text(json.dumps({'id': 'BUG', 'verdict': 'promoted', 'fix_commit': self.fix}))
            self.assertEqual(regressions._promotion_errors('BUG', bug), [])
            bug['status'] = 'open'
            self.assertRegex(regressions._promotion_errors('BUG', bug)[0], 'not fixed')

    def test_hand_flipped_row_fails_the_ledger_run(self):
        root = self.scratch()
        text = ledger.document(root).replace('status = "open"', 'status = "fixed"')
        ledger.write_rows(root, text)
        with patch.object(regressions, 'REPO_ROOT', root), patch.object(regressions, 'BASE_FIXED', frozenset()), patch.object(profiles, '_run_command', side_effect=AssertionError('must reject before executing')):
            with self.assertRaisesRegex(ValueError, 'BUG: fixed without a promotion receipt'):
                regressions.run(profiles.ProfileContext(self.artifacts))

    def test_reopened_base_fixed_row_must_leave_the_list(self):
        root = self.scratch()
        with patch.object(regressions, 'REPO_ROOT', root), patch.object(regressions, 'BASE_FIXED', frozenset({'BUG'})):
            with self.assertRaisesRegex(ValueError, 'BUG: reopened row is still in BASE_FIXED'):
                regressions.run(profiles.ProfileContext(self.artifacts))

    def test_probe_classifies_rows_and_never_skips_silently(self):
        root = self.scratch(ref='harness:entities:native-v2-craft-drag')
        bugs = ledger.load_rows(root)
        bugs.append({'id': 'EMPTY', 'status': 'open', 'regression': []})
        bugs.append({'id': 'BAD', 'status': 'open', 'regression': ['cargo:mc-core:mod::t', 'nonsense']})
        ctx = profiles.ProfileContext(self.artifacts)
        def runner(ctx, refs, tree, client):
            out = ledger.run_refs(ctx, [ref for ref in refs if ref.startswith('harness:') or ref == 'nonsense'], tree, client)
            out['cargo:mc-core:mod::t'] = {'state': ledger.RED, 'detail': 'FAIL', 'assertion': {'file': 'crates/mc-core/src/tests.rs', 'line': 1, 'error': 'panic', 'class': 'assertion'}}
            return out
        rows = ledger.probe(bugs, ['BUG', 'EMPTY', 'BAD'], client=False, ctx=ctx, runner=runner)
        self.assertEqual(rows['BUG']['verdict'], ledger.NEEDS_CLIENT)
        self.assertEqual(rows['EMPTY']['verdict'], ledger.UNRUNNABLE)
        self.assertEqual(ledger.format_row('EMPTY', rows['EMPTY']), 'EMPTY: unrunnable(no registered check)')
        self.assertEqual(rows['BAD']['verdict'], ledger.RED)
        self.assertIn('FAIL', rows['BAD']['reason'])
        with self.assertRaisesRegex(ledger.Refused, 'unknown ledger id'):
            ledger.probe(bugs, ['NOPE'], client=False, ctx=ctx, runner=runner)

    def test_probe_receipt_binds_dirty_tree_and_refuses_changed_tree(self):
        for change_during_probe in (False, True):
            with self.subTest(change_during_probe=change_during_probe):
                root = self.scratch()
                (root / 'src/engine.rs').write_text('dirty candidate\n')
                expected = ledger.tree_fingerprint(root)
                output = self.artifacts / 'out.json'
                ctx = profiles.ProfileContext(self.artifacts)

                def run(bugs, ids, *, client, ctx):
                    if change_during_probe:
                        (root / 'src/engine.rs').write_text('changed during probe\n')
                    return {'BUG': {'verdict': ledger.GREEN, 'reason': '', 'status': 'open',
                                    'refs': {'cargo:mc-core:mod::t': {'state': ledger.GREEN, 'detail': ''}}}}

                with patch.object(ledger, 'REPO_ROOT', root), patch.object(ledger, '_artifact_ctx', return_value=ctx), \
                        patch.object(ledger, 'probe', side_effect=run), patch('builtins.print'):
                    status = ledger.main(['probe', 'BUG', '--out', str(output)])
                receipt = json.loads(output.read_text())
                self.assertEqual(receipt['tree_start'], expected)
                self.assertEqual(receipt['tree_end'], ledger.tree_fingerprint(root))
                self.assertEqual(receipt['tree_stable'], not change_during_probe)
                self.assertEqual(status, 2 if change_during_probe else 0)
                self.assertEqual(receipt['rows']['BUG']['verdict'],
                                 ledger.UNRUNNABLE if change_during_probe else ledger.GREEN)
                self.assertEqual(receipt['rows']['BUG']['refs']['cargo:mc-core:mod::t']['state'], ledger.GREEN)

    def test_cargo_results_are_parsed_per_test(self):
        listing = {'rust-suites': {'lib': {'package-name': 'mc-core', 'testcases': {
            name: {'filter-match': {'status': 'matches'}} for name in
            ('a::ok', 'a::bad', 'a::timeout', 'a::abort', 'a::tmpass')
        }}}}
        listing['rust-suites']['lib']['testcases']['a::ignored'] = {
            'filter-match': {'status': 'matches'}, 'ignored': True}
        def run_command(argv, ctx, name, cwd=None, env=None):
            text = json.dumps(listing) if argv[2] == 'list' else (
                '        PASS [   0.010s] (1/5) mc-core a::ok\n'
                '        FAIL [   0.020s] (2/5) mc-core a::bad\n'
                '     TIMEOUT [   2.001s] (3/5) mc-core a::timeout\n'
                '       ABORT [   0.001s] (4/5) mc-core a::abort\n'
                '      TMPASS [   2.001s] (5/5) mc-core a::tmpass\n'
                '        SLOW [  90.001s] mc-core a::ok\n')
            (ctx.artifact_dir / name).write_text(text)
            ctx.logs.append(name)
        directory = tempfile.TemporaryDirectory()
        self.addCleanup(directory.cleanup)
        ctx = profiles.ProfileContext(Path(directory.name))
        tests = {('mc-core', f'a::{name}') for name in
                 ('ok', 'bad', 'timeout', 'abort', 'tmpass', 'ignored', 'missing')}
        with patch.object(profiles, '_run_command', run_command), patch.object(regressions, 'MEM_RUN', Path('/nonexistent/mem-run.sh')):
            results = ledger._run_cargo(ctx, tests, Path('.'))
        self.assertEqual(results[('mc-core', 'a::ok')][0], ledger.GREEN)
        self.assertEqual(results[('mc-core', 'a::bad')][:2], (ledger.RED, 'FAIL'))
        self.assertEqual(results[('mc-core', 'a::timeout')][:2], (ledger.UNRUNNABLE, 'TIMEOUT; see log'))
        self.assertEqual(results[('mc-core', 'a::abort')][:2], (ledger.UNRUNNABLE, 'ABORT; see log'))
        self.assertEqual(results[('mc-core', 'a::tmpass')][:2], (ledger.UNRUNNABLE, 'TMPASS; see log'))
        self.assertEqual(results[('mc-core', 'a::ignored')][0], ledger.UNRUNNABLE)
        self.assertEqual(results[('mc-core', 'a::missing')][0], ledger.UNRUNNABLE)

    def test_cargo_timeout_cannot_promote_as_a_negative_control(self):
        root = self.scratch()
        before = ledger.document(root)
        listing = {'rust-suites': {'lib': {'package-name': 'mc-core', 'testcases': {
            'mod::t': {'filter-match': {'status': 'matches'}}}}}}
        runs = []

        def run_command(argv, ctx, name, cwd=None, env=None):
            runs.append(argv[2])
            if argv[2] == 'list':
                (ctx.artifact_dir / name).write_text(json.dumps(listing))
                ctx.logs.append(name)
                return
            (ctx.artifact_dir / name).write_text('     TIMEOUT [   2.001s] mc-core mod::t\n')
            ctx.logs.append(name)
            raise RuntimeError('test timed out')

        with patch.object(profiles, '_run_command', run_command), \
                patch.object(regressions, 'MEM_RUN', Path('/nonexistent/mem-run.sh')):
            with self.assertRaisesRegex(ledger.Refused, 'negative control .* did not go red'):
                self.promote(root, ledger.run_refs, dry_run=True)
        self.assertEqual(runs, ['list', 'run'])
        self.assertEqual(ledger.document(root), before)

    def test_control_worktree_gets_a_private_copy_of_the_vanilla_cache(self):
        root = self.scratch()
        (root / '.gitignore').write_text('/data/vanilla\n')
        self.git(root, 'add', '.gitignore')
        self.git(root, 'commit', '-qm', 'ignore')
        (root / 'data/vanilla').mkdir(parents=True)
        (root / 'data/vanilla/res.json').write_text('{}')
        seen = []
        def runner(ctx, refs, tree, client):
            seen.append((tree / 'data/vanilla/res.json').exists() and not (tree / 'data').is_symlink() and not (tree / 'data/vanilla').is_symlink())
            (tree / 'data/vanilla/res.json').write_text('{"scribbled": true}')
            buggy = 'buggy' in (tree / 'src/engine.rs').read_text()
            return {ref: ({'state': state, 'detail': '', 'assertion': {'file': 'crates/mc-core/src/tests.rs', 'line': 1, 'error': 'panic', 'class': 'assertion'}} if state == ledger.RED else {'state': state, 'detail': ''}) for ref in refs for state in [ledger.RED if buggy else ledger.GREEN]}
        self.promote(root, runner, dry_run=True)
        self.assertEqual(seen, [True, True])
        self.assertEqual((root / 'data/vanilla/res.json').read_text(), '{}')

    def test_control_worktree_gets_the_translation_caches_a_java_client_joins_through(self):
        root = self.scratch()
        (root / '.gitignore').write_text('/data/vanilla*\n')
        self.git(root, 'add', '.gitignore')
        self.git(root, 'commit', '-qm', 'ignore')
        (root / 'data/vanilla/steps/777-776/upper').mkdir(parents=True)
        (root / 'data/vanilla/steps/777-776/upper/version.json').write_text('{}')
        (root / 'data/vanilla-26.1.2').mkdir()
        (root / 'data/vanilla-26.1.2/res.json').write_text('{}')
        os.symlink('vanilla/steps', root / 'data/vanilla-steps')
        seen = []
        def runner(ctx, refs, tree, client):
            data = tree / 'data'
            seen.append((data / 'vanilla-steps/777-776/upper/version.json').is_file()
                        and os.readlink(data / 'vanilla-steps') == 'vanilla/steps'
                        and (data / 'vanilla-26.1.2/res.json').is_file()
                        and not (data / 'vanilla-26.1.2').is_symlink())
            buggy = 'buggy' in (tree / 'src/engine.rs').read_text()
            return {ref: ({'state': state, 'detail': '', 'assertion': {'file': 'crates/mc-core/src/tests.rs', 'line': 1, 'error': 'panic', 'class': 'assertion'}} if state == ledger.RED else {'state': state, 'detail': ''}) for ref in refs for state in [ledger.RED if buggy else ledger.GREEN]}
        self.promote(root, runner, dry_run=True)
        self.assertEqual(seen, [True, True])

    def test_promote_outside_the_mem_run_scope_is_refused_before_the_control_lock(self):
        directory = tempfile.TemporaryDirectory()
        self.addCleanup(directory.cleanup)
        root = Path(directory.name) / 'wt' / 'Promoter'
        root.mkdir(parents=True)
        with patch.dict(os.environ, {}, clear=False):
            os.environ.pop('KRASNOKAMEN_HARNESS_CPU_SCOPE', None)
            with self.assertRaisesRegex(ledger.Refused, 'must run under mem-run'):
                with ledger._control_lock(root):
                    pass
        self.assertEqual(list(root.parent.glob('ledger-control-pool-*.lock')), [])
        with patch.dict(os.environ, {'KRASNOKAMEN_HARNESS_CPU_SCOPE': '1'}):
            with ledger._control_lock(root) as index:
                self.assertTrue((root.parent / f'ledger-control-pool-{index}.lock').exists())

    def test_a_promote_set_never_uses_the_old_host_wide_lock_or_paths(self):
        # Lanes still running the old ledger.py hold `ledger-control.lock` and build in
        # `ledger-control-<slot>`; a new-version promote must touch neither, or it would serialize
        # behind them again and then delete their control tree.
        directory = tempfile.TemporaryDirectory()
        self.addCleanup(directory.cleanup)
        root = Path(directory.name) / 'wt' / 'Promoter'
        root.mkdir(parents=True)
        old = root.parent / 'ledger-control.lock'
        old.write_text('old')  # what an old-version promote holds and builds behind
        with patch.dict(os.environ, {'KRASNOKAMEN_HARNESS_CPU_SCOPE': '1'}):
            with ledger._control_lock(root) as index:
                self.assertIn(index, range(1, ledger.CONTROL_POOL + 1))
                for slot in ('candidate', 'fix'):
                    tree = ledger._control_tree(root.parent, index, slot)
                    self.assertEqual(tree.name, f'ledger-control-p{index}-{slot}')
                    self.assertNotEqual(tree.name, f'ledger-control-{slot}')
                probe = os.open(str(old), os.O_RDWR)
                try:
                    fcntl.flock(probe, fcntl.LOCK_EX | fcntl.LOCK_NB)  # the promote never took it
                finally:
                    os.close(probe)
        self.assertEqual(old.read_text(), 'old')

    def test_two_promotes_hold_distinct_sets_at_the_same_time(self):
        directory = tempfile.TemporaryDirectory()
        self.addCleanup(directory.cleanup)
        root = Path(directory.name) / 'wt' / 'Promoter'
        root.mkdir(parents=True)
        both = threading.Barrier(2, timeout=30)  # inside both contexts at once: neither waited
        trees, errors = [], []

        def promote():
            try:
                with ledger._control_lock(root) as index:
                    trees.append(ledger._control_tree(root.parent, index, 'candidate'))
                    both.wait()
            except BaseException as error:  # a serialized pool shows up as a broken barrier
                errors.append(error)

        with patch.dict(os.environ, {'KRASNOKAMEN_HARNESS_CPU_SCOPE': '1'}):
            threads = [threading.Thread(target=promote, daemon=True) for _ in range(2)]
            for thread in threads:
                thread.start()
            for thread in threads:
                thread.join(30)
        self.assertEqual(errors, [])
        self.assertEqual(sorted(tree.name for tree in trees),
                         ['ledger-control-p1-candidate', 'ledger-control-p2-candidate'])

    def test_a_waiting_promote_takes_the_set_that_frees_first(self):
        directory = tempfile.TemporaryDirectory()
        self.addCleanup(directory.cleanup)
        root = Path(directory.name) / 'wt' / 'Promoter'
        root.mkdir(parents=True)
        held = self.hold_sets(root, *range(1, ledger.CONTROL_POOL + 1))
        blocked = threading.Event()  # the promote is in the blocking set wait, not in _free_set
        real_waiting = ledger._waiting_set
        def entering_wait(parent, hold):
            blocked.set()
            return real_waiting(parent, hold)
        entered, taken = threading.Event(), []
        def waiter():
            with ledger._control_lock(root) as index:
                taken.append(index)
                entered.set()
        with patch.dict(os.environ, {'KRASNOKAMEN_HARNESS_CPU_SCOPE': '1'}), \
                patch.object(ledger, '_waiting_set', entering_wait):
            thread = threading.Thread(target=waiter, daemon=True)
            thread.start()
            self.assertTrue(blocked.wait(30), 'the promote never reached the blocking set wait')
            fcntl.flock(held[2], fcntl.LOCK_UN)  # set 2 frees while 1 and 3 stay held
            self.assertTrue(entered.wait(30), 'the waiter did not take the set that freed')
        self.assertEqual(taken, [2])
        thread.join(30)

    def test_a_helper_that_loses_hands_its_set_to_the_next_waiter(self):
        # A helper thread that acquires its set after another set already won must hand it straight
        # back: without that LOCK_UN the abandoned set stays held by a thread nobody will join.
        directory = tempfile.TemporaryDirectory()
        self.addCleanup(directory.cleanup)
        root = Path(directory.name) / 'wt' / 'Promoter'
        root.mkdir(parents=True)
        held = self.hold_sets(root, *range(1, ledger.CONTROL_POOL + 1))
        real_waiting, real_open, real_flock = ledger._waiting_set, ledger._open_set_lock, fcntl.flock
        blocked, queued = threading.Event(), []
        all_queued, handed_back = threading.Event(), threading.Event()
        def entering_wait(parent, hold):
            blocked.set()
            return real_waiting(parent, hold)
        class Flock:
            """Watches the helper threads' calls: which of them reached a blocking attempt, and the
            losing helper of set 1 returning the set it took."""
            def __getattr__(self, name):
                return getattr(fcntl, name)
            def flock(self, fd, operation):
                thread = threading.current_thread().name
                if operation == fcntl.LOCK_EX and blocked.is_set():
                    queued.append(thread)
                    if len(queued) == ledger.CONTROL_POOL:
                        all_queued.set()
                if operation == fcntl.LOCK_UN and thread == 'ledger-control-pool-1':
                    handed_back.set()
                return real_flock(fd, operation)
        entered, taken, hold_set_two = threading.Event(), [], threading.Event()
        def waiter():
            with ledger._control_lock(root) as index:
                taken.append(index)
                entered.set()
                hold_set_two.wait(30)  # keep set 2 while the probe waits on set 1
        handed = []
        def probe():
            fd = real_open(root.parent, 1)
            try:
                # Queued behind the losing helper on set 1: it returns only once that helper has
                # acquired the set and handed it back.
                fcntl.flock(fd, fcntl.LOCK_EX)
                handed.append(True)
            finally:
                fcntl.flock(fd, fcntl.LOCK_UN)
                os.close(fd)
        with patch.dict(os.environ, {'KRASNOKAMEN_HARNESS_CPU_SCOPE': '1'}), \
                patch.object(ledger, '_waiting_set', entering_wait), \
                patch.object(ledger, 'fcntl', Flock()):
            thread = threading.Thread(target=waiter, daemon=True)
            thread.start()
            self.assertTrue(all_queued.wait(30), 'the helper threads did not all reach a blocking flock')
            probing = threading.Thread(target=probe, daemon=True)
            probing.start()  # queues on set 1 after the losing helper
            fcntl.flock(held[2], fcntl.LOCK_UN)  # set 2 wins the wait; 1 and 3 stay held
            self.assertTrue(entered.wait(30), 'the waiter did not take set 2')
            self.assertEqual(taken, [2])
            fcntl.flock(held[1], fcntl.LOCK_UN)  # the losing helper gets set 1, then must hand it over
            self.assertTrue(handed_back.wait(30), 'a losing helper kept the set it acquired after the winner')
            probing.join(30)
            self.assertEqual(handed, [True], 'the handed-back set was not acquirable by the next waiter')
            hold_set_two.set()
        thread.join(30)

    def test_one_failed_helper_neither_aborts_the_wait_nor_keeps_a_set(self):
        # A broken lock file on one set (or an flock failure there) must not abort a wait the other
        # sets can still satisfy, and it must not leave a set held with no owner.
        directory = tempfile.TemporaryDirectory()
        self.addCleanup(directory.cleanup)
        root = Path(directory.name) / 'wt' / 'Promoter'
        root.mkdir(parents=True)
        held = self.hold_sets(root, 1, 2)  # set 3 exists only for the helper that fails to open it
        blocked, failed_open = threading.Event(), threading.Event()
        real_waiting, real_open = ledger._waiting_set, ledger._open_set_lock
        def entering_wait(parent, hold):
            blocked.set()
            return real_waiting(parent, hold)
        def failing_open(parent, index):
            if index == 3:
                if threading.current_thread().name == 'ledger-control-pool-3':
                    failed_open.set()  # the helper recorded the broken set before any set could free
                raise OSError(errno.ENOSPC, 'simulated: no space for a lock file')
            return real_open(parent, index)
        got, errors = [], []
        def waiter():
            try:
                with ledger._control_lock(root) as index:
                    got.append(index)
            except BaseException as error:  # surfaced from the main thread below
                errors.append(error)
        with patch.dict(os.environ, {'KRASNOKAMEN_HARNESS_CPU_SCOPE': '1'}), \
                patch.object(ledger, '_waiting_set', entering_wait), \
                patch.object(ledger, '_open_set_lock', failing_open):
            thread = threading.Thread(target=waiter, daemon=True)
            thread.start()
            self.assertTrue(blocked.wait(30), 'the promote never reached the blocking set wait')
            self.assertTrue(failed_open.wait(30), 'the broken set was never attempted')
            fcntl.flock(held[1], fcntl.LOCK_UN)  # only set 1 can satisfy the wait
            thread.join(30)
        self.assertEqual(errors, [])
        self.assertEqual(got, [1])
        fcntl.flock(held[2], fcntl.LOCK_UN)
        def free(index):
            fd = real_open(root.parent, index)
            try:
                fcntl.flock(fd, fcntl.LOCK_EX | fcntl.LOCK_NB)
                return True
            except OSError:
                return False
            finally:
                fcntl.flock(fd, fcntl.LOCK_UN)
                os.close(fd)
        self.assertEqual([free(index) for index in range(1, ledger.CONTROL_POOL + 1)], [True] * ledger.CONTROL_POOL)

    def test_native_matrix_red_carries_structured_assertion_name(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            receipt = RegressionLedgerTests._named_matrix_receipt()
            row_id = receipt['details']['matrix']['rows'][0]['id']
            verdict = '26.3.' + row_id
            ref = 'harness:native-matrix:' + verdict
            ctx = profiles.ProfileContext(root)
            def release_server(ctx, profiles_module, tree=None):
                ctx.client_evidence['regressions_server'] = {'sha256': 'abc'}
                return root / 'server'
            def client_receipt(*args, **kwargs):
                raise regressions.ReceiptNotPassed('failed', receipt=receipt, path=root / 'result.json')
            with patch.object(regressions, '_release_server', release_server), \
                    patch.object(regressions, '_client_receipt', client_receipt), \
                    patch.object(ledger, 'tree_fingerprint', return_value={'head': 'h', 'sha256': 's'}), \
                    patch.object(ledger, '_register_server'), \
                    patch.dict(os.environ, {'KRASNOKAMEN_DEFAULT_PLUGINS_ROOT': str(root / 'plugins')}):
                result = ledger.run_refs(ctx, [ref], root, True)[ref]
            self.assertEqual(result['state'], ledger.RED)
            self.assertEqual(result.get('assertion'), {'name': 'server_no_error_or_panic'})
            row = {'id': 'R', 'proving_assertions': {ref: 'server_no_error_or_panic'}}
            classified = ledger._classify_control('R', {ref: result}, row, root)[ref]
            self.assertEqual(classified['state'], ledger.RED)

    def test_native_matrix_control_command_binds_tree_server_and_plugins(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            server = root / 'server'
            plugins = root / 'plugins'
            row_id = ('tr.dupe.kill9_between_click_and_checkpoint:containers.chest/native_linux/survival/'
                      'overworld/normal/1/normal/crash_kill9_wal_replay/non_op_0')
            verdict = '26.3.' + row_id
            ref = 'harness:native-matrix:' + verdict
            receipt = RegressionLedgerTests._named_matrix_receipt()
            receipt.update(status='passed', error=None)
            receipt['details']['matrix']['rows'][0]['status'] = 'pass'
            receipt['details']['verdicts'][verdict] = True
            receipt['details']['failed_rows'] = []
            receipt['details']['failure'] = None
            ctx = profiles.ProfileContext(root)
            commands = []
            def release_server(ctx, profiles_module, tree=None):
                ctx.client_evidence['regressions_server'] = {'sha256': 'abc'}
                return server
            def client_receipt(ctx, profiles_module, command, env, profile, check, is_profile, cwd=None):
                commands.append(command)
                return receipt, root / 'result.json'
            with patch.object(regressions, '_release_server', release_server), \
                    patch.object(regressions, '_client_receipt', client_receipt), \
                    patch.object(ledger, 'tree_fingerprint', return_value={'head': 'h', 'sha256': 's'}), \
                    patch.object(ledger, '_register_server'), \
                    patch.dict(os.environ, {'KRASNOKAMEN_DEFAULT_PLUGINS_ROOT': str(plugins)}):
                result = ledger.run_refs(ctx, [ref], root, True)
            self.assertEqual(result[ref]['state'], ledger.GREEN)
            command = commands[0]
            self.assertEqual(command[command.index('--server-bin') + 1], str(server))
            self.assertEqual(command[command.index('--plugins-dir') + 1], str(plugins))
            self.assertEqual(command[command.index('--only-id') + 1], row_id)

    def test_client_refs_are_classified_from_their_receipts(self):
        directory = tempfile.TemporaryDirectory()
        self.addCleanup(directory.cleanup)
        root = Path(directory.name)
        receipts = {}
        def run_command(argv, ctx, name, cwd=None, env=None):
            receipt = root / f'receipt-{len(ctx.logs)}'
            receipt.mkdir()
            (receipt / 'result.json').write_text(json.dumps(receipts['next']))
            (ctx.artifact_dir / name).write_text(f'[harness] artifact={receipt}\n')
            ctx.logs.append(name)
            if receipts['next']['status'] != 'passed':
                raise RuntimeError('exited 1')
        def release_server(ctx, profiles_module, tree=None):
            ctx.client_evidence['regressions_server'] = {'sha256': 'abc'}
            return root / 'server'
        ref = 'harness:entities:native-v2-craft-drag'
        ctx = profiles.ProfileContext(root)
        cases = [({'status': 'passed', 'details': {'x': 'abc'}}, ledger.GREEN),
                 # A failure without a negative verdict (missing root, never reached play, timeout) is
                 # not evidence about the check, in a probe or in a promotion control.
                 ({'status': 'failed', 'error': 'native client root is missing'}, ledger.UNRUNNABLE),
                 ({'status': 'failed', 'error': 'village-qa-settlements assertion failed: in_play'}, ledger.UNRUNNABLE),
                 # The same scenario id disconnecting mid-run is a flake, not a red.
                 ({'status': 'failed', 'error': 'native-v2-craft-drag assertion failed: in_play',
                   'details': {'named_scenario': {'id': 'native-v2-craft-drag'}}}, ledger.UNRUNNABLE),
                 ({'status': 'failed', 'error': 'timed out waiting for the client'}, ledger.UNRUNNABLE),
                 ({'status': 'prepared'}, ledger.UNRUNNABLE),
                 ({'status': 'passed', 'details': {}}, ledger.UNRUNNABLE)]
        registered = []
        with patch.object(profiles, '_run_command', run_command), patch.object(regressions, '_release_server', release_server), \
                patch.object(ledger, 'tree_fingerprint', return_value={'head': 'h', 'sha256': 's'}), \
                patch.object(ledger, '_register_server', lambda sha, tree: registered.append((sha, tree))):
            for receipt, state in cases:
                receipts['next'] = receipt
                self.assertEqual(ledger.run_refs(ctx, [ref], root, True)[ref]['state'], state, receipt)
            # A failed profile run naming an explicitly failing verdict is red.
            profile_ref = 'harness:village-qa:door_walk'
            receipts['next'] = {'status': 'failed', 'details': {'scenario': {'settlement_acceptance': {'behaviour': {'door_walk': 'FAIL'}}}}}
            self.assertEqual(ledger.run_refs(ctx, [profile_ref], root, True)[profile_ref]['state'], ledger.RED)
            receipts['next'] = {'status': 'failed', 'error': 'no client'}
            self.assertEqual(ledger.run_refs(ctx, [profile_ref], root, True)[profile_ref]['state'], ledger.UNRUNNABLE)
        # Every server binary the tooling builds is registered with the tree it was built from.
        self.assertEqual(registered[0], ('abc', {'head': 'h', 'sha256': 's'}))
        self.assertEqual(ledger.run_refs(ctx, [ref], root, False)[ref]['state'], ledger.NEEDS_CLIENT)
        with patch.object(regressions, '_release_server', side_effect=RuntimeError('no build')):
            self.assertEqual(ledger.run_refs(ctx, [ref], root, True)[ref]['state'], ledger.UNRUNNABLE)

    def test_client_receipts_of_a_removed_control_tree_stay_readable(self):
        # ledger promote runs its control and restore in a temporary worktree and removes it; the
        # receipt each ref records must still be there afterwards, red or green.
        directory = tempfile.TemporaryDirectory()
        self.addCleanup(directory.cleanup)
        base = Path(directory.name)
        tree = base / 'ledger-control-candidate'
        receipts = {}
        def run_command(argv, ctx, name, cwd=None, env=None):
            artifact = tree / '.analysis/validation' / f'run-{len(ctx.logs)}'
            (artifact / 'world/region').mkdir(parents=True)
            (artifact / 'world/region/r.0.0.mca').write_bytes(b'region')
            (artifact / 'screenshots').mkdir()
            (artifact / 'screenshots/site.png').write_bytes(b'png')
            (artifact / 'result.json').write_text(json.dumps(receipts['next']))
            (ctx.artifact_dir / name).write_text(f'[harness] artifact={artifact}\n')
            ctx.logs.append(name)
            if receipts['next']['status'] != 'passed':
                raise RuntimeError('exited 1')
        def release_server(ctx, profiles_module, tree=None):
            ctx.client_evidence['regressions_server'] = {'sha256': 'abc'}
            return base / 'server'
        ref = 'harness:village-qa:door_walk'
        (base / 'promote').mkdir()
        ctx = profiles.ProfileContext(base / 'promote')
        passing = {'settlement_acceptance': {'behaviour': {'door_walk': 'PASS'}}}
        failing = {'settlement_acceptance': {'behaviour': {'door_walk': 'FAIL'}}}
        cases = [({'status': 'passed', 'details': {'server_binary_sha256': 'abc', 'scenario': passing}}, ledger.GREEN),
                 ({'status': 'failed', 'details': {'scenario': failing}}, ledger.RED)]
        with patch.object(profiles, '_run_command', run_command), patch.object(regressions, '_release_server', release_server), \
                patch.object(ledger, 'tree_fingerprint', return_value={'head': 'h', 'sha256': 's'}), \
                patch.object(ledger, '_register_server', lambda sha, tree: None):
            for receipt, state in cases:
                tree.mkdir()
                receipts['next'] = receipt
                entry = ledger.run_refs(ctx, [ref], tree, True)[ref]
                shutil.rmtree(tree)
                self.assertEqual(entry['state'], state)
                kept = Path(entry['receipt'])
                self.assertTrue(kept.is_relative_to(ctx.artifact_dir), kept)
                self.assertEqual(json.loads(kept.read_text())['status'], receipt['status'])
                self.assertTrue((kept.parent / 'screenshots/site.png').is_file())
                self.assertFalse((kept.parent / 'world').exists())

    def test_each_client_run_gets_its_own_client_settings(self):
        # Windowed gates inherit the caller's XDG root; a probe or promote runs many in a row and
        # must not carry client-settings.json or caches from one into the next.
        directory = tempfile.TemporaryDirectory()
        self.addCleanup(directory.cleanup)
        base = Path(directory.name)
        caller = base / 'caller-xdg/krasnokamen-client'
        (caller / 'facts').mkdir(parents=True)
        (caller / 'client-settings.json').write_text('{"fov": 110}')
        seen = []
        def run_command(argv, ctx, name, cwd=None, env=None):
            client = Path(env['XDG_DATA_HOME']) / 'krasnokamen-client'
            seen.append((client, (client / 'facts').resolve(), (client / 'client-settings.json').exists()))
            (client / 'client-settings.json').write_text('{"fov": 30}')
            artifact = base / f'run-{len(ctx.logs)}'
            artifact.mkdir()
            (artifact / 'result.json').write_text(json.dumps({'status': 'passed', 'details': {
                'server_binary_sha256': 'abc', 'scenario': {'settlement_acceptance': {'behaviour': {'door_walk': 'PASS'}}}}}))
            (ctx.artifact_dir / name).write_text(f'[harness] artifact={artifact}\n')
            ctx.logs.append(name)
        def release_server(ctx, profiles_module, tree=None):
            ctx.client_evidence['regressions_server'] = {'sha256': 'abc'}
            return base / 'server'
        (base / 'promote').mkdir()
        ctx = profiles.ProfileContext(base / 'promote')
        with patch.dict(os.environ, {'XDG_DATA_HOME': str(caller.parent)}), \
                patch.object(profiles, '_run_command', run_command), patch.object(regressions, '_release_server', release_server), \
                patch.object(ledger, 'tree_fingerprint', return_value={'head': 'h', 'sha256': 's'}), \
                patch.object(ledger, '_register_server', lambda sha, tree: None):
            for _ in range(2):
                self.assertEqual(ledger.run_refs(ctx, ['harness:village-qa:door_walk'], base, True)['harness:village-qa:door_walk']['state'], ledger.GREEN)
        self.assertNotEqual(seen[0][0], seen[1][0])
        self.assertEqual([facts for _, facts, _ in seen], [(caller / 'facts').resolve()] * 2)
        self.assertEqual([settings for _, _, settings in seen], [False, False])
        self.assertEqual((caller / 'client-settings.json').read_text(), '{"fov": 110}')

    def test_a_caller_root_without_content_links_the_client_template(self):
        # A worktree's own XDG root starts empty; the run must still get the client content.
        directory = tempfile.TemporaryDirectory()
        self.addCleanup(directory.cleanup)
        base = Path(directory.name)
        template = base / 'template'
        for name in ('facts', 'resources/assets', 'data/vanilla'):
            (template / name).mkdir(parents=True)
        (base / 'empty-xdg').mkdir()
        (base / 'promote').mkdir()
        ctx = profiles.ProfileContext(base / 'promote')
        env = {'XDG_DATA_HOME': str(base / 'empty-xdg'), 'KRASNOKAMEN_CLIENT_DATA_DIR': str(template / 'data/vanilla')}
        with patch.dict(os.environ, env):
            root = regressions._fresh_client_data(ctx, env, 'regressions-client-0.log')
        self.assertEqual((root / 'krasnokamen-client/facts').resolve(), (template / 'facts').resolve())

    def uncommitted_fix(self):
        """Apply an uncommitted production fix over a re-broken HEAD with a committed extra test."""
        root = self.scratch(with_fix_commit=False)
        (root / 'src/engine.rs').write_text('value = buggy\n')
        (root / 'tests/extra.rs').write_text('extra check\n')
        self.git(root, 'add', '-A')
        self.git(root, 'commit', '-qm', 'regress production and add a check')
        (root / 'src/engine.rs').write_text('value = fixed again\n')
        patch = Path(self.artifacts) / 'fix.patch'
        patch.write_text(self.git(root, 'diff', 'HEAD', '--', 'src/engine.rs') + '\n')
        return root, patch

    def record(self, root, value):
        ledger.edit(root, 'BUG', [f'fix_commit = "{value}"'])
        return ledger.row_path(root, 'BUG')

    def test_uncommitted_fix_patch_is_promoted_without_a_commit(self):
        root, fix_file = self.uncommitted_fix()
        # Unrelated uncommitted work stays in the candidate and is not reversed by the control.
        (root / 'src/util.rs').write_text('u2\n')
        self.record(root, 'patch:' + '0' * 64)
        with self.assertRaisesRegex(ledger.Refused, 'supply the patch with --fix-patch'):
            self.promote(root, self.runner())
        with self.assertRaisesRegex(ledger.Refused, r"non-test hunks are (patch:[0-9a-f]{64}), not the recorded") as refusal:
            self.promote(root, self.runner(), fix_patch=fix_file)
        recorded = re.search(r'(patch:[0-9a-f]{64}), not', str(refusal.exception)).group(1)
        ledger_file = self.record(root, recorded)
        seen = []
        def runner(ctx, refs, tree, client):
            buggy = 'buggy' in (tree / 'src/engine.rs').read_text()
            seen.append(((tree / 'src/engine.rs').read_text(), (tree / 'src/util.rs').read_text(), (tree / 'tests/extra.rs').exists()))
            return {ref: ({'state': state, 'detail': '', 'assertion': {'file': 'crates/mc-core/src/tests.rs', 'line': 1, 'error': 'panic', 'class': 'assertion'}} if state == ledger.RED else {'state': state, 'detail': ''}) for ref in refs for state in [ledger.RED if buggy else ledger.GREEN]}
        receipt = self.promote(root, runner, fix_patch=fix_file)
        self.assertEqual(seen, [('value = buggy\n', 'u2\n', True), ('value = fixed again\n', 'u2\n', True)])
        self.assertEqual((receipt['control_tree'], receipt['reversed_files'], receipt['kept_test_files']),
                         ('head', ['src/engine.rs'], []))
        self.assertEqual(receipt['fix_patch_sha256'], recorded[len('patch:'):])
        self.assertTrue(receipt['tree_dirty'])
        self.assertIn('status = "fixed"', ledger_file.read_text())
        # A patch-mode row must carry its committed patch (fatal otherwise); a re-audit reverses it.
        (root / 'docs/bugs/fix-patches').mkdir(parents=True, exist_ok=True)
        (root / 'docs/bugs/fix-patches/BUG.patch').write_text(fix_file.read_text())
        bug = tomllib.loads(ledger_file.read_text())['bug'][0]
        with patch.object(regressions, 'REPO_ROOT', root):
            self.assertEqual(regressions._promotion_errors('BUG', bug), [])

    def test_uncommitted_fix_with_a_later_uncommitted_re_break_is_refused(self):
        root, fix_file = self.uncommitted_fix()
        self.record(root, 'patch:' + '0' * 64)
        with self.assertRaisesRegex(ledger.Refused, r'(patch:[0-9a-f]{64}), not the recorded') as refusal:
            self.promote(root, self.runner(), fix_patch=fix_file)
        recorded = re.search(r'(patch:[0-9a-f]{64}), not', str(refusal.exception)).group(1)
        self.record(root, recorded)
        (root / 'src/engine.rs').write_text('value = buggy again\n')
        with self.assertRaisesRegex(ledger.Refused, 'does not apply in reverse on the candidate'):
            self.promote(root, self.runner(), fix_patch=fix_file)

    def test_a_changed_fix_patch_no_longer_matches_the_recorded_identity(self):
        root, fix_file = self.uncommitted_fix()
        self.record(root, 'patch:' + '1' * 64)
        with self.assertRaisesRegex(ledger.Refused, 'not the recorded'):
            self.promote(root, self.runner(), fix_patch=fix_file)

    def test_fix_patch_is_only_for_patch_identities(self):
        root = self.scratch()
        fix_file = Path(self.artifacts) / 'x.patch'
        fix_file.write_text('')
        with self.assertRaisesRegex(ledger.Refused, 'only for a fix_commit of the form patch'):
            self.promote(root, self.runner(), fix_patch=fix_file)

    def test_control_worktrees_have_stable_paths_and_are_removed(self):
        root = self.scratch(under_wt=True)
        trees = []
        def runner(ctx, refs, tree, client):
            trees.append(tree)
            buggy = 'buggy' in (tree / 'src/engine.rs').read_text()
            return {ref: ({'state': state, 'detail': '', 'assertion': {'file': 'crates/mc-core/src/tests.rs', 'line': 1, 'error': 'panic', 'class': 'assertion'}} if state == ledger.RED else {'state': state, 'detail': ''}) for ref in refs for state in [ledger.RED if buggy else ledger.GREEN]}
        with patch.dict(os.environ, {'KRASNOKAMEN_HARNESS_CPU_SCOPE': '1'}):  # under wt/ a promote needs the mem-run scope
            self.promote(root, runner, dry_run=True)
            self.promote(root, runner, dry_run=True)
        # Same path every run: a lone promote takes set 1 and cargo reuses the build artifacts
        # instead of growing the target dir.
        self.assertEqual(len(set(trees)), 1)
        self.assertEqual(trees[0], root.parent / 'ledger-control-p1-candidate')
        self.assertFalse((root.parent / 'ledger-control-candidate').exists())
        self.assertFalse(trees[0].exists())
        self.assertEqual(self.git(root, 'worktree', 'list').count('\n'), 0)

    def test_unrunnable_control_is_not_a_red_control(self):
        root = self.scratch()
        def never_reached_play(ctx, refs, tree, client):
            return {ref: {'state': ledger.UNRUNNABLE, 'detail': 'assertion failed: in_play'} for ref in refs}
        with self.assertRaisesRegex(ledger.Refused, r'negative control \(head\) did not go red.*unrunnable'):
            self.promote(root, never_reached_play)

    def test_builds_for_another_tree_get_their_own_slot_through_mem_run(self):
        directory = tempfile.TemporaryDirectory()
        self.addCleanup(directory.cleanup)
        base = Path(directory.name)
        mem_run = base / 'mem-run.sh'
        mem_run.write_text('#!/bin/sh\n')
        tree_a, tree_b = base / 'wt/A', base / 'wt/B'
        with patch.object(regressions, 'MEM_RUN', mem_run), patch.object(regressions, 'REPO_ROOT', tree_a), \
                patch.dict('os.environ', {'CARGO_TARGET_DIR': str(base / 'targets/slot-a')}):
            argv, env = regressions.tree_build_command(tree_b, ['cargo', 'build'])
            self.assertEqual(argv, [str(mem_run), '-m', '12G', 'cargo', 'build'])
            self.assertNotIn('CARGO_TARGET_DIR', env)  # never the caller's slot, marked for tree A
            argv, env = regressions.tree_build_command(tree_a, ['cargo', 'build'])
            self.assertEqual((argv, env['CARGO_TARGET_DIR']), (['cargo', 'build'], str(base / 'targets/slot-a')))

class ReleasePinTests(unittest.TestCase):
    def setUp(self):
        temporary = tempfile.TemporaryDirectory()
        self.addCleanup(temporary.cleanup)
        self.root = Path(temporary.name) / 'tree'
        self.root.mkdir()
        for argv in (['init', '-q'], ['add', '.'], ['commit', '-qm', 'base']):
            if argv[0] == 'add':
                (self.root / 'source').write_text('candidate\n')
                (self.root / '.gitignore').write_text('.analysis/\n')
            subprocess.run(['git', '-C', str(self.root), *argv], check=True,
                           capture_output=True, env={**os.environ, **GIT_ENV})
        self.fingerprint = ledger.tree_fingerprint(self.root)
        self.pins = self.root.parent / 'pins'
        self.pins.mkdir()
        self.ctx = profiles.ProfileContext(self.root.parent / 'artifacts')
        self.addCleanup(patch.stopall)
        patch.object(regressions, 'REPO_ROOT', self.root).start()
        patch.object(regressions, 'PINS', self.pins).start()
        patch.object(regressions, '_host_target', return_value='x86_64-unknown-linux-gnu').start()
        patch.dict(os.environ, {'KRASNOKAMEN_SERVER_BINARY': '', 'KRASNOKAMEN_LEDGER_ROOT': ''}).start()
        self.build = patch.object(profiles, '_run_command',
                                  side_effect=AssertionError('must never build a release server')).start()

    def pin(self, *, register=True, name='candidate-server', binary_name='krasnokamen',
            target='x86_64-unknown-linux-gnu', drop=(), fingerprint=None, diff_sha256=None):
        fingerprint = fingerprint or self.fingerprint
        directory = self.pins / name
        directory.mkdir()
        binary = directory / binary_name
        binary.write_bytes(f'candidate {target}'.encode())
        binary.chmod(0o555)
        digest = hashlib.sha256(binary.read_bytes()).hexdigest()
        manifest = {
            'repo': 'core', 'kind': 'server', 'head': fingerprint['head'], 'target': target,
            'diff_sha256': diff_sha256 or fingerprint['sha256'], 'inputs_sha256': 'i' * 64, 'env_deps': {},
            'binary': str(binary), 'binary_sha256': digest,
        }
        for key in drop:
            del manifest[key]
        (directory / 'manifest.json').write_text(json.dumps(manifest))
        if register:
            registry = self.root / '.analysis/ledger-builds'
            registry.mkdir(parents=True, exist_ok=True)
            tree = {key: fingerprint[key] for key in ('head', 'sha256')}
            (registry / f'{digest}-{tree["head"]}-{tree["sha256"]}.json').write_text(
                json.dumps({'sha256': digest, 'tree': tree}))
        return binary

    def test_pin_is_accepted_for_its_registered_tree_without_building(self):
        binary = self.pin()
        self.assertEqual(regressions._release_server(self.ctx, profiles), binary)
        self.build.assert_not_called()
        evidence = self.ctx.client_evidence['regressions_server']
        self.assertEqual(evidence['sha256'], hashlib.sha256(b'candidate x86_64-unknown-linux-gnu').hexdigest())
        self.assertEqual(evidence['tree'], self.fingerprint)

    def test_explicit_pin_is_accepted_for_its_registered_tree(self):
        binary = self.pin()
        with patch.dict(os.environ, {'KRASNOKAMEN_SERVER_BINARY': str(binary)}):
            self.assertEqual(regressions._release_server(self.ctx, profiles), binary)
        self.build.assert_not_called()

    def test_pin_for_another_target_of_the_same_tree_is_never_selected(self):
        # Sorted discovery meets the Windows pin of the same tree first ('pc' < 'unknown').
        self.pin(name='a-server-x86_64-pc-windows-gnu', binary_name='krasnokamen.exe', target='x86_64-pc-windows-gnu')
        linux = self.pin(name='b-server-x86_64-unknown-linux-gnu')
        self.assertEqual(regressions._release_server(self.ctx, profiles), linux)

    def test_same_binary_pin_tracks_control_and_restore_tree(self):
        # LoaderReceipt: only harness Python is reversed, so the binaries are identical.
        # The dirty pin sorts first (the diff suffix precedes "-server").
        source = self.root / 'source'
        source.write_text('reverted control\n')
        control = self.pin(name='a-reverted-server', fingerprint=ledger.tree_fingerprint(self.root))
        candidate = self.pin(name='b-candidate-server')
        self.assertEqual(regressions._release_server(self.ctx, profiles), control)
        source.write_text('candidate\n')
        self.assertEqual(regressions._release_server(self.ctx, profiles), candidate)
        self.assertEqual(Path(self.ctx.client_evidence['regressions_server']['manifest']),
                         candidate.parent / 'manifest.json')
        with patch.dict(os.environ, {'KRASNOKAMEN_SERVER_BINARY': str(control)}):
            with self.assertRaisesRegex(RuntimeError, 'different tree.*pin-release'):
                regressions._release_server(self.ctx, profiles)

    def test_pin_with_untracked_source_uses_the_manifest_diff_not_the_ledger_hash(self):
        source = self.root / 'untracked.py'
        source.write_text('print("untracked")\n')
        fingerprint = ledger.tree_fingerprint(self.root)
        # The manifest includes the file as a Git addition; the ledger hashes its name and bytes.
        subprocess.run(['git', '-C', str(self.root), 'add', source.name], check=True)
        diff = subprocess.check_output(['git', '-C', str(self.root), 'diff', '--cached', '--binary',
                                        '--no-ext-diff', '--no-textconv', '--no-color'])
        subprocess.run(['git', '-C', str(self.root), 'rm', '--cached', '--quiet', source.name], check=True)
        diff_sha256 = hashlib.sha256(diff).hexdigest()
        self.assertNotEqual(diff_sha256, fingerprint['sha256'])
        binary = self.pin(fingerprint=fingerprint, diff_sha256=diff_sha256)
        self.assertEqual(regressions._release_server(self.ctx, profiles), binary)

    def test_explicit_pin_for_another_target_is_refused(self):
        windows = self.pin(binary_name='krasnokamen.exe', target='x86_64-pc-windows-gnu')
        with patch.dict(os.environ, {'KRASNOKAMEN_SERVER_BINARY': str(windows)}):
            with self.assertRaisesRegex(RuntimeError, "target 'x86_64-pc-windows-gnu', not this host"):
                regressions._release_server(self.ctx, profiles)
        self.build.assert_not_called()

    def test_pin_without_build_provenance_is_refused(self):
        for key in ('diff_sha256', 'inputs_sha256', 'env_deps'):
            with self.subTest(missing=key):
                binary = self.pin(name=f'pin-without-{key}', drop=(key,))
                with patch.dict(os.environ, {'KRASNOKAMEN_SERVER_BINARY': str(binary)}):
                    with self.assertRaisesRegex(RuntimeError, f'records no build provenance \\({key}\\)'):
                        regressions._release_server(self.ctx, profiles)
        self.build.assert_not_called()

    def test_relabelled_pin_is_refused(self):
        for name, origin in (('missing-source', None), ('other-tree-source', {'head': 'f' * 40, 'diff_sha256': 'e' * 64})):
            with self.subTest(source=name):
                if origin is not None:
                    (self.pins / name).mkdir()
                    (self.pins / name / 'manifest.json').write_text(json.dumps(origin))
                binary = self.pin(name=f'relabelled-from-{name}')
                manifest = binary.parent / 'manifest.json'
                manifest.write_text(json.dumps({**json.loads(manifest.read_text()), 'reused_from': name}))
                with patch.dict(os.environ, {'KRASNOKAMEN_SERVER_BINARY': str(binary)}):
                    with self.assertRaisesRegex(RuntimeError, f'relabelled pin of {name}|{name}/manifest.json'):
                        regressions._release_server(self.ctx, profiles)
        self.build.assert_not_called()

    def test_pin_reused_from_the_same_working_state_is_accepted(self):
        (self.pins / 'source-pin').mkdir()
        (self.pins / 'source-pin' / 'manifest.json').write_text(json.dumps(
            {'head': self.fingerprint['head'], 'diff_sha256': self.fingerprint['sha256']}))
        binary = self.pin()
        manifest = binary.parent / 'manifest.json'
        manifest.write_text(json.dumps({**json.loads(manifest.read_text()), 'reused_from': 'source-pin'}))
        self.assertEqual(regressions._release_server(self.ctx, profiles), binary)

    def test_pin_of_another_tree_is_refused(self):
        binary = self.pin()
        (self.root / 'source').write_text('reverted control\n')
        with patch.dict(os.environ, {'KRASNOKAMEN_SERVER_BINARY': str(binary)}):
            with self.assertRaisesRegex(RuntimeError, 'different tree.*pin-release'):
                regressions._release_server(self.ctx, profiles)
        self.build.assert_not_called()

    def test_missing_pin_is_refused_and_names_exact_pin_release_command(self):
        with self.assertRaisesRegex(RuntimeError, 'no registered pin-release server') as failure:
            regressions._release_server(self.ctx, profiles)
        self.assertIn(f'`{regressions.MEM_RUN.with_name("pin-release")} {self.root}`', str(failure.exception))
        self.assertIn('negative control needs its own reverted-tree pin', str(failure.exception))
        self.build.assert_not_called()

    def test_explicit_unregistered_pin_is_refused_without_building(self):
        binary = self.pin(register=False)
        with patch.dict(os.environ, {'KRASNOKAMEN_SERVER_BINARY': str(binary)}):
            with self.assertRaisesRegex(RuntimeError, 'cannot use KRASNOKAMEN_SERVER_BINARY.*pin-release'):
                regressions._release_server(self.ctx, profiles)
        self.build.assert_not_called()

    def test_another_tree_cannot_use_the_callers_pin(self):
        binary = self.pin()
        other = self.root.parent / 'control'
        subprocess.run(['git', 'clone', '-q', str(self.root), str(other)], check=True, capture_output=True)
        (other / 'source').write_text('control\n')
        with patch.dict(os.environ, {
                'KRASNOKAMEN_SERVER_BINARY': str(binary), 'KRASNOKAMEN_LEDGER_ROOT': str(self.root)}):
            with self.assertRaisesRegex(RuntimeError, 'different tree.*pin-release') as failure:
                regressions._release_server(self.ctx, profiles, other)
        self.assertIn(str(other), str(failure.exception))
        self.build.assert_not_called()

    def test_negative_control_accepts_only_its_own_registered_pin(self):
        other = self.root.parent / 'control'
        subprocess.run(['git', 'clone', '-q', str(self.root), str(other)], check=True, capture_output=True)
        (other / 'source').write_text('reverted control\n')
        self.root = other
        self.fingerprint = ledger.tree_fingerprint(other)
        binary = self.pin()
        self.assertEqual(regressions._release_server(self.ctx, profiles, other), binary)
        self.build.assert_not_called()

    def test_changed_pin_bytes_are_refused(self):
        binary = self.pin()
        binary.chmod(0o755)
        binary.write_bytes(b'not the pinned server')
        with patch.dict(os.environ, {'KRASNOKAMEN_SERVER_BINARY': str(binary)}):
            with self.assertRaisesRegex(RuntimeError, 'checksum mismatch.*pin-release'):
                regressions._release_server(self.ctx, profiles)
        self.build.assert_not_called()


def toml_assertion(ref, name='chase_speed_zombie'):
    return '{ "' + ref + '" = "' + name + '" }'


class ControlCoversEveryProvingRefTests(unittest.TestCase):
    """A row's control must be red on every ref it claims as proof (LEDGER-CONTROL-COVERS-ONE-REF).

    The hole this closes: a promoted row of two refs passed the control because ONE of them was red —
    a scene whose control run crashed (`failed`, no assertion verdict) still counted once the cargo
    ref flipped, and at e25d40529 that accepted a control which proved nothing about the scene.
    The helpers are looked up defensively so that on a tree without the rule these tests FAIL (an
    unimportable module or an exception would be unrunnable, and an unrunnable control proves nothing).
    """

    ROW = {'id': 'ROW', 'regression': ['cargo:t::flip', 'harness:scene-shot:scene']}

    def rule(self):
        fn = getattr(ledger, '_require_control_red', None)
        if fn is None:
            raise AssertionError('ledger keeps no rule that a control covers every proving ref')
        return fn

    def proving(self, row):
        fn = getattr(ledger, 'proving_refs', None)
        if fn is None:
            raise AssertionError('ledger has no proving_refs')
        return fn(row)

    def states(self, **overrides):
        base = {'cargo:t::flip': {'state': 'red', 'detail': 'FAIL'},
                'harness:scene-shot:scene': {'state': 'red', 'detail': 'assertion failed: speed'}}
        base.update(overrides)
        return base

    def test_every_ref_red_passes_without_a_proving_list(self):
        self.rule()('ROW', self.states(), self.proving(self.ROW))

    def test_an_unrunnable_run_never_counts_as_red(self):
        for state in ('unrunnable', 'needs-real-client', 'unproven-panic', 'fixture-failure'):
            with self.subTest(state=state):
                with self.assertRaisesRegex(ledger.Refused, 'not red on every proving ref'):
                    self.rule()('ROW', self.states(**{'harness:scene-shot:scene': {'state': state}}),
                                self.proving(self.ROW))

    def test_a_missing_entry_is_not_red(self):
        with self.assertRaisesRegex(ledger.Refused, 'no result for this ref'):
            self.rule()('ROW', {'cargo:t::flip': {'state': 'red'}}, self.proving(self.ROW))

    def test_a_row_may_name_the_refs_that_prove_it(self):
        row = {**self.ROW, 'proving_refs': ['harness:scene-shot:scene']}
        control = self.states(**{'harness:scene-shot:scene': {'state': 'red', 'detail': 'assertion failed: speed'},
                                 'cargo:t::flip': {'state': 'green', 'detail': ''}})
        self.assertEqual(list(self.proving(row)), ['harness:scene-shot:scene'])
        self.rule()('ROW', control, self.proving(row))

    def test_a_named_ref_still_has_to_be_red(self):
        row = {**self.ROW, 'proving_refs': ['harness:scene-shot:scene']}
        with self.assertRaisesRegex(ledger.Refused, 'harness:scene-shot:scene=unrunnable'):
            self.rule()('ROW', self.states(**{'harness:scene-shot:scene': {'state': 'unrunnable'}}),
                        self.proving(row))

    def test_proving_refs_must_name_registered_refs(self):
        for named in (['harness:scene-shot:other'], [], 'harness:scene-shot:scene'):
            with self.subTest(named=named):
                with self.assertRaisesRegex(ledger.Refused, 'proving_refs'):
                    self.proving({**self.ROW, 'proving_refs': named})

    def test_the_default_is_every_ref(self):
        self.assertEqual(list(self.proving(self.ROW)), self.ROW['regression'])

    def test_a_real_client_row_cannot_drop_its_scene(self):
        row = {'id': 'ROW', 'area': 'client', 'repro': 'client',
               'regression': ['cargo:t::flip', 'harness:scene-shot:issue1-19-hostile-motion'],
               'proving_refs': ['cargo:t::flip']}
        control = {'cargo:t::flip': {'state': 'red', 'detail': 'FAIL'},
                   'harness:scene-shot:issue1-19-hostile-motion': {'state': 'green', 'detail': ''}}
        with self.assertRaisesRegex(ledger.Refused, 'at least one graphical ref stays proving'):
            self.rule_choice()('ROW', row, control)

    def test_an_excluded_ref_that_flips_must_be_named(self):
        row = {**self.ROW, 'proving_refs': ['harness:scene-shot:scene']}
        with self.assertRaisesRegex(ledger.Refused, 'excluded ref must be green'):
            self.rule_choice()('ROW', row, self.states())

    def rule_choice(self):
        fn = getattr(ledger, '_check_proving_choice', None)
        if fn is None:
            raise AssertionError('ledger lets proving_refs drop a ref that flips')
        return fn


class ToolingReversalTests(LedgerToolTests):
    """Tooling reversals remain subject to the existing real-client policy."""

    REF = 'python:tools.harness.test_script:ScriptTests.test_guard'

    def scratch_tooling(self, *, area='harness', repro='manual', with_crate=False, refs=None):
        directory = tempfile.TemporaryDirectory()
        self.addCleanup(directory.cleanup)
        root = Path(directory.name) / 'repo'
        for part in ('tools/dev', 'tools/harness', 'docs/bugs'):
            (root / part).mkdir(parents=True)
        self.git(root, 'init', '-q')
        (root / 'tools/dev/scene-slot.sh').write_text('echo buggy\n')
        (root / 'tools/harness/test_script.py').write_text(
            'import unittest\n\n\nclass ScriptTests(unittest.TestCase):\n'
            '    def test_guard(self):\n        self.assertEqual("fixed", "fixed")\n')
        if with_crate:
            (root / 'crates/demo/src').mkdir(parents=True)
            (root / 'crates/demo/Cargo.toml').write_text('[package]\nname = "demo"\nversion = "0.1.0"\n')
            (root / 'crates/demo/src/lib.rs').write_text('value = buggy\n')
        self.git(root, 'add', '-A')
        self.git(root, 'commit', '-qm', 'base')
        (root / 'tools/dev/scene-slot.sh').write_text('echo fixed\n')
        if with_crate:
            (root / 'crates/demo/src/lib.rs').write_text('value = fixed\n')
        self.git(root, 'add', '-A')
        self.git(root, 'commit', '-qm', 'fix')
        self.fix = self.git(root, 'rev-parse', 'HEAD')
        ledger.write_rows(root, f'''[[bug]]
id = "TOOL"
title = "tooling"
area = "{area}"
repro = "{repro}"
severity = "major"
status = "open"
source = "s"
fix_commit = "{self.fix}"
regression = {json.dumps(refs or [self.REF])}
''')
        self.git(root, 'add', '-A')
        self.git(root, 'commit', '-qm', 'ledger')
        self.root = root
        self.artifacts = Path(directory.name) / 'artifacts'
        self.artifacts.mkdir()
        return root

    def script_runner(self, seen=None):
        def run(ctx, refs, tree, client):
            text = (tree / 'tools/dev/scene-slot.sh').read_text()
            if seen is not None:
                seen.append(text)
            reverted = 'buggy' in text
            entry = {'state': ledger.RED if reverted else ledger.GREEN,
                     'detail': 'test assertion failed' if reverted else '',
                     'assertion': {'file': 'tools/harness/test_script.py', 'line': 6, 'error': 'AssertionError'}}
            return {ref: entry for ref in refs}
        return run

    def promote_row(self, runner, **kwargs):
        return ledger.promote('TOOL', root=self.root, ctx=profiles.ProfileContext(self.artifacts),
                              runner=runner, **{'test_lister': no_tests, **kwargs})

    def test_a_tools_only_python_row_promotes_on_its_reversal(self):
        root = self.scratch_tooling(repro='source')
        seen = []
        try:
            receipt = self.promote_row(self.script_runner(seen))
        except ledger.Refused as error:
            self.fail(str(error))
        self.assertEqual(receipt['control'], 'reversed_fix_hunks')
        self.assertEqual(receipt['reversed_files'], ['tools/dev/scene-slot.sh'])
        self.assertEqual(seen, ['echo buggy\n', 'echo fixed\n'])
        self.assertEqual(ledger.load_rows(root)[0]['status'], 'fixed')

    def test_a_manual_tools_row_still_needs_a_real_client_check(self):
        self.scratch_tooling()
        with self.assertRaisesRegex(ledger.Refused, 'client-surface row has no real-client harness ref'):
            self.promote_row(self.script_runner())
        self.assertIn('status = "open"', ledger.document(self.root))

    def test_a_python_only_fix_outside_a_harness_row_still_needs_a_real_client_check(self):
        self.scratch_tooling(area='gameplay')
        try:
            self.promote_row(self.script_runner())
        except ledger.Refused as error:
            self.assertIn('client-surface row has no real-client harness ref', str(error))
        else:
            self.fail('a gameplay row with a python-only ref set must keep its real-client requirement')

    def test_a_mixed_ref_row_keeps_the_real_client_requirement(self):
        self.scratch_tooling(refs=[self.REF, 'cargo:demo:demo_tests::guard'])
        try:
            self.promote_row(self.script_runner())
        except ledger.Refused as error:
            self.assertIn('client-surface row has no real-client harness ref', str(error))
        else:
            self.fail('one non-python ref keeps the row on the real-client rule')

    def test_a_python_ref_outside_tools_keeps_the_real_client_requirement(self):
        self.scratch_tooling(refs=['python:scripts.test_script:ScriptTests.test_guard'])
        with self.assertRaisesRegex(ledger.Refused, 'client-surface row has no real-client harness ref'):
            self.promote_row(self.script_runner())

