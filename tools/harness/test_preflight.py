"""Regression checks for pre-launch refusal and failure receipts."""
import hashlib
import json
import os
import shutil
import tempfile
import unittest
from pathlib import Path
from unittest import mock

from tools.dev import wtlib

from . import __main__ as cli, profiles, runtime


class PreflightTests(unittest.TestCase):
    def test_missing_native_data_refuses_before_profile(self):
        with tempfile.TemporaryDirectory() as tmp, mock.patch.object(cli, 'ARTIFACT_ROOT', Path(tmp)):
            env = {'KRASNOKAMEN_CLIENT_DATA_DIR': str(Path(tmp) / 'missing'),
                   'KRASNOKAMEN_SERVER_BINARY': '/bin/true', 'KRASNOKAMEN_CLIENT_BINARY': '/bin/true'}
            with mock.patch.dict(os.environ, env, clear=True), mock.patch.dict(profiles.PROFILES['survival'], {'run': mock.Mock()}):
                self.assertEqual(cli.cmd_run(['survival', '--client', 'native']), 1)
                profiles.PROFILES['survival']['run'].assert_not_called()
            receipt = json.loads(next(Path(tmp).glob('*/result.json')).read_text())
            self.assertIn('KRASNOKAMEN_CLIENT_DATA_DIR', receipt['error'])
            self.assertEqual(receipt['details']['failure']['phase'], 'preflight')

    def test_invalid_scene_step_refused_before_profile(self):
        with tempfile.TemporaryDirectory() as tmp, mock.patch.object(cli, 'ARTIFACT_ROOT', Path(tmp)):
            scenario = Path(tmp) / 'scene.json'
            scenario.write_text(json.dumps({'steps': [{'tp': [1, 2]}]}))
            with mock.patch.dict(profiles.PROFILES['scene-shot'], {'run': mock.Mock(return_value={})}):
                self.assertEqual(cli.cmd_run(['scene-shot', '--client', 'native', '--windowed', str(scenario)]), 1)
                profiles.PROFILES['scene-shot']['run'].assert_not_called()
            receipt = json.loads(next(Path(tmp).glob('*/result.json')).read_text())
            self.assertIn('invalid scene step', receipt['error'])
            self.assertEqual(receipt['details']['failure']['phase'], 'preflight')

    def _executable(self, path):
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_bytes(b'#!/bin/sh\n')
        path.chmod(0o755)
        return path

    def test_pooled_binary_is_refused_even_through_symlink(self):
        from . import preflight
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp).resolve()
            pool = root / 'runtime' / 'targets'
            binary = self._executable(pool / 'slot-a' / 'release' / 'server')
            link = root / 'pinned'
            link.symlink_to(binary)
            pin = root / 'runtime' / 'pins' / 'server'
            pin.parent.mkdir()
            shutil.copy2(binary, pin)
            legacy = self._executable(root / 'targets' / 'slot-a' / 'release' / 'server')
            with mock.patch.object(wtlib, 'TARGETS', pool), \
                    mock.patch.dict(os.environ, {'KRASNOKAMEN_SLOT_TARGETS': ''}):
                with self.assertRaisesRegex(ValueError, 'pooled target'):
                    preflight._binary('KRASNOKAMEN_SERVER_BINARY', str(link), {}, 'server_binary')
                for accepted in (pin, legacy):
                    evidence = {}
                    preflight._binary('KRASNOKAMEN_SERVER_BINARY', str(accepted), evidence, 'server_binary')
                    self.assertEqual(evidence['server_binary_path'], str(accepted))
                    self.assertEqual(evidence['server_binary_sha256'], hashlib.sha256(binary.read_bytes()).hexdigest())

    def test_explicit_pool_override_also_refuses_mutable_binaries(self):
        from . import preflight
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            pool = root / 'runtime' / 'targets'
            override = root / 'targets'
            alias = root / 'pool alias'
            alias.symlink_to(override, target_is_directory=True)
            with mock.patch.object(wtlib, 'TARGETS', pool), \
                    mock.patch.dict(os.environ, {'KRASNOKAMEN_SLOT_TARGETS': str(alias)}):
                for directory in (override, pool):
                    with self.subTest(pool=directory):
                        binary = self._executable(directory / 'slot-b' / 'release' / 'server')
                        with self.assertRaisesRegex(ValueError, 'pooled target'):
                            preflight._binary('KRASNOKAMEN_SERVER_BINARY', str(binary), {}, 'server_binary')

    def test_native_profiles_supply_default_content_to_headless_peers(self):
        from . import preflight
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            data = root / 'template' / 'data' / 'vanilla'
            data.mkdir(parents=True)
            (root / 'template' / 'facts').mkdir()
            (root / 'template' / 'resources' / 'assets').mkdir(parents=True)
            fact = Path('krasnokamen-client/facts/block_collision_shapes_26_3.bin')
            (root / 'template' / 'facts' / fact.name).write_bytes(b'collision facts')
            inherited = root / 'empty-xdg'
            inherited.mkdir()
            with mock.patch.dict(os.environ, {'KRASNOKAMEN_CLIENT_DATA_DIR': str(data),
                                             'XDG_DATA_HOME': str(inherited)}):
                for windowed in (False, True):
                    with self.subTest(windowed=windowed):
                        ctx = profiles.ProfileContext(root, client='native', windowed=windowed)
                        with preflight.client_data_root(ctx):
                            xdg = Path(os.environ['XDG_DATA_HOME'])
                            self.assertTrue((xdg / fact).is_file(), 'headless peer needs the staged facts')
                            self.assertEqual((xdg / fact).read_bytes(), b'collision facts')
                            self.assertEqual((xdg / 'krasnokamen-client/resources').resolve(),
                                             (root / 'template' / 'resources').resolve())
                        self.assertFalse(xdg.exists(), 'profile must remove only its private state')
                        self.assertEqual(os.environ['XDG_DATA_HOME'], str(inherited))

    def test_windowed_launch_passes_the_content_root(self):
        # Standalone windowed launchers do not enter CLI preflight.
        from .backends import native_client
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp) / 'template'
            data = root / 'data' / 'vanilla'
            data.mkdir(parents=True)
            (root / 'facts').mkdir()
            (root / 'resources' / 'assets').mkdir(parents=True)
            windowed = profiles.ProfileContext(Path(tmp) / 'windowed', client='native', windowed=True)
            with mock.patch.dict(os.environ, {'KRASNOKAMEN_CLIENT_DATA_DIR': str(data)}, clear=True):
                argv = native_client.play_arguments(windowed, Path('/bin/client'), '127.0.0.1:25565',
                                                    'Harness', Path(tmp) / 'run', Path(tmp) / 'art')
            self.assertEqual(argv[argv.index('--data-dir') + 1], str(root.resolve()))
            headless = profiles.ProfileContext(Path(tmp) / 'headless', client='native')
            with mock.patch.dict(os.environ, {'KRASNOKAMEN_CLIENT_DATA_DIR': str(data)}, clear=True):
                argv = native_client.play_arguments(headless, Path('/bin/client'), '127.0.0.1:25565',
                                                    'Harness', Path(tmp) / 'run', Path(tmp) / 'art')
            self.assertNotIn('--data-dir', argv)

    def test_explicit_nested_phase_is_preserved_in_receipt(self):
        with tempfile.TemporaryDirectory() as tmp, mock.patch.object(cli, 'ARTIFACT_ROOT', Path(tmp)):
            def run(ctx):
                with runtime.phase('scenario'):
                    with runtime.phase('assertion'):
                        raise RuntimeError('assertion failed')
            with mock.patch.dict(profiles.PROFILES['code-health'], {'run': run}):
                self.assertEqual(cli.cmd_run(['code-health']), 1)
            receipt = json.loads(next(Path(tmp).glob('*/result.json')).read_text())
            self.assertEqual(receipt['details']['failure']['phase'], 'assertion')

    def test_server_exit_is_recorded(self):
        with tempfile.TemporaryDirectory() as tmp, mock.patch.object(cli, 'ARTIFACT_ROOT', Path(tmp)):
            def run(ctx):
                import subprocess
                child = subprocess.Popen(['/bin/sh', '-c', 'exit 23'])
                runtime.wait_port(1, 5, child, log_path=Path(tmp) / 'server.log')
            with mock.patch.dict(profiles.PROFILES['code-health'], {'run': run}):
                self.assertEqual(cli.cmd_run(['code-health']), 1)
            receipt = json.loads(next(Path(tmp).glob('*/result.json')).read_text())
            self.assertEqual(receipt['details']['failure']['phase'], 'server_start')
            self.assertEqual(receipt['details']['failure']['exit_code'], 23)
