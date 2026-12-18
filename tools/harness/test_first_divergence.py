"""Ordered observations: distinguish the cause even when the final owner agrees."""
import hashlib
import json
import unittest

from .first_divergence import first_divergence
from .pickup_trace import check_pickup_trace


def claim(actor, ordinal):
    return dict(tick=500, dimension="minecraft:overworld", phase="claim", ordinal=ordinal,
                key=str(actor), field="job_site", value=[-71, 201, -258],
                input={"target": [-71, 201, -258]}, rng=None, fifo=[[-5, -17]],
                budget={"remaining": [1, 32]})


class FirstDivergenceTests(unittest.TestCase):
    def test_independent_streams_and_unordered_object_members(self):
        expected = (claim(actor, i) for i, actor in enumerate([240, 241]))
        actual = (dict(reversed(claim(actor, i).items())) for i, actor in enumerate([240, 241]))
        self.assertIsNone(first_divergence(expected, actual))

    def test_context_and_nested_types(self):
        before = claim(240, 0)
        for field, value in [("tick", 501), ("dimension", "minecraft:the_end"), ("phase", "validate"),
                             ("ordinal", 1), ("key", "241"), ("field", "home"), ("value", None),
                             ("input", {"target": [-71.0, 201, -258]}), ("rng", 0), ("fifo", []),
                             ("budget", {"remaining": [True, 32]})]:
            with self.subTest(field=field):
                after = {**before, field: value}
                diff = first_divergence([before], [after])
                self.assertEqual(diff, {"expected": before, "actual": after})
                self.assertIs(diff["actual"], after)

    def test_order_stops_at_first_difference(self):
        first, second, third = claim(201, 0), claim(240, 1), claim(241, 2)

        def reordered():
            yield first
            yield third
            self.fail("read beyond the first difference")

        self.assertEqual(first_divergence([first, second, third], reordered()),
                         {"expected": second, "actual": third})

    def test_missing_middle_and_both_tails(self):
        a, b, c = claim(201, 0), claim(240, 1), claim(241, 2)
        self.assertEqual(first_divergence([a, b, c], [a, c]), {"expected": b, "actual": c})
        self.assertEqual(first_divergence([a, b], [a]), {"expected": b, "actual": None})
        self.assertEqual(first_divergence([a], [a, b]), {"expected": None, "actual": b})

    def test_missing_context_is_not_null_and_signed_zero_is_observable(self):
        full = claim(240, 0)
        missing = full.copy()
        del missing["rng"]
        self.assertEqual(first_divergence([full], [missing]), {"expected": full, "actual": missing})
        west = dict(full, field="velocity", value=[-0.0, 0.0, 0.0])
        east = dict(west, value=[0.0, 0.0, 0.0])
        self.assertEqual(first_divergence([west], [east]), {"expected": west, "actual": east})


class PickupTraceTests(unittest.TestCase):
    def trace(self, *, gap=None, different_start=None, short=None, same_winner=False,
              lost_move=False, lost_removal=False):
        held = dict(count=60, item_id=1)
        stock = hashlib.sha256(json.dumps([held]).encode()).hexdigest()
        item = dict(id=3, slot=2, uuid="3", position=[0, 0, 0], velocity=[0, 0, 0],
                    delay=1, age=1, stack=dict(count=8, item_id=1))
        for arm in ("expected", "actual", "control"):
            actors = [dict(id=i, slot=i-1, connection=3-i, uuid=str(i), position=[0, 0, i],
                           held=held, capacity=4, inventory_sha256=stock, selected=0,
                           alive=True, locked=False, picked_up=0) for i in (1, 2)]
            if arm == different_start:
                actors.reverse()
            start = json.dumps(dict(tick=3, dimension="minecraft:overworld", actors=actors, item=item))
            yield f"PICKUP_START {arm} {hashlib.sha256(start.encode()).hexdigest()} {start}"
            for i in range(8 if short in ("all", arm) else 9):
                tick, step = divmod(i, 3)
                miss = arm == "control" and tick == 0
                first = 2 if arm == "control" and not same_winner else 1
                winner = first if tick < 2 else 3 - first
                moves = [{"Move": dict(connection=c, on_ground=True, pitch=0, yaw=0,
                                       position=[0, 0, 2 if miss and c == 2 else 1])}
                         for c in ([1] if tick == 1 or (lost_move and tick == 2) else [1, 2])]
                row = dict(tick=4 + tick, ordinal=i, dimension="minecraft:overworld", key="item:3",
                           phase="publish", field="pickup", rng=None, fifo=None, budget=None,
                           input=moves, value=[] if tick == 1 else [[3, winner, 4]])
                ground = dict(count=4, item_id=1) if tick < 2 else None
                players = [[a, dict(held, count=64), 4] if tick == 2 or a == first else [a, held, 0]
                           for a in (1, 2)]
                if step == 1:
                    custody = dict(changed=[], held=[p[1] for p in players], hotbar=[],
                                   picked_up=[p[2] for p in players], removed=[3] if tick == 2 else [],
                                   appearance=ground)
                    row.update(field="custody", value=custody)
                elif step == 2:
                    wal = [dict(player=str(winner), held=players[winner - 1][1], picked_up=4)]
                    if tick == 0:
                        wal.append(dict(entity=3, stack=ground))
                    elif tick == 2 and not lost_removal:
                        wal.append(dict(remove=3))
                    row.update(phase="checkpoint+wal", field="custody",
                               value=dict(players=players, ground=ground), input=wal)
                if gap == i:
                    del row["input"]
                yield f"PICKUP_TRACE {arm} {json.dumps(row)}"

    def test_control_requires_a_different_winner_not_just_a_changed_move(self):
        pair = check_pickup_trace(self.trace())["control"]
        self.assertEqual(pair["actual"]["value"], [[3, 2, 4]])
        with self.assertRaisesRegex(ValueError, "winner"):
            check_pickup_trace(self.trace(same_winner=True))

    def test_equal_missing_input_and_truncated_recovery_are_not_replays(self):
        with self.assertRaisesRegex(ValueError, "input"):
            check_pickup_trace(self.trace(gap=5))
        with self.assertRaisesRegex(ValueError, "Move input"):
            check_pickup_trace(self.trace(lost_move=True))
        with self.assertRaisesRegex(ValueError, "WAL input"):
            check_pickup_trace(self.trace(lost_removal=True))
        for short in ("all", "control"):
            with self.subTest(short=short), self.assertRaisesRegex(ValueError, "8/9"):
                check_pickup_trace(self.trace(short=short))

    def test_different_pre_move_actor_order_invalidates_repeat_and_control(self):
        for arm in ("actual", "control"):
            with self.subTest(arm=arm), self.assertRaisesRegex(ValueError, f"{arm}.*start"):
                check_pickup_trace(self.trace(different_start=arm))


if __name__ == "__main__":
    unittest.main()
