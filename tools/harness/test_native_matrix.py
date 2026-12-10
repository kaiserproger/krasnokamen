"""Fail-closed native wave selection and canonical receipt-to-ledger tests."""
import hashlib
import json
import os
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path
from types import SimpleNamespace
from unittest.mock import Mock, patch

from tools.harness import ledger, wal_frame
from tools.harness.backends import native_matrix, native_matrix_custody, native_v2
from tools.harness.backends.protocol_lifecycle import ProtocolServer, transfer_publication_proof
from tools.harness.backends.probe_steps import ProbeSteps
from tools.harness.matrix_api import MatrixContext, MissingCapability


class NativeMatrixTests(unittest.TestCase):
    def test_keep_inventory_rejects_server_ground_copy_outside_respawn_view(self):
        passed = "Test passed\n"
        duplicate = "Test failed. Count: 1\n"
        cases = (
            (passed, passed, None),
            (duplicate, passed, "no_diamond_drop_at_death"),
            (passed, duplicate, "nothing_dropped"),
            ("", passed, "keepInventory: no definite death-drop census"),
        )
        for before, after, error in cases:
            with self.subTest(before=before, after=after), tempfile.TemporaryDirectory() as directory:
                inventory = []
                player = {"on_ground": True, "x": 192.5, "y": 100., "z": -447.5,
                          "health": 20, "experience_level": 20}
                replies = iter((before, after))

                def console(command):
                    if command.startswith("give "):
                        inventory.append({"item_id": "minecraft:diamond", "slot": 0, "count": 2})
                    elif command.startswith("kill "):
                        player["health"] = 0
                    elif command.startswith('execute positioned 192.5 100.5 -447.5 unless entity '):
                        return next(replies)
                    return ""

                def call(name, _args):
                    if name == "minecraft_respawn":
                        player.update(x=240.5, health=20)
                    if name == "minecraft_observe":
                        return {"in_play": True, "player": dict(player), "inventory": list(inventory),
                                "screen": {"open": False}}
                    if name == "minecraft_wait_for_no_visible_item":
                        # The server copy isn't in the respawned client's tracking range.
                        return {"matched": True, "visible": False, "item_id": "minecraft:diamond"}
                    return {"matched": True}

                steps = ProbeSteps(SimpleNamespace(call_tool=call), Path(directory), 20, "keep-inventory")
                lane = SimpleNamespace(names=["NativeMx0"], steps=steps, console=console,
                                       custody_boundary=Mock())
                scenario = {"subject": "death_respawn.keep_inventory_true"}
                if error:
                    expected = MissingCapability if not before else RuntimeError
                    with self.assertRaisesRegex(expected, error):
                        native_matrix_custody.run(lane, scenario)
                else:
                    native_matrix_custody.run(lane, scenario)
                    self.assertIs(steps.report["assertions"]["nothing_dropped"], True)

    def test_unoverridden_wave_uses_frozen_matrix_and_receipt_paths(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            specs = root / 'tools/harness/matrix_specs'
            specs.mkdir(parents=True)
            binary = root / 'server'
            binary.write_bytes(b'server')
            row = {'id': 'case', 'subject': 'containers.chest', 'origin': 'full', 'context': {
                'client_kind': 'native_windows', 'network_condition': 'normal',
                'server_lifecycle': 'steady', 'player_count': '1',
                'game_mode': 'survival', 'dimension': 'overworld'}}
            matrix = json.dumps({'scenarios': [row]}).encode()
            (specs / 'matrix.yaml').write_bytes(matrix)
            (specs / 'MATRIX_FREEZE.json').write_text(json.dumps({
                'matrix_yaml_sha256': hashlib.sha256(matrix).hexdigest(), 'wave1_ids': ['case']}))
            artifact = root / 'artifact'
            ctx = SimpleNamespace(extra_args=[], client='native', windowed=True, server_bin=binary,
                plugins_dir=root, timeout_seconds=5, artifact_dir=artifact, client_evidence={})
            with patch.dict(os.environ, clear=True), \
                 patch.object(native_matrix.runtime, 'REPO_ROOT', root), \
                 patch.object(native_matrix.native_client, 'resolve_binary', return_value=binary):
                try:
                    with self.assertRaisesRegex(RuntimeError, 'native matrix incomplete'):
                        native_matrix.run(ctx)
                except SystemExit as error:
                    self.fail(f'canonical wave refused to start without matrix/path overrides: {error}')
            self.assertIs(ctx.client_evidence['matrix_full_run'], True)
            self.assertEqual(ctx.client_evidence['verdicts'], {'26.3.case': False, 'all': False})
            matrix_receipt = ctx.client_evidence['matrix']
            self.assertEqual(matrix_receipt['ledger'], str(artifact / 'matrix-ledger.jsonl'))
            self.assertEqual(matrix_receipt['run_root'], str(artifact / 'matrix-runs'))
            native_matrix.record_receipt({'details': ctx.client_evidence}, artifact / 'result.json')
            self.assertEqual(json.loads((artifact / 'matrix-ledger.jsonl').read_text())['status'], 'blocked')

    def test_authenticate_waits_for_account_prompt_before_one_command(self):
        class Client:
            def __init__(self, states):
                self.states = list(states)
                self.sent = []
                self.prompt_seen = False
                self.command_prompt_seen = []

            def call_tool(self, name, arguments=None):
                if name == 'minecraft_wait_for_play':
                    return {'in_play': True}
                if name == 'minecraft_wait_for_state_change':
                    return {}
                if name == 'minecraft_observe':
                    state = self.states.pop(0)
                    if any('/login <password>' in line or '/register <password> <password>' in line
                           for line in state['recent_chat']):
                        self.prompt_seen = True
                    return state
                if name == 'minecraft_send_chat':
                    self.sent.append(arguments['message'])
                    self.command_prompt_seen.append(self.prompt_seen)
                    return {}
                raise AssertionError(name)

        cases = (
            ('Войдите /login <пароль> / Log in: /login <password>', 'login native-matrix-test'),
            ('Зарегистрируйтесь /register <пароль> <пароль> / Register: /register <password> <password>',
             'register native-matrix-test native-matrix-test'),
        )
        for prompt, expected in cases:
            with self.subTest(prompt=prompt), tempfile.TemporaryDirectory() as directory:
                states = [
                    {'in_play': True, 'state_version': 1, 'recent_chat': []},
                    {'in_play': True, 'state_version': 2, 'recent_chat': ['Подождите / Please wait']},
                    {'in_play': True, 'state_version': 3, 'recent_chat': [prompt]},
                    {'in_play': True, 'state_version': 4,
                     'recent_chat': ['Вход выполнен / Successfully logged in', prompt]},
                ]
                client = Client(states)
                lane = object.__new__(native_matrix.Lane)
                lane.host = SimpleNamespace(enabled_plugins={'krasnokamen-auth'})
                lane.timeout = 1
                lane.directory = Path(directory)
                lane.round = 2
                lane.authenticate(client, 'NativeMx0')
                self.assertEqual(client.sent, [expected])
                self.assertEqual(client.command_prompt_seen, [True])
                self.assertEqual(client.states, [])

    def test_wave_never_credits_missing_slow_or_restart_gap_health(self):
        from unittest.mock import MagicMock

        baseline = {'latest_tick': 10, 'source_skipped_ticks_total': 0,
                    'instance_started_unix_ns': 42}
        good = dict(baseline, latest_tick=11, after_tick=10, overrun=False,
                    samples=[{'tick': 11, 'wall_us': 1000}])
        for fault, expected in (('none', 'pass'), ('slow', 'fail'),
                                ('missing', 'blocked'), ('log', 'fail'), ('restart_gap', 'blocked')):
            with self.subTest(fault=fault), tempfile.TemporaryDirectory() as directory:
                root = Path(directory)
                binary = root / 'server'
                binary.write_bytes(b'server')
                log = root / 'server.log'
                log.write_text('INFO ready\n')
                row = {'id': 'case', 'subject': 'containers.chest', 'origin': 'full', 'context': {
                    'client_kind': 'native_linux', 'network_condition': 'normal',
                    'server_lifecycle': 'steady', 'player_count': '1',
                    'game_mode': 'survival', 'dimension': 'overworld'}}
                matrix = root / 'matrix.json'
                matrix.write_text(json.dumps({'scenarios': [row]}))
                ctx = SimpleNamespace(extra_args=['--matrix', str(matrix), '--ledger', str(root/'ledger'),
                    '--run-root', str(root/'runs')], client='native', windowed=True, server_bin=binary,
                    plugins_dir=root, timeout_seconds=5, artifact_dir=root/'artifact',
                    client_evidence={}, commands=[], cwds=[], exits=[], logs=[])
                ticks = iter((1, 2))
                host = SimpleNamespace(enabled_plugins=[], running=True, _process=object(), log_path=log,
                    dashboard_full_stats=lambda: {'simulation_tick': next(ticks),
                        'tick': {'source_tick': 2, 'samples': 1, 'p50_us': 1000}})
                client = SimpleNamespace(call_tool=lambda name, *args:
                    {'status': 'ok'} if name == 'minecraft_wait_ticks' else {'in_play': True})
                lane = SimpleNamespace(host=host, clients=[client])
                manager = MagicMock()
                manager.__enter__.return_value = lane
                manager.__exit__.return_value = False
                final = dict(good)
                if fault == 'slow':
                    final['samples'] = [{'tick': 11, 'wall_us': 50000}]
                elif fault == 'missing':
                    final['samples'] = []

                def action(lane, scenario):
                    if fault == 'restart_gap':
                        lane.health.restart_boundaries.append({'kind': 'clean'})

                def capture(*args):
                    if fault == 'log':
                        log.write_text('ERROR during final capture\n')

                with patch.object(native_matrix.native_client, 'resolve_binary', return_value=binary), \
                     patch.object(native_matrix.native_client, 'capture', side_effect=capture), \
                     patch.object(native_matrix, 'Lane', return_value=manager), \
                     patch.object(native_matrix, 'storage', side_effect=action), \
                     patch.object(native_matrix.HealthInterval, '_snapshot', side_effect=[baseline, final]), \
                     patch('tools.harness.matrix_execution.select_plugin_profile', return_value=([], None)), \
                     patch('tools.harness.matrix_execution.copy_plugins', return_value=[]), \
                     patch('tools.harness.matrix_execution.plugin_set_fingerprint', return_value='sha'):
                    if expected == 'pass':
                        native_matrix.run(ctx)
                    else:
                        with self.assertRaisesRegex(RuntimeError, 'native matrix incomplete'):
                            native_matrix.run(ctx)
                self.assertEqual(ctx.client_evidence['matrix']['rows'][0]['status'], expected,
                                 f'wave credited incomplete or unhealthy action interval: {fault}')

    def test_run_classifies_startup_and_oracle_exceptions(self):
        import yaml
        from types import SimpleNamespace
        from unittest.mock import MagicMock
        with tempfile.TemporaryDirectory() as directory:
            root=Path(directory)
            binary=root/'server'; binary.write_bytes(b'server')
            row={'id':'case','subject':'containers.chest','origin':'full','context':{
                'client_kind':'native_linux','network_condition':'normal',
                'server_lifecycle':'steady','player_count':'1','game_mode':'survival',
                'dimension':'overworld'}}
            matrix=root/'matrix.json'; matrix.write_text(json.dumps({'scenarios':[row]}))
            for startup,expected in ((True,'blocked'),(False,'fail')):
                run_root=root/('startup' if startup else 'oracle')
                ctx=SimpleNamespace(extra_args=['--matrix',str(matrix),'--ledger',str(root/'ledger'),
                    '--run-root',str(run_root)],client='native',windowed=True,server_bin=binary,
                    plugins_dir=root,timeout_seconds=5,artifact_dir=root/'artifact',
                    client_evidence={},commands=[],cwds=[],exits=[],logs=[])
                host=SimpleNamespace(enabled_plugins=[], log_path=root/'server.log')
                lane=SimpleNamespace(host=host,clients=[object()])
                manager=MagicMock()
                manager.__enter__.side_effect=RuntimeError('missing block_collision_shapes') if startup else None
                manager.__enter__.return_value=lane
                manager.__exit__.return_value=False
                with patch.object(native_matrix.native_client,'resolve_binary',return_value=binary), \
                     patch.object(native_matrix,'Lane',return_value=manager), \
                     patch.object(native_matrix,'HealthInterval',return_value=SimpleNamespace(segments=[],restart_boundaries=[])), \
                     patch.object(native_matrix,'storage',side_effect=AssertionError('oracle failed')) as oracle, \
                     patch('tools.harness.matrix_execution.select_plugin_profile',return_value=([],None)), \
                     patch('tools.harness.matrix_execution.copy_plugins',return_value=[]), \
                     patch('tools.harness.matrix_execution.plugin_set_fingerprint',return_value='sha'):
                    with self.assertRaisesRegex(RuntimeError,'native matrix incomplete'):
                        native_matrix.run(ctx)
                if startup:
                    oracle.assert_not_called()
                else:
                    oracle.assert_called_once()
                self.assertEqual(ctx.client_evidence['matrix']['rows'][0]['status'],expected)
                receipt={'details':{'matrix':ctx.client_evidence['matrix']}}
                native_matrix.record_receipt(receipt,run_root/'result.json')
                summary=yaml.safe_load((run_root/'summary.yaml').read_text())
                self.assertEqual(summary['executed'],0 if startup else 1)
                self.assertEqual(summary['fail'],0 if startup else 1)

    def test_health_rejects_dead_server_errors_missing_metrics_and_disconnect(self):
        from types import SimpleNamespace
        from tools.harness.backends.probe_steps import ProbeSteps
        with tempfile.TemporaryDirectory() as directory:
            log=Path(directory)/'server.log'
            log.write_text('INFO ready\n')
            current=[0]
            tick={'samples':10,'p50_us':49000,'source_tick':2}
            def stats():
                current[0]+=1
                return {'simulation_tick':current[0], 'tick':tick}
            host=SimpleNamespace(running=True,log_path=log,dashboard_full_stats=stats)
            client=SimpleNamespace(call_tool=lambda name,*args:
                {'status':'ok'} if name=='minecraft_wait_ticks' else {'in_play':True})
            lane=SimpleNamespace(host=host,clients=[client])
            def check():
                current[0]=0
                steps=ProbeSteps(client,Path(directory),10,'health')
                native_matrix.check_health(lane,steps)
                return steps.report['assertions']
            self.assertTrue(all(check().values()))
            for message in ('ERROR broken', 'thread panicked'):
                log.write_text(message)
                with self.assertRaisesRegex(RuntimeError,'server_no_error_or_panic'):
                    check()
            log.write_text('')
            host.running=False
            with self.assertRaisesRegex(RuntimeError,'server_alive'):
                check()
            host.running=True
            for invalid in ({'source_tick':2}, {'samples':0,'p50_us':1,'source_tick':2},
                            {'samples':1,'p50_us':50000,'source_tick':2}):
                tick.clear(); tick.update(invalid)
                current[0]=0
                with self.assertRaisesRegex(RuntimeError,'server_mspt_below_50'):
                    check()
            tick.update({'samples':1,'p50_us':1,'source_tick':2})
            current[0]=0
            lane.clients=[]
            with self.assertRaisesRegex(RuntimeError,'clients_present'):
                check()
            lane.clients=[client]
            client.call_tool=lambda *args:{}
            with self.assertRaisesRegex(RuntimeError,'client_0_in_play'):
                check()

    def test_health_rejects_frozen_server_despite_client_ticks(self):
        from types import SimpleNamespace
        from tools.harness.backends.probe_steps import ProbeSteps
        with tempfile.TemporaryDirectory() as directory:
            log=Path(directory)/'server.log'
            log.write_text('INFO ready\n')
            host=SimpleNamespace(running=True,log_path=log,dashboard_full_stats=lambda:{
                'simulation_tick':1,'tick':{'source_tick':1,'samples':2,'p50_us':1}})
            client=SimpleNamespace(call_tool=lambda name,*args:
                {'status':'ok'} if name=='minecraft_wait_ticks' else {'in_play':True})
            lane=SimpleNamespace(host=host,clients=[client])
            steps=ProbeSteps(client,Path(directory),10,'health')
            with patch.object(steps,'remaining',side_effect=[1,1,TimeoutError('frozen')]):
                with self.assertRaisesRegex(TimeoutError,'frozen'):
                    native_matrix.check_health(lane,steps)

    def test_first_mspt_breach_persists_raw_neighbours_before_raising(self):
        baseline = {'latest_tick': 10, 'source_skipped_ticks_total': 3,
                    'instance_started_unix_ns': 42}
        samples = [{'tick': tick, 'wall_us': 50000 if tick == 17 else 1000,
                    'wall_start_unix_ns': tick * 1000000,
                    'phase_us': {'journal_queue': tick}, 'extra': [tick]}
                   for tick in range(11, 25)]
        response = {'latest_tick': 24, 'source_skipped_ticks_total': 3, 'after_tick': 10,
                    'instance_started_unix_ns': 42, 'overrun': False, 'samples': samples}
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            host = SimpleNamespace(running=True, _process=object())
            with patch.object(native_matrix.HealthInterval, '_snapshot', side_effect=[baseline, response]) as snapshot:
                health = native_matrix.HealthInterval(host, root, 'case-identity')
                with self.assertRaises(RuntimeError) as error:
                    health.finish()
            self.assertEqual(str(error.exception), 'always_oracle:tick_mspt_at_least_50:17:50000')
            self.assertEqual(snapshot.call_args_list[1].args, (10,))
            evidence = json.loads((root / 'mspt-breach.json').read_text())
            self.assertEqual(evidence['scenario_id'], 'case-identity')
            self.assertEqual(evidence['baseline'], baseline)
            self.assertEqual(evidence['offending_tick'], 17)
            self.assertEqual(evidence['samples'], samples[1:12])
            self.assertEqual(evidence['response'], {k: v for k, v in response.items() if k != 'samples'})
            self.assertEqual(health.segments, [])
            first_artifact = (root / 'mspt-breach.json').read_bytes()
            health.segments.append({'samples': [{'tick': 16, 'wall_us': 1000}]})
            capture = SimpleNamespace(path=root / 'tick-health-0.bin',
                                      tail=lambda tick, wall: [{'tick': 17, 'wall_us': 60000}])
            with self.assertRaisesRegex(RuntimeError, '^always_oracle:tick_mspt_at_least_50:17:60000$'):
                health.observe_exit({'kind': 'clean'}, capture, 0, -1)
            self.assertEqual((root / 'mspt-breach.json').read_bytes(), first_artifact)

    def test_mspt_evidence_write_error_preserves_breach_exception(self):
        baseline = {'latest_tick': 10, 'source_skipped_ticks_total': 0,
                    'instance_started_unix_ns': 42}
        response = baseline | {'latest_tick': 11, 'after_tick': 10, 'overrun': False,
                               'samples': [{'tick': 11, 'wall_us': 50000}]}
        with tempfile.TemporaryDirectory() as directory:
            host = SimpleNamespace(running=True, _process=object())
            with patch.object(native_matrix.HealthInterval, '_snapshot', side_effect=[baseline, response]), \
                 patch.object(Path, 'write_text', side_effect=OSError('disk full')):
                health = native_matrix.HealthInterval(host, Path(directory), 'case')
                with self.assertRaises(RuntimeError) as error:
                    health.finish()
            self.assertEqual(str(error.exception), 'always_oracle:tick_mspt_at_least_50:11:50000')
            self.assertIn('mspt-breach.json', error.exception.__notes__[0])
            self.assertIn('disk full', error.exception.__notes__[0])

    def test_mspt_breach_stops_before_sigkill_boundary(self):
        baseline = {'latest_tick': 10, 'source_skipped_ticks_total': 0,
                    'instance_started_unix_ns': 42}
        response = baseline | {'latest_tick': 11, 'after_tick': 10, 'overrun': False,
                               'samples': [{'tick': 11, 'wall_us': 50000}]}
        with tempfile.TemporaryDirectory() as directory:
            host = object.__new__(native_matrix._NativeServer)
            host.lane = SimpleNamespace()
            host._tick_health = None
            process = SimpleNamespace(poll=lambda: None)
            host._process = process
            with patch.object(native_matrix.HealthInterval, '_snapshot', side_effect=[baseline, response]), \
                 patch.object(native_matrix.ProtocolServer, 'kill9_restart') as kill:
                host.lane.health = native_matrix.HealthInterval(host, Path(directory), 'case')
                with self.assertRaisesRegex(RuntimeError, '^always_oracle:tick_mspt_at_least_50:11:50000$'):
                    host.kill9_restart()
                kill.assert_not_called()
                self.assertEqual(host.lane.health.restart_boundaries, [])


    def test_health_interval_requires_live_complete_below_budget_samples_and_clean_log(self):
        baseline = {'latest_tick': 10, 'source_skipped_ticks_total': 0,
                    'instance_started_unix_ns': 42}
        good = {'latest_tick': 12, 'source_skipped_ticks_total': 0, 'after_tick': 10,
                'instance_started_unix_ns': 42, 'overrun': False,
                'samples': [{'tick': 11, 'wall_us': 1000}, {'tick': 12, 'wall_us': 49999}]}
        with tempfile.TemporaryDirectory() as directory:
            log = Path(directory) / 'server.log'
            log.write_text('2026-11-29T18:53:17Z  WARN mc_edge::server: connection closed error=EOF\n')
            host = SimpleNamespace(running=True, _process=object(), log_path=log)
            with patch.object(native_matrix.HealthInterval, '_snapshot', return_value=baseline | {'latest_tick': None}):
                with self.assertRaisesRegex(MissingCapability, 'missing_load_metrics_baseline'):
                    native_matrix.HealthInterval(host, Path(directory), 'case')
            with patch.object(native_matrix.HealthInterval, '_snapshot', side_effect=[baseline, good]):
                health = native_matrix.HealthInterval(host, Path(directory), 'case')
                health.finish()
                health.verify_log()
            self.assertEqual(health.segments[0]['samples'], good['samples'])
            for bad in (
                good | {'samples': []},
                good | {'overrun': True},
                good | {'after_tick': 9},
                good | {'source_skipped_ticks_total': 1},
                good | {'samples': [{'tick': 12, 'wall_us': 1}]},
                good | {'samples': [{'tick': 11, 'wall_us': 1}, {'tick': 13, 'wall_us': 1}]},
                good | {'samples': [{'tick': 11}]},
                good | {'instance_started_unix_ns': 43},
            ):
                with self.subTest(bad=bad), patch.object(native_matrix.HealthInterval, '_snapshot',
                                                         side_effect=[baseline, bad]):
                    health = native_matrix.HealthInterval(host, Path(directory), 'case')
                    with self.assertRaises(MissingCapability):
                        health.finish()
                    self.assertFalse((Path(directory) / 'mspt-breach.json').exists())
            slow = good | {'samples': [{'tick': 11, 'wall_us': 50000}]}
            with patch.object(native_matrix.HealthInterval, '_snapshot', side_effect=[baseline, slow]):
                health = native_matrix.HealthInterval(host, Path(directory), 'case')
                with self.assertRaisesRegex(RuntimeError, 'tick_mspt_at_least_50'):
                    health.finish()
            with patch.object(native_matrix.HealthInterval, '_snapshot', return_value=baseline):
                health = native_matrix.HealthInterval(host, Path(directory), 'case')
            host.running = False
            with self.assertRaisesRegex(RuntimeError, 'server_not_alive'):
                health.finish()
            host.running = True
            host._process = object()
            with self.assertRaisesRegex(RuntimeError, 'server_not_alive'):
                health.finish()
            for message in ('ERROR plugin failure', 'thread panicked at source',
                            '2026-11-29T18:53:17Z \x1b[31mERROR\x1b[0m mc_edge::server: halted'):
                log.write_text(message)
                with self.assertRaisesRegex(RuntimeError, 'server_log_error'):
                    health.verify_log()

    def test_bad_health_prevents_restart(self):
        from unittest.mock import Mock

        lane = native_matrix.Lane(SimpleNamespace(), {'context': {'server_lifecycle': 'steady'}},
                                  Path('/unused'), Path('/unused/server'), Path('/unused/client'), 26301, 30)
        lane.health = Mock(restart_boundaries=[])
        lane.health.finish.side_effect = RuntimeError('bad health')
        with patch.object(ProtocolServer, 'kill9_restart') as restart:
            with self.assertRaisesRegex(RuntimeError, 'bad health'):
                lane.restart(crash=True)
        restart.assert_not_called()

    def test_shared_domain_restarts_require_complete_exit_witness(self):
        from tools.harness import runtime

        def baseline(tick, instance):
            return {'latest_tick': tick, 'source_skipped_ticks_total': 0,
                    'instance_started_unix_ns': instance}

        def sample(after, instance):
            return dict(baseline(after + 1, instance), after_tick=after, overrun=False,
                        samples=[{'tick': after + 1, 'wall_us': 1000}])

        # Use actual process exit and SIGKILL. The fixture publishes one more
        # tick after the HTTP anchor; dropping its sample must not hide it.
        worker = """
import os, struct, sys
path = os.environ.get('KRASNOKAMEN_TICK_HEALTH_FIFO')
stream = open(path, 'wb', buffering=0) if path else None
if stream is not None:
    stream.write(struct.pack('<QQQQQQ', 11, 0, 11, 1001, 12, 0))
    if sys.argv[1] not in ('lost', 'gap'):
        stream.write(struct.pack('<QQ', 12, 50001 if sys.argv[1] == 'slow' else 2601))
    if sys.argv[1] == 'gap':
        stream.write(struct.pack('<QQQQ', 13, 0, 13, 1001))
if sys.argv[2] == 'True' and sys.argv[1] == 'successor_error':
    print('ERROR successor recovery error', flush=True)
print(f'witness ready {os.getpid()}', flush=True)
sys.stdin.readline()
"""

        def ready(port, limit, process, *, log_path):
            def reached():
                text = log_path.read_text()
                return f'witness ready {process.pid}' in text, text
            runtime.wait_for_path_condition(log_path, limit, reached, process=process)

        def console(host, *args, **kwargs):
            host._process.stdin.write(b'stop\n')
            host._process.stdin.flush()

        for operation, kind, fault in (
            ('clean_restart', 'clean', 'none'),
            ('reconfigure', 'clean', 'none'),
            ('kill9_restart', 'kill9', 'none'),
            ('kill9_restart', 'kill9', 'successor_error'),
            ('kill9_restart', 'kill9', 'lost'),
            ('kill9_restart', 'kill9', 'gap'),
            ('clean_restart', 'clean', 'slow'),
        ):
            with self.subTest(operation=operation, fault=fault), tempfile.TemporaryDirectory() as directory:
                root = Path(directory)
                run = SimpleNamespace(commands=[], cwds=[], exits=[], logs=[])
                row = {'context': {'server_lifecycle': 'steady'}}
                lane = native_matrix.Lane(run, row, root, Path(sys.executable), root/'client', 26301, 5)
                host = MatrixContext(row, lane.host, [], root).server
                host.vanilla_data = host.plugins_dir = root
                host.dashboard_port = 26302

                def spawn(argv, **kwargs):
                    return subprocess.Popen([sys.executable, '-c', worker, fault, str(lane.round > 0)], **kwargs)

                def restart():
                    if operation == 'reconfigure':
                        host.reconfigure({'server': {'max_players': 4}})
                    else:
                        getattr(host, operation)()

                with patch.object(runtime, 'start_server', side_effect=spawn), \
                     patch.object(runtime, 'wait_port', side_effect=ready), \
                     patch.object(native_matrix.ProtocolServer, 'console', console), \
                     patch.object(native_matrix.HealthInterval, '_snapshot',
                                  side_effect=[baseline(10, 42), sample(10, 42),
                                               baseline(11, 43), sample(11, 43)]), host:
                    host.start()
                    lane.health = native_matrix.HealthInterval(host, root, 'case')
                    if fault in {'lost', 'gap'}:
                        with self.assertRaisesRegex(MissingCapability, 'missing_terminal_tick_sample:12'):
                            restart()
                        with self.assertRaisesRegex(MissingCapability, 'final_tick_to_server_stop_unobservable'):
                            lane.health.require_complete()
                        continue
                    if fault == 'slow':
                        with self.assertRaisesRegex(RuntimeError, '^always_oracle:tick_mspt_at_least_50:12:50000$'):
                            restart()
                        evidence = json.loads((root / 'mspt-breach.json').read_text())
                        self.assertEqual(evidence['scenario_id'], 'case')
                        self.assertEqual(evidence['baseline'], baseline(10, 42))
                        self.assertEqual(evidence['offending_tick'], 12)
                        self.assertEqual(evidence['samples'], [{'tick': 12, 'wall_us': 50000}])
                        self.assertEqual(evidence['final_http_sample'], {'tick': 11, 'wall_us': 1000})
                        self.assertEqual(evidence['boundary_kind'], 'clean')
                        self.assertEqual(evidence['exit_code'], 0)
                        self.assertEqual(evidence['capture'], str(root / 'tick-health-0.bin'))
                        continue
                    restart()
                    lane.health.finish()
                    lane.health.require_complete()
                    boundary, = lane.health.restart_boundaries
                    self.assertEqual(boundary['kind'], kind)
                    self.assertEqual(boundary['exit_code'], -9 if kind == 'kill9' else 0)
                    self.assertEqual(boundary['final_http_tick'], 11)
                    self.assertEqual(boundary['terminal_tick'], 12)
                    self.assertEqual(boundary['shutdown_samples'], [{'tick': 12, 'wall_us': 2600}])
                    self.assertEqual([segment['last_tick'] for segment in lane.health.segments], [11, 12])
                    if fault == 'successor_error':
                        with self.assertRaisesRegex(RuntimeError, 'server_log_error:ERROR successor recovery error'):
                            lane.health.verify_log()


    def test_native_selection_preserves_windows_as_explicit_blockers(self):
        rows = [{"id": "linux", "context": {"client_kind": "native_linux"}},
                {"id": "windows", "context": {"client_kind": "native_windows"}},
                {"id": "java", "context": {"client_kind": "vanilla_java_26_1_2"}}]
        self.assertEqual([row["id"] for row in native_matrix.select(rows)], ["linux", "windows"])

    def test_row_verdicts_distinguish_declared_blockers_and_failures(self):
        details = {'verdicts': {}, 'blocked_rows': [], 'failed_rows': []}
        declared = {'windows': 'windows_mcp_lane', 'windows_b': 'windows_mcp_lane', 'other': None}
        native_matrix.record_outcome(details, {'id': 'ok', 'status': 'pass', 'note': ''}, declared)
        native_matrix.record_outcome(details, {'id': 'windows', 'status': 'blocked',
                                                'note': 'windows_mcp_lane'}, declared)
        native_matrix.record_outcome(details, {'id': 'other', 'status': 'blocked',
                                                'note': 'client startup failed'}, declared)
        native_matrix.record_outcome(details, {'id': 'bad', 'status': 'fail',
                                                'note': 'assertion'}, declared)
        native_matrix.record_outcome(details, {'id': 'windows_b', 'status': 'fail',
                                                'note': 'windows_mcp_lane'}, declared)
        self.assertEqual(details['verdicts'], {'26.3.ok': True, '26.3.windows': False,
                         '26.3.other': False, '26.3.bad': False, '26.3.windows_b': False})
        self.assertEqual(details['blocked_rows'], [{'id': 'windows', 'reason': 'windows_mcp_lane'}])
        self.assertEqual(details['failed_rows'], [{'id': 'other', 'reason': 'client startup failed'},
                         {'id': 'bad', 'reason': 'assertion'},
                         {'id': 'windows_b', 'reason': 'windows_mcp_lane'}])

    def test_receipt_records_exact_status_without_promoting_blocked(self):
        with tempfile.TemporaryDirectory() as directory:
            path = Path(directory)
            ledger = path / "ledger.jsonl"
            receipt = {"details": {"matrix": {"ledger": str(ledger), "server_sha": "a" * 64,
                "rows": [{"id": "tr:a", "status": "blocked", "run_dir": str(path),
                          "note": "windows_mcp_lane"}]}}}
            native_matrix.record_receipt(receipt, path / "result.json")
            line = json.loads(ledger.read_text())
            self.assertEqual(set(line), {"id", "status", "driver", "server_sha", "run_dir", "ts", "note"})
            self.assertEqual(line["status"], "blocked")
            self.assertEqual(line["driver"], "native_mcp")
            self.assertTrue(line["ts"].endswith("Z"))
            self.assertIn("windows_mcp_lane", line["note"])

    def test_missing_native_network_tools_are_precise(self):
        scenario = {"context": {"client_kind": "native_linux", "network_condition": "slow_reader_backpressure"}}
        self.assertEqual(native_matrix.transport_blocker(scenario), "slow_reader_backpressure: native MCP exposes no socket-reader rate control")
        scenario["context"]["client_kind"] = "native_windows"
        self.assertEqual(native_matrix.transport_blocker(scenario), "windows_mcp_lane: Windows VM is Main-owned; Linux evidence cannot substitute")

    def test_native_snapshot_normalizes_received_menu_and_entity_identity(self):
        from tools.harness.backends.native_matrix_client import NativeMatrixClient
        class Mcp:
            def call_tool(self, tool, arguments):
                if tool == 'minecraft_list_entities':
                    return {'entities':[{'entity_id':7,'entity_uuid':'u','entity_type':'minecraft:cow',
                                        'x':1,'y':2,'z':3,'health':10}], 'truncated':False}
                return {'in_play':True,'player':{'x':1,'y':2,'z':3,'health':20,'food':19,
                                               'experience_level':4,'total_experience':40},
                        'container':{'container_id':2,'container_state_id':9,'slots':[
                            {'slot':0,'item_id':'minecraft:iron_pickaxe','count':1,'damage':10,
                             'max_damage':250,'enchantments':[{'id':'minecraft:mending','level':1}]}],
                            'trades':{'offers':[{'buy_a':{'item_id':'minecraft:emerald','count':2},
                                'buy_b':None,'sell':{'item_id':'minecraft:bread','count':3},'uses':1,'max_uses':4}],
                                      'villager_level':2,'villager_xp':10,'can_restock':True},
                            'carried':{'item_id':'minecraft:diamond','count':1}},
                        'inventory':[{'slot':40,'item_id':'minecraft:torch','count':1},
                                     {'slot':41,'item_id':None,'count':None}],
                        'recent_chat':['received']}
        result = NativeMatrixClient('test',Mcp(),'127.0.0.1:1',[]).snapshot()
        self.assertEqual(result['menu']['state_id'],9)
        self.assertEqual(result['entities'][0]['id'],7)
        self.assertEqual(result['entities'][0]['position'],[1,2,3])
        self.assertNotIn('profession',result['entities'][0])
        self.assertEqual(result['cursor']['count'],1)
        self.assertEqual([s['slot'] for s in result['inventory']],[45])
        self.assertEqual(result['experience_level'],4)
        self.assertEqual(result['experience_total'],40)
        self.assertEqual(result['menu']['slots'][0]['components']['minecraft:damage'],10)
        self.assertEqual(result['menu']['slots'][0]['components']['minecraft:enchantments'],
                         {'minecraft:mending':1})
        self.assertEqual(result['menu']['offers'][0]['input1']['count'],2)
        self.assertEqual(result['menu']['offers'][0]['output']['count'],3)
        self.assertEqual(result['menu']['offers'][0]['uses'],1)
        self.assertIsNone(result['menu']['offers'][0]['input2'])
        self.assertEqual(result['menu']['level'],2)

    def test_item_birth_position_is_first_received_and_mobs_get_none(self):
        from tools.harness.backends.native_matrix_client import NativeMatrixClient
        rows=[{'entity_id':1,'entity_uuid':'item','entity_type':'minecraft:item','x':1.,'y':2.,'z':3.},
              {'entity_id':2,'entity_uuid':'cow','entity_type':'minecraft:cow','x':4.,'y':5.,'z':6.}]
        class Mcp:
            def call_tool(self, tool, arguments):
                if tool == 'minecraft_list_entities':
                    return {'entities':[dict(row) for row in rows],'truncated':False}
                return {'in_play':True,'player':{}}
        client=NativeMatrixClient('test',Mcp(),'127.0.0.1:1',[])
        first=client.snapshot()['entities']
        rows[0]['y']=0.; rows[1]['y']=0.
        later=client.snapshot()['entities']
        self.assertEqual(first[0]['spawn_position'],[1.,2.,3.])
        self.assertEqual(later[0]['spawn_position'],[1.,2.,3.])
        self.assertEqual(later[0]['position'],[1.,0.,3.])
        self.assertNotIn('spawn_position',later[1])

    def test_native_wait_ticks_respects_live_tool_bound(self):
        from tools.harness.backends.native_matrix_client import NativeMatrixClient
        class Mcp:
            def __init__(self):
                self.ticks=[]
            def call_tool(self, tool, arguments):
                self.ticks.append(arguments['ticks'])
                return {}
        mcp=Mcp()
        NativeMatrixClient('test',mcp,'127.0.0.1:1',[]).wait_ticks(600)
        self.assertEqual(mcp.ticks,[255,255,90])

    def test_native_launch_fails_closed_before_process_without_private_audio(self):
        from types import SimpleNamespace
        from unittest.mock import patch
        from tools.harness.matrix_api import MissingCapability
        lane=object.__new__(native_matrix.Lane)
        lane.directory=Path('/unused')
        lane.processes=[]
        lane.ctx=SimpleNamespace(client_evidence={})
        with patch('tools.harness.audio.private_audio_preflight',
                   side_effect=MissingCapability('private_audio:wrapper_required')), \
             patch.object(native_matrix.native_client,'start') as start:
            with self.assertRaises(MissingCapability):
                lane.launch('test')
            start.assert_not_called()

    def test_native_launch_context_has_every_attribute_start_reads(self):
        from types import SimpleNamespace
        from unittest.mock import MagicMock, patch
        lane=object.__new__(native_matrix.Lane)
        lane.directory=Path(tempfile.mkdtemp())
        lane.processes=[]; lane.handles=[]; lane.contexts=[]
        lane.native=Path('/native'); lane.address='127.0.0.1:1'; lane.timeout=5; lane.display=':99'
        lane.ctx=SimpleNamespace(client_evidence={},commands=[],cwds=[],exits=[],logs=[])
        client=MagicMock()
        seen={}
        def fake_start(ctx,*_,**__):
            # native_client.start reads ctx.scenario_id to pick the window size.
            seen['scenario_id']=ctx.scenario_id
            return MagicMock(),MagicMock(),client
        with patch('tools.harness.audio.private_audio_preflight'), \
             patch.object(native_matrix.native_client,'start',side_effect=fake_start):
            lane.launch('test')
        self.assertIsNone(seen['scenario_id'])

    def test_native_missing_content_is_blocked_not_product_failure(self):
        from types import SimpleNamespace
        from unittest.mock import patch
        from tools.harness import runtime
        from tools.harness.matrix_api import MissingCapability
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            log = root / 'client.log'
            log.write_text('krasnokamen-client: missing content file: /private/facts/block_collision_shapes_26_3.bin\n')
            lane = object.__new__(native_matrix.Lane)
            lane.directory, lane.processes = root, []
            lane.ctx = SimpleNamespace(client_evidence={}, commands=[], cwds=[], exits=[], logs=[])
            lane.scenario = {'id': 'matrix:chest'}
            lane.native, lane.address, lane.timeout, lane.display = Path('/client'), 'localhost:1', 30, ':1'
            with patch('tools.harness.audio.private_audio_preflight'), \
                 patch.object(native_matrix.native_client, 'start',
                              side_effect=runtime.ChildExited('startup failed', 1, log)):
                with self.assertRaisesRegex(MissingCapability, 'client:missing_content'):
                    lane.launch('test')

    def test_native_other_startup_crash_remains_failure(self):
        from types import SimpleNamespace
        from unittest.mock import patch
        from tools.harness import runtime
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            log = root / 'client.log'
            log.write_text('client panic\n')
            lane = object.__new__(native_matrix.Lane)
            lane.directory, lane.processes = root, []
            lane.ctx = SimpleNamespace(client_evidence={}, commands=[], cwds=[], exits=[], logs=[])
            lane.scenario = {'id': 'matrix:chest'}
            lane.native, lane.address, lane.timeout, lane.display = Path('/client'), 'localhost:1', 30, ':1'
            with patch('tools.harness.audio.private_audio_preflight'), \
                 patch.object(native_matrix.native_client, 'start',
                              side_effect=runtime.ChildExited('startup failed', 1, log)):
                with self.assertRaises(runtime.ChildExited):
                    lane.launch('test')

    def _loaded_lane(self, home):
        from unittest.mock import MagicMock
        lane=object.__new__(native_matrix.Lane)
        lane.timeout=300; lane.chunk_fences=[]; lane.names=['a']
        lane.scenario={'context':{'dimension':'overworld','game_mode':'survival'}}
        lane.commands=[]
        lane.console=lane.commands.append
        client=MagicMock()
        client.call_tool.side_effect=lambda tool,args=None:(
            {'player':home} if tool=='minecraft_observe' else {'loaded':True})
        lane.clients=[client]
        return lane,client

    def test_loaded_block_wait_stays_inside_declared_tool_range(self):
        # minecraft_wait_for_loaded_block accepts at most 120 s; a 300 s run
        # timeout must not be forwarded as the per-call bound.
        lane,client=self._loaded_lane({'x':1.5,'y':100.,'z':1.5})
        lane.ensure_loaded(((0,60,0),(0,70,0)))
        waits=[call.args[1] for call in client.call_tool.call_args_list
               if call.args[0]=='minecraft_wait_for_loaded_block']
        self.assertEqual([wait['timeout_seconds'] for wait in waits],[120])
        self.assertEqual(lane.commands,[])

    def test_fixture_area_outside_view_distance_is_visited_and_player_returned(self):
        # A native client only receives chunks inside its view distance, so a far
        # fixture area is visited as a spectator and the exact position and game
        # mode are restored.
        lane,client=self._loaded_lane({'x':192.5,'y':100.,'z':-447.5})
        lane.ensure_loaded(((-16,199,-16),(16,215,16)))
        self.assertEqual(lane.commands,[
            'gamemode spectator a',
            'execute in minecraft:overworld run tp a 0.5 207.0 0.5',
            'execute in minecraft:overworld run tp a 192.5 100.0 -447.5',
            'gamemode survival a'])
        loaded=[(call.args[1]['x'],call.args[1]['z']) for call in client.call_tool.call_args_list
                if call.args[0]=='minecraft_wait_for_loaded_block']
        self.assertEqual(sorted(loaded),sorted((x*16,z*16) for x in (-1,0,1) for z in (-1,0,1)))


    def test_chest_sigkill_requires_exact_published_transfer(self):
        from unittest.mock import Mock
        actor = '8d3a9195-2d6d-3e7d-925e-de516db9e30e'
        row_id = ('tr.dupe.kill9_between_click_and_checkpoint:containers.chest/native_linux/survival/'
                  'overworld/normal/1/normal/crash_kill9_wal_replay/non_op_0')
        pos = [192, 100, -446]
        class BoundaryReached(RuntimeError):
            pass
        for mode in ('missing', 'tmp-only', 'published'):
            with self.subTest(mode=mode), tempfile.TemporaryDirectory() as directory:
                root = Path(directory)
                journal = root / 'journal'
                journal.mkdir()
                (root / 'native').mkdir()
                (root / 'native' / 'state.redb').write_bytes(b'unchanged-checkpoint')
                if mode != 'missing':
                    slots = [{'item_id': 0, 'count': 0} for _ in range(27)]
                    slots[0] = {'item_id': 1012, 'count': 1}
                    rows = [
                        {'BlockEntity': {'pos': pos, 'tick': 530, 'slots': slots}},
                        {'Player': {'uuid': actor, 'tick': 530,
                                    'carried': {'item_id': 0, 'count': 0}, 'inventory': []}},
                    ]
                    payload = b'\n'.join(json.dumps(row).encode() for row in rows) + b'\n'
                    suffix = '.tmp' if mode == 'tmp-only' else ''
                    (journal / (wal_frame.batch_name(530, 530) + suffix)).write_bytes(
                        wal_frame.encode(530, 530, payload, (b's' * 16, b'b' * 8, b'p' * 8)))

                grounded = {'player': {'x': 192.5, 'y': 100.0, 'z': -447.5, 'on_ground': True}}
                fixture = {'inventory': [{'item_id': 'minecraft:diamond', 'count': 1}]}
                opened = {'container': {'slot_count': 63, 'slots': [
                    {'slot': 54, 'item_id': 'minecraft:diamond', 'count': 1}]}}
                deposit = {'container': {'slot_count': 63, 'slots': [
                    {'slot': 0, 'item_id': 'minecraft:diamond', 'count': 1}],
                    'carried': {'count': 0}}, 'inventory': [],
                    'player': {'entity_uuid': actor}, 'time': {'game_time': 530}}
                steps = SimpleNamespace(report={})
                def wait(predicate, name, **kwargs):
                    state = {'grounded': grounded, 'fixture_one_diamond': fixture,
                             'deposit_exact_once': deposit}[name]
                    self.assertTrue(predicate(state), name)
                    return state
                steps.wait = wait

                def publish(*args, **kwargs):
                    proof = transfer_publication_proof(journal, *args, **kwargs)
                    if proof is None:
                        raise TimeoutError('transfer WAL publication deadline expired')
                    return proof
                host = SimpleNamespace(world_dir=root,
                                       wait_for_transfer_publication=Mock(side_effect=publish))
                boundary = Mock(side_effect=BoundaryReached())
                lane = SimpleNamespace(host=host, names=['NativeMx0'], console=Mock(), steps=steps,
                                       custody_boundary=boundary, wal_checkpoint_baseline=None)
                scenario = {'subject': 'containers.chest',
                            'origin': 'triple:dupe:kill9_between_click_and_checkpoint'}
                with patch.object(native_v2, '_block'), \
                        patch.object(native_v2, '_open', return_value=opened), \
                        patch.object(native_v2, '_click'), \
                        patch.dict(os.environ, {'KRASNOKAMEN_VANILLA_DATA':
                            str(Path(native_matrix.runtime.REPO_ROOT) / 'data/vanilla/26.3')}):
                    if mode == 'published':
                        with self.assertRaises(BoundaryReached):
                            native_matrix.storage(lane, scenario)
                    else:
                        with self.assertRaises(TimeoutError):
                            native_matrix.storage(lane, scenario)
                if mode == 'published':
                    boundary.assert_called_once()
                    self.assertEqual(steps.report['transfer_wal_publication']['tick'], 530)
                    self.assertEqual(host.wait_for_transfer_publication.call_args.kwargs,
                                     {'expected_item_id': 1012, 'deposited_slot': 0,
                                      'container_slot_count': 27})
                else:
                    boundary.assert_not_called()
                    self.assertNotIn('transfer_wal_publication', steps.report)
                    verdict = '26.3.' + row_id
                    receipt = {'status': 'failed', 'details': {
                        'matrix_full_run': False,
                        'matrix': {'rows': [{'id': row_id, 'status': 'fail', 'run_dir': '/evidence'}]},
                        'verdicts': {verdict: False}, 'failure': {'phase': 'unknown'},
                        'scenario': {'id': row_id, 'passed': False,
                                     'assertions': {'deposit_exact_once': True},
                                     'error': 'TimeoutError: transfer WAL publication deadline expired'}}}
                    self.assertFalse(ledger._failing_verdict(receipt, 'native-matrix', verdict))


if __name__ == "__main__":
    unittest.main()
