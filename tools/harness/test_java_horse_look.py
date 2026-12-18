"""Negative controls for the Java horse evidence, not substitutes for a live inverse."""
from __future__ import annotations

import io
import struct
import unittest

from PIL import Image, ImageDraw

from tools.harness.backends import java_horse_look as scene


class HorseLookTests(unittest.TestCase):
    def test_packed_pitch_is_signed_and_head_does_not_replace_it(self):
        # 26.3 Rot puts ground before the angles. An upward look (-45) and a
        # later independent horizontal head turn must not become a downward nod.
        pose = scene._motion("move_entity_rot", bytes((17, 1, 64, 224)), (0, 0, 0))
        pose.update(scene._motion("rotate_head", bytes((17, 192)), (0, 0, 0)))
        self.assertEqual(pose, dict(yaw=90, pitch=-45, on_ground=True, head_yaw=-90))

    def test_stepped_delta_and_float_sync_do_not_swap_angles_or_drop_ground(self):
        raw = struct.pack(">BBBhhhBhhhBB", 17, 5, 1, 0, 256, 0, 2, 128, -128, -512, 192, 16)
        moved = scene._motion("move_entity_pos_rot", raw, (168.5, 143., 169.5))
        self.assertEqual(moved, dict(pos=(168.53125, 143.03125, 169.375), on_ground=True, yaw=-90, pitch=22.5))
        absolute = struct.pack(">BBBdddBdddBff?", 17, 1, 2, *moved["pos"], 1, 168.5, 143.25, 169., 2, 87.5, -19., False)
        self.assertEqual(scene._motion("entity_position_sync", absolute, moved["pos"]),
                         dict(pos=(168.5, 143.25, 169.), on_ground=False, yaw=87.5, pitch=-19.))

    def test_repeated_render_of_one_tick_cannot_prove_an_idle_window(self):
        frames = [dict(ticks=[i, i + 1], wire={"tick": 7}) for i in range(0, 101, 5)]
        m = scene._metrics(dict(at=scene.PARK, frames=frames, start=0), [])
        self.assertFalse(m["complete"])
        self.assertTrue(scene._evaluate({}))

    def test_nods_between_neutral_stills_and_a_missing_head_turn_fail(self):
        # A real cue cannot pass on yaw alone: these samples look settled
        # every five ticks but the intervening pitch packets swing up and back.
        pose = dict(pos=scene.SPAWN, pitch=-20, yaw=-90, on_ground=True, in_water=False)
        before = dict(tick=0, pitch=0)
        frames = []
        for t in range(0, 101, 5):
            wire = dict(pose, tick=t, head_yaw=-90)
            frames.append(dict(ticks=[t, t + 2], server=pose, java=pose, java_after=pose, wire=wire,
                               wire_after=wire, pixels=dict(visible=True, top_x=-1., height=2.)))
        events = [dict(kind="move_entity_rot", pitch=p, tick=t + dt)
                  for t in range(0, 100, 5) for dt, p in ((1, -60), (3, -20))]
        phase = dict(at=scene.CUES["east_high"], before=before, start=0, frames=frames)
        m = scene._metrics(phase, events)
        errors = scene._phase_errors("east_high", m, 0, None)
        self.assertIn("wire rapid nodding", errors)
        self.assertIn("no fresh opposite head turn", errors)
        self.assertNotIn("java rapid nodding", errors)

    def test_water_motion_is_not_a_head_and_bobbing_is_not_a_pitch_change(self):
        eye = dict(x=168.5, eye_y=145.5, z=160.5)
        empty = Image.new("RGB", (1024, 540), (95, 170, 25))

        def measure(offset, horse):
            frame = empty.copy()
            draw = ImageDraw.Draw(frame)
            draw.rectangle((400, 350, 600, 400), fill="blue")
            if horse:
                draw.rectangle((525, 245 - offset, 560, 325 - offset), fill="brown")
            png = io.BytesIO()
            frame.save(png, format="PNG")
            png.seek(0)
            return scene._silhouette(empty, png, eye, (168.5, 143 + offset / 50, 169.5), 450.)

        self.assertFalse(measure(0, False)["visible"])
        a, b = measure(0, True), measure(10, True)
        self.assertTrue(a["visible"] and b["visible"])
        self.assertGreater(a["top_x"], .5)
        self.assertAlmostEqual(a["height"], b["height"])
