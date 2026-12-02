"""Worktree helper behavior shared by migrated owner-host checkouts."""
import importlib.machinery
import importlib.util
import shutil
import subprocess
import tempfile
import unittest
from pathlib import Path

from tools.dev import wtlib


class WorkRootTests(unittest.TestCase):
    def test_relocated_checkout_anchors_shared_paths_to_its_runtime(self):
        with tempfile.TemporaryDirectory() as directory:
            runtime = (Path(directory) / 'migration' / 'runtime').resolve()
            main = runtime / 'solaris'
            main_source = main / 'tools' / 'dev' / 'wtlib.py'
            main_source.parent.mkdir(parents=True)
            shutil.copyfile(wtlib.__file__, main_source)

            def git(*args):
                subprocess.run(['git', '-C', str(main), *args], check=True,
                               capture_output=True, text=True)

            git('init', '-q')
            git('-c', 'user.name=wtlib-test', '-c', 'user.email=wtlib@example.invalid',
                'commit', '--allow-empty', '-qm', 'base')
            linked = runtime / 'wt' / 'Linked'
            git('worktree', 'add', '-q', '-b', 'linked-test', str(linked))
            linked_source = linked / 'tools' / 'dev' / 'wtlib.py'
            linked_source.parent.mkdir(parents=True)
            shutil.copyfile(wtlib.__file__, linked_source)

            for label, source in (('main', main_source), ('linked', linked_source)):
                with self.subTest(checkout=label):
                    loader = importlib.machinery.SourceFileLoader(f'wtlib_{label}_test', str(source))
                    spec = importlib.util.spec_from_loader(loader.name, loader)
                    module = importlib.util.module_from_spec(spec)
                    loader.exec_module(module)

                    self.assertEqual(module.WORK, runtime)
                    self.assertEqual(module.REPOS['core'], main)
                    self.assertEqual(module.WT, runtime / 'wt')
                    self.assertEqual(module.PINS, runtime / 'pins')
                    self.assertEqual(module.MEM_RUN, main / 'tools' / 'dev' / 'mem-run.sh')
                    module.check_host()


if __name__ == '__main__':
    unittest.main()
