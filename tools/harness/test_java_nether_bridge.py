"""Counterexamples for the Java bridge's passive wire and movement oracles."""
import unittest

from tools.harness.backends.java_nether_bridge import _backlogged, _crossed, _ordered


def use(seq, read=12):
    return {"packet": "use_item_on", "sequence": seq, "read": read, "tick": seq}


def update(pos, state):
    return {"packet": "block_update", "pos": pos, "state": state}


def ack(seq):
    return {"packet": "block_changed_ack", "sequence": seq}


def step(x, read=12):
    return {"packet": "move_player_pos", "read": read, "tick": 21,
            "position": (x, 96, 6.5), "ground": True}


class BridgeVerdictTests(unittest.TestCase):
    def test_cumulative_ack_cannot_hide_a_late_middle_support(self):
        b, c, d = (15, 95, 6), (16, 95, 6), (17, 95, 6)
        inputs = [use(7), use(8), use(9)]
        early = inputs + [update(b, 123), update(d, 123), ack(9), update(c, 123), ack(10)]
        self.assertFalse(_ordered(early, [b, c, d], 123))
        self.assertTrue(_ordered(inputs + [update(b, 123), update(d, 123), update(c, 123), ack(9)],
                                 [b, c, d], 123))

    def test_refusal_needs_fresh_air_at_the_destination_before_ack(self):
        pos = (16, 96, 10)
        air = update(pos, 0)
        for invalid in ([air, use(10), ack(10)], [use(10), update((16, 95, 10), 0), ack(11)],
                        [use(10), air, update(pos, 123), ack(11)], [use(10), ack(11), air],
                        [use(10), air, ack(9)]):
            with self.subTest(events=invalid):
                self.assertFalse(_ordered(invalid, [pos], 0))
        self.assertTrue(_ordered([use(10), air, ack(11)], [pos], 0))

    def test_transport_group_must_include_the_step_and_the_three_inputs(self):
        self.assertTrue(_backlogged([use(7), use(8), use(9), step(17.5)]))
        self.assertFalse(_backlogged([use(7), use(8), use(9), step(17.5, 13)]))
        self.assertFalse(_backlogged([use(7, 11), use(8), use(9), step(17.5)]))

    def test_later_grounded_contact_does_not_erase_a_fall_or_correction(self):
        start = [{"packet": "player_input", "forward": True}, step(17.55)]
        end = [step(16.42), step(15.3)]
        self.assertTrue(_crossed(start + end, 6))
        self.assertFalse(_crossed(start + [end[-1]], 6))
        for interruption in ({"packet": "move_player_status_only", "ground": False},
                             {"packet": "player_position"}, step(16.7) | {"position": (16.7, 95.9, 6.5)}):
            with self.subTest(interruption=interruption):
                self.assertFalse(_crossed(start + [interruption] + end, 6))
