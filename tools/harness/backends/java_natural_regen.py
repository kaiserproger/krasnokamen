"""Real Java natural-regeneration differential on isolated worlds."""
from contextlib import ExitStack
import json
import re

from ..java_clients import client_group
from .gameplay import require_tools
from .java_interaction_pair import compare
from .probe_steps import ProbeSteps
from .scene_shot_client import java_options

SCENARIO = 'java-natural-regen'
TOOLS = {'minecraft_observe', 'minecraft_wait_for_state_change', 'minecraft_wait_for_loaded_block', 'minecraft_read_block', 'minecraft_press_inputs', 'minecraft_wait_ticks'}


def _arm(ctx, gate, scenario, content, root, name, server, row, damage_amount):
    row['samples'] = []
    key = f'{name}_{damage_amount}'
    ctx.logs.append(str(server.log_path))
    game = root / name / 'java/client-00/game'
    game.mkdir(parents=True)
    (game / 'options.txt').write_text(java_options(fov=70, gui_scale=2, render_distance=4, screen_size=(960, 540), hide_chat=False))
    ctx.logs.append(str(game.parent / 'client.log'))
    def cmd(text):
        gate.report['fixture_commands'].append(text)
        reply = server.command(text)
        row['console'].append([text, reply])
        return reply
    def data(field):
        reply = cmd('data get entity JMatrix00 ' + field)
        match = re.search(r'JMatrix00 has the following entity data:\s*([-+\d.eE]+)[fFdDsSbBlL]?', reply)
        if not match:
            raise RuntimeError(f'authoritative {field} unavailable: {reply!r}')
        return float(match.group(1))
    def rule(value):
        cmd('gamerule minecraft:natural_health_regeneration ' + value)
        reply = cmd('gamerule minecraft:natural_health_regeneration')
        if not re.search(r'\b' + value + r'\b', reply, re.I):
            raise RuntimeError(f'gamerule query did not confirm {value}: {reply!r}')
    def sample(label, probe):
        tickreply = cmd('time query gametime')
        match = re.search(r'The (?:game )?time is (\d+)', tickreply)
        if not match:
            raise RuntimeError(f'game tick unavailable: {tickreply!r}')
        state = probe.observe()
        sample = {'label':label, 'game_tick':int(match.group(1)), 'Health':data('Health'),
                  'foodLevel':data('foodLevel'), 'foodSaturationLevel':data('foodSaturationLevel'),
                  'local_player':state['player'], 'screen':state.get('screen'), 'overlay':state.get('overlay')}
        row['samples'].append(sample)
        (root / name / 'progress.json').write_text(json.dumps(row, indent=2, default=str))
        return sample
    with ExitStack() as stack:
        stack.enter_context(server)
        if name == 'solaris':
            server.start(timeout=gate.remaining(limit=75))
        cmd('difficulty easy')
        difficulty = cmd('difficulty')
        if not re.search(r'\beasy\b', difficulty, re.I):
            raise RuntimeError(f'Easy not confirmed: {difficulty!r}')
        cmd('gamerule minecraft:spawn_mobs false')
        rule('false')
        cmd('setworldspawn 168 144 168')
        clients = stack.enter_context(client_group(root / name / 'java', 1, f'127.0.0.1:{server.port}',
                                                   client_profile='vanilla', timeout_seconds=gate.remaining(limit=90)))
        require_tools(clients[0].list_tools(), TOOLS, SCENARIO)
        probe = stack.enter_context(ProbeSteps(clients[0], root / name / 'actor', gate.remaining(limit=None), SCENARIO))
        cmd('gamemode spectator JMatrix00')
        cmd('tp JMatrix00 168.5 146 168.5 0 0')
        probe.wait(lambda s: s['player']['game_mode'] == 'spectator' and s['player']['y'] == 146, 'arrival', timeout_seconds=30)
        probe.call('minecraft_wait_for_loaded_block', {'x':168,'y':143,'z':168,'timeout_seconds':30})
        for text in ('fill 160 143 160 175 143 175 minecraft:stone', 'fill 160 144 160 175 150 175 minecraft:air'):
            reply = cmd(text)
            if 'position is not loaded' in reply.lower() or 'unknown' in reply.lower():
                raise RuntimeError(f'fixture refused: {text}: {reply}')
        for y, block in ((143,'minecraft:stone'), (144,'minecraft:air'), (145,'minecraft:air')):
            actual = probe.call('minecraft_read_block', {'x':168,'y':y,'z':168})
            if actual['block_id'] != block or not actual['fluid']['empty']:
                raise RuntimeError(f'bad dry arena: {actual}')
        cmd('tp JMatrix00 168.5 144 168.5 0 0')
        cmd('gamemode survival JMatrix00')
        cmd('effect clear JMatrix00')
        probe.wait(lambda s: s['player']['game_mode'] == 'survival' and s['player']['on_ground'] and not s['player']['in_water'] and not s['overlay']['open'] and not s['screen']['open'], 'ready', timeout_seconds=30)
        ready = sample('ready_before_protection_wait', probe)
        probe.call('minecraft_wait_ticks', {'ticks':80})
        initial = sample('initial', probe)
        if initial['game_tick'] - ready['game_tick'] < 60:
            raise RuntimeError('less than 60 server game ticks elapsed after Survival admission')
        if initial['Health'] != 20 or initial['foodLevel'] != 20 or initial['foodSaturationLevel'] != 5:
            raise RuntimeError(f'initial survival fixture not full and saturated: {initial}')
        damage = cmd(f'tp JMatrix00 168.5 {147 + damage_amount} 168.5 0 0')
        probe.wait(lambda s: s['player']['on_ground'] and s['player']['y'] == 144
                   and s['player']['health'] == 20 - damage_amount, 'landed_after_fall', timeout_seconds=30)
        before = sample('damaged_regen_disabled', probe)
        if before['Health'] != 20 - damage_amount or before['foodLevel'] != 20 or before['foodSaturationLevel'] != 5:
            raise RuntimeError(f'damage fixture refused or wrong: {damage!r}; {before}')
        probe.call('minecraft_wait_ticks', {'ticks':100})
        off = sample('disabled_after_100_client_ticks', probe)
        rule('true')
        gate.check(key + '_disabled', off['game_tick'] - before['game_tick'] >= 80 and
                   off['Health'] == off['local_player']['health'] == 20 - damage_amount)
        sample('reenabled', probe)
        probe.wait(lambda s: s['player']['health'] == 20, 'healed_on_client', timeout_seconds=25)
        healed = sample('healed', probe)
        gate.check(key + '_healed', healed['Health'] == healed['local_player']['health'] == 20)
        probe.call('minecraft_press_inputs', {'keys': ['sneak'], 'ticks': 2})
        crouch = sample('after_physical_sneak', probe)
        probe.call('minecraft_wait_ticks', {'ticks': 40})
        final = sample('after_sneak_plus_40', probe)
        gate.check(key + '_posture_window', final['game_tick'] - crouch['game_tick'] >= 40)
        gate.check(key + '_no_health_rollback_after_pose',
                   all(point['Health'] == point['local_player']['health'] == 20 for point in (crouch, final)))
        row['final_food'] = [final['foodLevel'], final['foodSaturationLevel']]
        if name == 'solaris':
            gate.check(key + '_food_matches_stock',
                       row['final_food'] == gate.report['arms'][f'stock_{damage_amount}']['final_food'])


def run(ctx, scenario):
    return compare(ctx, scenario, _arm, cases=scenario['damage'], players=1)
