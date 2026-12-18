"""Synthetic WAL classification and private Cargo target regressions."""
import base64
import copy
import importlib
import json
import os
from pathlib import Path
import struct
import sys
import tempfile
import unittest
import zlib
from unittest import mock

from tools.dev import bytecheck, wtlib


def frame(entries):
    payload = b''.join(json.dumps(entry, separators=(',', ':')).encode() + b'\n'
                       for entry in entries)
    header = struct.pack('<II16s8s8sQQII', 0x534F4C4A, 5, bytes(range(16)),
                         bytes(range(8)), bytes(range(8, 16)), 2, 2, len(payload),
                         zlib.crc32(payload))
    return header + payload


def artifact(raw):
    return {'batch-00000000000000000002-00000000000000000002.bin':
            base64.b64encode(raw).decode()}


def control_images(control):
    stable = 'global/transit/stable'
    base = {name: {} for name in bytecheck.ARTIFACTS}
    base['_stable_transit'] = stable
    for name in ('A', 'C-live', 'C-offline'):
        base[name] = {key: {'payload': 'before'} for key in
                      [stable, 'global/transit/gone', 'entity/1',
                       'global/settlement/1', 'global/settlement/2',
                       'global/settlement/3']}
    entries = [{'Dimension': {'dimension': 'Overworld', 'entries': [
        {'Settlement': {'owner_name': 'same', 'anchor': [0, 80, 0]}},
        {'Entity': {'mining_progress': 1, 'lumber_progress': 2}},
        {'Transit': {'record': '{"mining_progress":1,"lumber_progress":2}'}},
    ]}}]
    base['B'] = artifact(frame(entries))
    candidate = copy.deepcopy(base)
    changed = {
        'X1': {'A': ['global/settlement/1', 'global/settlement/2', 'global/settlement/3'],
               'C-live': ['global/settlement/1', 'global/settlement/3'],
               'C-offline': ['global/settlement/1']},
        'X2': {'A': [stable, 'global/transit/gone'], 'C-live': [stable]},
        'X3': {name: ['entity/1'] for name in ('A', 'C-live', 'C-offline')},
    }[control]
    for stage, keys in changed.items():
        for key in keys:
            candidate[stage][key]['payload'] = 'after'
    images = entries[0]['Dimension']['entries']
    if control == 'X1':
        images[0]['Settlement'] = {'anchor': [0, 80, 0], 'owner_name': 'same'}
    elif control == 'X2':
        images[1]['Entity'] = {'lumber_progress': 2, 'mining_progress': 1}
        images[2]['Transit']['record'] = '{"lumber_progress":2,"mining_progress":1}'
    else:
        candidate['D-export'] = {'entities/r.0.0.mca': 'changed NBT bytes'}
    candidate['B'] = artifact(frame(entries))
    return base, candidate


class WalClassificationTests(unittest.TestCase):
    def test_x1_x2_x3_expected_control_classification(self):
        for control, variants in [('X1', ['Settlement']), ('X2', ['Entity', 'Transit']),
                                  ('X3', [])]:
            with self.subTest(control=control):
                base, candidate = control_images(control)
                verdict = bytecheck.compare(base, candidate, control)
                self.assertEqual(verdict['control']['result'], 'RED')
                self.assertEqual(verdict['control']['wal_variants'], variants)

    def test_store_uuid_bytes_still_count_in_whole_frame_comparison(self):
        base, candidate = control_images('X3')
        raw = bytearray(base64.b64decode(next(iter(candidate['B'].values()))))
        raw[8] ^= 1
        candidate['B'] = artifact(raw)
        self.assertEqual(bytecheck.wal_lines(base['B']), bytecheck.wal_lines(candidate['B']))
        with self.assertRaisesRegex(SystemExit, 'changed artifacts'):
            bytecheck.compare(base, candidate, 'X3')

    def test_incomplete_headers_refuse(self):
        raw = frame([{'Entity': {'id': 1}}])
        for length in range(64):
            with self.subTest(length=length):
                with self.assertRaisesRegex(SystemExit, 'incomplete WAL v5'):
                    bytecheck.wal_lines(artifact(raw[:length]))

    def test_other_versions_refuse(self):
        for version in (0, 1, 2, 3, 4, 6):
            with self.subTest(version=version):
                raw = bytearray(frame([{'Entity': {'id': 1}}]))
                struct.pack_into('<I', raw, 4, version)
                with self.assertRaisesRegex(SystemExit, 'unsupported WAL frame'):
                    bytecheck.wal_lines(artifact(raw))

    def test_wrong_magic_refuses(self):
        raw = bytearray(frame([{'Entity': {'id': 1}}]))
        struct.pack_into('<I', raw, 0, 0)
        with self.assertRaisesRegex(SystemExit, 'unsupported WAL frame'):
            bytecheck.wal_lines(artifact(raw))

    def test_truncated_and_trailing_payloads_refuse(self):
        raw = frame([{'Entity': {'id': 1}}])
        for invalid in (raw[:-1], raw + b'\n'):
            with self.subTest(length=len(invalid)):
                with self.assertRaisesRegex(SystemExit, 'WAL frame length or CRC mismatch'):
                    bytecheck.wal_lines(artifact(invalid))

    def test_intact_json_with_bad_crc_refuses(self):
        raw = frame([{'Entity': {'id': 1}}])
        with self.assertRaisesRegex(SystemExit, 'CRC mismatch'):
            bytecheck.wal_lines(artifact(raw.replace(b'"id":1', b'"id":2')))

    def test_wrong_payload_length_refuses(self):
        raw = bytearray(frame([{'Entity': {'id': 1}}]))
        struct.pack_into('<I', raw, 56, len(raw))
        with self.assertRaisesRegex(SystemExit, 'WAL frame length or CRC mismatch'):
            bytecheck.wal_lines(artifact(raw))


class BytecheckTargetTests(unittest.TestCase):
    def setUp(self):
        self.root = Path(self.enterContext(tempfile.TemporaryDirectory())).resolve()
        self.pool = self.root / 'runtime' / 'targets'
        self.tree = self.root / 'tree'
        # bytecheck_real is a direct script and imports its bare sibling names.
        with mock.patch.dict(sys.modules, {'bytecheck': bytecheck, 'wtlib': wtlib}):
            self.real = importlib.import_module('tools.dev.bytecheck_real')
        self.enterContext(mock.patch.object(wtlib, 'TARGETS', self.pool))
        self.enterContext(mock.patch.dict(os.environ, {
            'KRASNOKAMEN_SLOT_TARGETS': str(self.root / 'override pool'),
            'CARGO_TARGET_DIR': str(self.root / 'inherited target'),
        }))
        for module in (bytecheck, self.real):
            self.enterContext(mock.patch.object(module, 'provenance', return_value={}))
            self.enterContext(mock.patch.object(module, 'vanilla_provenance', return_value={}))
        for name in ('BINARIES', 'BUILDS'):
            self.enterContext(mock.patch.object(bytecheck, name, {}))
        # A pre-fix control must not remove anything on the actual legacy disk.
        remove_tree = bytecheck.shutil.rmtree

        def remove_fixture_target(target):
            if target.is_relative_to(self.root):
                remove_tree(target)

        self.enterContext(mock.patch.object(bytecheck.shutil, 'rmtree', side_effect=remove_fixture_target))
        self.enterContext(mock.patch.object(bytecheck.subprocess, 'run', side_effect=self._runner))
        self.cargo_targets = []
        self.foreign = False

    def _runner(self, argv, *, env, stdout, **kwargs):
        mode = argv[3]
        if mode == 'cargo':
            target = Path(env['CARGO_TARGET_DIR'])
            self.cargo_targets.append(target)
            products = self.pool / target.name / 'debug' / 'deps'
            products.mkdir(parents=True, exist_ok=True)
            real = argv[4] == 'build'
            names = ('mc_core', 'mc_world_conversion')
            if real:
                names += ('mc_world', 'mc_nbt', 'serde_json')
            for name in names:
                artifact = products / (name + '.rlib' if real else name)
                if self.foreign and name == 'mc_core':
                    foreign = self.root / 'targets' / 'slot-a' / name
                    foreign.parent.mkdir(parents=True, exist_ok=True)
                    foreign.write_bytes(b'foreign artifact')
                    if real:
                        artifact.symlink_to(foreign)
                    else:
                        artifact = foreign
                else:
                    artifact.write_bytes(name.encode())
                entry = dict(reason='compiler-artifact', target={'name': name})
                if real:
                    entry.update(profile={'debuginfo': 'line-tables-only'}, filenames=[str(artifact)])
                else:
                    entry['executable'] = str(artifact)
                stdout.write(json.dumps(entry).encode() + b'\n')
        elif mode == 'rustc':
            inputs = (Path(value.split('=', 1)[1]) for flag, value in zip(argv, argv[1:]) if flag == '--extern')
            Path(argv[argv.index('-o') + 1]).write_bytes(b' '.join(path.read_bytes() for path in inputs))
        else:
            stdout.write(Path(mode).read_bytes() + b'\ntest result: ok. 1 passed;\n')

    def _pin(self, real):
        out = self.root / ('real' if real else 'synthetic')
        out.mkdir()
        if real:
            return self.real.build(self.tree, out)
        bytecheck.test(self.tree, out, 'mc-core', 'persistence_byte_capture')
        return out / 'binaries' / 'mc_core'

    def test_both_oracles_pin_from_private_runtime_targets(self):
        for real, expected in ((False, b'mc_core'),
                               (True, b'mc_core mc_world_conversion mc_world mc_nbt serde_json')):
            with self.subTest(real=real):
                self.assertEqual(self._pin(real).read_bytes(), expected)
                self.assertEqual(self.cargo_targets[-1].parent, self.pool)
                self.assertFalse(self.cargo_targets[-1].name.startswith('slot-'))

    def test_both_oracles_refuse_foreign_cargo_artifacts(self):
        self.foreign = True
        for real in (False, True):
            with self.subTest(real=real):
                with self.assertRaisesRegex(SystemExit, 'Cargo artifact outside private bytecheck target'):
                    self._pin(real)

    def test_uncached_real_main_uses_runtime_runner_for_precondition(self):
        retained = self.root / 'retained'
        (retained / 'world').mkdir(parents=True)
        (retained / 'plugins').mkdir()
        (retained / 'server.toml').write_text('[data]\nseed = 1\n')
        base_pin = self.root / 'base-pin'
        base_pin.write_bytes(b'pin')
        calls = []
        class StopAfterPrecondition(Exception):
            pass
        def stop(argv, **kwargs):
            calls.append(argv)
            raise StopAfterPrecondition
        argv = ['bytecheck_real.py', str(self.tree), str(self.tree), str(retained),
                '--out', str(self.root / 'out')]
        with mock.patch.object(self.real, 'build', return_value=base_pin), \
                mock.patch.object(self.real.subprocess, 'run', side_effect=stop), \
                mock.patch.object(sys, 'argv', argv):
            with self.assertRaises(StopAfterPrecondition):
                self.real.main()
        self.assertEqual(len(calls), 1)
        self.assertEqual(calls[0][0], str(wtlib.MEM_RUN))


if __name__ == '__main__':
    unittest.main()
