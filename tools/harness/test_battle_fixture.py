"""Battle fixture observations over the same WAL frames as live gates."""
import json
from pathlib import Path
import tempfile
import unittest

from . import wal_frame
from .backends.battle_fixture import PublishedBattle


def publish(root: Path, tick: int, kind: str, row: dict) -> None:
    payload = json.dumps({"Dimension": {
        "dimension": "minecraft:overworld",
        "entries": [{kind: {"id": 69, "tick": tick, **row}}],
    }}).encode() + b"\n"
    identity = (b"saddle-fixture!!", b"battle!!", b"palette!")
    (root / wal_frame.batch_name(tick, tick)).write_bytes(
        wal_frame.encode(tick, tick, payload, identity))


class PublishedBattleTests(unittest.TestCase):
    def test_saddle_and_remount_follow_compact_postimages(self):
        def state(riders, saddle):
            return {"entity_life": {"mount": {"riders": riders}},
                    "loot": {"saddle": saddle}, "age": 90, "breed_cooldown": 0}

        with tempfile.TemporaryDirectory() as path:
            root = Path(path)
            observer = PublishedBattle(root)
            identity = "bace79d1-a1b8-45ad-b306-8ed12ca87ebe"
            husk = "01312619-e8f1-464e-b659-a827b68539e5"
            player = "e65b121b-139d-3436-a2d9-8bd6d5b0baf1"
            saddle = {"item_id": 949, "count": 1}
            publish(root, 2641, "Entity", {"uuid": identity, "alive": True,
                                            "state": state([husk], None)})
            publish(root, 2747, "EntityState", {"state": state([], None)})
            publish(root, 2763, "EntityState", {"state": state([], saddle)})
            observer._advance()
            horse = observer.entities[69]
            self.assertEqual(horse["state"]["loot"]["saddle"], saddle)
            self.assertEqual(horse["state"]["entity_life"]["mount"]["riders"], [])

            publish(root, 2764, "EntityState", {"state": state([player], saddle)})
            observer._advance()
            horse = observer.entities[69]
            self.assertEqual(horse["state"]["entity_life"]["mount"]["riders"], [player])
            self.assertEqual(horse["uuid"], identity)
            self.assertTrue(horse["alive"])
            self.assertEqual(horse["tick"], 2764)
