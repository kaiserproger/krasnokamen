"""Negative controls for the Java chest verdict, not substitutes for real frames."""
from unittest import TestCase

from PIL import Image, ImageDraw

from .backends.java_chest_lids import _delivery, _menu_order, _patches, _stock_reentry, _visible


LEFT, RIGHT = (170, 144, 169), (171, 144, 169)
BLOCK = 245
CHUNK = {"kind": "level_chunk_with_light"}
FORGET = {"kind": "forget_level_chunk"}


def lids(count):
    return [dict(kind="block_event", block=BLOCK, pos=p, action=1, count=count) for p in (LEFT, RIGHT)]


def delivered(rows, before=1, after=1, *, fresh=True, cause=-1):
    ordered = [dict(r, index=i) for i, r in enumerate(rows)]
    return _delivery(ordered, (LEFT, RIGHT), BLOCK, before, after, cause, fresh=fresh)


class ChestLidEvidenceTests(TestCase):
    def test_replay_needs_both_halves_after_the_last_chunk(self):
        left, right = lids(1)
        self.assertTrue(delivered([FORGET, CHUNK, left, right]))
        for rows in ([left, CHUNK, left, right], [CHUNK, left, left], [CHUNK, left, CHUNK, right],
                     [CHUNK, left, right, FORGET], [CHUNK, left, dict(right, block=BLOCK + 1)],
                     [CHUNK, left, dict(right, action=2)], [CHUNK, left, right, CHUNK]):
            with self.subTest(rows=rows):
                self.assertFalse(delivered(rows))

    def test_stock_broadcast_before_return_cannot_replace_resident_counts(self):
        left, right = lids(1)
        for tail, expected in (([], False), ([left], False), ([left, right], True),
                               ([*lids(0), left, right], False)):
            rows = [dict(row, index=i) for i, row in enumerate([FORGET, left, right, CHUNK, *tail])]
            self.assertFalse(_delivery(rows, (LEFT, RIGHT), BLOCK, 1, 1, 0, fresh=True))
            ok, early = _stock_reentry(rows, (LEFT, RIGHT), BLOCK, 1, 1, 0)
            self.assertEqual(early, rows[1:3])
            self.assertEqual(ok, expected)

    def test_closed_fresh_chunk_is_not_a_resident_last_close(self):
        self.assertTrue(delivered([CHUNK], after=0))
        self.assertFalse(delivered([CHUNK, *lids(1), *lids(0)], after=0))
        self.assertFalse(delivered([], after=0, fresh=False))
        self.assertFalse(delivered(lids(0)[:1], after=0, fresh=False))
        self.assertTrue(delivered(lids(0), after=0, fresh=False))

    def test_repaired_flicker_and_pre_input_counts_cannot_pass(self):
        self.assertTrue(delivered([*lids(2), *lids(1)], before=2, fresh=False, cause=1))
        self.assertFalse(delivered([*lids(2), *lids(0), *lids(1)], before=2, fresh=False))
        self.assertFalse(delivered([*lids(1), *lids(2), *lids(1)], before=2, fresh=False))
        self.assertFalse(delivered(lids(1), before=2, fresh=False, cause=1))
        self.assertFalse(delivered(lids(1), after=2, fresh=False))

    def test_menu_cannot_borrow_another_screen_or_old_content(self):
        use = dict(kind="use_item_on", index=3, pos=RIGHT, hand=0)
        screen = dict(kind="open_screen", index=5, menu=9, menu_type=5)
        content = dict(kind="container_set_content", index=6, menu=9)
        self.assertTrue(_menu_order([use, screen, content], RIGHT, 9, 5))
        for rows in ([use, screen, dict(content, menu=8)], [use, dict(screen, menu_type=2), content],
                     [dict(content, index=1), use, screen], [dict(use, pos=LEFT), screen, content],
                     [use, screen, content, dict(kind="container_close", menu=9)]):
            with self.subTest(rows=rows):
                self.assertFalse(_menu_order(rows, RIGHT, 9, 5))

    def test_menu_changes_cannot_hide_a_static_second_half(self):
        # Independent schematic 1024x540 fixture: lime wall, brown body,
        # left-hand panel lifted, bright inventory rectangle elsewhere.
        image = Image.new("RGB", (1024, 540), (94, 168, 24))
        draw = ImageDraw.Draw(image)
        wood = (175, 105, 45)
        draw.rectangle((175, 285, 400, 390), fill=wood)
        draw.rectangle((424, 160, 600, 380), fill="white")

        def matches(up):
            return [_visible(metrics, up) for metrics, _ in _patches(image, 2)]

        self.assertEqual(matches(False), [True, True])
        draw.rectangle((175, 190, 265, 285), fill=wood)
        self.assertCountEqual(matches(True), [False, True])
        draw.rectangle((265, 190, 400, 285), fill=wood)
        self.assertEqual(matches(True), [True, True])
        draw.rectangle((0, 0, 1023, 539), fill="black")
        self.assertEqual(matches(True), [False, False])
        self.assertEqual(matches(False), [False, False])
