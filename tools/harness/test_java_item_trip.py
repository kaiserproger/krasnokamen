import unittest
from uuid import UUID

from tools.harness.backends.java_item_trip import LANES, _census, _checks


class ItemTripTest(unittest.TestCase):
    def setUp(self):
        observer = str(UUID(int=100))
        messages = ["JMatrix00 has the following entity data: {Inventory: [], playerGameType: 0, UUID: [I; 0, 0, 0, 100]}"]
        self.drops = []
        for n, (item, x) in enumerate(LANES.items(), 1):
            messages.append(f'Item has the following entity data: {{UUID: [I; 0, 0, 0, {n}], Age: 103s, '
                            f'Item: {{id: "{item}", count: 1}}, Pos: [{x}d, 144.0d, 9.25d]}}')
            self.drops.append({"entity_id": n, "uuid": str(UUID(int=n)), "item_id": item, "count": 1,
                               "pos": [x, 144., 9.25], "in_water": False})
        self.after = _census("\n".join(messages), observer)
        self.after.update(tick_hi=230, inventory=[], ground=[["minecraft:stone", "minecraft:air"] for _ in self.drops],
                          java_items=[row | {"entity_id": row["entity_id"] + 10} for row in reversed(self.drops)])
        self.before = {"items": [row | {"age": 95} for row in self.after["items"]], "tick_lo": 220}

    def verdict(self):
        return _checks(self.drops, self.after, self.before)

    def test_new_runtime_ids_and_reordered_publication_keep_the_same_items(self):
        self.assertTrue(all(self.verdict().values()))
        self.after["java_items"][0]["entity_id"] = self.after["java_items"][1]["entity_id"]
        self.assertFalse(self.verdict()["client_custody"])

    def test_server_retained_but_java_lost_pointed_dripstone(self):
        self.after["java_items"].pop()
        checks = self.verdict()
        self.assertTrue(checks["server_custody"])
        self.assertFalse(checks["client_custody"])

    def test_server_duplicate_not_hidden_by_one_client_stack(self):
        self.after["items"].append(self.after["items"][1].copy())
        checks = self.verdict()
        self.assertTrue(checks["client_custody"])
        self.assertFalse(checks["server_custody"])

    def test_unchanged_totals_with_swapped_identities_are_not_recovery(self):
        for rows in (self.after["items"], self.after["java_items"]):
            rows[0]["uuid"], rows[1]["uuid"] = rows[1]["uuid"], rows[0]["uuid"]
        checks = self.verdict()
        self.assertFalse(checks["server_custody"])
        self.assertFalse(checks["client_custody"])

    def test_reset_or_over_advanced_clocks_fail_even_when_every_stack_is_visible(self):
        for delta in ({"age": 1}, {"age": 106}, {"pickup_delay": 40}):
            with self.subTest(delta=delta):
                self.after["items"][0] = self.after["items"][0] | {"age": 103} | delta
                self.assertFalse(self.verdict()["clocks"])

    def test_inventory_copy_or_another_collector_invalidates_the_census(self):
        self.after["inventory"] = [{"item_id": "minecraft:dripstone_block", "count": 1}]
        self.after["observer"]["inventory"] = '[{id: "minecraft:dripstone_block", count: 1}]'
        self.after["other_entities"] = [str(UUID(int=10))]
        checks = self.verdict()
        self.assertFalse(checks["server_custody"])
        self.assertFalse(checks["client_custody"])
        self.assertFalse(checks["isolated_survival"])

    def test_water_or_hopper_under_a_drop_is_not_the_same_safe_ground(self):
        for cell in (["minecraft:stone", "minecraft:water"], ["minecraft:hopper", "minecraft:air"]):
            with self.subTest(cell=cell):
                self.after["ground"][1] = cell
                self.assertFalse(self.verdict()["safe_ground"])

    def test_one_extra_item_in_a_stack_is_a_duplicate_even_without_an_extra_entity(self):
        self.after["items"][0]["count"] = 2
        self.after["java_items"][-1]["count"] = 2
        checks = self.verdict()
        self.assertFalse(checks["server_custody"])
        self.assertFalse(checks["client_custody"])

    def test_console_error_is_not_an_observation_of_zero_drops(self):
        with self.assertRaisesRegex(RuntimeError, "missing unique observer"):
            _census("No entity was found", str(UUID(int=100)))


if __name__ == "__main__":
    unittest.main()
