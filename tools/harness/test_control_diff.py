import os
from pathlib import Path
import subprocess
import sys
import tempfile
import unittest
from unittest.mock import patch

from . import control_diff, ledger, regressions


class ControlDiffTests(unittest.TestCase):
    FILE = 'src/example.rs'

    def diff(self, hunks, path=FILE):
        return f'diff --git a/{path} b/{path}\nindex 1111111..2222222 100644\n--- a/{path}\n+++ b/{path}\n{hunks}'

    def test_mapping_uses_validated_complete_zero_context_diff(self):
        text = self.diff('@@ -79,4 +79 @@\n-a\n-b\n-c\n-d\n+e\n')
        files = control_diff.parse(text)
        self.assertEqual(control_diff.candidate_line(files, self.FILE, 82), 85)
        self.assertIsNone(control_diff.candidate_line(files, self.FILE, 79))
        self.assertEqual(control_diff.candidate_line(files, 'src/unchanged.rs', 9), 9)
        with self.assertRaises(control_diff.DiffError):
            control_diff.parse(text + 'unsupported output\n')

    def test_insertion_deletion_and_ambiguous_files(self):
        text = self.diff('@@ -1,0 +2 @@\n+inserted\n@@ -5,2 +5,0 @@\n-removed\n-removed\n')
        files = control_diff.parse(text)
        for line, expected in ((1, 1), (2, None), (3, 2), (6, 7), (7, 8)):
            with self.subTest(line=line):
                self.assertEqual(control_diff.candidate_line(files, self.FILE, line), expected)
        binary = f'diff --git a/{self.FILE} b/{self.FILE}\nBinary files a/{self.FILE} and b/{self.FILE} differ\n'
        self.assertIsNone(control_diff.candidate_line(control_diff.parse(binary), self.FILE, 2))
        created = f'diff --git a/{self.FILE} b/{self.FILE}\nnew file mode 100644\n--- /dev/null\n+++ b/{self.FILE}\n@@ -0,0 +1 @@\n+new\n'
        self.assertIsNone(control_diff.candidate_line(control_diff.parse(created), self.FILE, 1))

    def test_malformed_truncated_context_and_rename_fail_closed(self):
        cases = ('', 'unsupported output\n',
                 self.diff('@@ malformed\n'),
                 self.diff('@@ -1,2 +1 @@\n-old\n+new\n'),
                 self.diff('@@ -1 +1 @@\n context\n-old\n+new\n'),
                 self.diff('@@ -1 +1 @@\n-old\n+new\n@@ -1 +1 @@\n-old\n+new\n'),
                 f'diff --git a/{self.FILE} b/src/other.rs\n')
        for text in cases:
            with self.subTest(text=text), self.assertRaises(control_diff.DiffError):
                control_diff.parse(text)

    def repo(self):
        directory = tempfile.TemporaryDirectory()
        self.addCleanup(directory.cleanup)
        root = Path(directory.name)
        subprocess.run(['git', '-C', str(root), 'init', '-q'], check=True)
        (root / 'src').mkdir()
        (root / self.FILE).write_text('before\n')
        (root / '.gitattributes').write_text('*.rs diff=hidden\n')
        (root / '.gitignore').write_text('ignored.rs\n')
        subprocess.run(['git', '-C', str(root), 'add', '.'], check=True)
        return root

    def test_git_configuration_cannot_hide_or_reformat_the_control(self):
        root = self.repo()
        (root / self.FILE).write_text('after\n')
        baseline, _ = control_diff.capture(root, [self.FILE])
        overrides = {'GIT_CONFIG_COUNT': '6',
                     'GIT_CONFIG_KEY_0': 'diff.external', 'GIT_CONFIG_VALUE_0': '/usr/bin/true',
                     'GIT_CONFIG_KEY_1': 'diff.hidden.textconv', 'GIT_CONFIG_VALUE_1': '/usr/bin/true',
                     'GIT_CONFIG_KEY_2': 'diff.context', 'GIT_CONFIG_VALUE_2': '19',
                     'GIT_CONFIG_KEY_3': 'diff.interHunkContext', 'GIT_CONFIG_VALUE_3': '19',
                     'GIT_CONFIG_KEY_4': 'diff.noprefix', 'GIT_CONFIG_VALUE_4': 'true',
                     'GIT_CONFIG_KEY_5': 'diff.mnemonicPrefix', 'GIT_CONFIG_VALUE_5': 'true'}
        with patch.dict(os.environ, overrides):
            captured, _ = control_diff.capture(root, [self.FILE])
        self.assertEqual(captured, baseline)

    def test_fingerprint_ignores_external_diff_and_textconv_drivers(self):
        root = self.repo()
        subprocess.run(['git', '-C', str(root), '-c', 'user.name=Test', '-c', 'user.email=test@example',
                        'commit', '-qm', 'fixture'], check=True)
        (root / self.FILE).write_text('after\n')
        baseline = ledger.tree_fingerprint(root)
        overrides = {'GIT_CONFIG_COUNT': '2',
                     'GIT_CONFIG_KEY_0': 'diff.external', 'GIT_CONFIG_VALUE_0': '/usr/bin/true',
                     'GIT_CONFIG_KEY_1': 'diff.hidden.textconv', 'GIT_CONFIG_VALUE_1': '/usr/bin/true'}
        with patch.dict(os.environ, overrides):
            configured = ledger.tree_fingerprint(root)
        self.assertTrue(baseline['dirty'])
        self.assertEqual(configured, baseline)

    def test_empty_or_untracked_control_never_becomes_identity(self):
        root = self.repo()
        with self.assertRaises(control_diff.DiffError):
            control_diff.capture(root, [self.FILE])
        (root / self.FILE).write_text('after\n')
        (root / 'ignored.rs').write_text('untracked\n')
        with self.assertRaisesRegex(control_diff.DiffError, 'untracked'):
            control_diff.capture(root, [self.FILE, 'ignored.rs'])

    def test_control_diff_must_cover_every_touched_tracked_file(self):
        root = self.repo()
        (root / 'src/other.rs').write_text('unchanged\n')
        subprocess.run(['git', '-C', str(root), 'add', 'src/other.rs'], check=True)
        (root / self.FILE).write_text('after\n')
        with self.assertRaisesRegex(control_diff.DiffError, 'omits touched paths'):
            control_diff.capture(root, [self.FILE, 'src/other.rs'])

    def test_changed_but_empty_or_unknown_output_refuses(self):
        untracked = subprocess.CompletedProcess([], 0, b'', b'')
        for status, text in ((1, b''), (1, b'unsupported output\n'), (2, b'')):
            with self.subTest(status=status, text=text):
                result = subprocess.CompletedProcess([], status, text, b'producer failed')
                with patch.object(control_diff.subprocess, 'run', side_effect=[untracked, result]):
                    with self.assertRaises(control_diff.DiffError):
                        control_diff.capture(Path('.'), [self.FILE])


class ExplicitControlATests(unittest.TestCase):
    REF = 'cargo:mc-core:tests::water'
    FILE = 'src/water_tests.rs'

    def entry(self, line, kind='assertion'):
        return {'state': ledger.RED, 'detail': 'FAIL',
                'assertion': {'file': self.FILE, 'line': line, 'column': 1, 'error': 'panic', 'class': kind}}

    def test_old_oracle_must_be_the_named_unambiguous_assertion(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            (root / 'src').mkdir()
            (root / self.FILE).write_text(
                '#[test] fn water() {\n'
                'assert_eq!(1, 1); // assert!(ignored)\n'
                'assert!(true); assert!(true);\n'
                'let _ = "assert!(ignored)";\n'
                'assert!(true); assert ! [false];\n'
                'assert!(true); assert ! {false};\n'
                'assert!(true); assert\n'
                ' ! [false];\n'
                'assert ! [false];\n'
                'assert ! {false};\n'
                'assert ! (false);\n'
                'assert!(true); assert ! (false);\n'
                '}\n')
            for expected, entry, state in (
                    (2, self.entry(2), ledger.RED),
                    (2, self.entry(3), ledger.UNPROVEN_PANIC),
                    (3, self.entry(3), ledger.UNPROVEN_PANIC),
                    (4, self.entry(4), ledger.UNPROVEN_PANIC),
                    (5, self.entry(5), ledger.UNPROVEN_PANIC),
                    (6, self.entry(6), ledger.UNPROVEN_PANIC),
                    (7, self.entry(7), ledger.UNPROVEN_PANIC),
                    (9, self.entry(9), ledger.RED),
                    (10, self.entry(10), ledger.RED),
                    (11, self.entry(11), ledger.RED),
                    (12, self.entry(12), ledger.UNPROVEN_PANIC),
                    (2, self.entry(2, 'fixture'), ledger.UNPROVEN_PANIC),
                    (2, {'state': ledger.RED, 'detail': 'FAIL'}, ledger.UNPROVEN_PANIC)):
                row = {'regression': [self.REF], 'control_a_assertions': {self.REF: f'{self.FILE}:{expected}'}}
                with self.subTest(expected=expected, entry=entry):
                    result = ledger._strict_control_a({self.REF: entry}, row, root)
                    self.assertEqual(result[self.REF]['state'], state)
            self.assertEqual(ledger._panic_class(root, (self.FILE, 9), 'custom failure'), 'assertion')
            self.assertEqual(ledger._panic_class(root, (self.FILE, 10), 'custom failure'), 'assertion')
            self.assertEqual(ledger._client_test_assertion(root, self.entry(9), {self.FILE}), 'assertion')
            self.assertEqual(ledger._client_test_assertion(root, self.entry(10), {self.FILE}), 'assertion')
            self.assertEqual(ledger._panic_class(root, (self.FILE, 11), 'custom failure'), 'assertion')
            self.assertEqual(ledger._client_test_assertion(root, self.entry(11), {self.FILE}), 'assertion')

    def test_historical_water_and_summon_have_independent_a_b_assertions(self):
        for a_line, b_line in ((82, 85), (2462, 2488)):
            with self.subTest(a_line=a_line), tempfile.TemporaryDirectory() as directory:
                root = Path(directory)
                (root / 'src').mkdir()
                (root / self.FILE).write_text('// filler\n' * (a_line - 1) + 'assert!(true);\n')
                row = {'regression': [self.REF],
                       'control_a_assertions': {self.REF: f'{self.FILE}:{a_line}'},
                       'proving_assertions': {self.REF: f'{self.FILE}:{b_line}'}}
                a = ledger._classify_control('B', {self.REF: self.entry(a_line)}, row, root,
                                             expected=row['control_a_assertions'])
                self.assertEqual(ledger._strict_control_a(a, row, root)[self.REF]['state'], ledger.RED)
                # A nonempty validated change elsewhere leaves B's test-file coordinates unchanged.
                mapping = control_diff.parse(
                    'diff --git a/src/other.rs b/src/other.rs\n'
                    '--- a/src/other.rs\n+++ b/src/other.rs\n@@ -1 +1 @@\n-old\n+new\n')
                b = ledger._classify_control('B', {self.REF: self.entry(b_line)}, row, root, mapped=mapping)
                self.assertEqual(b[self.REF]['state'], ledger.RED)
                wrong = ledger._classify_control('B', {self.REF: self.entry(b_line - 1)}, row, root, mapped=mapping)
                self.assertEqual(wrong[self.REF]['state'], ledger.UNPROVEN_PANIC)

    def test_named_b_maps_shifted_control_line_back_to_candidate(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            row = {'proving_assertions': {self.REF: f'{self.FILE}:85'}}
            mapping = control_diff.parse(
                f'diff --git a/{self.FILE} b/{self.FILE}\n'
                f'--- a/{self.FILE}\n+++ b/{self.FILE}\n'
                '@@ -79,4 +79 @@\n-a\n-b\n-c\n-d\n+e\n')
            for line, state in ((82, ledger.RED), (83, ledger.UNPROVEN_PANIC),
                                (79, ledger.UNPROVEN_PANIC)):
                with self.subTest(line=line):
                    result = ledger._classify_control('B', {self.REF: self.entry(line)}, row, root, mapped=mapping)
                    self.assertEqual(result[self.REF]['state'], state)
            python_ref = 'python:tools.harness.test_x:X.test_x'
            python_row = {'proving_assertions': {python_ref: f'{self.FILE}:85'}}
            python_entry = {'state': ledger.RED, 'assertion': {'file': str(root / self.FILE),
                            'line': 82, 'error': 'AssertionError'}}
            result = ledger._classify_control('B', {python_ref: python_entry}, python_row, root, mapped=mapping)
            self.assertEqual(result[python_ref]['state'], ledger.RED)

    def test_cargo_rejects_every_malformed_explicit_b_binding(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            entry = self.entry(2)
            for value in (f'{self.FILE}:0', 'wrong-name', '', None, f'{self.FILE}:3'):
                with self.subTest(value=value):
                    row = {'proving_assertions': {self.REF: value}}
                    result = ledger._classify_control('B', {self.REF: entry}, row, root)
                    self.assertEqual(result[self.REF]['state'], ledger.UNPROVEN_PANIC)
            valid = {'proving_assertions': {self.REF: f'{self.FILE}:2'}}
            self.assertEqual(ledger._classify_control('B', {self.REF: entry}, valid, root)[self.REF]['state'],
                             ledger.RED)
            self.assertEqual(ledger._classify_control('B', {self.REF: entry}, {}, root)[self.REF]['state'],
                             ledger.RED)

    def test_python_non_location_proving_name_keeps_existing_meaning(self):
        ref = 'python:tools.harness.test_x:X.test_x'
        entry = {'state': ledger.RED, 'assertion': {'file': '/nonexistent/test_x.py',
                 'line': 2, 'error': 'AssertionError'}}
        row = {'proving_assertions': {ref: 'test_x'}}
        self.assertEqual(ledger._classify_control('B', {ref: entry}, row, Path('/nonexistent'))[ref]['state'],
                         ledger.RED)

    def test_python_traceback_location_and_syntax(self):
        ref = 'python:tools.harness.test_x:X.test_x'
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            (root / 'test_x.py').write_text('def test_x(self):\n    self.assertEqual(1, 1)\n    assert True; assert True\n    self.fail("wrong")\n')
            row = {'regression': [ref], 'control_a_assertions': {ref: 'test_x.py:2'}}
            entry = {'state': ledger.RED, 'assertion': {'file': str(root / 'test_x.py'),
                     'line': 2, 'error': 'AssertionError'}}
            self.assertEqual(ledger._strict_control_a({ref: entry}, row, root)[ref]['state'], ledger.RED)
            row['control_a_assertions'][ref] = 'test_x.py:3'
            entry['assertion']['line'] = 3
            self.assertEqual(ledger._strict_control_a({ref: entry}, row, root)[ref]['state'], ledger.UNPROVEN_PANIC)
            row['control_a_assertions'][ref] = 'test_x.py:4'
            entry['assertion']['line'] = 4
            self.assertEqual(ledger._strict_control_a({ref: entry}, row, root)[ref]['state'], ledger.RED)

    def test_real_python_control_b_rejects_another_assertion_on_named_line(self):
        ref = 'python:tools.harness.test_x:X.test_x'
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            source = root / 'test_x.py'
            row = {'regression': [ref], 'proving_assertions': {ref: 'test_x.py:3'}}
            for assertions, expected in (
                    ('assert value != "defect", "different"; assert value != "never", "declared"',
                     ledger.UNPROVEN_PANIC),
                    ('assert value != "defect", "declared"', ledger.RED)):
                source.write_text(f'def test_x():\n    value = "defect"\n    {assertions}\ntest_x()\n')
                result = subprocess.run([sys.executable, str(source)], capture_output=True, text=True)
                self.assertNotEqual(result.returncode, 0)
                assertion = ledger._python_assertion(result.stderr)
                self.assertIsNotNone(assertion)
                entry = {'state': ledger.RED, 'assertion': assertion}
                with self.subTest(assertions=assertions):
                    classified = ledger._classify_control('B', {ref: entry}, row, root)
                    self.assertEqual(ledger._strict_control_b(classified, row, root)[ref]['state'], expected)

    def test_real_rustc_operand_panic_is_not_macro_assertion(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            (root / 'src').mkdir()
            source = root / 'src' / 'operand_tests.rs'
            source.write_text(
                '#[test]\n'
                'fn operand() {\n'
                '    let fixture: Vec<u8> = Vec::new();\n'
                '    assert_eq!(fixture[0], 2);\n'
                '}\n'
                '#[test]\n'
                'fn comparison() {\n'
                '    let fixture = [1];\n'
                '    assert_eq!(fixture[0], 2);\n'
                '}\n')
            subprocess.run(['rustc', '--test', 'src/operand_tests.rs', '-o', 'tests-bin'],
                           cwd=root, check=True, capture_output=True, text=True)
            entries, expected = {}, {}
            for name, line in (('operand', 4), ('comparison', 9)):
                result = subprocess.run([str(root / 'tests-bin'), '--exact', name, '--nocapture'],
                                        cwd=root, capture_output=True, text=True)
                self.assertNotEqual(result.returncode, 0)
                ref = f'cargo:mc-core:tests::{name}'
                text = f'        FAIL [   0.001s] mc-core tests::{name}\n{result.stderr}'
                location = ledger._panic_locations(text)[('mc-core', f'tests::{name}')]
                self.assertEqual(location[:2], ('src/operand_tests.rs', line))
                entries[ref] = {'state': ledger.RED, 'assertion': {
                    'file': location[0], 'line': location[1], 'error': 'panic',
                    'class': ledger._panic_class(root, location[:2], location[2]), 'column': location[3]}}
                expected[ref] = f'src/operand_tests.rs:{line}'
            row = {'regression': list(entries), 'control_a_assertions': expected}
            a = ledger._strict_control_a(entries, row, root)
            b = ledger._strict_control_b(entries, row, root)
            for control in (a, b):
                self.assertEqual(control['cargo:mc-core:tests::operand']['state'], ledger.UNPROVEN_PANIC)
                self.assertEqual(control['cargo:mc-core:tests::comparison']['state'], ledger.RED)
            comparison = entries['cargo:mc-core:tests::comparison']['assertion']
            comparison.pop('column')
            self.assertEqual(ledger._strict_control_b(entries, row, root)
                             ['cargo:mc-core:tests::comparison']['state'], ledger.UNPROVEN_PANIC)

    def test_rust_macro_columns_include_qualified_paths_and_tabs(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            path = root / 'tests.rs'
            path.write_text('std::assert_eq!(1, 2);\n::std::assert!(false);\n\tassert ! [false];\n'
                            'let _ = "🐮"; assert!(false);\n')
            for line, column, expected in ((1, 1, True), (1, 6, False), (2, 1, True),
                                           (2, 8, False), (3, 5, True), (3, 2, False),
                                           (4, 17, False), (1, None, False)):
                with self.subTest(line=line, column=column):
                    self.assertEqual(ledger._source_has_one_assertion(root, 'tests.rs', line, column), expected)

    def test_row_schema_keeps_historical_rows_but_requires_a_before_reproof(self):
        row = {'test_only_fix': True, 'regression': [self.REF]}
        self.assertIsNone(regressions._control_a_assertions_error(row))
        self.assertIsNotNone(regressions._control_a_assertions_error(row, required=True))
        for location in ('/etc/x.rs:1', '../x.rs:1', 'src/../x.rs:1', 'src/x.rs:0', 'src/x.rs:x', 'src\\x.rs:1'):
            with self.subTest(location=location):
                row['control_a_assertions'] = {self.REF: location}
                self.assertIsNotNone(regressions._control_a_assertions_error(row))
        row['control_a_assertions'] = {self.REF: f'{self.FILE}:2'}
        self.assertIsNone(regressions._control_a_assertions_error(row, required=True))
        row['test_only_fix'] = False
        self.assertIsNotNone(regressions._control_a_assertions_error(row))
