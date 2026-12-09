"""Full-nextest evidence must replace, not bypass, registered Cargo checks."""
from pathlib import Path
import tempfile
import unittest
from unittest.mock import patch
import xml.etree.ElementTree as ET

from tools.harness import ledger, profiles, regressions


class L2CargoResultsTests(unittest.TestCase):
    def setUp(self):
        self.directory = tempfile.TemporaryDirectory()
        self.addCleanup(self.directory.cleanup)
        self.root = Path(self.directory.name)
        artifacts = self.root / '.analysis'
        artifacts.mkdir()
        self.ctx = profiles.ProfileContext(artifacts)
        self.report = artifacts / 'test-junit.xml'
        ledger.write_rows(self.root, '''[[bug]]
id = "RESULT-A"
title = "observed failure A"
area = "harness"
repro = "cargo"
severity = "major"
status = "open"
source = "observed failure"
regression = ["cargo:mc-core:checks::observed"]

[[bug]]
id = "RESULT-B"
title = "observed failure B"
area = "harness"
repro = "cargo"
severity = "major"
status = "open"
source = "observed failure"
regression = ["cargo:mc-edge:checks::other"]
''')
        self.enterContext(patch.object(regressions, 'REPO_ROOT', self.root))
        command = self.enterContext(patch.object(
            profiles, '_run_command', side_effect=AssertionError('must not rerun Cargo')))
        self.addCleanup(command.assert_not_called)

    def write_report(self, first=None, *, omitted=False, package='mc-core', name='checks::observed'):
        # Nextest's documented Jenkins XML: one suite per package/binary and
        # full Rust test names, with failure/error/skipped children as applicable.
        root = ET.Element('testsuites')
        if not omitted:
            suite = ET.SubElement(root, 'testsuite', name=f'{package}::mc_core')
            case = ET.SubElement(suite, 'testcase', name=name)
            if first:
                ET.SubElement(case, first)
        suite = ET.SubElement(root, 'testsuite', name='mc-edge::mc_edge')
        ET.SubElement(suite, 'testcase', name='checks::other')
        ET.ElementTree(root).write(self.report, encoding='utf-8', xml_declaration=True)

    def test_all_registered_refs_pass_without_second_cargo_run(self):
        self.write_report()
        details = regressions.run(self.ctx, cargo_junit=self.report)
        self.assertEqual(details['cargo_checks_reused'], 2)

    def test_failed_ref_names_its_row(self):
        for outcome in ('failure', 'error'):
            with self.subTest(outcome=outcome):
                self.write_report(outcome)
                with self.assertRaisesRegex(RuntimeError, 'RESULT-A.*failed'):
                    regressions.run(self.ctx, cargo_junit=self.report)

    def test_missing_ref_names_its_row(self):
        self.write_report(omitted=True)
        with self.assertRaisesRegex(RuntimeError, 'RESULT-A.*not executed'):
            regressions.run(self.ctx, cargo_junit=self.report)

    def test_ignored_ref_names_its_row(self):
        self.write_report('skipped')
        with self.assertRaisesRegex(RuntimeError, 'RESULT-A.*skipped'):
            regressions.run(self.ctx, cargo_junit=self.report)

    def test_package_and_full_test_name_must_match(self):
        for changes in ({'package': 'other-crate'}, {'name': 'checks::observed_suffix'}):
            with self.subTest(changes=changes):
                self.write_report(**changes)
                with self.assertRaisesRegex(RuntimeError, 'RESULT-A.*not executed'):
                    regressions.run(self.ctx, cargo_junit=self.report)

    def test_missing_or_malformed_report_fails_closed(self):
        for content in (None, '<testsuites>', '<not-nextest/>'):
            with self.subTest(content=content):
                if content is not None:
                    self.report.write_text(content)
                with self.assertRaisesRegex(RuntimeError, 'RESULT-A.*RESULT-B.*JUnit'):
                    regressions.run(self.ctx, cargo_junit=self.report)

    def test_success_in_another_binary_does_not_hide_failure(self):
        self.write_report('failure')
        root = ET.parse(self.report).getroot()
        suite = ET.SubElement(root, 'testsuite', name='mc-core::other_binary')
        ET.SubElement(suite, 'testcase', name='checks::observed')
        ET.ElementTree(root).write(self.report)
        with self.assertRaisesRegex(RuntimeError, 'RESULT-A.*failed'):
            regressions.run(self.ctx, cargo_junit=self.report)

    def test_python_refs_still_execute(self):
        self.write_report()
        row = ledger.load_rows(self.root)[0]
        row['regression'].append('python:tools.harness.test_example:Example.test_case')
        with patch.object(ledger, 'load_rows', return_value=[row]), patch.object(
                ledger, '_run_python', return_value={
                    ('tools.harness.test_example', 'Example.test_case'): (ledger.GREEN, '')
                }) as execute:
            regressions.run(self.ctx, cargo_junit=self.report)
        execute.assert_called_once_with(
            self.ctx, {('tools.harness.test_example', 'Example.test_case')}, self.root)

    def stub_rust_stages(self):
        ledger._git(self.root, 'init', '--quiet', '--template=')
        ledger._git(self.root, 'add', 'docs/bugs/rows')
        ledger._git(self.root, '-c', 'user.name=Test', '-c', 'user.email=test@example.invalid',
                    '-c', 'commit.gpgsign=false', 'commit', '--quiet', '-m', 'fixture')
        self.enterContext(patch.object(profiles, 'REPO_ROOT', self.root))
        return [self.enterContext(patch.object(profiles, stage, return_value={}))
                for stage in ('run_fmt', 'run_clippy', 'run_code_health', 'run_test')]

    def test_invalid_ledger_refuses_before_rust_stages(self):
        stages = self.stub_rust_stages()
        row = ledger.row_path(self.root, 'RESULT-A')
        row.write_text(row.read_text().replace('regression = ["cargo:mc-core:checks::observed"]\n', ''))
        with self.assertRaisesRegex(ValueError, 'RESULT-A: regression must be a list'):
            profiles.run_correctness(self.ctx)
        for stage in stages:
            stage.assert_not_called()

    def test_correctness_executes_the_validated_plan_and_keeps_failed_row(self):
        *_, run_test = self.stub_rust_stages()

        def failed_run(context, *, full):
            self.assertTrue(full)
            self.write_report('failure')
            raise RuntimeError('nextest failed')

        run_test.side_effect = failed_run
        with patch.object(ledger, 'load_rows', wraps=ledger.load_rows) as load_rows:
            with self.assertRaisesRegex(RuntimeError, 'nextest failed.*RESULT-A.*failed'):
                profiles.run_correctness(self.ctx)
        load_rows.assert_called_once_with(self.root)

    def test_correctness_keeps_native_scenes_out_of_default_scope(self):
        *_, run_test = self.stub_rust_stages()
        row = ledger.row_path(self.root, 'RESULT-A')
        row.write_text(row.read_text().replace(
            '"cargo:mc-core:checks::observed"]',
            '"cargo:mc-core:checks::observed", "harness:scene-shot:native-zombie-horse-saddle"]'))

        def passed_run(context, *, full):
            self.write_report()
            return {}

        run_test.side_effect = passed_run
        with patch.object(regressions, '_release_server',
                          side_effect=AssertionError('default scope must not require a pin')):
            details = profiles.run_correctness(self.ctx)
        self.assertEqual(details['client_checks'], 1)
        self.assertFalse(details['client_executed'])
        self.assertEqual(details['cargo_checks_reused'], 2)

    def test_ledger_edit_during_rust_stages_invalidates_the_plan(self):
        *_, run_test = self.stub_rust_stages()

        def edited_run(context, *, full):
            self.write_report()
            row = ledger.row_path(self.root, 'RESULT-A')
            row.write_text(row.read_text().replace('checks::observed', 'checks::not_executed'))
            return {}

        run_test.side_effect = edited_run
        with self.assertRaisesRegex(RuntimeError, 'ledger changed after preflight'):
            profiles.run_correctness(self.ctx)


class L2ReportCaptureTests(unittest.TestCase):
    def test_full_run_discards_stale_reports_and_captures_failed_run(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            artifacts = root / 'artifacts'
            artifacts.mkdir()
            source = root / 'target/nextest/default/junit.xml'
            source.parent.mkdir(parents=True)
            source.write_text('stale source')
            report = artifacts / 'test-junit.xml'
            report.write_text('stale artifact')

            def failed_run(*args, **kwargs):
                self.assertFalse(source.exists())
                self.assertFalse(report.exists())
                source.write_text('<testsuites/>')
                raise RuntimeError('nextest failed')

            # A Cargo slot target elsewhere must not move nextest's workspace-root store.
            with patch.object(profiles, 'REPO_ROOT', root), patch.dict(
                    'os.environ', {'CARGO_TARGET_DIR': str(root / 'slot-target')}), patch.object(
                    profiles, '_run_command', side_effect=failed_run):
                with self.assertRaisesRegex(RuntimeError, 'nextest failed'):
                    profiles.run_test(profiles.ProfileContext(artifacts), full=True)
            self.assertEqual(report.read_text(), '<testsuites/>')

    def test_full_run_cannot_opt_into_ignored_tests(self):
        with tempfile.TemporaryDirectory() as directory:
            for args in (['--run-ignored', 'all'], ['--run-ignored=only']):
                with self.subTest(args=args), patch.object(profiles, '_run_command') as command:
                    with self.assertRaisesRegex(ValueError, 'non-ignored'):
                        profiles.run_test(profiles.ProfileContext(Path(directory), extra_args=args), full=True)
                    command.assert_not_called()
