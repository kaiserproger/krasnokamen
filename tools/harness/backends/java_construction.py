"""Non-operator construction menus in stock Java. Only the private console sets up the world."""
from __future__ import annotations

from collections import Counter
from contextlib import ExitStack
import json
import os
from pathlib import Path
import re
import time

from PIL import Image, ImageChops

from tools import blueprints
from .. import java_clients, runtime
from ..profiles import ProfileContext, _server_binary
from . import java_p5, settlement_map_qa as menu
from .gameplay import require_tools
from .java_airborne_fall_rise import _identity
from .java_matrix import PORT_RANGE
from .light_wire import LightWireProxy, Reader
from .native_promotion_wire import read_nbt
from .native_settlement_storage import lore, plain, since
from .probe_steps import ProbeSteps
from .protocol_lifecycle import ProtocolServer, reserve_matrix_port
from .scene_shot_client import capture_java, check_java_language, java_options
from .village_autonomy_qa import PROJECTS_STATUS_SLOT, _read_storage_container

ACTION = 'krasnokamen:settlement/'
TOOLS = {'minecraft_' + name for name in ('observe', 'send_chat', 'wait_for_state_change', 'wait_for_loaded_block',
         'wait_for_block_state', 'scan_blocks', 'read_item_components', 'screenshot', 'wait_ticks')}


def require(ok, message):
    if not ok:
        raise RuntimeError(message)


def bill(blueprint):
    path = runtime.REPO_ROOT / f'crates/mc-core/assets/blueprints/{blueprint}.json'
    result = Counter()
    for _, state in next(blueprints.diffs(blueprints.load(path)[1])):
        item, count = blueprints.item_of(*state)
        if item:
            result['minecraft:' + item] += count
    return dict(sorted(result.items()))


def slots(state, low=0, high=54):
    return [r for r in state['container']['slots'] if low <= r['slot'] < high and r['count']]


def _matches(mask, ink, top):
    """All exact non-shadow glyph rectangles in the tooltip band, in frame coordinates."""
    width, height = ink.size
    row = ink.tobytes()[:width]
    pixels = mask.tobytes()
    boxes = []
    for y in range(mask.height - height + 1):
        line = pixels[y * mask.width:(y + 1) * mask.width]
        x = line.find(row)
        while x >= 0:
            if not ImageChops.difference(ink, mask.crop((x, y, x + width, y + height))).getbbox():
                boxes.append([x, top + y, x + width, top + y + height])
            x = line.find(row, x + 1)
    return boxes


def separate_rows(matches):
    return (len(matches) >= 3 and all(len(boxes) == 1 for boxes in matches)
            and all(a[0][3] < b[0][1] for a, b in zip(matches, matches[1:])))


class Wire:
    """Observe real clicks and responses before forwarding; keep only menu traffic."""
    def __init__(self, stack, root, server, content):
        ids = json.loads((content / 'reports/packets.json').read_bytes())['play']
        metadata = ids['clientbound']['minecraft:set_entity_data']['protocol_id']
        self.worker_observer = None
        self.events = []
        log = stack.enter_context((root / 'menu.jsonl').open('x', buffering=1))

        def listener(side, names):
            codes = {ids[side]['minecraft:' + name]['protocol_id']: name for name in names}

            def observe(_connection, phase, code, payload):
                if phase != 'play':
                    return
                if code == metadata and side == 'clientbound' and self.worker_observer is not None:
                    self.worker_observer(payload)
                if code in codes:
                    event = {'name': codes[code], 'unix_ns': time.time_ns()}
                    if event['name'] == 'container_set_content':
                        packet = Reader(payload)
                        event.update(container=packet.varint(), revision=packet.varint())
                    else:
                        event['payload'] = payload.hex()
                    self.events.append(event)
                    print(json.dumps(event), file=log)
            return observe

        self.proxy = LightWireProxy(server.port, root,
            listener('clientbound', ['show_dialog', 'container_set_content']),
            listener('serverbound', ['container_click', 'custom_click_action']), decode_light=False)
        stack.callback(self.proxy.close)

    def mark(self):
        with self.proxy.lock:
            return len(self.events)

    def event(self, start, name, **fields):
        with self.proxy.lock:
            require(not self.proxy.errors, str(self.proxy.errors))
            found = [event for event in self.events[start:] if event['name'] == name
                     and all(event[key] == value for key, value in fields.items())]
        require(len(found) == 1, f'expected one {name} after {start}: got {len(found)}')
        return found[0]

    def packet(self, start, name):
        return Reader(bytes.fromhex(self.event(start, name)['payload']))

    def clicked(self, start, container, slot):
        packet = self.packet(start, 'container_click')
        window = packet.varint()
        packet.varint()  # revision
        require(window == container and int.from_bytes(packet.take(2), 'big') == slot,
                f'Java did not click slot {slot} in window {container}')

    def action(self, start, expected):
        packet = self.packet(start, 'custom_click_action')
        require(packet.take(packet.varint()).decode() == ACTION + expected, f'expected action {expected}')

    def dialog(self, start):
        packet = self.packet(start, 'show_dialog')
        require(packet.varint() == 0, 'expected an inline dialog')
        return read_nbt(packet)


class Owner:
    def __init__(self, stack, steps, root, server, wire, player, lang, settings):
        self.p, self.report, self.root = steps, steps.report, root
        self.server, self.wire, self.player = server, wire, player
        self.ru = lang == 'ru_ru'
        self.title = 'Строительство' if self.ru else 'Construction'
        self.status = 'Статус' if self.ru else 'Status'
        self.back = 'Назад' if self.ru else 'Back'
        self.gui = menu.Gui(steps, root, 'java', settings['gui_scale'], tuple(settings['screen_size']))
        stack.callback(self.gui.close)
        self.log = stack.enter_context((root / 'console.jsonl').open('x', buffering=1))
        self.inks = {}

    def console(self, command):
        self.report['fixture_commands'].append(command)
        answer = self.server.command(command)
        print(json.dumps({'command': command, 'answer': answer}, ensure_ascii=False), file=self.log)
        require(not re.search(r'position is not loaded|Command failed|Unknown command|Incorrect argument|<--\[HERE\]',
                              answer, re.I), f'{command}: {answer}')

    def send(self, command):
        self.report.setdefault('player_commands', []).append(command)
        self.p.call('minecraft_send_chat', {'command': True, 'message': command})

    def wait(self, label, predicate, outside=False):
        return self.p.wait(predicate, label, outside_play=outside, timeout_seconds=15)

    def expect_reply(self, label, command, reply):
        marker = 'ClockFence' + label
        self.console('say ' + marker)
        self.wait(marker, lambda s: any(marker in line for line in s['recent_chat']))
        self.send(command)
        state = self.wait(label, lambda s: any(line.startswith(reply) for line in since(s['recent_chat'], marker)))
        self.report.setdefault('replies', {})[label] = since(state['recent_chat'], marker)

    def shot(self, label):
        self.p.call('minecraft_wait_ticks', {'ticks': 3})  # allow rendering, never used as an acknowledgement
        return capture_java(self.p, self.root, label)

    def position(self, label, x, z):
        self.console(f'tp {self.player} {x + .5} 144 {z + .5} 0 0')
        self.wait(label, lambda s: not s['screen']['open'] and not s['overlay']['open']
                  and (p := s['player'])['game_mode'] == 'survival' and p['on_ground']
                  and (p['x'], p['y'], p['z']) == (x + .5, 144, z + .5))

    def found(self, name, x, radius):
        self.console(f'gamemode spectator {self.player}')
        self.console(f'tp {self.player} {x + .5} 144 166.5 0 0')
        for cx in range((x - radius) // 16, (x + radius) // 16 + 1):
            for cz in range((166 - radius) // 16, (166 + radius) // 16 + 1):
                self.p.call('minecraft_wait_for_loaded_block', {'x': cx * 16, 'y': 143, 'z': cz * 16,
                                                               'timeout_seconds': 20})
        for y0, y1, block in [(142, 142, 'dirt'), (143, 143, 'grass_block'), (144, 155, 'air')]:
            self.console(f'fill {x-radius} {y0} {166-radius} {x+radius} {y1} {166+radius} minecraft:{block}')
        self.p.call('minecraft_wait_for_block_state', {'x': x, 'y': 143, 'z': 166,
                                                      'block_id': 'minecraft:grass_block', 'timeout_seconds': 20})
        self.console(f'gamemode survival {self.player}')
        self.position(name + '_survival', x, 166)
        self.send(f'settlement create {name} {radius}')
        self.wait(name + '_founded', lambda s: any('Founded ' + name in line for line in s['recent_chat']))
        scan = self.p.call('minecraft_scan_blocks', {'min_x': x-4, 'max_x': x+4, 'min_y': 143, 'max_y': 145,
                                                     'min_z': 162, 'max_z': 170, 'max_blocks': 243})
        chests = [(r['x'], r['y'], r['z']) for r in scan['blocks'] if r['block_id'] == 'minecraft:chest']
        require(len(chests) == 1, f'{name}: expected one starter chest, got {chests}')
        self.chest = chests[0]
        self.report.setdefault('villages', {})[name] = {'anchor': [x, 144, 166], 'radius': radius, 'chest': self.chest}
        self.stock(name + '_empty', {})

    def stock(self, label, expected):
        actual = _read_storage_container(self.server._process, self.server.log_path, self.chest, 10)
        self.report.setdefault('stock', {})[label] = actual
        self.p.check(label + '_stock', actual == expected)

    def replace(self, slot, item, amount):
        self.console(f'item replace block {" ".join(map(str, self.chest))} container.{slot} with {item} {amount}')

    def catalogue(self, label):
        self.send('settlement menu projects')
        return self.wait(label + '_catalogue', lambda s: menu._is_menu(s, self.title)
                         and any(r.get('name') == self.status for r in slots(s, PROJECTS_STATUS_SLOT, PROJECTS_STATUS_SLOT + 1)))

    def page(self, label):
        return self.wait(label, lambda s: menu._is_menu(s, self.title)
                         and any(r['item_id'] == 'minecraft:clock' and r.get('name') != self.status for r in slots(s)))

    def components(self, state, row):
        observation = self.p.call('minecraft_read_item_components', {'source': 'container', 'slot': row['slot']})
        require(observation['item_id'] == row['item_id']
                and observation['container_id'] == state['container']['container_id'], 'item changed during observation')
        return observation['components']

    def clock_page(self, stage, *, reread=False):
        label = stage + '_reread' if reread else stage
        first = self.catalogue(label)
        start = self.wire.mark()
        self.gui.slot(PROJECTS_STATUS_SLOT)
        s = self.page(label + '_page')
        self.wire.clicked(start, first['container']['container_id'], PROJECTS_STATUS_SLOT)
        pending, active = stage in ('shortage', 'funded'), stage == 'active'
        orders, projects = slots(s, 18, 26), slots(s, 0, 8)
        require(len(orders) == int(pending) and len(projects) == int(active), f'{stage}: wrong House fixture')
        if pending:
            prefix = 'В очереди #1: Дом ур. 1 · ' if self.ru else 'Pending #1: House L1 · '
            missing = 'не хватает материалов' if self.ru else 'not enough: minecraft:white_bed x1'
            waiting = 'ожидание места для стройки' if self.ru else 'waiting for a site'
            materials = [r['item_id'] for r in slots(s, 27, 45)]
            require(orders[0]['item_id'] == 'minecraft:book' and orders[0]['name'] == prefix + (
                missing if stage == 'shortage' else waiting) and materials == (
                    ['minecraft:white_bed'] if stage == 'shortage' else []), f'{stage}: {orders} {materials}')
        if active:
            require(projects[0]['name'].startswith('Дом L1 · ' if self.ru else 'House L1 · '), str(projects))
        self.report.setdefault('pages', {})[label] = slots(s)
        return s

    def hover(self, stage, state):
        active, pending = stage == 'active', stage in ('shortage', 'funded')
        clock, = [r for r in slots(state) if r['item_id'] == 'minecraft:clock']
        gui = self.gui
        x, y = menu._slot_point(gui.size, gui.scale, 6, clock['slot'])
        gui.input.move(x, y)
        frame = self.shot(stage + '-clock')
        data = self.components(state, clock)
        title = ('Активные стройки' if self.ru else 'Active projects') + f': {int(active)}/8'
        first = ('Дом L1' if self.ru else 'House L1') if pending else ('нет' if self.ru else 'none')
        lines = [('Заказы в очереди' if self.ru else 'Pending orders') + f': {int(pending)}/8',
                 ('Первый заказ' if self.ru else 'Head') + ': ' + first]
        if stage == 'empty':
            lines.append('Нет активной стройки и заказа в очереди' if self.ru else 'No active project; no queued order')
        top = y - 18 * gui.scale
        with Image.open(frame) as image:
            band = image.crop((0, top, image.width, y + 36 * gui.scale))
            mask = band.convert('L').point(lambda value: 255 if value > 110 else 0)
        boxes = {}
        for phrase in [title, *lines]:
            if phrase not in self.inks:
                ink = menu._label_bitmap(phrase, gui.jar)
                self.inks[phrase] = menu.nearest_scale(ink, gui.scale * ink.width, gui.scale * ink.height)
            boxes[phrase] = _matches(mask, self.inks[phrase], top)
        self.report.setdefault('tooltips', {})[stage] = {'frame': frame, 'components': data, 'boxes': boxes}
        return (clock['name'] == plain(data['minecraft:custom_name']) == title and lore(data) == lines
                and separate_rows(list(boxes.values())))

    def read_dialog(self, key, stage, order, start, review, *, click=None, action=None):
        cancel = 'Отменить заказ в очереди #1'
        title = cancel if review else self.status
        s = self.wait(key, lambda v: not v['in_play'] or ('.screens.dialog.' in v['screen']['class']
                      and v['screen']['title'] == title), outside=True)
        if click is not None:
            self.wire.clicked(start, *click)
        else:
            self.wire.action(start, action)
        dialog = self.wire.dialog(start)
        entry = self.report.setdefault('dialogs', {})[key] = {
            'dialog': dialog, 'screen': s['screen'], 'in_play': s['in_play'], 'disconnect_reason': s.get('disconnect_reason')}
        if not s['in_play']:
            entry['frame'] = capture_java(self.p, self.root, key + '-disconnect')
            reason = s.get('disconnect_reason') or ''
            require('DecoderException' in reason and 'minecraft:show_dialog' in reason,
                    f'unrelated disconnect: {reason}')
        self.p.check(key + '_stays_in_play', s['in_play'])
        entry['frame'] = self.shot(key)
        buttons = {row['action']['id']: row for row in dialog['actions']}
        target = ACTION + ('project_cancel_pending' if review else 'project_cancel_review')
        identity = buttons[target]['action']['additions']
        original = self.report.setdefault('original_order', identity)
        self.p.check(key + '_same_order', identity == original and identity['pending_blueprint'] == 'house'
                     and identity['pending_level'] == '1' and identity['pending_seq'] and identity['pending_index'] == '1')
        body = [part['contents'] for part in dialog['body']]
        text = '\n'.join(map(plain, body))
        shortage = stage == 'shortage'
        labels = ['Белая кровать', 'Не хватает:'] if shortage else ['места']
        self.p.check(key + '_russian_details', dialog['title'] == title and buttons[target]['label'] == cancel
                     and buttons[ACTION + 'back']['label'] == self.back and order['name'] in text
                     and all(self.gui.text_visible(label, entry['frame']) for label in labels)
                     and ('Не хватает:' in text) == shortage and ('block.minecraft.white_bed' in json.dumps(body)) == shortage
                     and ('×1' in text) == shortage and all(plain(part).strip() for part in body)
                     and (not review or 'только этот заказ' in text))
        return buttons

    def pending(self, stage, state):
        order, = slots(state, 18, 26)
        for kind in ('clock', 'via_status', 'book'):
            key = stage + '_' + kind
            slot = order['slot'] if kind == 'book' else next(r['slot'] for r in slots(state) if r['item_id'] == 'minecraft:clock')
            if kind == 'book':
                self.gui.input.move(*menu._slot_point(self.gui.size, self.gui.scale, 6, slot))
                self.shot(stage + '-order')
            start = self.wire.mark()
            self.gui.slot(slot)
            buttons = self.read_dialog(key, stage, order, start, kind == 'book',
                                       click=(state['container']['container_id'], slot))
            if kind == 'via_status':
                require(ACTION + 'project_cancel_pending' not in buttons, 'not a safe review button')
                start = self.wire.mark()
                self.gui.button('заказ в очереди')  # scrolling middle of the vanilla button
                self.read_dialog(key + '_review', stage, order, start, True, action='project_cancel_review')
                start = self.wire.mark()
                self.gui.button(self.back)
                self.read_dialog(key + '_parent', stage, order, start, False, action='back')
            start = self.wire.mark()
            self.gui.button(self.back)
            restored = self.page(key + '_back')
            self.wire.action(start, 'back')
            self.gui.input.move(40, 40)
            self.shot(key + '-back')
            self.p.check(key + '_preserved', slots(restored, 18, 26) == [order]
                         and restored['prediction_level_generation'] == state['prediction_level_generation']
                         and restored['player']['entity_uuid'] == state['player']['entity_uuid'])
            state = restored
        self.gui.escape()
        self.p.check(stage + '_fresh_order', slots(self.clock_page(stage, reread=True), 18, 26) == [order])

    def houses(self, tooltip):
        required = bill('house')
        require(required['minecraft:white_bed'] == 1, 'expected one House bed')
        results = []
        self.found('SmallPad', 168, 5)  # no legal House lot beyond the plaza
        stages = ['empty', 'shortage', 'funded', 'active'] if tooltip else ['shortage', 'funded']
        for stage in stages:
            if stage == 'active':
                self.found('LargePad', 216, 24)
            expected = required.copy() if stage != 'empty' else {}
            if stage == 'shortage':
                del expected['minecraft:white_bed']
            slot = 0
            for item, count in required.items():
                while count:
                    amount = min(64, count)
                    if item in expected and (stage != 'funded' or item == 'minecraft:white_bed'):
                        self.replace(slot, item, amount)
                    count -= amount
                    slot += 1
            self.stock(stage, expected)
            if stage in ('shortage', 'active'):
                self.expect_reply(stage + '_build', 'settlement build house', 'Queued house: not enough: minecraft:white_bed x1'
                                  if stage == 'shortage' else 'Started house construction.')
            state = self.clock_page(stage)
            if tooltip:
                results.append(self.hover(stage, state))
                if stage == 'active':
                    self.gui.input.move(*menu._slot_point(self.gui.size, self.gui.scale, 6, slots(state, 0, 8)[0]['slot']))
                    self.shot('active-project')
            else:
                self.pending(stage, state)
            self.gui.escape()
            if stage != 'active':
                self.stock(stage + '_after', expected)
        if tooltip:
            self.p.check('construction_clock_readable_on_separate_rows', all(results))


def run(ctx: ProfileContext, fixture: dict) -> dict:
    scenario = ctx.scenario_id
    materials = scenario == 'java-construction-materials'
    slopes = scenario == 'java-construction-slopes'
    lang = 'en_us' if materials or slopes or scenario.endswith('-en') else 'ru_ru'
    require(ctx.plugins_dir is None and os.environ.get('KRASNOKAMEN_SERVER_BINARY')
            and os.environ.get('KRASNOKAMEN_JAVA_VERSION') == '26.3', 'requires pinned Core and vanilla Java 26.3')
    binary = _server_binary(ctx)
    content = Path(os.environ.get('KRASNOKAMEN_SERVER_VANILLA_DATA_DIR', runtime.REPO_ROOT / 'data/vanilla')).resolve()
    require(json.loads((content / 'version.json').read_bytes())['id'] == '26.3', 'requires 26.3 server data')
    root = (ctx.artifact_dir / scenario).resolve()
    java = root / 'java'
    game = java / 'client-00/game'
    game.mkdir(parents=True)
    settings = fixture['client_settings']
    (game / 'options.txt').write_text(java_options(settings['render_distance'], 70, gui_scale=settings['gui_scale'],
                                                   language=lang, screen_size=tuple(settings['screen_size'])))
    plugins = root / 'plugins'
    plugins.mkdir()
    inputs = _identity(binary, content)
    ctx.client_evidence.update(probe_scope=scenario, server_binary_path=str(binary), inputs=inputs,
                               server_binary_sha256=inputs['server']['sha256'], headless=False, java_version='26.3',
                               java_client_profile='vanilla', java_group_receipt=str(java / 'group.json'), locale=lang,
                               seed=fixture['seed'], world_dir=str(root / 'server/world'))
    steps = ProbeSteps(None, root / 'probe', ctx.timeout_seconds or 240, scenario)
    report = steps.report
    try:
        with steps, ExitStack() as stack:
            server = stack.enter_context(ProtocolServer(binary=binary, run_dir=root / 'server', vanilla_data=content,
                port=reserve_matrix_port(port_range=PORT_RANGE), port_range=PORT_RANGE, seed=fixture['seed'],
                plugins_dir=plugins, view_distance=4, command_timeout_seconds=25))
            server.config_overrides = {'server': {'spawn_protection': 0}}
            logfile = game.parent / 'client.log'
            ctx.logs.extend(map(str, (server.log_path, logfile, java / 'weston.log')))
            server.start(timeout=steps.remaining(limit=75))
            stack.callback(server.stop)
            wire = Wire(stack, root, server, content)
            for command in ('difficulty peaceful', 'gamerule minecraft:spawn_mobs false', 'weather clear',
                            'time set 3000', 'setworldspawn 168 144 166'):
                report['fixture_commands'].append(command)
                server.command(command)
            client, = stack.enter_context(java_clients.client_group(java, 1, wire.proxy.address,
                                         client_profile='vanilla', timeout_seconds=steps.remaining(limit=90)))
            steps.client = client
            extra = {'minecraft_list_entities'} if materials else set()
            if slopes:
                from . import java_construction_slopes
                extra = java_construction_slopes.TOOLS
            require_tools(client.list_tools(), TOOLS | extra, scenario)
            group = json.loads((java / 'group.json').read_bytes())
            display = group['display']
            check_java_language(logfile, lang)
            logs = logfile.read_text().splitlines()
            gpu = next((line for line in logs if 'Using graphics device:' in line), '')
            audio = next((line for line in logs if 'OpenAL initialized' in line), '')
            report.update(display=display, backend=group['display_backend'], graphics=gpu, audio=audio, locale=lang)
            require(group['display_backend'] == 'weston' and re.fullmatch(r':\d+', display) and int(display[1:]) > 1
                    and gpu and not re.search('llvmpipe|softpipe|swrast', gpu, re.I) and 'No Output' in audio,
                    f'private Weston, GPU or null audio missing: {display} {gpu} {audio}')
            client.p4_window = report['focus'] = java_p5.acquire_window(display, steps.remaining(limit=8))
            owner = Owner(stack, steps, root, server, wire, fixture['username'], lang, settings)
            if slopes:
                java_construction_slopes.exercise(owner)
            elif materials:
                from .java_construction_materials import exercise
                exercise(owner)
            else:
                owner.houses(tooltip='-tooltip-' in scenario)
            admitted = [line for line in server.log_path.read_text().splitlines()
                        if 'login admitted' in line and f'name={owner.player} ' in line]
            report['admissions'] = admitted
            steps.check('one_unbroken_play', steps.observe()['in_play'] and len(admitted) == 1
                        and 'release="26.3"' in admitted[0] and wire.proxy.query(lambda _: sum(c.played for c in wire.proxy.connections)) == 1)
            require(not wire.proxy.errors, str(wire.proxy.errors))
    except Exception as error:
        ctx.failure_scenario = {'scenario': steps.report, 'error': str(error)}
        raise
    return {'scenario': steps.report, 'screenshots': steps.report['screenshots'], 'seed': fixture['seed'],
            'client_evidence': ctx.client_evidence}
