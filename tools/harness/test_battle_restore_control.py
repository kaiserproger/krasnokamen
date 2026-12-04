"""Independent expected custody vs. real-reopen-shaped output edge cases."""
import unittest

from .backends import battle_recovery as recovery
from .backends.battle_restore_control import adjudicate, custody_witness

DIM = "minecraft:overworld"
UUID = "4d13f76b-0749-4c3a-b96d-75e5c3ad48f7"
HOLDER = f"{DIM}/{UUID}"
MODEL = {"minecraft:item_model": "krasnokamen_battle:iron_spear"}
SPEAR = recovery._stack_record(f"entity:{HOLDER}", "item_entity", DIM, "/Item",
                               {"id": "minecraft:iron_spear", "count": 1, "components": MODEL}, 5)
STONE = recovery._stack_record(f"entity:{HOLDER}", "item_entity", DIM, "/Item",
                                {"id": "minecraft:stone", "count": 1}, 7)
KIT = {SPEAR["key"]: 1}
BIRTH = {"dimension": DIM, "uuid": UUID, "id": 331, "tick": 9, "alive": True, "has_item": True, "age": 1}


def phase(name, tick, age):
    stack = {**SPEAR, "age": age}
    return {"phase": name, "replay_tick": tick, "epoch": 0, "stacks": [stack], "entities": {HOLDER: {}},
            "reopen": {"replay_tick": tick + 1, "stacks": [{**stack, "age": age + 1}]}}


class RestoreOnlyControlTests(unittest.TestCase):
    def setUp(self):
        self.early = phase("early", 11, 3)
        self.candidate = phase("crash", 13, 5)
        self.history = {"spans": [(i, i) for i in range(9, 14)], "spawns": [BIRTH], "removals": [], "motions": {}}
        self.witness = custody_witness(self.candidate, KIT, set(), self.history)

    def run_control(self, actual):
        mutated = {"replay_tick": 14, "stacks": actual}
        return adjudicate(self.early, self.candidate, mutated, KIT, set(), self.history, self.witness)

    def test_exact_loss_is_detected_even_when_both_exports_agree(self):
        result = self.run_control([STONE])
        self.assertTrue(result["candidate_pass"])
        self.assertTrue(result["g3_mismatch"])
        self.assertTrue(result["g1_not_passed"])
        self.assertEqual(result["masked_control"]["verdict"], "incomplete")
        self.assertEqual(self.witness["wire_id"], 331)

    def test_unchanged_custody_is_not_a_successful_control(self):
        result = self.run_control(self.candidate["reopen"]["stacks"])
        self.assertTrue(result["candidate_pass"])
        self.assertFalse(result["g3_mismatch"])
        self.assertFalse(result["g1_not_passed"])

    def test_losing_the_whole_holder_does_not_count_as_slot_mutation(self):
        result = self.run_control([])
        self.assertFalse(result["g3_mismatch"])
        self.assertTrue(result["g1_not_passed"])

    def test_witness_refuses_wire_id_reused_before_cut(self):
        self.history["spawns"].append({**BIRTH, "tick": 12, "uuid": "f0cf037d-012c-4453-bfbe-703984f5136d"})
        with self.assertRaisesRegex(recovery.Incomplete, "reused or removed wire ID"):
            custody_witness(self.candidate, KIT, set(), self.history)
