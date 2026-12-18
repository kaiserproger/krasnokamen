"""Real 26.3 Survival pickup of a naturally fired skeleton projectile."""
from __future__ import annotations

import json
import math
import os
from pathlib import Path

from .. import runtime
from ..battle_crash import fields
from ..crash_wal import read_published
from ..transit_crash import last_checkpoint
from ..java_clients import client_group
from ..java_matrix_client import JavaMatrixClient
from ..profiles import ProfileContext, _server_binary
from .gameplay import require_tools
from .java_airborne_fall_rise import _identity
from .java_matrix import PORT_RANGE
from .battle_recovery import nbt_uuid
from .probe_steps import ProbeSteps, item_count
from .protocol_lifecycle import ProtocolServer, reserve_matrix_port

SCENARIO = 'java-skeleton-drop'
PLAYER = 'JMatrix00'
TOOLS = {'minecraft_observe', 'minecraft_wait_for_state_change', 'minecraft_wait_for_loaded_block',
         'minecraft_read_block', 'minecraft_list_entities', 'minecraft_wait_ticks',
         'minecraft_disconnect', 'minecraft_connect', 'minecraft_wait_for_play'}


def _one_entity(reply):
    marker = ' has the following entity data: '
    rows = [fields(line.split(marker, 1)[1].strip()) for line in reply.splitlines() if marker in line]
    if len(rows) != 1:
        raise RuntimeError(f'expected one entity data row: {reply!r}')
    row = rows[0]
    return nbt_uuid(json.loads(row['UUID'].replace('[I;', '['))), row


def _java_player(state):
    return sorted((x['slot'], (x['item_id'], x['count'])) for x in state['inventory'] if x['count'])


def _pickup_wal(proof, checkpoint, player_id, projectile_id, arrow_item):
    crash = Path(proof['crash_snapshot_dir'])
    if last_checkpoint(crash / 'server.log') != checkpoint:
        raise RuntimeError('a later checkpoint would hide whether the pickup survived WAL recovery')
    wal = read_published(crash / 'world/journal', checkpoint)
    matches = []
    for frame in wal['frames']:
        if frame['hi'] <= checkpoint:
            continue
        removed = {row['tick'] for entry in frame['entries'] if (row := entry.get('RemoveEntity'))
                   and row['id'] == projectile_id}
        for entry in frame['entries']:
            player = entry.get('Player')
            if not player or player['uuid'] != player_id or player['tick'] not in removed:
                continue
            arrows = [(slot, stack['count']) for slot, stack in enumerate(player['inventory'])
                      if stack['item_id'] == arrow_item and stack['count']]
            matches.append({'file': frame['file'], 'sha256': frame['sha256'], 'tick': player['tick'],
                            'arrows': arrows, 'dimension': player['dimension']})
    return matches


def run(ctx: ProfileContext, fixture: dict) -> dict:
    if ctx.client != 'java' or not ctx.windowed or os.environ.get('KRASNOKAMEN_JAVA_VERSION') != '26.3':
        raise ValueError('requires windowed Java 26.3')
    binary = _server_binary(ctx)
    content = Path(os.environ.get('KRASNOKAMEN_SERVER_VANILLA_DATA_DIR', runtime.REPO_ROOT / 'data/vanilla')).resolve()
    if json.loads((content / 'version.json').read_bytes())['id'] != '26.3':
        raise ValueError('requires 26.3 content')
    root = (ctx.artifact_dir / SCENARIO).resolve()
    plugins = root / 'plugins'
    plugins.mkdir(parents=True)
    java_root = root / 'java'
    identity = _identity(binary, content)
    items = json.loads((content / 'reports/registries.json').read_bytes())['minecraft:item']['entries']
    arrow_item = items['minecraft:arrow']['protocol_id']
    ctx.client_evidence.update(probe_scope=SCENARIO, inputs=identity, seed=fixture['seed'],
                               java_group_receipt=str(java_root / 'group.json'), java_client_profile='vanilla',
                               server_binary_path=str(binary), server_binary_sha256=identity['server']['sha256'],
                               java_version='26.3', headless=False, world_dir=str(root / 'server/world'))
    steps = ProbeSteps(None, root, ctx.timeout_seconds or 600, SCENARIO)
    steps.report['scope'] = 'Server-specific skeleton-shot arrow pickup, not vanilla parity; private new world.'
    try:
        with steps, ProtocolServer(binary=binary, run_dir=root / 'server', vanilla_data=content,
                port=reserve_matrix_port(port_range=PORT_RANGE), port_range=PORT_RANGE, seed=fixture['seed'],
                plugins_dir=plugins, view_distance=4, command_timeout_seconds=25) as server:
            ctx.logs.extend(map(str, (server.log_path, java_root / 'client-00/client.log', java_root / 'weston.log')))
            server.start(timeout=steps.remaining(limit=75))
            with client_group(java_root, 1, f'127.0.0.1:{server.port}', client_profile='vanilla',
                              timeout_seconds=steps.remaining(limit=90)) as (client,):
                steps.client = client
                require_tools(client.list_tools(), TOOLS, SCENARIO)
                java = JavaMatrixClient(PLAYER, client, f'127.0.0.1:{server.port}', root, timeout_seconds=20)

                def command(text):
                    steps.report['fixture_commands'].append(text)
                    return server.command(text)

                def inventory():
                    state = steps.observe()
                    return state, _java_player(state)

                def entities():
                    view = steps.call('minecraft_list_entities', {'radius': 32, 'limit': 128})
                    if view['truncated'] or view['visible_count'] != len(view['entities']):
                        raise RuntimeError('incomplete Java entity census')
                    return view['entities']

                for text in ('difficulty normal', 'gamerule minecraft:spawn_mobs false', 'time set midnight',
                             'gamerule minecraft:advance_time false', f'gamemode spectator {PLAYER}',
                             f'teleport {PLAYER} 8.5 144 8.5'):
                    command(text)
                steps.call('minecraft_wait_for_loaded_block', {'x': 8, 'y': 143, 'z': 8, 'timeout_seconds': steps.remaining()})
                for text in ('fill 1 143 1 15 143 15 minecraft:stone',
                             'fill 1 144 1 15 150 15 minecraft:air',
                             'fill 2 144 14 14 149 14 minecraft:stone',
                             f'clear {PLAYER}', f'gamemode survival {PLAYER}',
                             f'effect give {PLAYER} minecraft:resistance 1000 4 true'):
                    command(text)
                for slot in range(36):
                    name = f'hotbar.{slot}' if slot < 9 else f'inventory.{slot - 9}'
                    command(f'item replace entity {PLAYER} {name} with minecraft:cobblestone 64')
                steps.wait(lambda s: s['player']['game_mode'] == 'survival' and s['player']['on_ground']
                           and len([x for x in s['inventory'] if x['count']]) == 36, 'survival_inventory_full')
                state, full = inventory()
                steps.check('full_inventory_has_no_arrows', len(full) == 36 and
                            all(stack == ('minecraft:cobblestone', 64) for _, stack in full) and
                            item_count(state, 'minecraft:arrow') == 0)
                steps.check('no_existing_arrows', not any(e['entity_type'] == 'minecraft:arrow' for e in entities()))
                command('summon minecraft:skeleton 8.5 144 3.5')
                steps.wait(lambda _: any(e['entity_type'] == 'minecraft:skeleton' for e in entities()),
                           'ordinary_skeleton_visible', timeout_seconds=20)
                skels = [e for e in entities() if e['entity_type'] == 'minecraft:skeleton']
                steps.check('one_skeleton', len(skels) == 1)
                steps.report['skeleton'] = skels[0]
                found = {}

                def embedded(_state):
                    for arrow in (e for e in entities() if e['entity_type'] == 'minecraft:arrow'):
                        reply = server.query(f"data get entity {arrow['entity_uuid']}")
                        # A flying arrow can hit the player and disappear between
                        # the client census and the authoritative console query.
                        if reply.strip() == 'No entity was found':
                            continue
                        uid, row = _one_entity(reply)
                        if row.get('inGround', row.get('in_ground')) in ('1b', '1', 'true'):
                            found.update(client=arrow, uuid=uid, server=row)
                            return True
                    return False

                steps.wait(embedded, 'skeleton_fired_arrow_embedded_in_block', timeout_seconds=90)
                steps.report['embedded_arrow'] = found
                arrow = found['client']
                steps.check('arrow_identity_matches', found['uuid'] == arrow['entity_uuid'])
                owner = nbt_uuid(json.loads(found['server']['Owner'].replace('[I;', '[')))
                steps.check('shot_by_observed_skeleton', owner == skels[0]['entity_uuid'])
                command('kill @e[type=minecraft:skeleton]')
                floor_x, floor_y, floor_z = math.floor(arrow['x']), math.floor(arrow['y']) - 1, math.floor(arrow['z'])
                command(f'setblock {floor_x} {floor_y} {floor_z} minecraft:stone')
                steps.wait(lambda _: steps.call('minecraft_read_block',
                           {'x': floor_x, 'y': floor_y, 'z': floor_z})['block_id'] == 'minecraft:stone',
                           'arrow_pickup_platform_observed')
                # The projectile is in the z=14 wall. Keep the player's
                # bounding box on its near side while overlapping the arrow.
                target_z = min(arrow['z'], 13.65)
                command(f"teleport {PLAYER} {arrow['x']} {floor_y + 1} {target_z}")
                steps.wait(lambda s: math.dist([s['player'][k] for k in 'xyz'],
                           [arrow['x'], floor_y + 1, target_z]) < .2 and s['player']['on_ground'],
                           'player_at_embedded_arrow', timeout_seconds=20)
                steps.call('minecraft_wait_ticks', {'ticks': 40})
                state, still_full = inventory()
                steps.report['full_near_arrow'] = {'inventory': still_full, 'entities': entities()}
                steps.check('full_inventory_keeps_same_arrow', still_full == full and
                            any(e['entity_uuid'] == found['uuid'] for e in steps.report['full_near_arrow']['entities']))
                player_id = state['player']['entity_uuid']
                server.save_all()
                checkpoint = last_checkpoint(server.log_path)
                steps.report['before_pickup_checkpoint'] = checkpoint
                command(f'item replace entity {PLAYER} hotbar.0 with minecraft:air')
                steps.wait(lambda s: item_count(s, 'minecraft:arrow') == 1, 'one_arrow_arrives_in_java_inventory', timeout_seconds=30)
                state, after = inventory()
                steps.wait(lambda _: not any(e['entity_uuid'] == found['uuid'] for e in entities()),
                           'same_projectile_removed_from_java', timeout_seconds=10)
                remaining = entities()
                steps.report['after_pickup'] = {'inventory': after, 'entities': remaining}
                steps.check('exactly_one_ordinary_arrow_and_no_other_changes', after ==
                            [(slot, ('minecraft:arrow', 1) if slot == 0 else stack) for slot, stack in full])
                steps.check('same_projectile_uuid_disappeared', not any(e['entity_uuid'] == found['uuid'] for e in remaining))
                world_stat = server.world_dir.stat()
                published = server.wait_for_player_publication(player_id, 'minecraft:overworld',
                    after_tick=checkpoint, removed_id=arrow['entity_id'])
                crash = steps.report['crash'] = server.kill9_restart(timeout=steps.remaining(limit=90))
                matches = _pickup_wal(crash, checkpoint, player_id, arrow['entity_id'], arrow_item)
                steps.report['pickup_wal'] = matches
                steps.check('one_arrow_and_projectile_removal_in_same_published_tick',
                            len(matches) == 1 and matches[0]['arrows'] == [(0, 1)] and
                            matches[0]['file'] == published['batch'] and matches[0]['tick'] > checkpoint and
                            matches[0]['dimension'] == 'minecraft:overworld')
                steps.wait(lambda s: s['in_play'] is False, 'disconnected_by_crash', outside_play=True)
                java.reconnect()
                java.wait_for_chunk((8, 144, 8))
                state, recovered = inventory()
                steps.report['after_wal'] = {'inventory': recovered, 'entities': entities()}
                steps.check('one_arrow_after_wal_only', state['player']['entity_uuid'] == player_id and
                            recovered == after and not any(e['entity_uuid'] == found['uuid']
                                                        for e in steps.report['after_wal']['entities']))
                java.disconnect()
                steps.report['restart'] = server.clean_restart()
                steps.check('restart_keeps_same_world', os.path.samestat(world_stat, server.world_dir.stat()))
                java.reconnect()
                java.wait_for_chunk((8, 144, 8))
                state, reopened = inventory()
                steps.report['after_restart'] = {'inventory': reopened, 'entities': entities()}
                steps.check('arrow_custody_survives_clean_restart', state['player']['entity_uuid'] == player_id and
                            reopened == after and
                            not any(e['entity_uuid'] == found['uuid'] for e in steps.report['after_restart']['entities']))
    except Exception as error:
        ctx.failure_scenario = {'scenario': steps.report, 'error': str(error)}
        raise
    return {'scenario': steps.report, 'screenshots': [], 'seed': fixture['seed'],
            'client_evidence': ctx.client_evidence}
