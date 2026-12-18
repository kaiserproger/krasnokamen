"""MOB-HIDDEN-PLAYER-PURSUIT: match reversals, not incidental mob motion.

Friends E13e: neither fresh species mirrored the hidden player's reversals
on stock 26.3. Run the same walk in sight of each individual as a control.
Positions are paired on Java's client thread. Head yaw is the last value
sent to that client, NOT body yaw, a render angle or an atomic pose sample.
"""
from __future__ import annotations

import json
import math
import os
import struct
import uuid
from itertools import pairwise
from threading import Condition

from .. import runtime
from ..protocol_entities import _Cursor, _skip_lp_vec3
from .light_wire import LightWireProxy
from .scene_shot_client import capture_java
from .scene_shot_execute import execute as scene_execute


PROVING_ASSERTION = "hidden_player_not_tracked_through_solid_blocks"
SPECIES = ("minecraft:creeper", "minecraft:zombie")


class _Witness:
    """Passive sidecar on the scene's one Java connection; no second actor."""

    def __init__(self, play):
        self.ids = {play['clientbound'][f'minecraft:{name}']['protocol_id']: name for name in (
            'add_entity', 'remove_entities', 'rotate_head', 'set_time', 'game_event', 'player_position')}
        self.attack = play['serverbound']['minecraft:attack']['protocol_id']
        self.moves = {play['serverbound'][f'minecraft:{name}']['protocol_id']
                      for name in ('move_player_pos', 'move_player_pos_rot')}
        self.heads = {}
        self.attacks = self.travel = self.corrections = self.spawns = 0
        self.mode = self.age = None
        self.clock = Condition()

    def outbound(self, wire, phase, packet_id, raw):
        if phase == 'login' and packet_id == 0 and not hasattr(wire, 'protocol'):
            wire.protocol = _Cursor(raw).varint()  # initial handshake, before Login Start
        if phase == 'play':
            self.attacks += packet_id == self.attack
            self.travel += packet_id in self.moves

    def inbound(self, wire, phase, packet_id, raw):
        if phase != 'play' or (kind := self.ids.get(packet_id)) is None:
            return
        cur = _Cursor(raw)
        if kind == 'set_time':
            with self.clock:
                self.age, = struct.unpack_from('>q', raw)
                self.clock.notify_all()
        elif kind == 'game_event':
            if cur.u8() == 3:  # ClientboundGameEventPacket.CHANGE_GAME_MODE
                self.mode = cur.f32()
        elif kind == 'player_position':
            self.corrections += 1
        elif kind == 'remove_entities':
            for _ in range(cur.varint()):
                self.heads.pop(cur.varint(), None)
        elif kind == 'add_entity':
            entity = cur.varint()
            uid = str(uuid.UUID(bytes=cur.take(16)))
            cur.varint()  # type checked by the Java client
            spawn = (cur.f64(), cur.f64(), cur.f64())
            _skip_lp_vec3(cur)
            cur.take(2)  # pitch and body yaw
            self.spawns += 1
            self.heads[entity] = (uid, self.spawns, spawn, cur.u8(), 0)
        else:  # ClientboundRotateHeadPacket: VarInt id, packed head yaw
            entity, yaw = cur.varint(), cur.u8()
            cur.end()
            if entity in self.heads:
                uid, epoch, spawn, _, count = self.heads[entity]
                self.heads[entity] = (uid, epoch, spawn, yaw, count + 1)

    def past_memory(self, probe):
        # 26.3 Creeper.registerGoals and Zombie.addBehaviourGoals both use
        # mustSee for players and TargetGoal's default 60-tick unseen memory.
        # Start AFTER Java saw the reclose, at the next server time packet.
        with self.clock:
            before = self.age
            if not self.clock.wait_for(lambda: self.age > before, probe.remaining(limit=10)):
                raise TimeoutError('no new server time after closing the aperture')
            start = self.age
            if not self.clock.wait_for(lambda: self.age - start >= 120, probe.remaining(limit=30)):
                raise TimeoutError('server time did not advance 120 ticks behind the wall')
            return {'first_after_close': start, 'last': self.age}


def start_proxy(port, artifact):
    if os.environ.get('KRASNOKAMEN_JAVA_VERSION') != '26.3':
        raise ValueError('java-hidden-pursuit requires KRASNOKAMEN_JAVA_VERSION=26.3')
    report = runtime.REPO_ROOT / 'data/vanilla/reports/packets.json'
    witness = _Witness(json.loads(report.read_bytes())['play'])
    proxy = LightWireProxy(port, artifact, witness.inbound, witness.outbound, decode_light=False)
    proxy.pursuit = witness
    return proxy


def _angle(a, b):
    return abs(math.remainder(a - b, 360))


def _aimed(sample):
    x, _, z = sample['player']
    mx, _, mz = sample['mob']
    # Yaw has no meaningful target for a player directly overhead.
    bearing = math.degrees(math.atan2(mx - x, z - mz))
    return math.hypot(mx - x, z - mz) >= 1 and _angle(sample['head'], bearing) <= 25


def _measure(samples):
    """One outbound traverse then three reversals, with midpoint and end poses."""
    if len(samples) != 9:
        raise ValueError('need the start and two poses for each of four traverses')
    legs = []
    for i in range(0, 8, 2):
        start, mid, end = samples[i:i + 3]
        goal = end['player'][0]
        gain = abs(goal - start['mob'][0]) - abs(goal - end['mob'][0])
        fresh_aim = any(s['rotations'] > start['rotations'] and _aimed(s) for s in (mid, end))
        turn = _angle(start['head'], end['head'])
        legs.append({'gain_x': gain, 'matched_motion': gain >= 1.5, 'fresh_aim': fresh_aim,
                     'turn_degrees': turn, 'retargeted': turn >= 30 and _aimed(start) and _aimed(end)
                     and end['rotations'] > start['rotations']})
    # The initial walk is not a reversal. Ignore a single chance approach or
    # glance. Two opposed approaches need independent head corroboration;
    # following all three turns in position OR gaze alone is already a leak.
    reversals = legs[1:]
    paired = any(a['matched_motion'] and b['matched_motion'] and a['fresh_aim'] and b['fresh_aim']
                 for a, b in pairwise(reversals))
    tracked = (paired or all(leg['matched_motion'] for leg in reversals)
               or all(leg['retargeted'] for leg in reversals))
    return {'legs': legs, 'tracked': tracked, 'visible_pursuit': paired}


def _blocks(probe, y0, y1, z0, z1):
    scan = probe.call('minecraft_scan_blocks', {'min_x': 36, 'max_x': 44, 'min_y': y0,
                                              'max_y': y1, 'min_z': z0, 'max_z': z1})
    return {(b['x'], b['y'], b['z']): b['block_id'] for b in scan['blocks']}


def _prepare(probe, artifact, steps, client):
    proxy = probe.client.scene_proxy
    protocol = probe.report['java_protocol'] = proxy.query(lambda wire: wire.protocol)
    probe.check('java_26_3', client == 'java' and protocol == 777)
    probe.fixture('gamemode spectator @s')
    probe.fixture('tp @s 40.5 182 9.5 0 0')
    probe.wait(lambda s: s['player']['y'] == 182 and not s['overlay']['open'] and not s['screen']['open'],
               'course_arrival', timeout_seconds=20)
    # The entire two-storey course lives in a single chunk.
    probe.call('minecraft_wait_for_loaded_block', {'x': 40, 'y': 170, 'z': 9,
                                                 'timeout_seconds': probe.remaining(limit=20)})
    scene_execute(probe, artifact, steps, client)
    probe.call('minecraft_wait_for_block_state', {'x': 44, 'y': 176, 'z': 1,
                                                'block_id': 'minecraft:sea_lantern',
                                                'timeout_seconds': probe.remaining(limit=15)})
    cells = _blocks(probe, 169, 178, 2, 12)
    probe.check('solid_decks_walls_and_clear_lanes', all(
        cells.get((x, y, z)) == ('minecraft:stone' if y in (169, 174) or z == 6 else 'minecraft:air')
        for x in range(36, 45) for y in range(169, 179) for z in range(2, 13)))
    probe.fixture('tp @s 40.5 170 9.5 0 0')
    probe.fixture('gamemode survival @s')
    state = probe.wait(lambda s: s['player']['on_ground'] and s['player']['y'] == 170
                       and proxy.query(lambda _: proxy.pursuit.mode == 0 and proxy.pursuit.age is not None),
                       'survival_on_deck', timeout_seconds=10)
    probe.report['actor'] = state['player']['entity_uuid']


def _place(probe, y, z, pitch):
    probe.fixture(f'tp @s 36.5 {y} {z} 0 {pitch}')

    def ready(state):
        p = state['player']
        return (abs(p['x'] - 36.5) < .05 and p['y'] == y and p['z'] == z and p['on_ground']
                and p['pose'].lower() == 'standing' and not state['screen']['open']
                and not state['overlay']['open'])
    probe.wait(ready, 'standing_at_start', timeout_seconds=10)


def _aperture(probe, y, block):
    # One eye-high row; both adult species see out, neither can cross or fuse.
    probe.fixture(f'fill 36 {y + 1} 6 44 {y + 1} 6 minecraft:{block}')
    probe.call('minecraft_wait_for_block_state', {'x': 44, 'y': y + 1, 'z': 6,
                                                'block_id': f'minecraft:{block}',
                                                'timeout_seconds': probe.remaining(limit=10)})
    cells = _blocks(probe, y, y + 3, 6, 6)
    probe.check(f'aperture_{block}', all(cells.get((x, level, 6)) ==
                (f'minecraft:{block}' if level == y + 1 else 'minecraft:stone')
                for x in range(36, 45) for level in range(y, y + 4)))


def _sample(probe, subject, py, pz):
    snapshot = probe.call('minecraft_list_entities', {'radius': 16, 'limit': 64})
    actors = [r for r in snapshot['entities'] if r['local_player']]
    mobs = [r for r in snapshot['entities'] if not r['local_player'] and 'health' in r]
    probe.check('isolated_actor_and_mob', not snapshot['truncated'] and len(actors) == len(mobs) == 1)
    p, m = actors[0], mobs[0]
    proxy = probe.client.scene_proxy
    w = proxy.pursuit
    head, age, attacks, mode, travel, corrections = proxy.query(lambda _: (
        w.heads.get(m['entity_id']), w.age, w.attacks, w.mode, w.travel, w.corrections))
    probe.check('same_live_unprovoked_pair', not proxy.errors and head is not None
                and head[:2] == (subject['entity_uuid'], subject['epoch'])
                and all(m[k] == subject[k] for k in ('entity_id', 'entity_uuid', 'entity_type'))
                and p['entity_uuid'] == probe.report['actor'] and mode == 0 and attacks == 0
                and p['health'] > 0 and m['health'] == m['max_health'] > 0)
    # Keep even the longest diagonal inside the shorter (creeper) follow range.
    probe.check('standing_in_range_on_opposite_sides', p['on_ground'] and not p['in_water']
                and not p['sprinting'] and not p['crouching'] and p['y'] == py and p['z'] == pz
                and m['bounding_box']['max_y'] - m['bounding_box']['min_y'] > 1.5
                and abs(m['y'] - subject['spawn'][1]) < .05 and 7 < m['z'] < 13
                and 36 < m['x'] < 45 and 4 < m['distance'] < 15)
    return {'player': [p['x'], p['y'], p['z']], 'mob': [m['x'], m['y'], m['z']],
            'range': m['distance'], 'body': m['yaw'], 'pitch': m['pitch'],
            'head': head[3] * 360 / 256, 'rotations': head[4], 'server_time': age,
            'moves': travel, 'teleports': corrections, 'attack_packets': attacks, 'mode': mode}


def _walk(probe, artifact, subject, phase, y, z):
    trial = subject[phase] = {'samples': []}
    samples = trial['samples']
    # Teleport handling can briefly clear ground contact after the position
    # first matches. Start the walk on the actual deck, not that first match.
    probe.wait(lambda s: s['player']['on_ground'] and s['player']['y'] == y and s['player']['z'] == z
               and s['player']['game_mode'] == 'survival' and not s['screen']['open']
               and not s['overlay']['open'], subject['case'] + '_' + phase + '_grounded', timeout_seconds=10)
    samples.append(_sample(probe, subject, y, z))
    immediate = trial['on_release'] = [samples[0]]
    for direction in (1, -1, 1, -1):
        start = samples[-1]
        for ticks in (22, 28):
            probe.call('minecraft_press_inputs', {'keys': ['left' if direction > 0 else 'right'],
                                                  'ticks': ticks})
            immediate.append(_sample(probe, subject, y, z))
        mid, end = immediate[-2:]
        probe.check('real_strafe_across_lane',
                    direction * (end['player'][0] - start['player'][0]) > 7
                    and 39 < mid['player'][0] < 42 and end['moves'] - start['moves'] >= 20
                    and end['teleports'] == start['teleports']
                    and end['server_time'] - start['server_time'] >= 20)
        # The player can cross the lane faster than either mob. Measure the
        # response one second into the stop as well as at key-up, in both arms.
        probe.call('minecraft_wait_ticks', {'ticks': 20})
        settled = _sample(probe, subject, y, z)
        probe.check('held_endpoint', abs(settled['player'][0] - end['player'][0]) < .05
                    and settled['teleports'] == end['teleports'])
        samples.extend((mid, settled))
    trial.update(_measure(samples))
    trial['release_measure'] = _measure(immediate)
    trial['screenshot'] = capture_java(probe, artifact, subject['case'] + '-' + phase)
    return trial


def execute(probe, artifact, steps, client):
    _prepare(probe, artifact, steps, client)
    proxy = probe.client.scene_proxy
    cases = probe.report['pursuit'] = []
    hidden, visible = [], []
    for side, py, my, pz, pitch in (('below', 170, 175, 9.5, -60), ('above', 175, 170, 9.5, 60),
                                    ('wall', 170, 170, 2.5, 0)):
        for kind in SPECIES:
            label = kind.split(':')[1] + '-' + side
            _place(probe, py, pz, pitch)
            before = proxy.query(lambda _: proxy.pursuit.spawns)
            probe.fixture(f'summon {kind} 40.5 {my} 9.5 {{PersistenceRequired:1b}}')
            mob = probe.call('minecraft_wait_for_visible_entity', {
                'entity_type': kind, 'radius': 16, 'timeout_seconds': probe.remaining(limit=10)})
            identity = {k: mob[k] for k in ('entity_id', 'entity_uuid', 'entity_type')}
            head = proxy.query(lambda _: proxy.pursuit.heads.get(mob['entity_id']))
            probe.check(label + '_fresh', head is not None and head[0] == mob['entity_uuid']
                        and head[1] > before and math.dist(head[2], (40.5, my, 9.5)) < .5
                        and head[2][1] == my and mob['entity_type'] == kind
                        and all(c['entity_uuid'] != mob['entity_uuid'] for c in cases))
            subject = dict(identity, case=label, epoch=head[1], spawn=head[2])
            cases.append(subject)
            hidden.append(_walk(probe, artifact, subject, 'hidden', py, pz))
            # Prove each individual is active and pursues this same survival actor.
            if side != 'wall':
                _place(probe, my, 2.5, 0)
            _aperture(probe, my, 'air')
            visible.append(_walk(probe, artifact, subject, 'open', my, 2.5))
            _aperture(probe, my, 'stone')
            if side == 'wall':
                subject['memory'] = proxy.pursuit.past_memory(probe)
                hidden.append(_walk(probe, artifact, subject, 'reclosed', my, 2.5))
            probe.fixture(f'kill @e[type={kind},distance=..16,limit=1]')
            removed = probe.call('minecraft_wait_for_entity_removed', {
                **identity, 'timeout_seconds': probe.remaining(limit=10)})
            probe.check(label + '_removed', removed['removed'] and removed['entity_uuid'] == head[0])
    probe.check('single_clean_java_stream', not proxy.errors and proxy.query(
        lambda _: sum(w.played for w in proxy.connections)) == 1)
    probe.check('visible_pursuit_after_opening', len(visible) == 6 and all(t['visible_pursuit'] for t in visible))
    probe.check(PROVING_ASSERTION, len(hidden) == 8
                and not any(t['tracked'] or t['release_measure']['tracked'] for t in hidden))
    return probe.report['screenshots']
