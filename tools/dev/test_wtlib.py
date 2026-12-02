"""Worktree helper behavior shared by migrated owner-host checkouts."""
import importlib.machinery
import importlib.util
import shutil
import tempfile
import unittest
from pathlib import Path

from tools.dev import wtlib


class WorkRootTests(unittest.TestCase):
    def test_relocated_checkout_anchors_shared_paths_to_its_runtime(self):
        with tempfile.TemporaryDirectory() as directory:
            runtime = Path(directory) / 'migration' / 'runtime'
            source = runtime / 'solaris' / 'tools' / 'dev' / 'wtlib.py'
            source.parent.mkdir(parents=True)
            shutil.copyfile(wtlib.__file__, source)
            loader = importlib.machinery.SourceFileLoader('wtlib_relocated_test', str(source))
            spec = importlib.util.spec_from_loader(loader.name, loader)
            module = importlib.util.module_from_spec(spec)
            loader.exec_module(module)

            self.assertEqual(module.WORK, runtime)
            self.assertEqual(module.REPOS['core'], runtime / 'solaris')
            self.assertEqual(module.WT, runtime / 'wt')
            self.assertEqual(module.PINS, runtime / 'pins')
            self.assertEqual(module.MEM_RUN, runtime / 'solaris' / 'tools' / 'dev' / 'mem-run.sh')


if __name__ == '__main__':
    unittest.main()
