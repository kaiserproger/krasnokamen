"""Score mounted gallop sway directly from the native recorder's received packets."""
from __future__ import annotations

import json
import math
import struct
import uuid
from collections import deque
from dataclasses import dataclass, field
from pathlib import Path

from ..battle_exposure import _varint

FAST = 0.20  # blocks per tick
TURN = 32  # angle-byte units: 45 degrees
PATH_COS = math.cos(math.radians(65))


@dataclass
class Horse:
    x: int
    z: int
    yaw: float
    riders: list[int] = field(default_factory=list)
    position_update: bool = False
    previous: tuple[int, int, int, float, bool] | None = None
    window: deque = field(default_factory=lambda: deque(maxlen=4))

    @classmethod
    def at(cls, x: float, z: float, yaw: float) -> Horse:
        return cls(math.floor(x * 4096 + 0.5), math.floor(z * 4096 + 0.5), yaw)

    def sample(self, tick: int, mounted: bool) -> tuple[bool, list]:
        previous = self.previous
        self.previous = (tick, self.x, self.z, self.yaw, self.position_update) if mounted else None
        self.position_update = False
        if self.previous is None or previous is None:
            self.window.clear()
            return False, []
        t, x, z, yaw, moved = previous
        dt = tick - t
        dx, dz = (self.x - x) / 4096, (self.z - z) / 4096
        speed = math.hypot(dx, dz) / dt
        fast = moved and self.previous[4] and dt <= 3 and speed >= FAST
        turn = (self.yaw - yaw + 128) % 256 - 128
        if not fast or not TURN <= abs(turn) < 128:
            self.window.clear()
            return fast, []
        if self.window:
            last = self.window[-1]
            dot = last['dx'] * dx + last['dz'] * dz
            if last['angle_byte_delta'] * turn >= 0 or dot < PATH_COS * speed * dt * last['speed'] * last['gap']:
                self.window.clear()
        self.window.append({'tick': tick, 'gap': dt, 'angle_byte_delta': turn, 'delta_deg': turn * 360 / 256,
                            'dx': dx, 'dz': dz, 'speed': speed})
        return fast, list(self.window) if len(self.window) == 4 else []


def score(run: Path, reports: Path, start: int) -> dict:
    packets = json.loads((reports / 'packets.json').read_text())
    entities = json.loads((reports / 'registries.json').read_text())['minecraft:entity_type']['entries']
    horse_type = entities['minecraft:horse']['protocol_id']
    roster = {uuid.UUID(line).bytes for line in (run / 'roster.txt').read_text().splitlines()}

    def names(phase, *kinds):
        return {packets[phase]['clientbound'][f'minecraft:{name}']['protocol_id']: name for name in kinds}

    login = names('login', 'login_finished')
    config = names('configuration', 'finish_configuration')
    play = names('play', 'start_configuration', 'custom_payload', 'add_entity', 'remove_entities',
                 'move_entity_pos', 'move_entity_pos_rot', 'move_entity_rot', 'entity_position_sync',
                 'teleport_entity', 'set_passengers')

    phase, tick, fast_intervals = 'login', None, 0
    changed, seen, soldiers = set(), set(), set()
    horses = {}
    windows = []

    def finish_tick():
        nonlocal fast_intervals
        if tick is not None and tick >= start:
            for entity in sorted(changed):
                horse = horses[entity]
                fast, window = horse.sample(tick, any(rider in soldiers for rider in horse.riders))
                fast_intervals += fast
                if window:
                    windows.append({'id': entity, 'rows': window})
        changed.clear()

    with (run / 'take.solrec').open('rb') as recording:
        header = json.loads(recording.readline())
        while prefix := recording.read(8):
            _, size = struct.unpack('>II', prefix)
            data = recording.read(size)
            if len(data) != size:
                raise ValueError('truncated native recording frame')
            key, pos = _varint(data, 0)
            if phase == 'login':
                if key in login:
                    phase = 'configuration'
                continue
            if phase == 'configuration':
                if key in config:
                    phase = 'play'
                continue
            kind = play.get(key)
            if kind == 'start_configuration':
                raise ValueError('unexpected play/config transition')
            if kind == 'custom_payload':
                count, pos = _varint(data, pos)
                if data[pos:pos + count] in (b'krasnokamen:tick', b'solaris:tick'):
                    finish_tick()
                    new_tick, = struct.unpack_from('>Q', data, pos + count)
                    if tick is not None and new_tick != tick + 1:
                        raise ValueError(f'nonconsecutive recording ticks: {tick}, {new_tick}')
                    tick = new_tick
                continue
            if kind is None:
                continue
            entity, pos = _varint(data, pos)
            if kind == 'add_entity':
                uid = data[pos:pos + 16]
                if uid not in roster:
                    continue
                ty, pos = _varint(data, pos + 16)
                if ty != horse_type:
                    soldiers.add(entity)
                    continue
                x, _, z = struct.unpack_from('>ddd', data, pos)
                pos += 24
                first = data[pos]
                pos += 1 if first == 0 else 6
                if first & 4:
                    _, pos = _varint(data, pos)
                horses[entity] = Horse.at(x, z, data[pos + 1])
                seen.add(uid)
            elif kind == 'remove_entities':
                for _ in range(entity):
                    removed, pos = _varint(data, pos)
                    horses.pop(removed, None)
                    soldiers.discard(removed)
                    changed.discard(removed)
            elif (horse := horses.get(entity)) is not None:
                if kind == 'set_passengers':
                    count, pos = _varint(data, pos)
                    horse.riders.clear()
                    for _ in range(count):
                        passenger, pos = _varint(data, pos)
                        horse.riders.append(passenger)
                elif kind in ('move_entity_pos', 'move_entity_pos_rot'):
                    flags, pos = _varint(data, pos)
                    if flags >> 1:
                        raise ValueError('unexpected stepped relative movement')
                    dx, _, dz = struct.unpack_from('>hhh', data, pos)
                    horse.x += dx
                    horse.z += dz
                    if kind == 'move_entity_pos_rot':
                        horse.yaw = data[pos + 6]
                    horse.position_update = True
                    changed.add(entity)
                elif kind == 'move_entity_rot':
                    horse.yaw = data[pos + 1]
                    changed.add(entity)
                elif kind == 'entity_position_sync':
                    path, pos = _varint(data, pos)
                    if path != 0:
                        raise ValueError('unexpected stepped absolute movement')
                    x, _, z, yaw = struct.unpack_from('>dddf', data, pos)
                    horses[entity] = Horse.at(x, z, yaw * 256 / 360)
                    horses[entity].riders = horse.riders
                    changed.discard(entity)
                elif kind == 'teleport_entity':
                    raise ValueError('unexpected roster teleport in the natural field take')
        finish_tick()
    if tick is None or not fast_intervals:
        raise ValueError('recording lacks a measured galloping cohort')
    return {'header': header, 'start_tick': start, 'last_tick': tick, 'received_horses': len(seen),
            'fast_intervals': fast_intervals, 'windows': windows}
