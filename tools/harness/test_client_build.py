import hashlib
import json
from pathlib import Path
import subprocess
import tempfile
import unittest
from unittest.mock import patch

from . import client_build, client_runtime_receipt, ledger, profiles, regressions


class ClientBuildTests(unittest.TestCase):
    package = 'fixture-client'
    library = 'crates/client/src/lib.rs'
    broken = 'pub fn open() {\n    let _ = missing;\n}\n'
    fixed = broken.replace('missing', '0')
    diagnostic = f'error[E0425]: cannot find value `missing` in this scope ({library}:2)'
    ident = 'SOURCE-BUILD-FAILURE'

    @classmethod
    def setUpClass(cls):
        toolchain = subprocess.check_output(['rustc', '-vV'], text=True)
        cls.target = next(line.removeprefix('host: ') for line in toolchain.splitlines() if line.startswith('host: '))
        cls.ref = f'client-build:{cls.target}:{cls.package}:lib'

    @staticmethod
    def git(root, *args):
        return subprocess.run(['git', '-C', str(root), '-c', 'user.name=Test', '-c', 'user.email=test@example.invalid',
                               '-c', 'commit.gpgsign=false', *args], check=True, text=True, capture_output=True).stdout

    def setUp(self):
        base = self.base = Path(self.enterContext(tempfile.TemporaryDirectory())).resolve()
        self.root, self.repo, self.control = (base / name for name in ('core', 'client', 'reversed'))
        for repo in (self.root, self.repo):
            repo.mkdir()
            self.git(repo, 'init', '-q')
        self.git(self.root, 'commit', '-qm', 'core', '--allow-empty')
        src = self.repo / self.library
        src.parent.mkdir(parents=True)
        src.write_text(self.broken)
        (src.parent / 'main.rs').write_text('fn main() { missing(); }\n')
        (src.parent.parent / 'Cargo.toml').write_text(
            f'[package]\nname = "{self.package}"\nversion = "0.1.0"\nedition = "2021"\n'
            '[[bin]]\nname = "fixture-bin"\npath = "src/main.rs"\n')
        (self.repo / 'Cargo.toml').write_text('[workspace]\nmembers = ["crates/client"]\nresolver = "2"\n')
        (self.repo / 'Cargo.lock').write_text(f'version = 4\n\n[[package]]\nname = "{self.package}"\nversion = "0.1.0"\n')
        self.git(self.repo, 'add', '.')
        self.git(self.repo, 'commit', '-qm', 'before')
        src.write_text(self.fixed)
        self.git(self.repo, 'commit', '-qam', 'fix')
        self.head = self.git(self.repo, 'rev-parse', 'HEAD').strip()
        self.git(self.repo, 'worktree', 'add', '--detach', '-q', str(self.control), self.head)
        (self.control / self.library).write_text(self.broken)
        (base / 'wt.json').write_text(json.dumps({'repo': 'client', 'base': self.head, 'worktree': str(self.control)}))
        (base / 'exit').write_text('cargo_exit=101\n')
        self.control_receipt = {'patch': 'reverse.patch', 'log': 'red.log', 'exit': 'exit'}
        self.record_reverse_patch()
        self.log_control(self.control / 'crates/client')
        self.write_row()
        self.ctx = profiles.ProfileContext(base / 'stages')
        self.enterContext(patch.dict('os.environ', {'KRASNOKAMEN_CLIENT_ROOT': str(self.repo),
                                                    'CARGO_TARGET_DIR': str(base / 'targets')}))
        self.enterContext(patch.object(regressions, 'REPO_ROOT', self.root))
        self.enterContext(patch.object(regressions, 'MEM_RUN', base / 'no-owner-mem-run'))

    def log_control(self, package_dir, line=2):
        (self.base / 'red.log').write_text(
            f"mem-run: scope key='cargo check --locked --target {self.target} -p {self.package} --lib'\n"
            f'    Checking {self.package} v0.1.0 ({package_dir})\n'
            f'error[E0425]: cannot find value `missing` in this scope\n  --> {self.library}:{line}:13\n')

    def record_reverse_patch(self):
        reverse = self.git(self.control, 'diff', '--binary', 'HEAD').encode()
        (self.base / 'reverse.patch').write_bytes(reverse)
        self.control_receipt['patch_sha256'] = hashlib.sha256(reverse).hexdigest()

    def write_row(self, repro='source', refs=None):
        path = ledger.row_path(self.root, self.ident)
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_text(f'''[[bug]]
id = "{self.ident}"
title = "The native client fails to compile"
area = "client"
repro = "{repro}"
severity = "major"
status = "open"
source = "reported source build"
fix_commit = "client:{self.head}"
regression = {json.dumps(refs or [self.ref])}
proving_assertions = {{ "{self.ref}" = {json.dumps(self.diagnostic)} }}
''')

    def control_evidence(self, diagnostic=None):
        return client_build._control(ledger, self.repo, self.base, self.control_receipt, head=self.head,
                                     fix=self.head, spec=client_build.check_spec(self.ref),
                                     assertion=diagnostic or self.diagnostic)

    def test_reversal_receipt_accepts_a_nested_workspace_package(self):
        red = self.control_evidence()
        self.assertEqual(red['diagnostic'], self.diagnostic)
        self.assertEqual(red['reversed_files'], [self.library])

    def test_receipt_rejects_package_outside_control_checkout(self):
        self.log_control(self.repo / 'crates/client')
        with self.assertRaisesRegex(ValueError, 'a package in the reversal checkout'):
            self.control_evidence()

    def test_unrelated_error_or_extra_change_does_not_prove_the_reversal(self):
        self.log_control(self.control / 'crates/client', line=1)
        with self.assertRaisesRegex(ValueError, 'on a reversed line'):
            self.control_evidence(self.diagnostic.replace(':2)', ':1)'))
        (self.control / self.library).write_text(self.broken + '// extra change\n')
        self.record_reverse_patch()
        with self.assertRaisesRegex(ValueError, 'more than the fix production patch'):
            self.control_evidence()

    def test_probe_detects_a_real_compile_regression_only_when_enabled(self):
        def probe(enabled):
            return ledger.probe(ledger.load_rows(self.root), [self.ident], client=enabled,
                                ctx=self.ctx, tree=self.root)[self.ident]

        self.assertEqual(probe(False)['verdict'], ledger.NEEDS_CLIENT)
        self.assertEqual(probe(True)['verdict'], ledger.GREEN)
        (self.repo / self.library).write_text(self.broken)
        observed = probe(True)
        self.assertEqual(observed['verdict'], ledger.RED)
        self.assertEqual(observed['refs'][self.ref]['assertion']['file'], self.library)
        self.assertIn('missing', observed['reason'])

    def test_client_tier_checks_selected_binary_not_library(self):
        bin_ref = f'client-build:{self.target}:{self.package}:bin=fixture-bin'
        self.write_row(refs=[bin_ref])
        path = ledger.row_path(self.root, self.ident)
        path.write_text(path.read_text().replace(self.ref, bin_ref))
        regressions.run(self.ctx)  # Default L2 cannot see the broken bin at all.
        self.ctx.include_regression_client = True
        with self.assertRaisesRegex(RuntimeError, r'fixture-bin.*red.*missing.*main\.rs'):
            regressions.run(self.ctx)

    def test_compile_evidence_cannot_close_an_ordinary_client_row(self):
        for repro, refs in (('client', [self.ref]), ('source', [self.ref, 'harness:entities:native-v2-craft-drag'])):
            with self.subTest(repro=repro, refs=refs):
                self.write_row(repro, refs)
                with self.assertRaisesRegex(ledger.Refused, 'only ref on a client source-build row'):
                    ledger.promote(self.ident, root=self.root, ctx=self.ctx)
                self.assertEqual(ledger.load_rows(self.root)[0]['status'], 'open')


class ClientRuntimeEvidenceTests(unittest.TestCase):
    def setUp(self):
        self.base = Path(self.enterContext(tempfile.TemporaryDirectory())).resolve()
        gates = {}
        self.actions = []
        for seconds, gate in ((10, 'title'), (30, 'join_local_and_enter_play'), (50, 'clean_disconnect')):
            name = f'{gate}.png'
            gates[gate] = {'result': 'pass', 'screenshot': name}
            instant = f'2026-12-02T03:00:{seconds}+00:00'
            self.actions.append({'started': instant, 'finished': instant, 'request': {'id': gate, 'cmd': 'shot'},
                                 'response': {'id': gate, 'ok': True, 'path': str(self.base / name)}})
        self.receipt = {'candidate': {}, 'runtime': {'gates': gates, 'server_admit': 'server.log'}}

    def verify(self):
        (self.base / 'actions.jsonl').write_text(''.join(json.dumps(action) + '\n' for action in self.actions))
        return client_runtime_receipt.verify(self.base, self.receipt, self.base / 'client')

    def test_placeholder_png_never_counts_as_runtime_evidence(self):
        (self.base / 'title.png').write_bytes(b'arbitrary nonempty bytes')
        with self.assertRaisesRegex(ValueError, 'invalid captured PNG .*title'):
            self.verify()

    def test_valid_png_must_be_named_in_the_capture_log(self):
        from PIL import Image

        Image.new('RGB', (8, 8)).save(self.base / 'title.png')
        self.actions.pop(0)
        with self.assertRaisesRegex(ValueError, 'PNG was not captured by the runtime action log'):
            self.verify()

    def test_valid_pngs_cannot_substitute_for_matching_server_events(self):
        from PIL import Image

        for gate in self.receipt['runtime']['gates'].values():
            Image.new('RGB', (8, 8)).save(self.base / gate['screenshot'])
        log = self.base / 'server.log'
        log.write_text('2026-12-02T03:00:20Z INFO mc_edge::server::connection: login admitted '
                       'peer=127.0.0.1:12345 connection=11 name=qa protocol=777 release="26.3"\n'
                       '2026-12-02T03:00:40Z WARN mc_edge::server::connection: connection closed '
                       'peer=127.0.0.1:12345 connection=12 stage="play-read" name=qa error=connection closed (EOF)\n')
        with self.assertRaisesRegex(ValueError, 'do not show a matching Play session and clean disconnect'):
            self.verify()

    def test_missing_runtime_gate_cannot_be_filled_by_compile_success(self):
        del self.receipt['runtime']['gates']['join_local_and_enter_play']
        with self.assertRaisesRegex(ValueError, 'must record title, local Play and clean disconnect'):
            self.verify()
