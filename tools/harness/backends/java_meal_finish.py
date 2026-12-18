"""Java food completion: real inputs, server custody and actor/observer wire."""
from contextlib import ExitStack
import json
import re
import struct
import time

from .gameplay import require_tools
from .java_interaction_pair import compare
from .java_player_pair import NAMES, SIZES
from .light_wire import LightWireProxy
from .probe_steps import ProbeSteps
from .scene_shot_client import java_options
from ..java_clients import client_group
from ..protocol_entities import _Cursor, _skip_metadata_value

CASE_SPECS = (('apple-hold', 'apple', (82,), 2), ('kelp-hold', 'dried_kelp', (45,), 2),
              ('apple-repress', 'apple', (45, 45), 2), ('apple-cancel', 'apple', (5,), 0),
              ('full-apple-hold', 'apple', (82,), 0))
SCENARIO = 'java-meal-finish'
PROVING_ASSERTION = 'food_completion_event_exactly_once_per_consumption_only_to_actor'
ACTOR, PEER = NAMES
TOOLS = {'minecraft_observe', 'minecraft_wait_for_state_change', 'minecraft_wait_for_loaded_block',
         'minecraft_read_block', 'minecraft_list_entities', 'minecraft_set_hotbar_slot',
         'minecraft_wait_ticks', 'minecraft_press_inputs'}


def write_json(path, data):
    path.write_text(json.dumps(data, indent=2) + '\n')


def require(result, detail):
    if not result:
        raise RuntimeError(detail)


class Trace:
    def __init__(self, content):
        paths = content / 'reports'
        play = json.loads((paths / 'packets.json').read_bytes())['play']
        self.names = {direction: {packet['protocol_id']: name.removeprefix('minecraft:')
                                  for name, packet in packets.items()}
                      for direction, packets in play.items()}
        items = json.loads((paths / 'registries.json').read_bytes())['minecraft:item']['entries']
        self.items = {items[f'minecraft:{item}']['protocol_id']: item for _, item, _, _ in CASE_SPECS}
        self.actor = self.peer = None
        self.case = None
        self.actor_tick = 0
        self.events = []

    def note(self, kind, **fields):
        row = dict(case=self.case, kind=kind, actor_tick=self.actor_tick,
                   ns=time.monotonic_ns(), **fields)
        self.events.append(row)
        return row

    def send(self, wire, phase, ident, raw):
        if phase != 'play' or self.actor is None or getattr(wire, 'player', None) != self.actor:
            return
        kind = self.names['serverbound'][ident]
        if kind == 'client_tick_end':
            self.actor_tick += 1
            if self.case is not None:
                self.note(kind)
        elif self.case is not None and kind in ('use_item', 'use_item_on', 'player_action'):
            cur = _Cursor(raw)
            event = {'raw': raw.hex()}
            if kind == 'use_item':
                event.update(hand=cur.varint(), sequence=cur.varint())
            if kind == 'player_action':
                event.update(action=cur.varint())  # 6 = ReleaseUseItem
            self.note(kind, **event)

    def receive(self, wire, phase, ident, raw):
        if phase != 'play':
            return
        kind = self.names['clientbound'][ident]
        cur = _Cursor(raw)
        if kind == 'login':
            wire.player = cur.i32()
            return
        if self.case is None or self.actor is None:
            return
        player = getattr(wire, 'player', None)
        if player not in (self.actor, self.peer):
            return
        dst = 'actor' if player == self.actor else 'observer'
        if kind == 'set_entity_data' and cur.varint() == self.actor:
            while (index := cur.u8()) != 255:
                serializer = cur.varint()
                if index == 8 and serializer == 0:
                    self.note('living_flags', dst=dst, flags=cur.u8(), raw=raw.hex())
                else:
                    _skip_metadata_value(cur, serializer)
            cur.end()
        elif kind == 'entity_event' and cur.i32() == self.actor:
            self.note(kind, dst=dst, status=cur.u8(), raw=raw.hex())
            cur.end()
        elif dst == 'actor' and kind == 'set_health':
            self.note(kind, health=cur.f32(), food=cur.varint(), saturation=cur.f32(), raw=raw.hex())
            cur.end()
        elif dst == 'actor' and kind == 'set_time':
            self.note(kind, game_time=struct.unpack_from('>q', raw)[0], raw=raw.hex())
        elif dst == 'actor' and kind in ('container_set_slot', 'set_player_inventory'):
            if kind == 'container_set_slot':
                menu, _state, slot = cur.varint(), cur.varint(), cur.i16()
                if (menu, slot) != (0, 36):
                    return
            elif cur.varint() != 0:
                return
            count = cur.varint()
            item = self.items.get(cur.varint()) if count else None
            self.note(kind, slot=0, count=count, item=item, raw=raw.hex())


def stable_player(probe, x, z):
    def ready(state):
        p = state['player']
        return p['game_mode'] == 'survival' and (p['x'], p['y'], p['z']) == (x, 144, z) \
            and p['on_ground'] and not p['in_water'] and not p['under_water'] \
            and p['health'] > 0 and not state['overlay']['open'] and not state['screen']['open']
    return probe.wait(ready, 'grounded_dry_survival', timeout_seconds=30)


def custody(command, item):
    hunger = command(f'data get entity {ACTOR} foodLevel')
    stack = command(f'data get entity {ACTOR} Inventory[{{Slot:0b}}]')
    level = re.search(r'entity data:\s*(\d+)', hunger)
    count = re.search(r'\bcount:\s*(\d+)', stack)
    require(level and count and f'minecraft:{item}' in stack, f'cannot read food custody: {hunger!r}; {stack!r}')
    return {'hunger': int(level[1]), 'count': int(count[1]), 'raw': [hunger, stack]}


def _arm(ctx, gate, scenario, content, base, name, server, result, case_id):
    root = base / name
    root.mkdir(parents=True, exist_ok=True)
    java = root / 'java'
    trace = Trace(content)
    result.update({'server_log': str(server.log_path), 'console': [], 'cases': {},
                   'wire': str(root / 'meal-wire.json')})
    ctx.logs.extend([str(server.log_path), str(java / 'weston.log')])

    def command(text):
        reply = server.command(text)
        result['console'].append([text, reply])
        gate.report['fixture_commands'].append(text)
        return reply

    for index, size in enumerate(SIZES):
        game = java / f'client-{index:02d}/game'
        game.mkdir(parents=True)
        (game / 'options.txt').write_text(java_options(**scenario['client_settings'], screen_size=size,
                                                        hide_chat=scenario['java_hide_chat']))
        ctx.logs.append(str(game.parent / 'client.log'))
    try:
        with ExitStack() as stack:
            stack.enter_context(server)
            if name == 'solaris':
                server.start(timeout=gate.remaining(limit=90))
            for text in ('difficulty normal', 'gamerule minecraft:spawn_mobs false',
                         'gamerule minecraft:natural_health_regeneration false', 'setworldspawn 168 144 168'):
                reply = command(text)
                require('Unknown' not in reply and 'Incorrect argument' not in reply, reply)
            proxy = LightWireProxy(server.port, root, trace.receive, trace.send, decode_light=False)
            stack.callback(proxy.close)
            clients = stack.enter_context(client_group(java, 2, proxy.address, client_profile='vanilla',
                                                       timeout_seconds=gate.remaining(limit=90)))
            for client in clients:
                require_tools(client.list_tools(), TOOLS, SCENARIO)
            actor, peer = (stack.enter_context(ProbeSteps(client, root / name_, gate.remaining(limit=None), SCENARIO))
                           for name_, client in zip(NAMES, clients))
            command('gamemode spectator @a')
            for probe, player, z, yaw in ((actor, ACTOR, 168, -90), (peer, PEER, 170, 180)):
                command(f'tp {player} 168.5 144 {z}.5 {yaw} 0')
                probe.wait(lambda s: s['player']['game_mode'] == 'spectator'
                           and s['player']['z'] == z + 0.5 and s['player']['y'] == 144,
                           'arena_arrival', timeout_seconds=30)
                probe.call('minecraft_wait_for_loaded_block', dict(x=168, y=143, z=z, timeout_seconds=30))
            for block, first, last in (('stone', '162 143 162', '175 143 175'),
                                       ('air', '162 144 162', '175 150 175')):
                reply = command(f'fill {first} {last} minecraft:{block}')
                require('not loaded' not in reply, reply)
            result['geometry'] = {}
            for probe, player, z in ((actor, ACTOR, 168), (peer, PEER, 170)):
                for y, block in ((143, 'stone'), (144, 'air'), (145, 'air')):
                    probe.wait(lambda _s: probe.call('minecraft_read_block', dict(x=168, y=y, z=z))['block_id']
                               == f'minecraft:{block}', f'arena_{y}_{block}', timeout_seconds=30)
                result['geometry'][player] = {'support': [168, 143, z], 'blocks': ['stone', 'air', 'air']}
            command('gamemode survival @a')
            actor.call('minecraft_set_hotbar_slot', {'slot': 0})
            a = stable_player(actor, 168.5, 168.5)['player']
            b = stable_player(peer, 168.5, 170.5)['player']
            result['players'] = dict(zip(NAMES, [{k: p[k] for k in ('entity_id', 'entity_uuid', 'x', 'y', 'z',
                'game_mode', 'health', 'on_ground', 'in_water', 'under_water')} for p in (a, b)]))
            require(a['health'] == b['health'] == 20, f'expected full health on arena arrival: {result["players"]}')
            peer.wait(lambda _s: any(entity.get('entity_id') == a['entity_id'] and
                                      entity.get('entity_uuid') == a['entity_uuid'] for entity in
                                      peer.call('minecraft_list_entities', {'radius': 8, 'limit': 32})['entities']),
                      'observer_tracks_exact_actor', timeout_seconds=30)
            with proxy.lock:
                trace.actor, trace.peer = a['entity_id'], b['entity_id']
                require({getattr(w, 'player', None) for w in proxy.connections if w.played}
                        == {trace.actor, trace.peer}, 'proxy login IDs do not match the paired Java players')
            if sum(w.played for w in proxy.connections) != 2:
                raise RuntimeError('expected two Java streams')
            for label, item, native_holds, expected in CASE_SPECS:
                print(f'{name}: {label}', flush=True)
                case = result['cases'][label] = {'requested_holds': native_holds, 'inventory_expected': expected}
                command(f'item replace entity {ACTOR} hotbar.0 with minecraft:{item} 8')
                if label == 'full-apple-hold':
                    command(f'effect give {ACTOR} minecraft:saturation 1 20 true')
                    actor.call('minecraft_wait_ticks', {'ticks': 24})
                else:
                    command(f'effect give {ACTOR} minecraft:hunger 20 255 true')
                    actor.call('minecraft_wait_ticks', {'ticks': 110})
                    command(f'effect clear {ACTOR} minecraft:hunger')
                before = case['before'] = custody(command, item)
                state = stable_player(actor, 168.5, 168.5)
                case['actor_before'] = {k: state['player'][k] for k in ('health', 'food')}
                require(before['count'] == 8 and (before['hunger'] == 20 if label == 'full-apple-hold'
                                                 else before['hunger'] <= 11),
                        f'{name} {label} insufficient hunger fixture: {before}')
                actor.wait(lambda s: s['selected_item']['item_id'] == f'minecraft:{item}' and
                           s['selected_item']['count'] == 8 and s['player']['food'] == before['hunger'],
                           'fixture_visible', timeout_seconds=15)
                with proxy.lock:
                    trace.case = label
                for number, ticks in enumerate(native_holds, start=1):
                    with proxy.lock:
                        trace.note('press_request', number=number, requested_ticks=ticks)
                    case.setdefault('press_returns', []).append(actor.call('minecraft_press_inputs',
                                                                                {'keys': ['use'], 'ticks': ticks}))
                    with proxy.lock:
                        trace.note('press_return', number=number)
                    actor.call('minecraft_wait_ticks', {'ticks': 40 if label == 'apple-cancel' else 6})
                    with proxy.lock:
                        trace.note('release_settled', number=number)
                after = case['after'] = custody(command, item)
                local = actor.wait(lambda s: s['selected_item']['count'] == after['count'] and
                                   s['player']['food'] == after['hunger'],
                                   'client_custody_converges', timeout_seconds=15)
                case['actor_after'] = {k: local['player'][k] for k in ('health', 'food')}
                case['selected'] = local['selected_item']
                case['consumed'] = before['count'] - after['count']
                case['client_matches_server'] = (local['selected_item']['count'] == after['count'] and
                                                local['player']['food'] == after['hunger'])
                with proxy.lock:
                    trace.case = None
                require(not proxy.errors, f'proxy did not decode unmodified real wire: {proxy.errors}')
    finally:
        write_json(root / 'meal-wire.json', trace.events)
    errors = result['errors'] = evaluate(result['cases'], trace.events)
    gate.check(PROVING_ASSERTION if name == 'solaris' else 'stock_complete_meal_control', not errors)


def evaluate(cases, wire, specs=CASE_SPECS):
    """Evaluate packet ordering and custody without comparing client or server clocks."""
    errors = []
    for label, item, holds, expected in specs:
        case = cases.get(label)
        if not case:
            errors.append(f'{label}: missing case')
            continue
        rows = [row for row in wire if row['case'] == label]
        before, after = case['before'], case['after']
        food = 1 if item == 'dried_kelp' else 4
        if (before['count'] != 8 or after['count'] != 8 - expected or
                after['hunger'] != min(20, before['hunger'] + food * expected) or
                (before['hunger'] != 20 if label == 'full-apple-hold' else before['hunger'] > 11) or
                not case['client_matches_server']):
            errors.append(f'{label}: server/player custody or food mismatch')
        finishes = [r for r in rows if r['kind'] == 'entity_event' and r['status'] == 9]
        if len(finishes) != expected or any(r['dst'] != 'actor' for r in finishes):
            errors.append(f'{label}: event 9 expected {expected} actor-only, got '
                          f'{[(r["dst"], r["status"]) for r in finishes]}')
        slots = [r['count'] for r in rows if r['kind'] in ('container_set_slot', 'set_player_inventory')
                 and r['count'] < before['count']]
        if slots != list(range(7, 7 - expected, -1)):
            errors.append(f'{label}: inventory decrement wire {slots}')
        milestones = [r for r in rows if (r['kind'] == 'entity_event' and r['status'] == 9
                      and r['dst'] == 'actor') or (r['kind'] in ('container_set_slot', 'set_player_inventory')
                      and r['count'] < before['count'])]
        if [r['kind'] == 'entity_event' for r in milestones] != [True, False] * expected:
            errors.append(f'{label}: each actor completion must precede its own slot debit')
        previous_settle = -1
        for number, ticks in enumerate(holds, 1):
            requests = [i for i, r in enumerate(rows) if r['kind'] == 'press_request' and r['number'] == number
                        and r['requested_ticks'] == ticks]
            returns = [i for i, r in enumerate(rows) if r['kind'] == 'press_return' and r['number'] == number]
            settles = [i for i, r in enumerate(rows) if r['kind'] == 'release_settled' and r['number'] == number]
            if len(requests) != 1 or len(returns) != 1 or len(settles) != 1:
                errors.append(f'{label}/{number}: missing physical input boundaries')
                continue
            start, end, settled = requests[0], returns[0], settles[0]
            if not start < end < settled or (number > 1 and start <= previous_settle):
                errors.append(f'{label}/{number}: overlapping press/release')
            previous_settle = settled
            phase = rows[start:settled + 1]
            if not any(r['kind'] == 'use_item' for r in phase):
                errors.append(f'{label}/{number}: no real use packet')
            if label != 'full-apple-hold' and not any(
                    r['kind'] == 'player_action' and r['action'] == 6 for r in phase):
                errors.append(f'{label}/{number}: no actual release packet')
            phase_finishes = sum(r['kind'] == 'entity_event' and r['status'] == 9 and r['dst'] == 'actor'
                                 for r in phase)
            phase_decrements = sum(r['kind'] in ('container_set_slot', 'set_player_inventory')
                                   and r['count'] < 8 for r in phase)
            per_press = 1 if label == 'apple-repress' else expected
            if phase_finishes != per_press or phase_decrements != per_press:
                errors.append(f'{label}/{number}: event 9 and decrements '
                              f'{phase_finishes}/{phase_decrements}, expected {per_press} each')
    return errors


def run(ctx, scenario):
    return compare(ctx, scenario, _arm)
