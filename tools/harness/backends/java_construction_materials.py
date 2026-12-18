"""Storage L1: user-visible source changes and the server input phase during each click."""
from __future__ import annotations

import json
import threading
import urllib.request

from ..protocol_entities import _Cursor, _skip_metadata_value
from . import settlement_map_qa as menu
from .java_construction import ACTION, Owner, bill, lore, plain, require, slots
from .village_autonomy_qa import PROJECTS_STATUS_SLOT

PLANKS = 'minecraft:oak_planks'
LOG = 'minecraft:oak_log'
NO_CAMP = 'needs a lumber camp'
NO_WORKER = 'no lumberjack'
WORKING = 'awaiting production'
CHANGED = 'The target or queued order changed. Review the current state before confirming again.'


def _label(item):
    return item.removeprefix('minecraft:').replace('_', ' ').title()


def _shortages(required, stock, wood):
    """Expected Storage L1 cards. Source hints are examples, not a test of full affordability."""
    result = {}
    for item, total in required.items():
        count = total - stock.get(item, 0)
        if count <= 0:
            continue
        if item == 'minecraft:cobblestone':
            reason, source = 'needs a mine', None
        elif item == LOG:
            reason, source = wood, None
        elif item == PLANKS:
            reason = WORKING if stock.get(LOG) else wood
            source = None if reason == WORKING else LOG
        else:
            generic = item in ('minecraft:chest', 'minecraft:barrel')
            reason = WORKING if stock.get(PLANKS) or (stock.get(LOG) and not generic) else wood
            source = None if reason == WORKING else ('minecraft:acacia_log' if generic else LOG)
        result[item] = (count, reason, source)
    return result


def _detail_matches(body, item, expected):
    if item not in expected:
        return body == [CHANGED]
    count, reason, source = expected[item]
    if len(body) != (4 if source else 2) or not isinstance(body[0], dict):
        return False
    if (body[0].get('translate') != 'block.' + item.replace(':', '.')
            or plain(body[0]) != f' ×{count}' or body[1] != reason):
        return False
    return not source or (body[2] == 'Native production input, for example:' and isinstance(body[3], dict)
                          and body[3].get('translate') == 'block.' + source.replace(':', '.') and not plain(body[3]))


def _check_samples(initial, current):
    require(not current['overrun'] and not current['wait_timed_out'] and current['samples']
            and current['instance_started_unix_ns'] == initial['instance_started_unix_ns']
            and current['source_skipped_ticks_total'] == initial['source_skipped_ticks_total'],
            'load sample loss, timeout or server replacement')
    samples = current['samples']
    previous = initial['samples'][-1]
    for row in samples:
        require(row['tick'] == previous['tick'] + 1 and row['wall_start_unix_ns'] > previous['wall_start_unix_ns'],
                f'non-contiguous load samples at tick {row["tick"]}')
        previous = row
    return samples


def _window(samples, sent, reply):
    # The proxy timestamps a click before forwarding it and the matching response on receipt.
    # Keep overlapping ticks even if another input contributes. Never substitute RTT or GUI time.
    require(samples[0]['wall_start_unix_ns'] < sent < reply < samples[-1]['wall_start_unix_ns'],
            'click/response outside measured interval')
    ticks = [s for s in samples if s['wall_start_unix_ns'] <= reply
             and s['wall_start_unix_ns'] + 1000 * (s['wall_us'] + 1) > sent]
    require(ticks, 'no server tick in click/response interval')
    return {'ticks': [s['tick'] for s in ticks], 'input_us': [s['phase_us']['input_us'] for s in ticks]}


class InputWindows:
    def __init__(self, owner):
        self.owner = owner
        self.url = f'http://127.0.0.1:{owner.server.dashboard_port}/load-metrics'
        self.actions = owner.report['input_windows'] = {}
        self.initial = self.read()
        self.start = self.initial['samples'][-1]

    def read(self, after=None, minimum=1):
        query = '' if after is None else f'?after_tick={after}&wait=true&min_samples={minimum}'
        with urllib.request.urlopen(self.url + query, timeout=self.owner.p.remaining(limit=12)) as response:
            return json.load(response)

    def record(self, label, start, *, page=None, back=False):
        event = self.owner.wire.event
        sent = event(start, 'custom_click_action' if back else 'container_click')
        if page is None:
            answer = event(start, 'show_dialog')
        else:
            window = page['container']
            answer = event(start, 'container_set_content', container=window['container_id'],
                           revision=window['container_state_id'])
        self.actions[label] = {'request_ns': sent['unix_ns'], 'response_ns': answer['unix_ns']}

    def hold(self):
        wire = self.owner.wire
        start = wire.mark()
        before = self.read(self.start['tick'])
        # Exclude any tick already in progress when the page was observed.
        after = self.read(before['latest_tick'], 21)
        held = _check_samples(before, after)[1:21]
        self.owner.report['hold'] = {'ticks': [s['tick'] for s in held],
                                     'input_us': [s['phase_us']['input_us'] for s in held]}
        require(len(held) == 20, 'incomplete hold interval')
        self.owner.p.check('twenty_ticks_without_click_or_menu_republication', start == wire.mark())

    def finish(self):
        last = self.read(self.start['tick'])
        end = self.read(last['latest_tick'], 2)
        with (self.owner.root / 'input-samples.json').open('x') as stream:
            json.dump({'initial_tick': self.start, 'interval': last, 'tail': end}, stream)
        samples = [self.start, *_check_samples(self.initial, last), *_check_samples(last, end)]
        for action in self.actions.values():
            action.update(_window(samples, action['request_ns'], action['response_ns']))
        self.owner.report['measurement'] = ('Input phase wall microseconds of all ticks overlapping each request/reply. '
                                            'Not exclusive CPU, recipe calls, frame time or a throughput comparison.')


def _workshop(owner, x, kind):
    # An owner certifies from inside the real room, without privileged bounds or a job assignment.
    owner.console(f'fill {x-2} 143 164 {x+2} 147 168 minecraft:cobblestone outline')
    for y, half in [(144, 'lower'), (145, 'upper')]:
        owner.console(f'setblock {x} {y} 168 minecraft:oak_door[half={half},facing=south,hinge=left,open=false]')
    owner.console(f'setblock {x-1} 144 165 minecraft:crafting_table')
    owner.position(kind + '_inside', x, 166)
    owner.expect_reply(kind + '_certified', 'settlement building certify ' + kind, f'Certified {kind} #')


def _staff(owner, x, role, projection):
    def villagers():
        view = owner.p.call('minecraft_list_entities', {'radius': 32, 'limit': 64})
        return {r['entity_uuid']: r for r in view['entities'] if r['entity_type'] == 'minecraft:villager'}

    before = villagers()
    owner.console(f'summon minecraft:villager {x + .5} 144 165.5')
    owner.wait(role + '_present', lambda _: villagers().keys() - before.keys())
    current = villagers()
    uuid, = current.keys() - before.keys()
    entity = current[uuid]['entity_id']
    signal = threading.Event()
    observed = owner.report.setdefault('workers', {})[role] = {'uuid': uuid, 'entity_id': entity, 'metadata': []}

    def changed(payload):
        cur = _Cursor(payload)
        if cur.varint() != entity:
            return
        while (index := cur.u8()) != 255:
            serializer = cur.varint()
            if index == 19:
                require(serializer == 18, 'villager data serializer changed')
                data = [cur.varint(), cur.varint(), cur.varint()]
                observed['metadata'].append(data)
                if data[1] == projection:
                    signal.set()
                return
            _skip_metadata_value(cur, serializer)

    with owner.wire.proxy.lock:
        owner.wire.worker_observer = changed
    try:
        owner.expect_reply(role + '_bound', f'settlement bind Woodside {uuid}', f'Bound {uuid} to Woodside.')
        require(signal.wait(owner.p.remaining(limit=15)), f'{role} not assigned: {observed}')
    finally:
        with owner.wire.proxy.lock:
            owner.wire.worker_observer = None
    # The vanilla appearance alone cannot distinguish a builder from a mason, or a lumberjack from a fletcher.
    owner.send('settlement menu residents')
    page = owner.wait(role + '_census', lambda s: menu._is_menu(s, 'Residents / households') and slots(s, 9, 45))
    crew = [lore(owner.components(page, r)) for r in slots(page, 9, 45)]
    observed['census'] = crew
    owner.p.check(role + '_staffed', sorted(lines[0] for lines in crew) == sorted(owner.report['workers'])
                  and all(lines[1].startswith('Works at ') and 'Child' not in lines for lines in crew))
    owner.gui.escape()


class Materials:
    def __init__(self, owner):
        self.o = owner
        self.required = bill('storage')
        require(len(self.required) == 9 and self.required[PLANKS] == 26, 'changed Storage L1 fixture')
        self.windows = InputWindows(owner)
        self.cards = owner.report['cards'] = {}
        self.details = owner.report['materials'] = {}

    def page(self, label, stock, wood, *, refresh=False):
        o = self.o
        before = o.p.observe() if refresh else o.catalogue(label)
        menu_id = before['container']['container_id']
        slot = 11 if refresh else PROJECTS_STATUS_SLOT
        if refresh:
            require(not slots(before, slot, slot + 1), 'slot 11 is not empty')
        start = o.wire.mark()
        o.gui.slot(slot)
        page = o.wait(label + '_repainted', lambda s: menu._is_menu(s, o.title)
                      and s['container']['container_id'] == menu_id
                      and s['container']['container_state_id'] != before['container']['container_state_id']
                      and slots(s, 27, 45))
        o.wire.clicked(start, menu_id, slot)
        self.windows.record(label, start, page=page)
        self.check_cards(label, page, stock, wood)
        return page

    def check_cards(self, label, page, stock, wood):
        o = self.o
        queue = slots(page, 18, 26)
        o.p.check(label + '_one_pending_storage', not slots(page, 0, 8) and len(queue) == 1
                  and queue[0]['name'].startswith('Pending #1: Storage L1 · '))
        expected = _shortages(self.required, stock, wood)
        rows = slots(page, 27, 45)
        cards = self.cards[label] = [{'item': r['item_id'], 'name': r['name'], 'count': r['count'], 'slot': r['slot'],
                                      'lore': lore(o.components(page, r))} for r in rows]
        o.p.check(label + '_shortages', len(cards) == len(expected) and {r['item'] for r in cards} == expected.keys()
                  and all((r['name'], r['count'], r['lore']) == (f'{_label(r["item"])} ×{count}', count, [reason])
                          for r in cards for count, reason, _ in [expected[r['item']]]))

    def detail(self, label, page, item, stock, wood):
        o = self.o
        slot, = [r['slot'] for r in slots(page, 27, 45) if r['item_id'] == item]
        if item == PLANKS:
            require(slot == 28, f'expected plank slot 28, got {slot}')
        start = o.wire.mark()
        o.gui.slot(slot)
        o.wait(label + '_opened', lambda s: '.screens.dialog.' in s['screen']['class']
               and s['screen']['title'] == 'waiting for materials')
        o.wire.clicked(start, page['container']['container_id'], slot)
        self.windows.record(label, start)
        dialog = o.wire.dialog(start)
        body = [r['contents'] for r in dialog['body']]
        frame = o.shot(label)
        self.details[label] = {'frame': frame, 'item': item, 'body': body, 'slot': slot}
        expected = _shortages(self.required, stock, wood)
        o.p.check(label + '_quantity_and_source', _detail_matches(body, item, expected))
        if item in expected:
            count, reason, source = expected[item]
            visible = [f'{_label(item)} ×{count}', reason]
            if source:
                visible.append(_label(source))
        else:
            visible = ['The target or queued order changed.']
        o.p.check(label + '_rendered', all(o.gui.text_visible(line, frame) for line in visible))
        require(any(a['action']['id'] == ACTION + 'back' and a['label'] == 'Back' for a in dialog['actions']),
                'material dialog has no Back')
        start = o.wire.mark()
        o.gui.button(o.back)
        restored = o.page(label + '_returned')
        o.wire.action(start, 'back')
        self.windows.record(label + '_back', start, page=restored, back=True)
        self.check_cards(label + '_back', restored, stock, wood)
        return restored


def exercise(owner: Owner):
    owner.found('Woodside', 168, 24)
    _workshop(owner, 158, 'builder')
    _staff(owner, 158, 'Builder', 10)
    owner.stock('before_order', {})
    owner.expect_reply('queue_storage', 'settlement build storage', 'Queued storage: ')
    probe = Materials(owner)
    page = probe.page('status', {}, NO_CAMP)
    probe.windows.hold()
    page = probe.page('refresh', {}, NO_CAMP, refresh=True)
    for item in (PLANKS, *(item for item in probe.required if item != PLANKS)):
        page = probe.detail(item.split(':')[1], page, item, {}, NO_CAMP)
    owner.stock('after_navigation', {})
    # Change the same slot behind an open page; the next physical click must re-read the current chest.
    partial = {PLANKS: 3}
    for label, item, count in [('partial', PLANKS, 3), ('logs', LOG, 7), ('full', PLANKS, 26)]:
        owner.replace(0, item, count)
        owner.stock(label, {item: count})
        page = probe.detail(label, page, PLANKS, {item: count}, NO_CAMP)
        owner.stock(label + '_after', {item: count})
    owner.gui.escape()
    owner.replace(0, PLANKS, 3)
    _workshop(owner, 178, 'lumber_camp')
    owner.console('setblock 183 143 176 minecraft:dirt')
    owner.console('fill 183 144 176 183 149 176 minecraft:oak_log')
    owner.console('setblock 183 150 176 minecraft:oak_leaves[distance=1,persistent=false]')
    page = probe.page('camp', partial, NO_WORKER)
    probe.detail('vacant', page, PLANKS, partial, NO_WORKER)
    owner.gui.escape()
    _staff(owner, 178, 'Lumberjack', 7)
    owner.stock('staffed', partial)
    page = probe.page('staffed', partial, WORKING)
    probe.detail('production', page, PLANKS, partial, WORKING)
    owner.gui.escape()
    owner.stock('staffed_after', partial)
    probe.windows.finish()
