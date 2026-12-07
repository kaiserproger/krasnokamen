"""A Java miner and a windowed native observer on a continuously loaded block."""
from __future__ import annotations

import json
import math
import struct
from contextlib import contextmanager
from pathlib import Path
from threading import Event
from unittest.mock import patch

from .. import runtime
from ..java_clients import client_group
from ..java_matrix_client import JavaMatrixClient
from . import native_client
from .battle_recovery import FifoConsole
from .java_p5 import acquire_window
from .light_wire import LightWireProxy, Reader
from .native_craft_drag import Pointer
from .probe_steps import ProbeSteps

TARGET = (8, 144, 8)
POSITION = struct.pack('>q', (TARGET[0] << 38) | (TARGET[2] << 12) | TARGET[1])
NEAR, FAR = (8.5, 144., 6.), (44.5, 144., 6.)
ACTOR, OBSERVER = 'JMatrix00', 'CrackWitness'


class MiningWire:
    def __init__(self) -> None:
        registry = json.loads((runtime.REPO_ROOT / 'data/vanilla/reports/packets.json').read_text())
        self.ids = {entry['protocol_id']: name.removeprefix('minecraft:')
                    for name, entry in registry['play']['clientbound'].items()}
        self.rows: list[tuple[str, int, int]] = []
        self.progress = Event()

    def observe(self, _wire, phase: str, ident: int, payload: bytes) -> None:
        if phase != 'play':
            return
        name = self.ids.get(ident)
        reader = Reader(payload)
        if name == 'block_destruction':
            breaker = reader.varint()
            if reader.take(8) == POSITION:
                stage = struct.unpack('b', reader.take(1))[0]
                self.rows.append((name, breaker, stage))
                if 2 <= stage <= 9:
                    self.progress.set()
        elif name == 'forget_level_chunk' and reader.take(8) == bytes(8):
            self.rows.append((name, 0, 0))
        elif name == 'block_update' and reader.take(8) == POSITION:
            self.rows.append((name, 0, reader.varint()))


@contextmanager
def java_miner(artifact: Path, address: str, timeout: float):
    displays = []
    start_xvfb = runtime.start_xvfb

    def launch(*args, **kwargs):
        result = start_xvfb(*args, **kwargs)
        displays.append(result[1])
        return result

    with patch.object(runtime, 'start_xvfb', launch), client_group(
            artifact/'java-miner', 1, address, client_profile='vanilla', timeout_seconds=timeout) as group:
        pointer = Pointer(acquire_window(displays[0], min(10., timeout)))
        try:
            yield JavaMatrixClient(ACTOR, group[0], address, artifact), pointer
        finally:
            pointer.close()


def pixels(before: dict, after: dict) -> int:
    from PIL import Image, ImageChops

    with Image.open(before['retained_path']) as a, Image.open(after['retained_path']) as b:
        assert a.size == b.size == (1280, 720), (a.size, b.size)
        # Interior of the observed block's front face; excludes player, UI and terrain.
        region = (555, 322, 725, 468)
        diff = ImageChops.difference(a.convert('RGB').crop(region), b.convert('RGB').crop(region))
        return sum(max(rgb) > 8 for rgb in diff.getdata())


def execute(probe: ProbeSteps, artifact: Path, _steps: list, _client: str, *,
            port: int, wire: MiningWire, miss_clear: bool) -> list[str]:
    console = FifoConsole(artifact)
    proxy: LightWireProxy = probe.client.scene_proxy
    block = 'minecraft:obsidian'
    x, y, z = TARGET
    target = dict(x=x, y=y, z=z)
    shots = []

    def fixture(command: str) -> None:
        probe.report['fixture_commands'].append(command)
        console.send(command)

    def arrived(spot):
        fixture(f'tp {OBSERVER} {spot[0]} {spot[1]} {spot[2]} 0 24')
        return probe.wait(lambda s: s['player']['game_mode'] == 3 and math.dist(
            [s['player'][k] for k in 'xyz'], spot) < .05, f'observer_at_x{int(spot[0])}')

    def capture(name: str) -> dict:
        probe.call('minecraft_wait_ticks', {'ticks': 3})
        received = probe.call('minecraft_read_block', target)
        probe.check(f'{name}_obsidian_remains', received['block_id'] == block)
        meta = native_client.capture(probe.client, artifact, name)
        shots.append(meta['retained_path'])
        return meta

    for command in ('gamerule minecraft:spawn_mobs false', 'gamerule minecraft:advance_time false',
                    'time set noon', 'difficulty peaceful', 'weather clear 100000',
                    f'gamemode spectator {OBSERVER}'):
        fixture(command)
    arrived(NEAR)
    probe.call('minecraft_wait_for_loaded_block', target | {'timeout_seconds': probe.remaining()})
    for command in ('fill 2 143 2 13 143 13 minecraft:stone', 'fill 2 144 2 13 151 13 minecraft:air',
                    f'setblock {x} {y} {z} {block}'):
        fixture(command)
    probe.wait(lambda _: probe.call('minecraft_read_block', target)['block_id'] == block, 'target_loaded')

    with java_miner(artifact, f'127.0.0.1:{port}', probe.remaining(limit=60)) as (miner, pointer):
        for command in (f'tp {ACTOR} 8.5 144 10.5', f'gamemode survival {ACTOR}',
                        f'item replace entity {ACTOR} hotbar.0 with minecraft:diamond_pickaxe'):
            fixture(command)
        miner.select_hotbar(0)
        def prepared():
            snapshot = miner.snapshot()
            return (snapshot['in_play'] and snapshot['position']
                    and math.dist(snapshot['position'], [8.5,144,10.5]) < .1
                    and any(it['slot'] == 36 and it['item_id'] == 'minecraft:diamond_pickaxe'
                            for it in snapshot['inventory']))
        miner.wait_until(prepared, description='Java miner on the pad with a diamond pickaxe')
        miner.look_at(x+.5, y+.5, z+.5)
        breaker = miner.snapshot()['entity_id']
        clean = capture('uncracked')
        mark = proxy.query(lambda _: len(wire.rows))
        pointer.button(True)
        try:
            grew = wire.progress.wait(probe.remaining(limit=2.5))
            report = probe.report['received_mining_packets'] = proxy.query(lambda _: wire.rows[mark:])
            stages = [stage for family, entity, stage in report if family == 'block_destruction' and entity == breaker]
            probe.check('observer_received_crack_progress', grew and len(set(stages) & set(range(10))) >= 2)
            active = capture('cracking')
            probe.check('observer_rendered_crack_progress', pixels(clean, active) > 0)
            if miss_clear:
                far = arrived(FAR)
                probe.check('observer_outside_clear_radius', abs(far['player']['x']-8.5) > 32)
                probe.check('observer_retains_target_at_far_position',
                            probe.call('minecraft_read_block', target)['block_id'] == block)
        finally:
            pointer.button(False)
        miner.wait_ticks(4)
        probe.check('miner_aborted_without_breaking', miner.read_block_state(TARGET)['block_id'] == block)
        if not miss_clear:
            cleared = capture('cleared_after_abort')
            packets = probe.report['received_mining_packets'] = proxy.query(lambda _: wire.rows[mark:])
            probe.check('observer_received_abort_clear', packets[-1:] == [('block_destruction', breaker, -1)])
            probe.check('no_block_replacement_explains_clear', all(
                family == 'block_destruction' and entity == breaker for family, entity, _ in packets))
            probe.check('observer_rendered_abort_clear', pixels(clean, cleared) == 0)
            probe.check('mining_wire_decodes_cleanly', not proxy.errors)
            return shots
        stopped_at = probe.observe()['time']['game_time']
        arrived(NEAR)
        early = capture('still_cracked')
        probe.check('missed_clear_overlay_still_visible', pixels(clean, early) > 0)
        fresh = probe.observe()['time']['game_time']
        probe.check('early_capture_within_lifetime', fresh - stopped_at < 100)
        for _ in range(2):
            probe.call('minecraft_wait_ticks', {'ticks': 225})
        late = capture('after_expiry')
        elapsed = probe.observe()['time']['game_time'] - stopped_at
        probe.check('world_clock_advanced_past_crack_expiry', elapsed > 420)
        packets = proxy.query(lambda _: wire.rows[mark:])
        probe.report['received_mining_packets'] = packets
        probe.check('no_clear_unload_or_block_update_before_expiry', all(
            family == 'block_destruction' and entity == breaker and 0 <= stage <= 9
            for family, entity, stage in packets))
        probe.check('mining_wire_decodes_cleanly', not proxy.errors)
        probe.report['expiry'] = {'world_ticks_after_abort': elapsed,
                                  'early_pixels': pixels(clean, early), 'late_pixels': pixels(clean, late)}
        probe.check('remote_crack_expires_on_intact_block', probe.report['expiry']['late_pixels'] == 0)
    return shots
