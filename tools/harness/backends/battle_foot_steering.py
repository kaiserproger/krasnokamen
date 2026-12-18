"""Natural-field foot steering gate; score the native recorder's received positions."""
from __future__ import annotations

import json
import math
import os
import struct
import subprocess
import sys
import uuid
from pathlib import Path

from .. import runtime
from ..battle_exposure import _varint
from ..profiles import ProfileContext
from . import battle_foot_wire, battle_recovery, native_client
from .battle_cavalry_yaw import _capture

SCENARIO = 'native-battle-foot-steering'
ASSERTION = 'no_repeating_foot_steering_reversals'


def score(run: Path, reports: Path, start: int, foot: battle_foot_wire.FootWitness) -> dict:
    packets = json.loads((reports / 'packets.json').read_text())
    entities = json.loads((reports / 'registries.json').read_text())['minecraft:entity_type']['entries']
    husk_type = entities['minecraft:husk']['protocol_id']
    roster = {uuid.UUID(line).bytes for line in (run / 'roster.txt').read_text().splitlines()}

    def names(phase, *kinds):
        return {packets[phase]['clientbound'][f'minecraft:{name}']['protocol_id']: name for name in kinds}

    login = names('login', 'login_finished')
    config = names('configuration', 'finish_configuration')
    play = names('play', 'start_configuration', 'custom_payload', 'add_entity', 'remove_entities',
                 'move_entity_pos', 'move_entity_pos_rot', 'entity_position_sync', 'teleport_entity',
                 'set_passengers')
    phase, tick = 'login', None
    changed, seen = set(), set()
    positions, vehicles, mounted = {}, {}, {}

    def reset_position(entity, x, z):
        positions[entity] = (math.floor(x * 4096 + 0.5), math.floor(z * 4096 + 0.5))

    def set_passengers(vehicle, occupants):
        for actor in vehicles.pop(vehicle, ()):
            if actor not in occupants and mounted.get(actor) == vehicle:
                mounted.pop(actor)
                foot.forget(actor)
        if occupants:
            vehicles[vehicle] = occupants
        for actor in occupants:
            if mounted.get(actor) != vehicle:
                foot.forget(actor)
            mounted[actor] = vehicle

    def finish_tick():
        if tick is not None and tick >= start:
            for entity in sorted(changed):
                if entity not in mounted:
                    foot.sample(tick, entity, *positions[entity])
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
                if ty == husk_type:
                    x, _, z = struct.unpack_from('>ddd', data, pos)
                    reset_position(entity, x, z)
                    seen.add(uid)
            elif kind == 'remove_entities':
                for _ in range(entity):
                    removed, pos = _varint(data, pos)
                    positions.pop(removed, None)
                    changed.discard(removed)
                    set_passengers(removed, ())
                    mounted.pop(removed, None)
                    foot.forget(removed)
            elif kind == 'set_passengers':
                count, pos = _varint(data, pos)
                occupants = set()
                for _ in range(count):
                    actor, pos = _varint(data, pos)
                    occupants.add(actor)
                set_passengers(entity, occupants)
            elif entity in positions:
                if kind in ('move_entity_pos', 'move_entity_pos_rot'):
                    flags, pos = _varint(data, pos)
                    if flags >> 1:
                        raise ValueError('unexpected stepped relative movement')
                    dx, _, dz = struct.unpack_from('>hhh', data, pos)
                    x, z = positions[entity]
                    positions[entity] = x + dx, z + dz
                    changed.add(entity)
                elif kind == 'entity_position_sync':
                    path, pos = _varint(data, pos)
                    if path != 0:
                        raise ValueError('unexpected stepped absolute movement')
                    x, _, z = struct.unpack_from('>ddd', data, pos)
                    reset_position(entity, x, z)
                    changed.discard(entity)
                    foot.forget(entity)
                elif kind == 'teleport_entity':
                    raise ValueError('unexpected roster teleport in the natural field take')
        finish_tick()
    if tick is None or not seen:
        raise ValueError('recording lacks a measured foot cohort')
    return {'header': header, 'start_tick': start, 'last_tick': tick,
            'received_husks': len(seen), **foot.report()}


def run(ctx: ProfileContext) -> dict:
    if ctx.scenario_id != SCENARIO or ctx.client != 'native' or not ctx.windowed:
        raise ValueError(f'{SCENARIO} requires its named windowed native scenario')
    required = ('KRASNOKAMEN_BATTLE_WORLD', 'KRASNOKAMEN_BATTLE_RECORDER_DATA', 'KRASNOKAMEN_CLIENT_BINARY')
    for var in required:
        if not os.environ.get(var):
            raise ValueError(f'{SCENARIO} requires {var}')
    server = Path(os.environ['KRASNOKAMEN_SERVER_BINARY']).resolve()
    binary = native_client.resolve_binary(ctx)
    root = ctx.artifact_dir / 'battle'
    cache = runtime.REPO_ROOT / 'data' / 'vanilla'
    port, dashboard = runtime.reserve_port(), runtime.reserve_port()
    argv = [sys.executable, runtime.REPO_ROOT / 'tools' / 'battle' / 'run-battle.py',
            '--pin', server.parent, '--client', binary,
            '--client-data', Path(os.environ['KRASNOKAMEN_BATTLE_RECORDER_DATA']).resolve(),
            '--cache', cache, '--world', Path(os.environ['KRASNOKAMEN_BATTLE_WORLD']).resolve(),
            '--run-dir', root, '--world-seed', '935', '--seed', '42', '--scenario', 'field-1k',
            # The recorder starts before the battle. Leave room for the roster-to-start gap;
            # the qualifying sample count below is unchanged.
            '--take', '--view-distance', '8', '--duration', '100', '--console-fifo',
            '--port', str(port), '--dashboard-port', str(dashboard)]
    report = {'id': SCENARIO, 'assertions': {}}
    server_env = os.environ.copy()
    server_env['RUST_LOG'] = server_env.get('RUST_LOG', 'info') + ',mc_core::battle_foot_steering=trace'
    ctx.failure_scenario = report
    display_process, display, display_log = runtime.start_weston(ctx.artifact_dir)
    runner = None
    try:
        log = ctx.artifact_dir / 'battle-runner.log'
        with log.open('xb') as output:
            runner, index = battle_recovery._launch(ctx, argv, log, cwd=runtime.REPO_ROOT,
                                                    stdout=output, stderr=subprocess.STDOUT, env=server_env)
            battle_recovery._runner_module().watch_ready(root, runner, timeout=120, label='battle run directory')
            runtime.wait_port(port, 120, runner, log_path=root / 'server.log')
            console = battle_recovery.FifoConsole(root)
            console.wait(r'Battle started tick=', timeout=120)
            report['observer'] = _capture(ctx, binary, f'127.0.0.1:{port}', display, console)
            if runner.wait(timeout=480) != 0:
                raise RuntimeError(f'battle recorder failed ({runner.returncode}); see {log}')
    finally:
        if runner is not None:
            battle_recovery._record_exit(ctx, index, runner)
            runtime.stop_process(runner)
        runtime.stop_process(display_process)
        display_log.close()

    take = json.loads((root / 'take.json').read_text())
    manifest = json.loads((root / 'manifest.json').read_text())
    report['server_binary_sha256'] = manifest['server_pin']['binary_sha256']
    if (take['clean'] is not True or take['window']['samples'] < 1450 or take['recorder']['marker_gaps'] != 0
            or take['census_before_start']['horses'] != 200):
        raise RuntimeError(f'incomplete seed-935 take: {root / "take.json"}')
    phase = json.loads((root / 'phase-boundaries.json').read_text())
    with (root / 'server.log').open() as log:
        motion = score(root, cache / '26.3' / 'reports', phase['battle_command_tick'], battle_foot_wire.FootWitness(log))
    artifact = root / 'foot-motion.json'
    artifact.write_text(json.dumps(motion, indent=2) + '\n')
    if (motion['received_husks'] < 1800 or motion['moving_pairs'] < 1000
            or motion['unjoined_pairs'] > motion['moving_pairs'] * 0.01
            or not all(motion['coverage'].values()) or not motion['reachable_progress']):
        raise RuntimeError(f'incomplete foot steering coverage or trace join: {artifact}')
    report['foot_motion'] = motion
    report['assertions'][ASSERTION] = motion['repeating_windows'] == 0
    (root / 'scenario.json').write_text(json.dumps(report, indent=2) + '\n')
    if not report['assertions'][ASSERTION]:
        with runtime.phase('assertion'):
            raise RuntimeError(f'{SCENARIO} assertion failed: {ASSERTION}')
    return {'server_binary_sha256': report['server_binary_sha256'], 'scenario': report}
