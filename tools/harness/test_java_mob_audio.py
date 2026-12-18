"""Exercise the acceptance oracle without starting a client or a sound graph."""
from array import array
from pathlib import Path
import struct
from tempfile import TemporaryDirectory
from threading import Condition
from unittest import TestCase

from .audio import SoundCapture
from .backends.java_mob_audio import (
    MOB_AT, _audible, _bytes, _motion, _source, _stationary, _walked,
)


def _relative_packet(dz):
    # 26.3: entity id 21, single on-ground motion, three signed 1/4096 deltas.
    return {"kind": "move_entity_pos", "entity": 21,
            "payload": (b"\x15\x01" + struct.pack(">hhh", 0, 0, dz)).hex()}


class MobAudioTests(TestCase):
    def test_teleport_and_missing_client_motion_do_not_prove_a_walk(self):
        before = MOB_AT
        after = (168.5, 144, 170.625)
        moves = [_relative_packet(-2560) for _ in range(3)]
        self.assertTrue(_walked(_motion(moves, 21, before), before, after))
        self.assertFalse(_walked(_motion([], 21, before), before, after))
        jumped = [moves[0], {"kind": "teleport_entity", "entity": 21}, *moves[1:]]
        self.assertFalse(_walked(_motion(jumped, 21, before), before, after))

    def test_return_to_start_cannot_pass_as_stationary(self):
        path = _motion([_relative_packet(-2048), _relative_packet(2048)], 21, MOB_AT)
        self.assertEqual(path[-1], MOB_AT)
        self.assertFalse(_stationary(path, MOB_AT, MOB_AT))

    def test_other_entity_or_position_cannot_supply_a_mob_packet(self):
        positional = {"kind": "sound", "source": 5, "position": (168.5, 144, 171.5), "volume": .15, "pitch": 1.0}
        path = [MOB_AT, (168.5, 144, 171.5)]
        self.assertTrue(_source(positional, 21, path, 5))
        self.assertFalse(_source(positional | {"position": (165.5, 144, 169.5)}, 21, path, 5))
        self.assertFalse(_source(positional | {"kind": "sound_entity", "entity": 22}, 21, path, 5))

    def test_playback_must_belong_to_the_cue_not_a_neighboring_ambient_packet(self):
        with TemporaryDirectory() as directory:
            capture = self._recorded(directory, [(.30, .60)])
            packets = [{"pcm_offset": _bytes(.25)}]
            window = {"packets": packets, "pcm_range": [0, _bytes(2)]}
            self.assertTrue(_audible(capture, window, {0}))
            self.assertFalse(_audible(capture, window, set()))
            # Same non-zero audio, but the earlier ambient packet could have made it.
            packets.insert(0, {"pcm_offset": _bytes(.12)})
            self.assertFalse(_audible(capture, window, {1}))
            packets[:] = [{"pcm_offset": _bytes(1.0)}]
            self.assertFalse(_audible(capture, window, {0}))

    def test_heartbeat_like_pulse_cannot_supply_sustained_roar_pcm(self):
        window = {"packets": [{"pcm_offset": 0}], "pcm_range": [0, _bytes(3)],
                  "active_pcm_range": [0, _bytes(.2)]}
        with TemporaryDirectory() as directory:
            self.assertFalse(_audible(self._recorded(directory, [(.98, 1.03)]), window, {0}, sustained=True))
            # Even continuous energy in the early roar windows is insufficient
            # if it could be a local heartbeat started near the freeze.
            self.assertFalse(_audible(self._recorded(directory, [(.85, 1.75)]), window, {0}, sustained=True))
            self.assertTrue(_audible(self._recorded(directory, [(.85, 1.45), (2.0, 2.15)]), window, {0}, sustained=True))

    @staticmethod
    def _recorded(directory, intervals):
        # A closed monitor file exercises the production PCM reader/rms path;
        # no Pulse/ALSA/Java program or device is started by these tests.
        capture = SoundCapture.__new__(SoundCapture)
        capture.path = Path(directory) / "recorded.f32le"
        capture.condition = Condition()
        capture.written = _bytes(3)
        pcm = bytearray(capture.written)
        for a, b in intervals:
            start, end = _bytes(a), _bytes(b)
            pcm[start:end] = array("f", [.02, .02]).tobytes() * ((end - start) // SoundCapture.BYTES_PER_FRAME)
        capture.path.write_bytes(pcm)
        return capture
