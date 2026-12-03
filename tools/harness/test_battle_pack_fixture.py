"""The private battle pack server serves the exact archive it hashes."""
import hashlib
import io
import tempfile
import unittest
from urllib.error import HTTPError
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

    def test_delayed_exact_get_cannot_be_bypassed_and_serves_canonical_bytes(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            (root / "assets").mkdir()
            (root / "pack.mcmeta").write_text('{}')
            server = BattlePackServer(root, root)
            canonical = (root / "battle-pack.zip").read_bytes()
            try:
                with server.delay_next_get(.03) as transfer:
                    with self.assertRaises(HTTPError) as not_found:
                        urllib.request.urlopen(server.url + '?wrong', timeout=3)
                    with not_found.exception as error:
                        self.assertEqual(error.code, 404)
                    with urllib.request.urlopen(server.url, timeout=3) as response:
                        self.assertEqual(response.read(), canonical)
                    evidence = transfer.wait(1)
                    self.assertGreaterEqual(evidence["observed_delay_seconds"], .03)
                    self.assertEqual(evidence["response_bytes_written"], len(canonical))
                    with self.assertRaises(HTTPError) as duplicate:
                        urllib.request.urlopen(server.url, timeout=3)
                    with duplicate.exception as error:
                        self.assertEqual(error.code, 409)
                with urllib.request.urlopen(server.url, timeout=3) as response:
                    self.assertEqual(response.read(), canonical)
            finally:
                server.close()


if __name__ == "__main__":
    unittest.main()
