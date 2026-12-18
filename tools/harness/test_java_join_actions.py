"""Contradictory evidence for the Java join-actions reducer, not a simulated live pass."""
import struct
from unittest import TestCase

from .backends.java_join_actions import (
    CHUNK, JUMP, START, _admission, _fields, _hit_checks, _join_epochs, _jump_checks, _resident, _stats_window,
)
from .wire import write_varint

ACTOR, VIEWER = 0, 1
PLAYER, COW = 42, 17
UID = "27bf281d-fad8-4802-a42b-07c349d05da9"
IDENTITY = dict(entity_id=PLAYER, entity_uuid=UID)
CELL = (168, 143, 168)
EXPECTED = {CELL: 7}


def at(y):
    return (START[0], START[1] + y, START[2])


def event(conn, kind, **fields):
    return dict(conn=conn, kind=kind, **fields)


def numbered(rows):
    return [dict(r, index=i, ns=(i + 1) * 100) for i, r in enumerate(rows)]


def jump_rows():
    return [
        event(VIEWER, "level_chunk_with_light", chunk=CHUNK),
        event(ACTOR, "player_position", teleport=3, pos=START),
        event(ACTOR, "level_chunk_with_light", chunk=CHUNK),
        event(VIEWER, "add_entity", entity=PLAYER, uid=UID, pos=START),
        event(ACTOR, "player_input", keys=JUMP, tick=11),
        event(ACTOR, "move_player_pos", ground=False, pos=at(.42), tick=11),
        event(VIEWER, "entity_position_sync", entity=PLAYER, absolute=[(None, at(.42))], ground=False),
        event(ACTOR, "move_player_pos_rot", ground=False, pos=at(.82), tick=12),
        event(VIEWER, "move_entity_pos", entity=PLAYER, deltas=[(None, (0, 1638, 0))], ground=False),
        event(ACTOR, "player_input", keys=0, tick=13),
        event(ACTOR, "move_player_pos", ground=False, pos=at(.44), tick=20),
        event(VIEWER, "entity_position_sync", entity=PLAYER, absolute=[(None, at(.44))], ground=False),
        event(ACTOR, "move_player_pos", ground=True, pos=at(0), tick=22),
        event(VIEWER, "move_entity_pos_rot", entity=PLAYER, deltas=[(None, (0, -1802, 0))], ground=True),
    ]


def player(y):
    return dict(zip("xyz", at(y))) | IDENTITY


def jump(rows, *, samples=None):
    if samples is None:
        samples = [dict(before={"index": 8}, after={"index": 10}, peer=player(.7))]
    rows = numbered(rows)
    return _jump_checks(rows, ACTOR, VIEWER, IDENTITY, 1, 4, len(rows), EXPECTED, START,
                        samples, player(0), START, START, player(0))[0]


class JavaJoinActionsTests(TestCase):
    def test_join_correction_and_falling_to_changed_support_are_not_a_jump(self):
        rows = numbered([
            event(ACTOR, "login", entity=PLAYER),
            event(ACTOR, "player_position", teleport=9, pos=START),
            event(ACTOR, "accept_teleportation", teleport=9, pos=START),
            event(ACTOR, "move_player_pos", pos=at(-.1), ground=False, tick=10),
            event(ACTOR, "level_chunk_with_light", chunk=CHUNK),
            event(ACTOR, "move_player_pos_rot", pos=at(-1.), ground=True, tick=17),
        ])
        proof = _join_epochs(rows, ACTOR, 0, len(rows))
        self.assertEqual(proof["initial_or_later_position_corrections"], [rows[1]])
        self.assertEqual(proof["matched_corrections"], [dict(issued=1, applied=2, applied_pos=START)])
        foreign = [r | {"conn": VIEWER} if r["kind"] == "accept_teleportation" else r for r in rows]
        self.assertFalse(_join_epochs(foreign, ACTOR, 0, len(rows))["matched_corrections"])
        self.assertEqual(proof["moves_before_support_packet"], [rows[3]])
        self.assertEqual(proof["moves_after_support_packet"], [rows[5]])
        queued = _join_epochs(rows, ACTOR, 0, len(rows), dict(held_ns=500, forwarded_ns=650))
        self.assertEqual(queued["position_events_while_queued"], [rows[5]])
        checks, _ = _jump_checks(rows, ACTOR, VIEWER, IDENTITY, 0, 0, len(rows), EXPECTED, at(-1.),
                                 [], player(-1.), START, at(-1.), player(-1.))
        self.assertFalse(checks["jump_used_one_on_foot_space_press"])
        self.assertFalse(checks["jump_server_published_matching_arc"])

    def test_admission_requires_real_support_delta_and_observation_while_queued(self):
        terrain = {"ns": 100}
        hold = dict(held_ns=110, observation_ns=120, release_request_ns=130, forwarded_ns=140)
        self.assertTrue(_admission(START, at(-1.), at(-1.), -1, terrain, hold))
        self.assertTrue(_admission(START, START, START, 0, terrain, None))
        self.assertFalse(_admission(START, START, at(-1.), -1, terrain, hold))
        self.assertFalse(_admission(at(-1.), at(-1.), at(-1.), -1, terrain, hold))
        self.assertFalse(_admission(START, at(-1.), at(-1.), -1, None, hold))
        self.assertFalse(_admission(START, at(-1.), at(-1.), -1, terrain, hold | {"observation_ns": 150}))

    def test_chunk_replacement_or_support_change_invalidates_action_window(self):
        initial = [event(VIEWER, "level_chunk_with_light", chunk=CHUNK),
                   event(ACTOR, "level_chunk_with_light", chunk=CHUNK)]
        for kind, fields in (("forget_level_chunk", {"chunk": CHUNK}), ("level_chunk_with_light", {"chunk": CHUNK}),
                             ("block_update", {"blocks": [(CELL, 0)]})):
            with self.subTest(kind=kind):
                rows = numbered(initial + [event(VIEWER, kind, **fields)])
                self.assertTrue(_resident(rows, ACTOR, 2, 3, EXPECTED))
                self.assertFalse(_resident(rows, VIEWER, 2, 3, EXPECTED))
                checks = jump(jump_rows() + [event(ACTOR, kind, **fields)])
                self.assertFalse(checks["jump_server_published_matching_arc"])
        self.assertTrue(_resident(numbered(initial + [event(ACTOR, "block_update", blocks=[(CELL, 7)])]),
                                  ACTOR, 2, 3, EXPECTED))

    def test_valid_key_and_java_prediction_do_not_prove_server_registration(self):
        rows = jump_rows()
        self.assertTrue(all(jump(rows).values()))
        local_only = [r for r in rows if r.get("entity") != PLAYER or r["kind"] == "add_entity"]
        checks = jump(local_only)
        self.assertTrue(checks["jump_outgoing_pos_and_landing"])
        self.assertFalse(checks["jump_server_published_matching_arc"])
        stale = rows[:3] + [rows[3] | {"uid": "wrong-connection"}] + rows[4:]
        self.assertFalse(jump(stale)["jump_server_published_matching_arc"])
        no_landing = [r for r in rows if not (r["conn"] == ACTOR and r.get("ground"))]
        self.assertFalse(jump(no_landing)["jump_outgoing_pos_and_landing"])

    def test_vehicle_teleport_and_duplicate_space_pulse_are_not_on_foot_proof(self):
        rows = jump_rows()
        for other in (event(ACTOR, "move_vehicle"), event(ACTOR, "set_passengers", vehicle=77, passengers=[PLAYER]),
                      event(ACTOR, "player_input", keys=JUMP, tick=25)):
            with self.subTest(other=other):
                self.assertFalse(jump(rows + [other])["jump_used_one_on_foot_space_press"])
        corrected = jump(rows + [event(ACTOR, "player_position", teleport=4, pos=at(.8))])
        self.assertFalse(corrected["jump_without_player_position_correction"])
        self.assertFalse(corrected["jump_server_published_matching_arc"])
        self.assertFalse(jump(rows + [event(VIEWER, "teleport_entity", entity=PLAYER)])[
            "jump_server_published_matching_arc"])

    def test_observer_wire_without_fresh_java_midair_state_is_not_observed_motion(self):
        rows = jump_rows()
        stale_air_sample = [dict(before={"index": 3}, after={"index": 4}, peer=player(.7))]
        stationary = [dict(before={"index": 8}, after={"index": 10}, peer=player(0))]
        wrong_peer = [dict(before={"index": 8}, after={"index": 10}, peer=player(.7) | {"entity_id": PLAYER + 1})]
        for samples in ([], stale_air_sample, stationary, wrong_peer):
            with self.subTest(samples=samples):
                checks = jump(rows, samples=samples)
                self.assertTrue(checks["jump_server_published_matching_arc"])
                self.assertFalse(checks["jump_second_java_saw_rise_and_return"])

    def test_attack_health_and_observer_damage_are_independent_witnesses(self):
        click = event(ACTOR, "attack", entity=COW)
        hurt = event(VIEWER, "damage_event", entity=COW, cause=PLAYER, direct=PLAYER)

        def checks(rows, *, hp=9, observed=9):
            return _hit_checks(numbered(rows), ACTOR, VIEWER, PLAYER, COW, 10, hp, hp, observed)

        self.assertTrue(all(checks([click, hurt]).values()))
        for rows in ([click | {"kind": "punch"}, hurt], [click | {"entity": COW + 1}, hurt],
                     [click | {"conn": VIEWER}, hurt], [click, click, hurt]):
            self.assertFalse(checks(rows)["hit_outgoing_one_attack_at_target"])
        self.assertFalse(checks([click, hurt], hp=10)["hit_server_damaged_target"])
        for rows in ([hurt, click], [click, hurt | {"direct": PLAYER + 1}], [click],
                     [click, hurt | {"conn": ACTOR}], [click, hurt | {"entity": COW + 1}]):
            result = checks(rows)
            self.assertTrue(result["hit_server_damaged_target"])
            self.assertFalse(result["hit_second_java_saw_same_damage"])
        self.assertFalse(checks([click, hurt], observed=10)["hit_second_java_saw_same_damage"])

    def test_wire_reads_signed_delta_and_correction_vector_and_separates_damage_source(self):
        relative = write_varint(300) + b"\x01" + struct.pack(">hhhBB", 0, -1664, 15, 64, 255)
        self.assertEqual(_fields("move_entity_pos_rot", relative),
                         dict(entity=300, deltas=[(None, (0, -1664, 15))], ground=True))
        correction = b"\x07" + struct.pack(">6d2fI", 0., -.5, .25, 0., 0., 0., 0., 0., 7)
        accept = b"\x07" + struct.pack(">3d2f", *at(-.5), 0., 0.)
        self.assertEqual(_fields("player_position", correction)["relative_flags"], 7)
        self.assertEqual(_fields("player_position", correction)["pos"], (0., -.5, .25))
        self.assertEqual(_fields("accept_teleportation", accept)["pos"], at(-.5))
        self.assertEqual(_fields("damage_event", bytes((COW, 3, PLAYER + 1, 0, 0))),
                         dict(entity=COW, source=3, cause=PLAYER, direct=-1))

    def test_counter_window_does_not_substitute_pump_skips_for_input_drops(self):
        before = dict(response_ns=0, counters={"network.input_drops": 5, "pump_skipped_ticks": 7,
                                               "pump_stale_skipped_ticks": 3}, simulation_tick=40)
        after = dict(response_ns=10**9, counters={"network.input_drops": 5, "pump_skipped_ticks": 12,
                                                   "pump_stale_skipped_ticks": 4}, simulation_tick=60)
        result = _stats_window(before, after)
        self.assertEqual(result["delta"], {"network.input_drops": 0, "pump_skipped_ticks": 5,
                                           "pump_stale_skipped_ticks": 1})
        self.assertEqual(result["simulation_ticks_per_wall_second"], 20)
        for fields in ({}, {"network.input_drops": 2}):
            self.assertIsNone(_stats_window(before, after | {"counters": fields})["delta"]["network.input_drops"])
