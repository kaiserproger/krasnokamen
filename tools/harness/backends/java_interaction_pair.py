"""Run one Java interaction on fresh stock and Core 26.3 worlds with the same seed."""
import hashlib
import json
import os
from pathlib import Path

from ..profiles import _server_binary
from ..quirk_parity.player import VanillaMatrixServer
from ..quirk_parity.vanilla import resolve_jar, resolve_java
from .java_airborne_fall_rise import _identity
from .java_player_pair import vanilla_content
from .probe_steps import ProbeSteps
from .protocol_lifecycle import ProtocolServer, reserve_matrix_port


def compare(ctx, scenario, arm, *, cases=(None,), players=2):
    name = ctx.scenario_id
    if (ctx.client != 'java' or not ctx.windowed or ctx.platform is not None or ctx.plugins_dir is not None
            or ctx.extra_args or os.environ.get('SCENE_SHOT_SCENARIO')
            or not os.environ.get('KRASNOKAMEN_SERVER_BINARY')
            or os.environ.get('KRASNOKAMEN_JAVA_VERSION') != '26.3'):
        raise ValueError(f'{name} requires pinned Core and --client java --windowed (26.3), no Loader or plugins')
    content, binary = vanilla_content(), _server_binary(ctx)
    if json.loads((content / 'version.json').read_bytes())['id'] != '26.3':
        raise ValueError(f'{name} requires 26.3 server content')
    jar = resolve_jar('26.3', os.environ.get('KRASNOKAMEN_ORACLE_JAR')).resolve()
    java = str(Path(resolve_java()).resolve())
    inputs = _identity(binary, content)
    with jar.open('rb') as stream:
        inputs['stock_server'] = {'path': str(jar), 'sha256': hashlib.file_digest(stream, 'sha256').hexdigest()}
    root = (ctx.artifact_dir / name).resolve()
    seed, view = scenario['seed'], scenario['server_view_distance']
    ctx.client_evidence.update(probe_scope=name, headless=False, java_version='26.3', seed=seed,
                               java_client_profile='vanilla', inputs=inputs, server_binary_path=str(binary),
                               server_binary_sha256=inputs['server']['sha256'])
    properties = {
        'max-players': str(players), 'view-distance': str(view), 'simulation-distance': str(view),
        'white-list': 'false', 'generator-settings': json.dumps({
            'biome': 'minecraft:plains', 'features': False, 'lakes': False, 'structure_overrides': [],
            'layers': [{'height': 208, 'block': 'minecraft:stone'}],
        }),
    }
    gate = ProbeSteps(None, root, ctx.timeout_seconds or 600, name)
    gate.report.update(arms={}, inputs=inputs, screenshots=[])
    try:
        with gate:
            for case in cases:
                base = root if case is None else root / str(case)
                stock = VanillaMatrixServer(base / 'stock/server', seed=seed, jar=jar, java=java,
                                            use_mem_run=False, timeout=20, properties=properties.copy())
                plugins = base / 'solaris/plugins'
                plugins.mkdir(parents=True)
                server = ProtocolServer(binary=binary, run_dir=base / 'solaris/server', port=reserve_matrix_port(),
                                        vanilla_data=content, seed=seed, view_distance=view, plugins_dir=plugins,
                                        command_timeout_seconds=20)
                server.config_overrides = {'server': {'spawn_protection': 0}}
                ctx.client_evidence.update(world_dir=str(server.world_dir),
                                           java_group_receipt=str(base / 'solaris/java/group.json'))
                for side, instance in (('stock', stock), ('solaris', server)):
                    key = side if case is None else f'{side}_{case}'
                    report = gate.report['arms'][key] = {'console': []}
                    arm(ctx, gate, scenario, content, base, side, instance, report, case)
    except Exception as error:
        ctx.failure_scenario = {'scenario': gate.report, 'error': str(error)}
        raise
    return {'scenario': gate.report, 'screenshots': [], 'seed': seed, 'client_evidence': ctx.client_evidence}
