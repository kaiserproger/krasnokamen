import unittest
from copy import deepcopy

from tools.harness.backends.java_saddle_use import (
    HORSE_MENU, OFFHAND, ONE, SADDLE, _appearance, _event, _field, _matches_menu,
    _one_entity, _outcome, _server_player, _use_matches,
)


class SaddleOracleTest(unittest.TestCase):
    def setUp(self):
        self.player = "e65cfa83-ae8f-4ea5-9104-f5e2aad85747"
        self.mount = "f6912931-f421-4e1b-9200-3f834dfd6f5e"
        self.sample = {
            "actor_uuid": self.player, "client_actor_uuid": self.player, "actor_id": 93,
            "client_mode": "survival", "server_mode": 0, "alive": True,
            "server_mount_uuid": self.mount, "client_mount_uuid": self.mount,
            "server_inventory": [], "client_inventory": [],
            "server_saddle": ONE, "wire_saddle": ONE, "saddle_update": True,
            "wire_passengers": [], "client_passengers": [], "menu_id": 0, "screen_open": False,
        }

    def checks(self, sample=None, *, slot=None, saddle=ONE, riding=False, publish=True):
        return _outcome(self.sample if sample is None else sample, mount=self.mount, player=self.player,
                        slot=slot, saddle=saddle, riding=riding, publish=publish)

    def test_one_consumed_and_render_slot_published_not_just_one_or_the_other(self):
        self.assertTrue(all(self.checks().values()))
        for changes, check in (
            ({"server_inventory": [(OFFHAND, ONE)]}, "exact_player_custody"),
            ({"client_inventory": [(0, ONE)]}, "exact_player_custody"),
            ({"server_saddle": None}, "server_equipment"),
            ({"wire_saddle": (SADDLE, 2)}, "published_equipment"),
            ({"wire_saddle": None}, "published_equipment"),
            ({"saddle_update": False}, "published_equipment"),
        ):
            with self.subTest(changes=changes):
                self.assertFalse(self.checks(self.sample | changes)[check])

    def test_reload_must_use_saved_mount_not_reused_numeric_entity_id(self):
        self.assertTrue(all(self.checks(self.sample | {"actor_id": 162}).values()))
        self.assertFalse(self.checks(self.sample | {"client_mount_uuid": self.player})["same_mount"])
        self.assertFalse(self.checks(self.sample | {"server_mount_uuid": self.player})["same_mount"])

    def test_offhand_horse_precedence_requires_boarding_and_saddle_still_in_left_hand(self):
        boarded = self.sample | {"server_inventory": [(OFFHAND, ONE)], "client_inventory": [(OFFHAND, ONE)],
                                 "server_saddle": None, "wire_saddle": None, "saddle_update": False,
                                 "wire_passengers": [93], "client_passengers": [self.player]}
        check = lambda row: self.checks(row, slot=OFFHAND, saddle=None, riding=True, publish=False)
        self.assertTrue(all(check(boarded).values()))
        self.assertFalse(check(boarded | {"client_passengers": []})["same_passengers"])
        self.assertFalse(check(boarded | {"wire_passengers": [94]})["same_passengers"])
        self.assertFalse(check(boarded | {"client_inventory": [(0, ONE)]})["exact_player_custody"])
        self.assertFalse(check(boarded | {"server_saddle": ONE})["server_equipment"])

    def test_wild_or_baby_refusal_is_not_a_hidden_menu_or_mount(self):
        refused = self.sample | {"server_inventory": [(0, ONE)], "client_inventory": [(0, ONE)],
                                 "server_saddle": None, "wire_saddle": None, "saddle_update": False}
        check = lambda row: self.checks(row, slot=0, saddle=None, publish=False)
        self.assertTrue(all(check(refused).values()))
        self.assertFalse(check(refused | {"wire_passengers": [93]})["same_passengers"])
        self.assertFalse(check(refused | {"menu_id": 12, "screen_open": True})["no_open_menu"])
        self.assertFalse(check(refused | {"client_mode": "creative"})["same_living_survival_actor"])

    def test_physical_offhand_fallback_cannot_be_a_direct_hand_packet_or_wrong_target(self):
        main = {"kind": "interact", "entity": 31, "hand": 0, "secondary": False}
        off = main | {"hand": 1}
        self.assertTrue(_use_matches([main, off], 31, [0, 1], False))
        for packets in ([off], [main, off, off], [main, off | {"entity": 32}], [main, off | {"secondary": True}]):
            with self.subTest(packets=packets):
                self.assertFalse(_use_matches(packets, 31, [0, 1], False))

    def test_menu_cannot_be_an_old_window_wrong_horse_or_cursor_only(self):
        menu = {"container_id": 3, "menu_class": HORSE_MENU, "slot_count": 38,
                "slots": [{"slot": 0, "item_id": SADDLE, "count": 1}],
                "carried": {"item_id": "minecraft:air", "count": 0}}
        packet = {"kind": "mount_screen_open", "menu": 3, "entity": 71, "columns": 0}
        self.assertTrue(_matches_menu(menu, True, [packet], 71, ONE))
        self.assertFalse(_matches_menu(menu, True, [packet | {"entity": 72}], 71, ONE))
        self.assertFalse(_matches_menu(menu, True, [packet | {"menu": 2}], 71, ONE))
        self.assertFalse(_matches_menu(menu, False, [packet], 71, ONE))
        wrong = deepcopy(menu)
        wrong["carried"] = wrong["slots"].pop()
        self.assertFalse(_matches_menu(wrong, True, [packet], 71, ONE))

    def test_saddle_slot_is_not_body_slot_and_fresh_clear_overrides_old_packet(self):
        # Entity 31, BODY + continuation, one item 12/no components; then SADDLE #42.
        worn = _event("set_equipment", bytes([31, 0x86, 1, 12, 0, 0, 7, 1, 42, 0, 0]),
                      {12: "minecraft:iron_horse_armor", 42: SADDLE})
        cleared = _event("set_equipment", bytes([31, 7, 0]), {})
        other = worn | {"entity": 32}
        self.assertEqual(_field([worn, other], 31, "saddle"), ONE)
        self.assertIsNone(_field([worn, other, cleared], 31, "saddle"))
        self.assertNotIn("saddle", _event("set_equipment", bytes([31, 6, 1, 12, 0, 0]),
                                          {12: "minecraft:iron_horse_armor"}))

    def test_mount_screen_open_reads_full_width_mount_id(self):
        self.assertEqual(_event("mount_screen_open", bytes([0x82, 1, 0, 0, 0, 1, 23]), {}),
                         {"kind": "mount_screen_open", "menu": 130, "columns": 0, "entity": 279})

    def test_authoritative_offhand_and_hotbar_copies_are_not_collapsed(self):
        nbt = ('Actor has the following entity data: {UUID: [I; 0, 0, 0, 1], '
               'Inventory: [{Slot: 0b, id: "minecraft:saddle", count: 1}], '
               'equipment: {offhand: {id: "minecraft:saddle", count: 1}}, playerGameType: 0}')
        _, source = _one_entity(nbt)
        self.assertEqual(_server_player(source), [(0, ONE), (OFFHAND, ONE)])
        with self.assertRaisesRegex(RuntimeError, "exactly one"):
            _one_entity("No entity was found")
        with self.assertRaisesRegex(RuntimeError, "exactly one"):
            _one_entity(nbt + "\n" + nbt)

    def test_appearance_rejects_background_motion_and_persistent_lookalike(self):
        from PIL import Image

        bare = Image.new("RGB", (200, 200), (155, 155, 155))
        equipped = bare.copy()
        equipped.paste((99, 57, 32), (95, 70, 106, 90))
        self.assertTrue(_appearance(bare, equipped)["visible"])
        outside = bare.copy()
        outside.paste((99, 57, 32), (14, 70, 25, 90))
        self.assertFalse(_appearance(bare, outside)["visible"])
        self.assertFalse(_appearance(equipped, equipped)["visible"])
        pink = bare.copy()
        pink.paste((199, 123, 126), (95, 70, 106, 90))
        self.assertFalse(_appearance(bare, pink)["visible"])


if __name__ == "__main__":
    unittest.main()
