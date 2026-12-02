import hashlib
import tempfile
from contextlib import ExitStack
from types import SimpleNamespace
import unittest
from pathlib import Path
from unittest.mock import patch

from tools.harness import ledger, plugin_promotion


class PluginManifestBindingTests(unittest.TestCase):
    def test_real_preimage_and_all_other_files_are_required(self):
        fix = 'a' * 40
        old, new = 'loaders = ["fabric"]\n', 'loaders = ["fabric", "native"]\n'
        path = 'computer/plugin.toml'
        digest = lambda value: hashlib.sha256(value.encode()).hexdigest()
        control = {path: digest(old), 'computer/plugin.wasm': digest('same')}
        candidate = {path: digest(new), 'computer/plugin.wasm': digest('same')}

        def git(_repo, *args, **_kwargs):
            if args[0] == 'rev-parse':
                return 0, fix
            if args[0] == 'merge-base':
                return 0, ''
            if args[0] == 'diff':
                return 0, 'README.md\n' + path + '\n'
            if args[0] == 'show':
                return 0, old if '^1:' in args[1] else new
            self.fail(args)

        with patch.object(ledger, '_git', side_effect=git):
            self.assertEqual(plugin_promotion.manifest_delta(Path('/unused'), fix, control, candidate), [path])
            forged = dict(control, **{path: digest('invented')})
            with self.assertRaisesRegex(ledger.Refused, 'real Git pre-image'):
                plugin_promotion.manifest_delta(Path('/unused'), fix, forged, candidate)
            changed = dict(candidate, **{'computer/plugin.wasm': digest('changed')})
            with self.assertRaisesRegex(ledger.Refused, 'delta'):
                plugin_promotion.manifest_delta(Path('/unused'), fix, control, changed)
            with self.assertRaisesRegex(ledger.Refused, 'file hashes'):
                plugin_promotion.manifest_delta(Path('/unused'), fix, None, candidate)

    def test_promotion_refuses_tampered_pack_or_unobserved_red(self):
        ref = 'harness:screens-voice-qa:native_loads_computer_monitor'
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            receipts = []
            for name, passed in (('control', False), ('candidate', True)):
                base = root / name
                pack = base / 'pack'
                pack.mkdir(parents=True)
                manifest = pack / 'plugin.toml'
                manifest.write_text(name)
                digest = hashlib.sha256(name.encode()).hexdigest()
                receipts.append(({
                    'profile': 'screens-voice-qa', 'status': 'passed' if passed else 'failed',
                    'client_binary': {'sha256': 'same'},
                    'details': {'verdicts': {'native_loads_computer_monitor': passed},
                                'plugin_pack': {'path': str(pack), 'files': {'plugin.toml': digest}}},
                }, base / 'result.json', 'same-server', {}))
            ctx = SimpleNamespace(artifact_dir=root)
            tree = {'head': 'a' * 40, 'dirty': False, 'sha256': 'b' * 64}
            row = {'regression': [ref]}
            with ExitStack() as stack:
                stack.enter_context(patch.object(ledger, '_dirty_test_paths', return_value=[]))
                identity = stack.enter_context(patch.object(ledger, '_receipt_identity', side_effect=receipts))
                stack.enter_context(patch.object(ledger, '_client_pin_of_receipt', return_value='same-client'))
                stack.enter_context(patch.object(ledger, '_require_candidate_frozen'))
                stack.enter_context(patch.object(ledger, '_git', return_value=(0, 'a' * 40)))
                stack.enter_context(patch.object(plugin_promotion, 'manifest_delta', return_value=['computer/plugin.toml']))
                args = dict(ident='X', row=row, fix='a' * 40, root=root, tree=tree, dry_run=True,
                            ctx=ctx, control_path='control', candidate_path='candidate', runner=None)
                self.assertEqual(plugin_promotion.promote(**args)['verdict'], 'promoted')
                (root / 'control/pack/plugin.toml').write_text('tampered')
                identity.side_effect = receipts
                with self.assertRaisesRegex(ledger.Refused, 'changed after receipt'):
                    plugin_promotion.promote(**args)
                (root / 'control/pack/plugin.toml').write_text('control')
                (root / 'control/pack/added.wasm').write_text('unrecorded')
                identity.side_effect = receipts
                with self.assertRaisesRegex(ledger.Refused, 'changed after receipt'):
                    plugin_promotion.promote(**args)
                (root / 'control/pack/added.wasm').unlink()
                receipts[0][0]['details']['verdicts'].clear()
                identity.side_effect = receipts
                with self.assertRaisesRegex(ledger.Refused, 'flip red to green'):
                    plugin_promotion.promote(**args)


if __name__ == '__main__':
    unittest.main()
