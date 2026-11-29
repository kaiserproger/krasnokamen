import hashlib
import os
from pathlib import Path
import tempfile
import unittest
from unittest.mock import patch

from tools.harness.backends import f3_construction_supply as scene


class RetainedWorldTest(unittest.TestCase):
    def test_requires_exact_checkpoint_and_no_journal(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            (root / "native").mkdir()
            (root / "journal").mkdir()
            (root / "checkpoint.marker").write_bytes(b"marker")
            (root / "native/state.redb").write_bytes(b"world")
            hashes = {"checkpoint.marker": hashlib.sha256(b"marker").hexdigest(),
                      "native/state.redb": hashlib.sha256(b"world").hexdigest()}
            with patch.dict(os.environ, {scene.WORLD_ENV: str(root)}), patch.object(scene, "WORLD_HASHES", hashes):
                self.assertEqual(scene.retained_world(), str(root))
                (root / "native/state.redb").write_bytes(b"changed")
                with self.assertRaisesRegex(ValueError, "sha256"):
                    scene.retained_world()
                (root / "native/state.redb").write_bytes(b"world")
                (root / "journal/batch").write_bytes(b"extra")
                with self.assertRaisesRegex(ValueError, "unexpected journal"):
                    scene.retained_world()

    def test_requires_world_environment(self):
        with patch.dict(os.environ, {}, clear=True):
            with self.assertRaisesRegex(ValueError, scene.WORLD_ENV):
                scene.retained_world()


if __name__ == "__main__":
    unittest.main()
