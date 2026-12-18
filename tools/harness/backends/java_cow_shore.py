"""Real Java cow shoreline comparison against an isolated stock 26.3 server."""
from contextlib import ExitStack
import math

from ..java_clients import client_group
from .gameplay import require_tools
from .java_interaction_pair import compare
from .java_player_pair import NAMES, SIZES
from .probe_steps import ProbeSteps
from .scene_shot_client import capture_java, java_options

ACTOR, CAMERA = NAMES
TARGET = (175.5, 144.0, 169.5)
EYE = (168.5, 150.0, 158.5)
TOOLS = {'minecraft_observe', 'minecraft_wait_for_state_change', 'minecraft_wait_for_loaded_block',
         'minecraft_wait_ticks', 'minecraft_wait_for_visible_entity', 'minecraft_list_entities',
         'minecraft_wait_for_block_state', 'minecraft_wait_for_entity_removed', 'minecraft_scan_blocks',
         'minecraft_screenshot'}
CASES = ('dry', 'wrong_food', 'no_ai', 'direct', 'land_obstacle', 'pier')


def xyz(e):
    return (e['x'], e['y'], e['z'])


def _arm(ctx, gate, scenario, content, base, name, server, result, case_id):
    root = base / name
    java = root / 'java'
    result.update(cases={}, group=str(java / 'group.json'))
    ctx.logs.append(str(server.log_path))
    for i, size in enumerate(SIZES):
        game = java / f'client-{i:02d}/game'
        game.mkdir(parents=True)
        (game / 'options.txt').write_text(java_options(**scenario['client_settings'], screen_size=size, hide_chat=True))
        ctx.logs.append(str(game.parent / 'client.log'))
    with ExitStack() as stack:
        stack.enter_context(server)
        if name != 'stock':
            server.start(timeout=gate.remaining(limit=75))
            stack.callback(server.stop)
        def cmd(text):
            gate.remaining()
            reply = server.command(text)
            result['console'].append([text, reply])
            return reply
        for text in ('difficulty peaceful', 'gamerule minecraft:spawn_mobs false', 'time set noon',
                     'gamerule minecraft:advance_time false', 'weather clear',
                     'gamerule minecraft:fall_damage false', 'setworldspawn 168 144 165'):
            cmd(text)
        clients = stack.enter_context(client_group(java, 2, f'127.0.0.1:{server.port}', client_profile='vanilla',
                                                   timeout_seconds=gate.remaining(limit=90)))
        probes = []
        for i, client in enumerate(clients):
            require_tools(client.list_tools(), TOOLS, 'java-cow-shore')
            client.scene_window_size = SIZES[i]
            probes.append(stack.enter_context(ProbeSteps(client, root / NAMES[i], gate.remaining(limit=None), 'java-cow-shore')))
        actor, camera = probes
        cmd('gamemode spectator @a')
        cmd('tp @a 168.5 150 169.5 0 0')
        for client in (actor, camera):
            client.wait(lambda s: s['player']['game_mode'] == 'spectator' and abs(s['player']['y']-150)<.1,
                        'arena_chunk', timeout_seconds=15)
            client.call('minecraft_wait_for_loaded_block', {'x':168,'y':143,'z':169,'timeout_seconds':client.remaining(limit=15)})
        for text in ('fill 158 139 157 184 155 180 minecraft:air',
                     'fill 158 139 157 184 143 180 minecraft:stone',
                     f'tp {CAMERA} {EYE[0]} {EYE[1]} {EYE[2]} 0 20',
                     f'tp {ACTOR} {TARGET[0]} {TARGET[1]} {TARGET[2]} 90 0',
                     f'gamemode survival {ACTOR}', f'clear {ACTOR}'):
            cmd(text)
        actor.wait(lambda s: s['player']['game_mode']=='survival' and s['player']['on_ground'] and
                   math.dist(xyz(s['player']), TARGET)<.1, 'dry_actor', timeout_seconds=15)
        camera.wait(lambda s: s['player']['game_mode']=='spectator' and math.dist(xyz(s['player']), EYE)<.1,
                    'camera', timeout_seconds=15)
        for case_name in CASES:
            food = 'minecraft:carrot' if case_name == 'wrong_food' else 'minecraft:wheat'
            case = result['cases'][case_name] = {'samples': [], 'food': food}
            # x=168 cow, shore x=172, actor x=175; water depth four.
            cmd('fill 162 140 164 171 143 174 minecraft:' + ('stone' if case_name in ('dry', 'pier') else 'water'))
            if case_name == 'pier':
                cmd('fill 166 140 167 171 143 171 minecraft:water')
            cmd('fill 171 144 169 171 146 169 minecraft:' + ('stone' if case_name == 'pier' else 'air'))
            if case_name == 'pier':
                cmd('fill 171 140 169 171 143 169 minecraft:stone')
            cmd('setblock 173 144 169 minecraft:' + ('stone' if case_name == 'land_obstacle' else 'air'))
            camera.call('minecraft_wait_for_block_state', {'x':171,'y':143,'z':169,
                'block_id':'minecraft:stone' if case_name in ('pier','dry') else 'minecraft:water',
                'timeout_seconds':camera.remaining(limit=15)})
            scan = camera.call('minecraft_scan_blocks', {'min_x':168,'max_x':175,'min_y':139,'max_y':146,
                                                         'min_z':167,'max_z':171})
            case['terrain'] = scan
            cells = {(b['x'],b['y'],b['z']): b['block_id'] for b in scan['blocks']}
            expected = {(168,139,169):'stone', (168,140,169):'stone' if case_name == 'dry' else 'water',
                        (168,143,169):'stone' if case_name == 'dry' else 'water', (172,143,169):'stone',
                        (171,140,169):'stone' if case_name in ('pier','dry') else 'water',
                        (171,143,169):'stone' if case_name in ('pier','dry') else 'water',
                        (171,144,169):'stone' if case_name == 'pier' else 'air',
                        (171,146,169):'stone' if case_name == 'pier' else 'air',
                        (171,143,168):'stone' if case_name == 'dry' else 'water',
                        (171,143,170):'stone' if case_name == 'dry' else 'water',
                        (173,144,169):'stone' if case_name == 'land_obstacle' else 'air'}
            if case_name == 'pier':
                expected.update({(171, y, 169): 'stone' for y in range(140, 147)})
            else:
                expected.update({(x, 145, 169): 'air' for x in range(168, 176)})
                if case_name != 'land_obstacle':
                    # The adult's eyes start above the water; verify the whole
                    # corridor up to the standing player's eyes, not just the bank.
                    expected.update({(x, 144, 169): 'air' for x in range(168, 176)})
            for coord, block in expected.items():
                if cells.get(coord) != 'minecraft:'+block:
                    raise RuntimeError(f'{case_name}: unexpected terrain {coord}: {cells.get(coord)} expected {block}')
            cmd(f'item replace entity {ACTOR} hotbar.0 with {food}')
            actor.wait(lambda s: s['selected_item']['item_id']==food and s['selected_item']['count']==1 and
                       math.dist(xyz(s['player']),TARGET)<.1 and s['player']['on_ground'],
                       case_name+'_held', timeout_seconds=15)
            spawn_y = 144 if case_name == 'dry' else 140 if case_name == 'pier' else 143
            nbt = '{PersistenceRequired:1b,NoAI:1b}' if case_name == 'no_ai' else '{PersistenceRequired:1b}'
            cmd(f'summon minecraft:cow 168.5 {spawn_y} 169.5 {nbt}')
            cow = camera.call('minecraft_wait_for_visible_entity', {'entity_type':'minecraft:cow','radius':32,
                                                                      'timeout_seconds':camera.remaining(limit=15)})
            uid = cow['entity_uuid']
            case['identity'] = {k:cow[k] for k in ('entity_type','entity_uuid','entity_id')}
            for i in range(31):
                entities = camera.call('minecraft_list_entities', {'radius':40,'limit':128})
                cows = [e for e in entities['entities'] if e.get('entity_uuid')==uid]
                if entities['truncated'] or len(cows)!=1:
                    raise RuntimeError(f'{case_name}: cow missing or ambiguous')
                cow = cows[0]
                row = {'tick':entities.get('game_time'), 'position':xyz(cow), 'bounding_box':cow['bounding_box'],
                       'in_water':cow['in_water'], 'on_ground':cow['on_ground'], 'health':cow['health'],
                       'yaw':cow['yaw'], 'pitch':cow['pitch']}
                case['samples'].append(row)
                if i in (0,15,30):
                    row['screenshot'] = capture_java(camera, root, case_name+f'-{i:02}')
                if i != 30:
                    camera.call('minecraft_wait_ticks', {'ticks':10})
            case['end_actor'] = actor.observe()
            if (case['end_actor']['selected_item']['item_id'] != food or
                    math.dist(xyz(case['end_actor']['player']),TARGET) >= .1 or not case['end_actor']['player']['on_ground']):
                raise RuntimeError(f'{case_name}: actor did not retain cue')
            cmd('kill '+uid)
            camera.call('minecraft_wait_for_entity_removed', {**case['identity'], 'timeout_seconds':camera.remaining(limit=15)})
    errors = evaluate(result)
    result['errors'] = errors
    for case in CASES:
        gate.report['assertions'][name+'_'+case+'_shore_contract'] = not any(
            error.startswith(case+':') for error in errors)
    # A stock animal can take longer than the observation window to get
    # around the pier. Keep that failure, but collect the other arm too.
    gate.report['assertions'][name+'_cow_shore_contract'] = not errors
    if name == 'solaris':
        for side in ('stock', 'solaris'):
            gate.check(side+'_cow_shore_contract', not gate.report['arms'][side]['errors'])


def evaluate(result):
    errors = []
    for name in CASES:
        case = result['cases'][name]
        rows = case['samples']
        if len(rows) != 31 or any(type(r['tick']) is not int for r in rows) or rows[-1]['tick']-rows[0]['tick'] < 250:
            errors.append(name+': insufficient measured simulation time')
            continue
        start = rows[0]
        # The spawn packet can precede the first fluid-state update on the Java client.
        if (name != 'dry' and not any(r['in_water'] for r in rows[:3])) or start['bounding_box']['max_y']-start['bounding_box']['min_y'] < 1:
            errors.append(name+': subject not an adult with expected initial immersion')
        if name == 'pier' and start['position'][1] > 142:
            errors.append(name+': bottom spawn not observed before rising')
        dry = [r for r in rows if r['bounding_box']['min_x'] >= 172 and r['on_ground'] and not r['in_water']]
        case['arrived_dry'] = bool(dry)
        case['max_x'] = max(r['position'][0] for r in rows)
        case['max_y'] = max(r['position'][1] for r in rows)
        case['min_pitch'] = min(r['pitch'] for r in rows)
        case['max_pitch'] = max(r['pitch'] for r in rows)
        case['oriented_toward_actor'] = any(
            abs(math.remainder(r['yaw'] - math.degrees(math.atan2(
                -(TARGET[0]-r['position'][0]), TARGET[2]-r['position'][2])), 360)) <= 45 for r in rows)
        case['min_actor_distance'] = min(math.hypot(TARGET[0]-r['position'][0], TARGET[2]-r['position'][2]) for r in rows)
        if name == 'wrong_food' and any(abs(r['pitch']) > 45 for r in rows):
            errors.append(name+': idle animal looked vertically while floating')
        if name == 'no_ai' and any(abs(r['pitch']) > 1 or abs(r['position'][1] - 143) > .01 for r in rows):
            errors.append(name+': disabled AI pitched or travelled in still water')
        if name not in ('wrong_food', 'no_ai') and not dry:
            errors.append(name+': no full-body dry shore arrival')
        # Wrong-food animals can wander ashore; reaching the actor, not any bank, is the control.
        if name in ('wrong_food','no_ai') and case['min_actor_distance'] < 3.5:
            errors.append(name+': control approached the actor')
        if name not in ('wrong_food', 'no_ai'):
            if case['min_actor_distance'] >= 3.5:
                errors.append(name+': did not approach the player holding wheat')
            if not case['oriented_toward_actor']:
                errors.append(name+': never faced toward actor')
            if dry and not any(abs(r['pitch']) < 45 for r in dry):
                errors.append(name+': still staring vertically on shore')
    return errors


def run(ctx, scenario):
    return compare(ctx, scenario, _arm)
