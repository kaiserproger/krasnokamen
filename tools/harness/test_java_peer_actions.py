"""False-witness controls for the real Java peer-action oracle; no client is simulated here."""
import struct
from unittest import TestCase

from .backends.java_peer_actions import (
    TARGET, ActionTrace, _abort_cleared, _arm_pixels, _changed, _darkened, _elapsed_during_hold,
)
from .backends.light_wire import Reader
from .wire import pack_block_position, write_varint


class JavaPeerActionsTests(TestCase):
    def test_only_fresh_same_peer_same_target_clear_on_resident_stone_counts(self):
        start = dict(owner=21, entity=18, pos=TARGET, kind="block_destruction", index=1, stage=0)
        clear = dict(start, index=5, stage=-1)
        self.assertTrue(_abort_cleared([start, clear], 21, 18, 4))
        self.assertFalse(_abort_cleared([clear], 21, 18, 4))
        for mutation in (dict(owner=18), dict(entity=17), dict(pos=(169, 144, 170)), dict(index=3), dict(stage=0)):
            with self.subTest(mutation=mutation):
                self.assertFalse(_abort_cleared([start, clear | mutation], 21, 18, 4))
        for obscurer in (dict(kind="block_update", pos=TARGET, state=1),
                         dict(kind="section_blocks_update", pos=TARGET, state=1),
                         dict(kind="forget_level_chunk"), dict(kind="level_chunk_with_light"),
                         dict(kind="block_destruction", entity=18, pos=TARGET, stage=2)):
            with self.subTest(obscurer=obscurer):
                self.assertFalse(_abort_cleared([start, clear, dict(owner=21, index=6, **obscurer)], 21, 18, 4))

    def test_clear_byte_is_signed_and_neighbor_updates_do_not_apply(self):
        class SceneCell:
            target = pack_block_position(TARGET)

        def decode(pos, stage):
            raw = write_varint(300) + pack_block_position(pos) + struct.pack("b", stage)
            return ActionTrace._fields(SceneCell(), "block_destruction", Reader(raw), raw)

        self.assertEqual(decode(TARGET, -1), dict(entity=300, pos=TARGET, stage=-1))
        self.assertEqual(decode(TARGET, 3)["stage"], 3)
        self.assertIsNone(decode((TARGET[0], TARGET[1], TARGET[2] + 1), -1))

    def test_slow_hold_cannot_borrow_clock_ticks_from_after_release_or_other_client(self):
        rows = [dict(kind="set_time", owner=owner, index=index, game_time=age)
                for owner, index, age in ((21, 0, 20), (21, 2, 40), (18, 3, 60), (21, 4, 60), (21, 8, 140))]
        self.assertEqual(_elapsed_during_hold(rows, 21, 1, 5), 20)
        self.assertEqual(_elapsed_during_hold(rows, 21, 2, 5), 0)

    def test_lighting_noise_and_persistent_idle_pose_do_not_count_as_arm_motion(self):
        green, dim_green, skin = (60, 130, 25), (50, 100, 14), (185, 130, 105)
        quiet = (green, skin, green, green)
        settled = (green, skin, skin, green)  # an idle-pose edge at pixel 2
        noise = (dim_green, (168, 120, 90), skin, green)
        moving = (dim_green, (168, 120, 90), skin, skin)
        self.assertEqual(_arm_pixels(quiet, noise, settled), 0)
        self.assertEqual(_arm_pixels(quiet, moving, settled), 1)

    def test_exposed_backdrop_is_not_a_crack_and_redrawn_stage_is_not_progress(self):
        stone, crack, backdrop = (128, 126, 124), (70, 69, 68), (38, 95, 24)
        clean = (stone, stone, stone, stone)
        first = (crack, stone, stone, stone)
        later = (crack, stone, crack, stone)
        self.assertEqual(_darkened(clean, (backdrop,) * 4), 0)
        self.assertEqual(_darkened(clean, first), 1)
        self.assertEqual(_darkened(clean, later), 2)
        self.assertEqual(_changed(first, first), 0)
        self.assertEqual(_changed(first, later), 1)
