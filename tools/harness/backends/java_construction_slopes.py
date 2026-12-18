"""Two owner-founded terraces, observed through the ordinary Java construction session."""
from __future__ import annotations

from collections import Counter
import math
from uuid import UUID

from ..growth_accounting import live_carries
from . import perimeter_qa as perimeter
from .civ_row_signals import street_completion_audit
from .civilization_seed_qa import population
from .java_construction import Owner, lore, require, slots
from .java_item_trip import _census
from .mob_footsteps import _feet, _ticks
from .perimeter_qa import AIR, COBBLE, DOOR, LAYOUT_RING as R, PATH
from .village_autonomy_qa import PROJECTS_STATUS_SLOT, _listed_buildings, _read_storage_container

TOOLS = {'minecraft_' + tool for tool in ('list_entities', 'look', 'look_at_block', 'use_item_on', 'press_inputs')}
GROUND = 200
STONE, GRASS, DIRT = 'minecraft:stone', 'minecraft:grass_block', 'minecraft:dirt'
STAIRS, FENCE, TORCH = 'minecraft:cobblestone_stairs', 'minecraft:oak_fence', 'minecraft:torch'
PAID = (COBBLE, DOOR, STAIRS, FENCE, TORCH)
PITS = {(0, -R), (0, -R - 1)}
GATES = {(0, -R): 'north', (0, R): 'south', (-R, 0): 'west', (R, 0): 'east'}
DIRECTIONS = {'north': (0, -1), 'south': (0, 1), 'east': (1, 0), 'west': (-1, 0)}
# The only interruptions are a certified house with its setback and the two protected cells.
WALL = {(x, z): across for x, z, across in perimeter.ring_columns(0, 0, R)
        if not (z == -R and (7 <= x <= 13 or x in (16, 17)))}
WALL.update({(x, -R - 1): x for x in range(15, 19)})


def level(sign, x, z):
    rise = (abs(z) >= 11) + (abs(z) >= 19) + (abs(z) >= 23 and x >= 6)
    return GROUND + (sign if z < 0 else -sign) * rise


def _page(scan, lo, hi):
    rows = scan['blocks']
    size = math.prod(b - a + 1 for a, b in zip(lo, hi))
    result = {(r['x'], r['y'], r['z']): r for r in rows}
    require(not scan.get('truncated') and scan.get('next_offset') is None and len(rows) == len(result) == size
            and all(all(a <= v <= b for a, v, b in zip(lo, pos, hi)) and row.get('loaded') is not False
                    for pos, row in result.items()), f'incomplete Java slice {lo}..{hi}: {len(result)}/{size}')
    return result


def _scan(o, anchor, lo, hi):
    ax, az = anchor
    def absolute(pos):
        x, y, z = pos
        return x + ax, y, z + az
    low, high = absolute(lo), absolute(hi)
    bounds = {edge + '_' + axis: value for edge, pos in [('min', low), ('max', high)]
              for axis, value in zip('xyz', pos)}
    scan = o.p.call('minecraft_scan_blocks', bounds | {'max_blocks': math.prod(b-a+1 for a, b in zip(low, high))})
    return {(x-ax, y, z-az): row for (x, y, z), row in _page(scan, low, high).items()}


def _survey(o, anchor):
    # Narrow vertical slices through the four walls, approaches and lamp verges, not a town-sized cube.
    boxes = [(-R, z, R, z) for z in (-R, R)] + [(x, -R+1, x, R-1) for x in (-R, R)]
    boxes += [(3, -R-3, 18, -R+4), (-4, -4, 4, 4)]
    for d in range(-2, 3):
        boxes += [(d, -R-2, d, R+5), (-R-2, d, R+2, d)]
    world = {}
    for x, z, u, v in boxes:
        world.update(_scan(o, anchor, (x, GROUND-5, z), (u, GROUND+8, v)))
    return world


def _dry(world, pos, *allowed):
    row = world[pos]
    require(row['block_id'] in allowed and row['fluid']['empty'] is True,
            f'{pos}: expected dry {allowed}, got {row}')
    return row


def _water(world, x, y, z):
    _dry(world, (x, y-1, z), STONE)
    cell = world[x, y, z]
    fluid = cell['fluid']
    water = ('minecraft:water', 'minecraft:flowing_water')
    require(cell['block_id'] in water and fluid['empty'] is False and fluid['fluid_id'] in water
            and 0 < fluid['amount'] <= 8, f'{x, y, z}: missing water over the bed: {fluid}')
    _dry(world, (x, y+1, z), AIR)
    return fluid['amount']


def _door(world, x, base, z, facing):
    lower, upper = [_dry(world, (x, base+i, z), DOOR) for i in (1, 2)]
    a, b = lower['properties'], upper['properties']
    require(a['half'] == 'lower' and b == a | {'half': 'upper'} and a['facing'] == facing
            and a['hinge'] == 'left' and perimeter.door_property(lower) in ('true', 'false')
            and str(a['powered']).lower() == 'false', f'{x, base, z}: split or wrong door: {a} / {b}')
    return lower


def _house(world, sign):
    floor = level(sign, 10, -R)
    for x in range(7, 14):
        for z in range(-R-3, -R+4):
            inside = 8 <= x <= 12 and -R-2 <= z <= -R+2
            _dry(world, (x, floor-1, z), STONE)
            for h in range(5):
                at = x, floor+h, z
                if not inside:
                    if h:
                        _dry(world, at, AIR)
                    continue
                if (x, z) == (10, -R+2) and h in (1, 2):
                    continue
                if h == 1 and z == -R-1 and x in (9, 10):
                    bed = _dry(world, at, 'minecraft:red_bed')['properties']
                    require(bed['facing'] == 'east' and bed['part'] == ('foot' if x == 9 else 'head'),
                            f'{at}: broken bed pair')
                    continue
                shell = h in (0, 4) or x in (8, 12) or z in (-R-2, -R+2)
                _dry(world, at, STONE if shell else AIR)
    _door(world, 10, floor, -R+2, 'south')
    _dry(world, (10, floor, -R+3), PATH)
    _dry(world, (16, floor, -R), GRASS, DIRT)
    _dry(world, (16, floor+1, -R), 'minecraft:poppy')
    for x in (16, 17):
        for h in range(2, 5):
            _dry(world, (x, floor+h, -R), AIR)
    return _water(world, 17, floor, -R)


def _fort(world, sign, built):
    for x, z in WALL.keys() | PITS:
        base = level(sign, x, z)
        low = base - 2 if (x, z) in PITS else base
        for y in range(GROUND-5, low):
            _dry(world, (x, y, z), STONE)
        if low < base:
            _dry(world, (x, low, z), STONE)
            for y in range(low+1, base+1):
                _dry(world, (x, y, z), COBBLE if built else AIR)
        else:
            _dry(world, (x, base, z), GRASS, DIRT)
        if (x, z) not in WALL:
            continue
        column = perimeter.wanted(WALL[x, z])
        # Three shared courses on each actual edge, including the two returns of the bend.
        for neighbour in ((x-1, z), (x+1, z), (x, z-1), (x, z+1)):
            if neighbour in WALL and level(sign, *neighbour) > base and len(column) == 3:
                column.append(COBBLE)
        for h, block in enumerate([*column, AIR], 1):
            _dry(world, (x, base+h, z), block if built else AIR)
        if built and (x, z) in GATES:
            _door(world, x, base, z, GATES[x, z])


def _well(world, built):
    found = []
    for x, z in perimeter.wells(0, 0):
        standing = world[x, GROUND, z]['fluid']['empty'] is False
        for dx in (-1, 0, 1):
            for dz in (-1, 0, 1):
                u, v = x+dx, z+dz
                if standing and not (dx or dz):
                    found.append((x, z, _water(world, x, GROUND, z)))
                    continue
                _dry(world, (u, GROUND-1, v), STONE)
                _dry(world, (u, GROUND, v), GRASS, DIRT)
                _dry(world, (u, GROUND+1, v), COBBLE if standing else AIR)
    require(len(found) == int(built), f'expected {int(built)} complete wells: {found}')
    return found


def _walkway(world, sign, built):
    # All three lanes up to each gate. The founding chest occupies one plaza cell, not an approach.
    road = {(i, d) for i in (-1, 0, 1) for d in range(1-R, R)}
    road |= {(z, x) for x, z in road}
    road.remove((1, 0))
    exits = {(x*k//R, z*k//R) for x, z in GATES for k in (R+1, R+2)}
    for x, z in road | exits | {(i, -R+3) for i in range(1, 11)}:
        base = level(sign, x, z)
        if not built and (x, z) in PITS:
            continue
        _dry(world, (x, base-1, z), COBBLE if (x, z) in PITS else STONE)
        if built and x == 0 and (x, z) in road and max(level(sign, x, z-1), level(sign, x, z+1)) > base:
            _dry(world, (x, base+1, z), STAIRS)
        if built and world[x, base+1, z]['block_id'] == STAIRS:
            _dry(world, (x, base, z), GRASS, DIRT, PATH)
            base += 1
            stair = _dry(world, (x, base, z), STAIRS)['properties']
            dx, dz = DIRECTIONS[stair['facing']]
            require(stair['half'] == 'bottom' and level(sign, x+dx, z+dz) == base,
                    f'{x, base, z}: stair does not climb the terrace: {stair}')
        elif (x, z) in road and built:
            _dry(world, (x, base, z), PATH)
        elif not built and (x, z) != (10, -R+3):
            _dry(world, (x, base, z), GRASS)
        else:
            _dry(world, (x, base, z), GRASS, DIRT, PATH, COBBLE)
        for h in (1, 2):
            weed = not built and (x, h, z) == (0, 1, 0)
            _dry(world, (x, base+h, z), 'minecraft:short_grass' if weed else AIR)
    _dry(world, (1, GROUND+1, 0), 'minecraft:chest')
    bank = level(sign, 0, R)
    _dry(world, (0, bank, R+5), GRASS, DIRT)
    _dry(world, (0, bank+1, R+5), AIR)
    _dry(world, (0, bank+2, R+5), AIR)
    return [_water(world, 0, bank, z) for z in (R+3, R+4)]


def survey(world, sign, built):
    _fort(world, sign, built)
    observations = {'house_floor': level(sign, 10, -R), 'sill': level(sign, 0, -R),
                    'protected_water': _house(world, sign), 'wells': _well(world, built),
                    'ford': _walkway(world, sign, built), 'columns': len(WALL)}
    charges = Counter()
    posts = []
    for (x, y, z), row in world.items():
        item = row['block_id']
        if item not in PAID or (x, z) == (10, -R+2) and item == DOOR:
            continue
        require(built, f'prebuilt {item} at {x, y, z}')
        if item == DOOR and row['properties']['half'] == 'upper':
            continue
        if item == TORCH:
            for dy in (1, 2):
                _dry(world, (x, y-dy, z), FENCE)
            _dry(world, (x, y-3, z), GRASS, DIRT)
            posts.append((x, y-2, z))
        charges[item] += 1
    if built:
        require(charges[DOOR] == len(GATES) and charges[FENCE] == 2*len(posts)
                and (2, GROUND+1, 2) in posts, f'gate or lamp count: {charges}, posts {posts}')
    return observations | {'posts': sorted(posts), 'charges': dict(charges)}


def debit(before, after):
    def total(sample):
        items = Counter(sample['chest'])
        for hand in sample['carries'].values():
            items.update(hand)
        return items
    first, last = total(before), total(after)
    return {item: first[item]-last[item] for item in PAID if first[item] != last[item]}


def accounted(census, crew):
    """A chest withdrawal can still be in a hand, in the player's inventory or on the ground."""
    others = Counter(census['other_entities'])
    return (all(others[uid] == 1 for uid in crew) and census['observer']['inventory'] == '[]'
            and census['observer']['game_type'] == 0 and not any(row['item_id'] in PAID for row in census['items']))


def _inventory(o, town, name):
    ax, az = town['anchor']
    crew = town['crew']
    info = o.server.query(f'settlement info {name}')
    require(population(info.splitlines(), name) == len(crew), f'changed population: {info}')
    census = _census(o.server.query(f'execute as @e[x={ax},y={GROUND+1},z={az},distance=..{perimeter.RADIUS}] '
                                    'run data get entity @s'), o.p.observe()['player']['entity_uuid'])
    require(accounted(census, crew), f'unaccounted custody: {census}')
    replies = {}
    for uid in crew:
        raw = o.server.query(f'data get entity {uid} Inventory')
        answer, = [line for line in raw.splitlines() if 'Villager has the following entity data: ' in line]
        replies[uid] = answer
    chest = _read_storage_container(o.server._process, o.server.log_path, o.chest, o.p.remaining(limit=10))
    return {'chest': chest, 'replies': replies, 'carries': live_carries(replies), 'census': census, 'info': info}


def _status(o, label):
    first = o.catalogue(label)
    mark = o.wire.mark()
    o.gui.slot(PROJECTS_STATUS_SLOT)
    page = o.page(label + '_clock')
    o.wire.clicked(mark, first['container']['container_id'], PROJECTS_STATUS_SLOT)
    clock, = [row for row in slots(page) if row['item_id'] == 'minecraft:clock']
    result = {'active': [r['name'] for r in slots(page, 0, 8)], 'pending': slots(page, 18, 26),
              'title': clock['name'], 'lines': lore(o.components(page, clock))}
    o.gui.escape()
    o.wait(label + '_closed', lambda s: not s['screen']['open'])
    return result


def idle(status):
    return (not status['active'] and not status['pending'] and status['title'] == 'Active projects: 0/8'
            and status['lines'] == ['Pending orders: 0/8', 'Head: none', 'No active project; no queued order'])


def _completions(log, anchor):
    ax, az = anchor
    while True:
        start = log.tell()
        line = log.readline()
        if not line.endswith('\n'):
            log.seek(start)
            return
        event = street_completion_audit(line)
        if event:
            x, _, z = event['origin']
            if max(abs(x-ax), abs(z-az)) <= perimeter.PAD:
                yield event


def committed(events, anchor, crew, sign, start, end):
    """Only the core's post-retirement signal qualifies, not project progress or a quiet page."""
    ax, az = anchor
    if (len({e['settlement'] for e in events}) != 1
            or any(e['builder'] not in crew or not start <= e['game_time'] <= end for e in events)):
        return False
    origins = {(e['blueprint'], x-ax, y, z-az) for e in events for x, y, z in [e['origin']]}
    half = perimeter.GATE_HALF
    gates = {(-half, level(sign, 0, -R)-1, -R-1), (-half, level(sign, 0, R)+1, R),
             (-R, GROUND+1, -half), (R, GROUND+1, -half)}
    doors = [e['structure'] for e in events if e['blueprint'] == 'perimeter_gate']
    sides = {(x, z) for kind, x, _, z in origins if kind == 'perimeter'}
    return (len(doors) == len(set(doors)) == len(gates)
            and {(x, y, z) for kind, x, y, z in origins if kind == 'perimeter_gate'} == gates
            and all(any(p[axis] == edge and abs(p[1-axis]) < R for p in sides)
                    for axis in (0, 1) for edge in (-R, R))
            and ('road', -1, GROUND, -1) in origins and ('lamp', 2, GROUND+1, 2) in origins
            and any(kind == 'well' for kind, *_ in origins))


def _build(o, town, name, anchor, sign):
    start = now = town['start']
    events, samples = town['completed'], town['sprints']
    labels = set()
    with o.server.log_path.open(errors='replace') as log:
        log.seek(0, 2)
        while now - start < 96000:
            count = 240 if not labels else 1600
            command = f'tick sprint {count}'
            o.report['fixture_commands'].append(command)
            reply = o.server.console(command, 'tick sprint finished', o.p.remaining(limit=120))
            prev, now = now, _ticks(o.server)
            require(count <= now-prev <= count+1, f'{command}: gametime {prev} -> {now}')
            events.extend(_completions(log, anchor))
            sample = {'start': prev, 'end': now, 'reply': reply, 'commits': len(events)}
            samples.append(sample)
            label = f'{name}_{now}'
            if not labels:
                page = sample['status'] = _status(o, label)
                found = perimeter.project_labels_from(page['active'])
                if perimeter.project_named(found):
                    labels = found
                    town['observed_projects'] = sorted(labels)
            if not committed(events, anchor, town['crew'], sign, start, now):
                continue
            o.expect_reply(label + '_layout', 'settlement layout', f'Street plan of {name}:')
            plan = '\n'.join(o.report['replies'][label + '_layout'])
            if 'Next street work: none.' not in plan:
                continue
            page = sample['final_status'] = _status(o, label + '_final')
            if idle(page):
                o.p.check(name + '_observed_active_then_finished', bool(labels)
                          and 'Buildings: 1/1 face a reachable road.' in plan)
                return now
    require(events and labels, f'{name}: missing settlement_audit commits or active Java project cards')
    o.p.check(name + '_completed_before_game_tick_limit', False)


def _position(o, label, x, y, z):
    o.console(f'tp {o.player} {x+.5} {y+1} {z+.5} 0 0')
    o.wait(label, lambda s: (p := s['player'])['game_mode'] == 'survival' and p['on_ground']
           and not p['in_water'] and math.dist([p[k] for k in 'xyz'], [x+.5, y+1, z+.5]) < .1)


def _terrain(o, anchor, sign):
    ax, az = anchor
    pad = perimeter.PAD
    o.console(f'gamemode spectator {o.player}')
    o.console(f'tp {o.player} {ax+.5} {GROUND+8} {az+.5} 0 0')
    for cx in range((ax-pad)//16, (ax+pad)//16+1):
        for cz in range((az-pad)//16, (az+pad)//16+1):
            o.p.call('minecraft_wait_for_loaded_block', {'x': cx*16, 'y': GROUND, 'z': cz*16,
                                                         'timeout_seconds': o.p.remaining(limit=25)})
    def fill(x, y, z, u, v, w, material):
        o.console(f'fill {ax+x} {y} {az+z} {ax+u} {v} {az+w} minecraft:{material}')
    for y in range(GROUND-5, GROUND+8, 4):
        fill(-pad, y, -pad, pad, y+3, pad, 'air')
    def terrace(x, z, u, w, height):
        fill(x, GROUND-5, z, u, height-1, w, 'stone')
        fill(x, height, z, u, height, w, 'grass_block')
    terrace(-pad, -10, pad, 10, GROUND)
    for side in (-1, 1):
        for low, high, height, left, right in [(11, 18, 1, -pad, pad), (19, 22, 2, -pad, pad),
                                               (23, pad, 2, -pad, 5), (23, pad, 3, 6, pad)]:
            first, last = sorted([low*side, high*side])
            terrace(left, first, right, last, GROUND-side*sign*height)
    floor, sill, bank = (level(sign, *pos) for pos in [(10, -R), (0, -R), (0, R)])
    fill(8, floor, -R-2, 12, floor+4, -R+2, 'stone outline')
    fill(0, sill-1, -R-1, 0, sill, -R, 'air')
    # The gate needs two dry landings at admission. Leave both intact before the shallow ford.
    fill(-2, bank, R+3, 2, bank, R+4, 'water')
    for x, y, z, block in [(10, floor+1, -R+2, 'oak_door[half=lower,facing=south,hinge=left,open=false]'),
                           (10, floor+2, -R+2, 'oak_door[half=upper,facing=south,hinge=left,open=false]'),
                           (9, floor+1, -R-1, 'red_bed[part=foot,facing=east]'),
                           (10, floor+1, -R-1, 'red_bed[part=head,facing=east]'),
                           (10, floor, -R+3, 'dirt_path'), (16, floor+1, -R, 'poppy'), (17, floor, -R, 'water'),
                           (0, GROUND+1, 0, 'short_grass')]:
        o.console(f'setblock {ax+x} {y} {az+z} minecraft:{block}')
    o.p.call('minecraft_wait_for_block_state', {'x': ax, 'y': GROUND+1, 'z': az,
                                               'block_id': 'minecraft:short_grass', 'timeout_seconds': 20})
    o.console(f'gamemode survival {o.player}')


def _certificate(o, anchor, sign, label):
    ax, az = anchor
    y = level(sign, 10, -R)
    o.expect_reply(label, 'settlement building list', 'Buildings: ')
    house, = _listed_buildings(o.report['replies'][label])
    require(house['kind'] == 'house' and house['level'] == 1 and not house['natural']
            and house['min'] == [ax+8, y, az-R-2] and house['max'] == [ax+12, y+4, az-R+2],
            f'{label}: wrong certificate: {house}')
    return house


def _found(o, name, anchor, sign):
    ax, az = anchor
    _terrain(o, anchor, sign)
    _position(o, name + '_anchor', ax, GROUND, az)
    o.expect_reply(name + '_found', f'settlement create {name} {perimeter.RADIUS}', f'Founded {name} (revision ')
    o.chest = ax+1, GROUND+1, az
    o.p.call('minecraft_wait_for_block_state', dict(zip('xyz', o.chest)) | {'block_id': 'minecraft:chest',
                                                                         'timeout_seconds': 20})
    o.stock(name + '_empty', {})
    _position(o, name + '_room', ax+10, level(sign, 10, -R), az-R)
    o.expect_reply(name + '_certify', 'settlement building certify house', 'Certified house #')
    house = _certificate(o, anchor, sign, name + '_initial_house')
    _position(o, name + '_observer', ax-5, GROUND, az-5)
    o.console('tick freeze')
    stock = [(COBBLE, 64)] * perimeter.COBBLE_STACKS + [(DOOR, perimeter.DOORS), (perimeter.SEEDS, 64),
                                                      (STAIRS, 64), (FENCE, 64), (TORCH, 64)]
    expected = Counter()
    for slot, (item, count) in enumerate(stock):
        o.replace(slot, item, count)
        expected[item] += count
    o.stock(name + '_funded', dict(expected))
    crew = [str(UUID(int=(ax << 64) + i + 1, version=4)) for i in range(perimeter.RESIDENTS)]
    for i, uid in enumerate(crew):
        o.console(f'summon minecraft:villager {ax-4+2*(i%5)+.5} {GROUND+1} {az+5+2*(i//5)+.5} '
                  f'{{UUID:"{uid}",PersistenceRequired:1b}}')
    def present(_):
        view = o.p.call('minecraft_list_entities', {'radius': 32, 'limit': 128})
        require(not view['truncated'] and view['visible_count'] == len(view['entities']), 'incomplete crew scan')
        return {r['entity_uuid'] for r in view['entities'] if r['entity_type'] == 'minecraft:villager'} == set(crew)
    o.wait(name + '_present', present)
    town = o.report.setdefault('terraces', {})[name] = {'anchor': anchor, 'sign': sign, 'house': house,
            'chest': o.chest, 'crew': crew, 'completed': [], 'sprints': [], 'walks': {}}
    town['before'] = survey(_survey(o, anchor), sign, False)
    town['start'] = _ticks(o.server)
    for i, uid in enumerate(crew):
        o.expect_reply(f'{name}_bind_{i}', f'settlement bind {name} {uid}', f'Bound {uid} to {name}.')
    town['initial_stock'] = _inventory(o, town, name)
    require(town['initial_stock']['chest'] == expected and not town['initial_stock']['carries']
            and _ticks(o.server) == town['start'], 'fixture advanced or stock changed before the first sprint')
    return town


def _feet_sample(o):
    p = o.p.observe()['player']
    return {'uuid': p['entity_uuid'], 'client': [p[k] for k in 'xyz'], 'server': _feet(o.server, o.player),
            'dry': p['on_ground'] and not p['in_water'] and p['game_mode'] == 'survival' and p['health'] > 0}


def crossed(samples, x, y, z, facing):
    if len(samples) != 3 or not samples[0]['uuid'] or len({s['uuid'] for s in samples}) != 1:
        return False
    dx, dz = DIRECTIONS[facing]
    for sample, side in zip(samples, (-1, 1, -1)):
        if not sample['dry'] or math.dist(sample['server'], sample['client']) > .12:
            return False
        for a, b, c in (sample['client'], sample['server']):
            if math.floor(a) != x+dx*side or abs(b-y-1) > .1 or math.floor(c) != z+dz*side:
                return False
    return True


def _passage(o, town, label, x, z, facing, *, door=True):
    ax, az = town['anchor']
    y = level(town['sign'], x, z)
    dx, dz = DIRECTIONS[facing]
    _position(o, label + '_inside', ax+x-dx, y, az+z-dz)
    if door:
        def pair():
            return _scan(o, town['anchor'], (x, y+1, z), (x, y+2, z))
        def toggle(opening):
            face = next(name for name, direction in DIRECTIONS.items() if direction == (-dx, -dz))
            target = {'x': ax+x, 'y': y+1, 'z': az+z, 'face': face}
            o.p.call('minecraft_look_at_block', target)
            o.p.call('minecraft_use_item_on', target | {'hand': 'main_hand'})
            o.wait(label + ('_opened' if opening else '_closed'), lambda _: all(
                perimeter.door_property(r) == str(opening).lower() for r in pair().values()))
            return _door(pair(), x, y, z, facing)
        before = _door(pair(), x, y, z, facing)
        if perimeter.door_property(before) == 'true':
            before = toggle(False)
        o.p.check(label + '_both_panels_open', perimeter.door_opens(before, toggle(True)))
    samples = town['walks'][label] = [_feet_sample(o)]
    for direction in (1, -1):
        yaw = math.degrees(math.atan2(-dx*direction, dz*direction))
        o.p.call('minecraft_look', {'yaw_deg': yaw, 'pitch_deg': 8})
        if direction == 1:
            o.shot(label)
        o.p.call('minecraft_press_inputs', {'keys': ['forward'], 'ticks': 10})
        o.p.call('minecraft_wait_ticks', {'ticks': 6})  # let momentum decay; both endpoints are measured
        samples.append(_feet_sample(o))
    o.p.check(label + '_out_and_back', crossed(samples, ax+x, y, az+z, facing))


def exercise(owner: Owner):
    o = owner
    o.console('gamerule minecraft:advance_time false')
    o.console('time set 3000')
    for name, sign, anchor in [('NorthRise', 1, (168, 166)), ('NorthFall', -1, (360, 166))]:
        town = _found(o, name, anchor, sign)
        end = town['end'] = _build(o, town, name, anchor, sign)
        world = _survey(o, anchor)  # MCP, chunk and page errors are not a geometry verdict.
        try:
            town['after'] = survey(world, sign, True)
        except RuntimeError as problem:
            town['geometry_error'] = str(problem)
            o.p.check(name + '_completed_geometry', False)
        o.p.check(name + '_completed_geometry', True)
        del world
        ax, az = anchor
        posts = sorted((x-ax, y, z-az) for e in town['completed'] if e['blueprint'] == 'lamp'
                       for x, y, z in [e['origin']])
        o.p.check(name + '_committed_lamps', posts == town['after']['posts'])
        (wx, wz, _), = town['after']['wells']
        o.p.check(name + '_committed_well', [e['origin'] for e in town['completed'] if e['blueprint'] == 'well']
                  == [[ax+wx-1, GROUND, az+wz-1]])
        o.p.check(name + '_same_house', town['house'] == _certificate(o, anchor, sign, name + '_final_house'))
        town['final_stock'] = _inventory(o, town, name)
        town['spent'] = debit(town['initial_stock'], town['final_stock'])
        o.p.check(name + '_physical_debit', town['spent'] == town['after']['charges'])
        o.p.check(name + '_same_instant', _ticks(o.server) == end)
        o.console('tick unfreeze')
        _passage(o, town, name + '_house', 10, -R+2, 'south')
        _passage(o, town, name + '_crossing', 0, 0, 'south', door=False)
        for (x, z), facing in GATES.items():
            _passage(o, town, name + '_' + facing, x, z, facing)
        town['live_status'] = _status(o, name + '_live')
        town['live_time'] = _ticks(o.server)
        o.p.check(name + '_still_complete_in_live_play', town['live_time'] > end and idle(town['live_status']))
        o.console(f'gamemode spectator {o.player}')
        x, y, z = ax+9.5, level(sign, 10, -R)+7, az-R+13.5
        o.console(f'tp {o.player} {x} {y} {z} 180 26')
        o.wait(name + '_view', lambda s: s['player']['game_mode'] == 'spectator'
               and math.dist([s['player'][k] for k in 'xyz'], (x, y, z)) < .1)
        o.shot(name + '_house_seam_and_gate')
