"""DATAPACK-NEW-PACK-WORLDGEN-SKIP: the start-skip assertion reads red before the fix.

The assertion is the datapack-reload scenario's `new_worldgen_pack_skipped_and_named`, taken
from the restarted server's own log. This test drives the two pieces it is built from with a
pre-fix start (the refusal the row records) and with a fixed start (the skip line):

* `write_worldgen_pack` writes exactly the trigger the cargo oracle uses — a new pack with
  `data/mod/worldgen/structure_set/a.json`, which this server cannot prepare;
* `worldgen_skip_named` distinguishes the startup error from the named skip warning emitted
  with that same error on a server that has the vanilla cache.
"""

from __future__ import annotations

import tempfile
import unittest
from pathlib import Path

from tools.harness.backends import datapack_reload

PREFIX_REFUSAL = (
    "ERROR krasnokamen: refusing to start: worldgen: Selected datapack resource "
    "mod/worldgen/structure_set/a.json: structure set mod:a is missing field placement\n"
)
FIXED_SKIP = (
    "WARN mc_core::core::recovery: Skipping new datapack file/newwg, it is not enabled: worldgen: "
    "Selected datapack resource mod/worldgen/structure_set/a.json: structure set mod:a is missing field placement\n"
)


class WorldgenSkipTest(unittest.TestCase):
    def test_writes_the_pack_the_cargo_oracle_uses(self):
        with tempfile.TemporaryDirectory() as root:
            pack = datapack_reload.write_worldgen_pack(Path(root))
            self.assertEqual(pack.name, datapack_reload.WORLDGEN_PACK)
            self.assertTrue((pack / "pack.mcmeta").is_file())
            self.assertEqual(
                (pack / "data/mod/worldgen/structure_set/a.json").read_text(),
                "{}\n", "the worldgen input the server cannot prepare")

    def test_start_refusal_does_not_satisfy_the_assertion(self):
        self.assertFalse(datapack_reload.worldgen_skip_named(PREFIX_REFUSAL))

    def test_skip_line_satisfies_the_assertion(self):
        self.assertTrue(datapack_reload.worldgen_skip_named("INFO krasnokamen: listening\n" + FIXED_SKIP))

    def test_unrelated_skip_and_refusal_lines_do_not_satisfy_the_assertion(self):
        log = "WARN Skipping new datapack file/newwg, it is not enabled: missing pack.mcmeta\n" + PREFIX_REFUSAL
        self.assertFalse(datapack_reload.worldgen_skip_named(log))


if __name__ == "__main__":
    unittest.main()
