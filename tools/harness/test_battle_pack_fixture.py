"""The private battle pack server serves the exact archive it hashes."""
import hashlib
import io
import tempfile
import unittest
import urllib.request
import zipfile
from pathlib import Path

from .backends.battle_pack_fixture import BattlePackServer


class BattlePackFixtureTests(unittest.TestCase):
    def test_served_archive_contains_pack_and_has_matching_sha1(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory) / "source"
            (root / "assets/example").mkdir(parents=True)
            (root / "pack.mcmeta").write_text('{}')
            (root / "assets/example/model.json").write_text('{"x":1}')
            server = BattlePackServer(root, Path(directory))
            try:
                with urllib.request.urlopen(server.url, timeout=3) as response:
                    data = response.read()
                self.assertEqual(hashlib.sha1(data).hexdigest(), server.sha1)
                self.assertEqual(server.requests, ["/battle-pack.zip"])
                with zipfile.ZipFile(io.BytesIO(data)) as archive:
                    self.assertEqual(set(archive.namelist()), {"pack.mcmeta", "assets/example/model.json"})
            finally:
                server.close()


if __name__ == "__main__":
    unittest.main()
