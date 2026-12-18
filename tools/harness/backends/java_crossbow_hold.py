"""Crossbow hold differential: real inputs, inventory custody and peer metadata."""
from contextlib import ExitStack
from concurrent.futures import ThreadPoolExecutor
import json
import time
import threading

from ..java_clients import client_group
from ..protocol_entities import _Cursor, _skip_metadata_value
from .gameplay import require_tools
from .java_interaction_pair import compare
from .java_player_pair import NAMES, SIZES
from .light_wire import LightWireProxy
from .probe_steps import ProbeSteps, item_count
from .scene_shot_client import java_options

SCENARIO = 'java-crossbow-hold'
TOOLS = {'minecraft_observe', 'minecraft_wait_for_state_change', 'minecraft_wait_for_loaded_block',
         'minecraft_press_inputs', 'minecraft_set_hotbar_slot', 'minecraft_wait_ticks'}

class Trace:
    def __init__(self, content):
        play = json.loads((content / 'reports/packets.json').read_bytes())['play']
        self.meta = play['clientbound']['minecraft:set_entity_data']['protocol_id']
        self.login = play['clientbound']['minecraft:login']['protocol_id']
        self.tick = play['serverbound']['minecraft:client_tick_end']['protocol_id']
        self.use = play['serverbound']['minecraft:use_item']['protocol_id']
        self.action = play['serverbound']['minecraft:player_action']['protocol_id']
        self.actor = None
        self.events = []
        self.active = False
        self.actor_tick = 0
        self.mid_hold = threading.Event()

    def send(self, wire, phase, ident, raw):
        if phase != 'play' or not self.active or getattr(wire, 'player', None) != self.actor:
            return
        if ident == self.tick:
            self.actor_tick += 1
            if self.actor_tick == 70:
                self.mid_hold.set()
        elif ident in (self.use, self.action):
            self.events.append(dict(kind='use' if ident == self.use else 'action', tick=self.actor_tick,
                                    time_ns=time.monotonic_ns(), payload=raw.hex()))

    def receive(self, wire, phase, ident, raw):
        if phase != 'play':
            return
        cur = _Cursor(raw)
        if ident == self.login:
            wire.player = cur.i32()
        elif ident == self.meta and self.active and getattr(wire, 'player', None) != self.actor:
            if cur.varint() != self.actor:
                return
            while (index := cur.u8()) != 255:
                serializer = cur.varint()
                if index == 8 and serializer == 0:
                    self.events.append(dict(kind='flags', value=cur.u8(), tick=self.actor_tick,
                                            time_ns=time.monotonic_ns()))
                else:
                    _skip_metadata_value(cur, serializer)
            cur.end()


def _arm(ctx, gate, scenario, content, base, name, server, report, case):
    root = base / name
    java = root / 'java'
    report['samples'] = {}
    trace = Trace(content)
    ctx.logs.append(str(server.log_path))
    for i, size in enumerate(SIZES):
        game = java / f'client-{i:02d}/game'
        game.mkdir(parents=True)
        (game / 'options.txt').write_text(java_options(fov=70, gui_scale=2, render_distance=4,
                                                        screen_size=size, hide_chat=False))
        ctx.logs.append(str(game.parent / 'client.log'))
    def command(text):
        reply = server.command(text)
        gate.report['fixture_commands'].append(text)
        report['console'].append([text, reply])
        return reply
    with ExitStack() as stack:
        stack.enter_context(server)
        if name == 'solaris':
            server.start(timeout=gate.remaining(limit=75))
        for text in ('difficulty peaceful', 'gamerule minecraft:spawn_mobs false', 'setworldspawn 168 144 168'):
            command(text)
        proxy = LightWireProxy(server.port, root, trace.receive, trace.send, decode_light=False)
        stack.callback(proxy.close)
        clients = stack.enter_context(client_group(java, 2, proxy.address, client_profile='vanilla',
                                                   timeout_seconds=gate.remaining(limit=90)))
        probes = []
        for i, client in enumerate(clients):
            require_tools(client.list_tools(), TOOLS, SCENARIO)
            probes.append(stack.enter_context(ProbeSteps(client, root / NAMES[i], gate.remaining(limit=None), SCENARIO)))
        actor, peer = probes
        command('gamemode spectator @a')
        command('tp @a 168.5 146 168.5 0 0')
        for probe in probes:
            probe.wait(lambda s: s['player']['game_mode'] == 'spectator' and s['player']['y'] == 146,
                       'chunk_arrival', timeout_seconds=30)
            probe.call('minecraft_wait_for_loaded_block', {'x':168,'y':143,'z':168,'timeout_seconds':30})
        for row in scenario['steps']:
            command(row['cmd'])
        actor.call('minecraft_set_hotbar_slot', {'slot':0})
        a = actor.wait(lambda s: s['player']['game_mode'] == 'survival' and s['player']['on_ground']
                       and s['selected_item']['item_id'] == 'minecraft:crossbow'
                       and item_count(s, 'minecraft:arrow') == 3 and not s['overlay']['open']
                       and not s['screen']['open'], 'survival_inventory_ready', timeout_seconds=30)
        b = peer.wait(lambda s: s['player']['game_mode'] == 'spectator' and not s['overlay']['open'],
                      'observer_ready', timeout_seconds=30)
        trace.actor = a['player']['entity_id']
        with proxy.lock:
            if {getattr(w, 'player', None) for w in proxy.connections if w.played} != {trace.actor, b['player']['entity_id']}:
                raise RuntimeError('wire login identities unavailable')
        def sample(label):
            reply = command('data get entity JMatrix00 Inventory')
            if 'has the following entity data:' not in reply:
                raise RuntimeError(f'authoritative inventory unavailable: {reply!r}')
            local = actor.observe()
            report['samples'][label] = {'server_inventory_raw': reply,
                                         'client_inventory': local['inventory'], 'client_selected': local['selected_item']}
            return reply, local
        before, local_before = sample('before')
        gate.check(name + '_initial_three_arrows', item_count(local_before, 'minecraft:arrow') == 3 and
                   ('minecraft:arrow' in before and 'count: 3' in before))
        with proxy.lock:
            trace.active = True
            trace.actor_tick = 0
        with ThreadPoolExecutor(max_workers=1) as pool:
            hold = pool.submit(actor.call, 'minecraft_press_inputs', {'keys':['use'], 'ticks':scenario['hold_ticks']})
            if not trace.mid_hold.wait(15):
                raise RuntimeError('actor did not reach tick 70 during held input')
            report['samples']['during_hold'] = {'server_inventory_raw': command('data get entity JMatrix00 Inventory')}
            hold.result(timeout=20)
        with proxy.lock:
            hold_end = trace.actor_tick
            trace.events.append(dict(kind='press_call_return', tick=hold_end, time_ns=time.monotonic_ns()))
        actor.call('minecraft_wait_ticks', {'ticks':6})
        held, local_held = sample('after_hold_release')
        actor.call('minecraft_press_inputs', {'keys':['use'], 'ticks':2})
        actor.call('minecraft_wait_ticks', {'ticks':6})
        fired, local_fired = sample('after_new_press')
        with proxy.lock:
            trace.active = False
            report['wire'] = list(trace.events)
        report['hold_end_actor_ticks'] = hold_end
        events = report['wire']
        uses = [e for e in events if e['kind'] == 'use']
        release = next((e for e in events if e['kind'] == 'action' and e['payload'].startswith('06')), None)
        gate.check(name + '_release_after_held_use', bool(release and len(uses) == 2
                   and release['tick'] - uses[0]['tick'] >= scenario['hold_ticks']
                   and release['time_ns'] < uses[1]['time_ns']))
        active = next((e for e in events if e['kind'] == 'flags' and e['value'] & 1), None)
        gate.check(name + '_observer_active_seen', bool(active and
                   uses[0]['time_ns'] < active['time_ns'] < release['time_ns']))
        clear = next((e for e in events if e['kind'] == 'flags' and not e['value'] & 1
                      and e['time_ns'] > active['time_ns']), None)
        report['during_hold'] = {'active': active, 'release': release, 'first_clear': clear}
        gate.check(name + '_first_clear_after_release', bool(clear and
                   release['time_ns'] < clear['time_ns'] < uses[1]['time_ns']))
        during = report['samples']['during_hold']['server_inventory_raw']
        gate.check(name + '_during_hold_loaded_with_two_arrows', 'minecraft:arrow' in during and
                   'count: 2' in during and 'charged_projectiles' in during)
        gate.check(name + '_hold_consumes_one', item_count(local_held, 'minecraft:arrow') == 2 and
                   'minecraft:arrow' in held and 'count: 2' in held and 'charged_projectiles' in held)
        gate.check(name + '_new_press_fires_without_extra_ammo', item_count(local_fired, 'minecraft:arrow') == 2 and
                   'minecraft:arrow' in fired and 'count: 2' in fired and 'charged_projectiles' not in fired and
                   local_fired['selected_item']['damage'] > local_held['selected_item']['damage'])
        if proxy.errors:
            raise RuntimeError(f'wire errors: {proxy.errors}')


def run(ctx, scenario):
    return compare(ctx, scenario, _arm)
