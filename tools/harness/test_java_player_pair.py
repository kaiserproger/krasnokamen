"""Distinguish a listed name from one live peer and actual post-death scenery."""
from unittest import TestCase
from uuid import UUID

from .backends.java_player_pair import _landscape, _lifecycle, _player_info, _same_body
from .backends.light_wire import Reader


class PlayerPairTests(TestCase):
    def test_readded_profile_cannot_retroactively_rescue_a_discarded_spawn(self):
        a, b = UUID(int=1), UUID(int=2)
        # ADD_PLAYER | UPDATE_LISTED, a single packet containing both profiles.
        entries = _player_info(Reader(b"\x09\x02" + a.bytes + b"\x03Ann\x00\x01"
                                     + b.bytes + b"\x03Bob\x00\x01"))
        peer = {"name": "Bob", "entity_uuid": str(b), "entity_id": 7}
        events = [
            {"kind": "player_info_update", "entries": entries, "index": 0},
            {"kind": "player_info_remove", "removed": [str(b)], "index": 1},
            {"kind": "add_entity", "uuid": str(b), "entity": 7, "index": 2},
            {"kind": "player_info_update", "entries": entries, "index": 3},
        ]
        late = _lifecycle(events, peer, 2)
        self.assertEqual(late["listed"], {str(a): "Ann", str(b): "Bob"})
        self.assertEqual(late["before_profile"], [2])
        events.append({"kind": "add_entity", "uuid": str(b), "entity": 7, "index": 4})
        next_epoch = _lifecycle(events, peer, 3)
        self.assertEqual(next_epoch["peer_spawns"], [4])
        self.assertEqual(next_epoch["before_profile"], [])

    def test_old_or_duplicate_body_does_not_follow_the_moving_peer(self):
        peer = dict(name="Bob", entity_uuid="b", entity_id=7, x=4.5, y=64, z=11, health=20)
        self.assertTrue(_same_body([dict(peer, x=4.501)], peer))
        for rows in ([], [dict(peer, x=5.5)], [dict(peer, entity_id=3)], [dict(peer, health=0)],
                     [dict(peer, entity_uuid="a")], [dict(peer, entity_id=3), peer]):
            with self.subTest(rows=rows):
                self.assertFalse(_same_body(rows, peer))

    def test_torch_and_loaded_blocks_are_not_rendered_terrain_or_the_original_mobs(self):
        wire = {"center": [10, 10], "torch_light": (15, 14)}
        pixels = dict(floor=.97, wall=.95, pigs=[.9, .8], torch=.2)
        blocks = [{"block_id": "minecraft:" + name, "block_light": light} for name, light in
                  (("lime_concrete", 0), ("magenta_concrete", 0), ("torch", 14), ("air", 13))]
        mobs = [{"entity_uuid": "a"}, {"entity_uuid": "b"}]

        def visible(image, entities):
            return all(_landscape(wire, image, blocks, entities, ["a", "b"]).values())

        self.assertTrue(visible(pixels, mobs))
        self.assertFalse(visible(dict(pixels, floor=0., wall=0.), mobs))
        self.assertFalse(visible(dict(pixels, pigs=[.9, 0.]), mobs))
        self.assertFalse(visible(pixels, [mobs[0], {"entity_uuid": "c"}]))
        self.assertFalse(visible(dict(pixels, torch=0.), mobs))
        blocks[3]["block_light"] = 0
        self.assertFalse(visible(pixels, mobs))
