"""Natural-field cavalry yaw: a native window and a packet recording of the same live battle."""
from __future__ import annotations

import json
import math
import os
import subprocess
import sys
from pathlib import Path

from .. import runtime
from ..profiles import ProfileContext
from . import battle_cavalry_wire, battle_recovery, native_client
from .probe_steps import ProbeSteps

SCENARIO = 'native-battle-cavalry-yaw'
ASSERTION = 'no_fast_continuing_body_yaw_sway'
OBSERVER = 'YawObserver'
CAMERA = (-152.5, 119, 126.5)


def _capture(ctx: ProfileContext, binary: Path, address: str, display: str, console) -> dict:
    process, log, client = native_client.start(ctx, binary, address, OBSERVER, 120, display=display)
    try:
        probe = ProbeSteps(client, ctx.artifact_dir, 100, SCENARIO)
        joined = probe.call('minecraft_wait_for_play', {'timeout_seconds': 90})
        if joined.get('in_play') is not True:
            raise RuntimeError(f'battle spectator never entered Play: {joined}')
        console.send(f'gamemode spectator {OBSERVER}')
        console.send(f'tp {OBSERVER} {CAMERA[0]} {CAMERA[1]} {CAMERA[2]} 0 55')

        def position(state):
            player = state.get('player')
            return (player['x'], player['y'], player['z']) if player else None

        observer = probe.wait(lambda state: (pos := position(state)) is not None and math.dist(pos, CAMERA) < 1,
                              'camera_at_battlefield', timeout_seconds=30, record=False)
        frame = native_client.capture(client, ctx.artifact_dir, 'cavalry-field')
        return {'position': position(observer), 'frame': frame}
    finally:
        client.close()
        runtime.stop_process(process)
        battle_recovery._record_exit(ctx, ctx.client_evidence['command_index'], process)
        log.close()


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
            '--take', '--view-distance', '8', '--duration', '240', '--console-fifo',
            '--port', str(port), '--dashboard-port', str(dashboard)]
    report = {'id': SCENARIO, 'assertions': {}}
    ctx.failure_scenario = report
    display_process, display, display_log = runtime.start_weston(ctx.artifact_dir)
    runner = None
    try:
        log = ctx.artifact_dir / 'battle-runner.log'
        with log.open('xb') as output:
            runner, index = battle_recovery._launch(ctx, argv, log, cwd=runtime.REPO_ROOT,
                                                    stdout=output, stderr=subprocess.STDOUT)
            battle_recovery._runner_module().watch_ready(root, runner, timeout=120, label='battle run directory')
            runtime.wait_port(port, 120, runner, log_path=root / 'server.log')
            console = battle_recovery.FifoConsole(root)
            console.wait(r'Battle started tick=', timeout=120)
            report['observer'] = _capture(ctx, binary, f'127.0.0.1:{port}', display, console)
            if runner.wait(timeout=420) != 0:
                raise RuntimeError(f'battle recorder failed ({runner.returncode}); see {log}')
    finally:
        if runner is not None:
            runtime.stop_process(runner)
            battle_recovery._record_exit(ctx, index, runner)
        runtime.stop_process(display_process)
        display_log.close()

    take = json.loads((root / 'take.json').read_text())
    manifest = json.loads((root / 'manifest.json').read_text())
    report['server_binary_sha256'] = manifest['server_pin']['binary_sha256']
    if (take['clean'] is not True or take['window']['samples'] < 4700 or take['recorder']['marker_gaps'] != 0
            or take['census_before_start']['horses'] != 200):
        raise RuntimeError(f'incomplete seed-935 take: {root / "take.json"}')
    phase = json.loads((root / 'phase-boundaries.json').read_text())
    motion = battle_cavalry_wire.score(root, cache / '26.3' / 'reports', phase['battle_command_tick'])
    (root / 'wire-motion.json').write_text(json.dumps(motion, indent=2) + '\n')
    if motion['received_horses'] != 200 or motion['fast_intervals'] < 4700:
        raise RuntimeError(f'incomplete gallop coverage: {root / "wire-motion.json"}')
    report['fast_intervals'] = motion['fast_intervals']
    report['sway_windows'] = len(motion['windows'])
    report['assertions'][ASSERTION] = not motion['windows']
    (root / 'scenario.json').write_text(json.dumps(report, indent=2) + '\n')
    if not report['assertions'][ASSERTION]:
        with runtime.phase('assertion'):
            raise RuntimeError(f'{SCENARIO} assertion failed: {ASSERTION}')
    return {'server_binary_sha256': report['server_binary_sha256'], 'scenario': report}
