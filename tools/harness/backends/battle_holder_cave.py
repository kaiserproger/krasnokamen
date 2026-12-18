"""Reproduce the natural seed-935 shaft fall independently of camera binding."""
from __future__ import annotations

import json
import os
import subprocess
import sys
from math import dist
from pathlib import Path

from .. import runtime
from ..profiles import ProfileContext
from . import battle_recovery, native_client
from .probe_steps import ProbeSteps

SCENARIO = 'battle-live-holder-cave-route'
HOLDER = battle_recovery.HOLDER
# Stopped seed-935 site: solid at (-188, 73, 24) and air for feet/head above it.
# At z=24 the valley terraces descend west to y=65 at x=-192, then open
# into the shaft (column -193,24 is air from y=20 to y=73).
ENTRY = (-187.5, 74.0, 24.5)
INPUT = {'keys': ['back'], 'ticks': 8}
MAX_STEPS = 12


def _sample(state):
    player = state['player']
    return {'tick': state['client_tick'], 'entity_id': player['entity_id'],
            'position': [player[axis] for axis in 'xyz'], 'health': player['health'],
            'on_ground': player['on_ground'], 'corrections': player['corrections'],
            'server_position': player['server_position'], 'screen': state.get('screen')}


def _fell_in_shaft(trace, holder_id):
    """A death endpoint alone cannot establish that this holder walked into the shaft."""
    last = trace[-1]
    x, y, z = last['position']
    return (last['health'] == 0 and -202 <= x < -193 and y <= 24 and 21 <= z < 27
            and all(sample['entity_id'] == holder_id for sample in trace)
            and any(s['health'] > 0 and s['position'][0] < -193
                    and 24 < s['position'][1] < 60 and 21 <= s['position'][2] < 27
                    and not s['on_ground'] for s in trace[1:-1]))



def _drive_route(probe, console, holder_id, report):
    # Start at the surveyed lip to reproduce the fall, not the whole original retreat.
    # This is the only teleport, before any input; nothing moves the holder after it.
    x, y, z = ENTRY
    console.send(f'tp {HOLDER} {x} {y} {z} -90 0')
    initial = probe.wait(lambda s: s['player']['entity_id'] == holder_id
                         and s['player']['game_mode'] == 0 and s['player']['on_ground']
                         and s['player']['health'] > 0
                         and dist(s['player']['server_position'], ENTRY) < 0.15
                         and dist(s['player']['local_position'], ENTRY) < 0.15,
                         'survival_holder_on_the_surveyed_approach', timeout_seconds=30)
    trace = report['motion'] = [_sample(initial)]
    mark = console.mark()
    state = initial
    for _ in range(MAX_STEPS):
        probe.call('minecraft_press_inputs', INPUT)
        state = probe.observe()
        trace.append(_sample(state))
        if state['player']['health'] <= 0:
            break
    if state['player']['health'] > 0:
        # Let ordinary gravity finish a fall, without moving or issuing a kill.
        probe.call('minecraft_wait_ticks', {'ticks': 40})
        trace.append(_sample(probe.observe()))
    # A timeout, a surface death or a dead endpoint without an airborne
    # sample inside the surveyed shaft is not a reproduction.
    if not _fell_in_shaft(trace, holder_id):
        raise RuntimeError(f'natural cave fall not reproduced: {trace[-1]}')
    died = console.wait(rf'Battle live died: {HOLDER} deaths=1\b', mark, timeout=30)
    report['observed_death'] = died.group(0)
    report['assertions']['holder_entered_natural_shaft_and_died'] = True


def run(ctx: ProfileContext) -> dict:
    if ctx.scenario_id != SCENARIO or ctx.client != 'native' or not ctx.windowed or ctx.extra_args:
        raise ValueError(f'{SCENARIO} requires its named windowed native scenario')
    server = Path(os.environ['KRASNOKAMEN_SERVER_BINARY']).resolve()
    client_binary = native_client.resolve_binary(ctx)
    world = Path(os.environ['KRASNOKAMEN_BATTLE_WORLD']).resolve()
    recorder_data = Path(os.environ['KRASNOKAMEN_BATTLE_RECORDER_DATA']).resolve()
    root = ctx.artifact_dir / 'battle'
    port, dashboard = runtime.reserve_port(), runtime.reserve_port()
    argv = [sys.executable, runtime.REPO_ROOT / 'tools' / 'battle' / 'run-battle.py',
            '--pin', server.parent, '--client', client_binary, '--client-data', recorder_data,
            '--cache', runtime.REPO_ROOT / 'data' / 'vanilla', '--world', world, '--run-dir', root,
            '--world-seed', '935', '--seed', '42', '--scenario', 'field-1k', '--count', '200',
            '--view-distance', '12', '--duration', '180', '--pre-stage-ticks', '120',
            '--port', str(port), '--dashboard-port', str(dashboard), '--console-fifo',
            '--live-player', f'{HOLDER}:red', '--allow-marker-gaps', '--no-phase-log']
    report = {'scenario': SCENARIO, 'assertions': {}, 'entry': ENTRY}
    ctx.failure_scenario = report
    display_process, display, display_log = runtime.start_weston(ctx.artifact_dir)
    runner = process = client = log = None
    try:
        runner_log = ctx.artifact_dir / 'battle-runner.log'
        with runner_log.open('xb') as output:
            runner, index = battle_recovery._launch(ctx, argv, runner_log, cwd=runtime.REPO_ROOT,
                                                    stdout=output, stderr=subprocess.STDOUT)
            battle_recovery._runner_module().watch_ready(root, runner, timeout=120, label='battle run directory')
            runtime.wait_port(port, 300, runner, log_path=root / 'server.log')
            process, log, client = native_client.start(ctx, client_binary, f'127.0.0.1:{port}', HOLDER, 120,
                                                       display=display)
            console = battle_recovery.FifoConsole(root)
            holder_id = battle_recovery._holder_entity(console)
            report['hold'] = console.wait(rf'Battle live placed: {HOLDER} side=1 regiment=\d+ file=\d+ rank=0[^\n]*',
                                          0, timeout=240).group(0)
            console.wait(r'Battle started tick=', 0, timeout=240)
            manifest = json.loads((root / 'manifest.json').read_text())
            report['server_binary_sha256'] = manifest['server_pin']['binary_sha256']
            probe = ProbeSteps(client, ctx.artifact_dir, 120, SCENARIO)
            probe.call('minecraft_wait_for_play', {'timeout_seconds': 90})
            try:
                _drive_route(probe, console, holder_id, report)
            finally:
                (ctx.artifact_dir / 'holder-cave-route.json').write_text(json.dumps(report, indent=2) + '\n')
    finally:
        if client is not None:
            client.close()
        if process is not None:
            runtime.stop_process(process)
            battle_recovery._record_exit(ctx, ctx.client_evidence['command_index'], process)
        if log is not None:
            log.close()
        if runner is not None:
            runtime.stop_process(runner)
            battle_recovery._record_exit(ctx, index, runner)
        runtime.stop_process(display_process)
        display_log.close()
    return {'scenario': report, 'server_binary_sha256': report['server_binary_sha256']}
