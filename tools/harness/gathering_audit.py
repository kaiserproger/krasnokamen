"""Fail-closed D54 accounting from immutable native WAL and physical preimages.

A carry increase alone is not production. Credit requires a profession, a
matching work cursor (miners/loggers), an actual block transition and the
configured yield in that actor's inventory. Deposits are separate transfers,
never production. Unknown causes stay visible in the all-item balance.
"""
from collections import Counter
import copy
import hashlib
import json
from pathlib import Path
import struct
import zlib

from .gathering_natural import NaturalObserver
DIMENSION = 'minecraft:overworld'
MINING_DROPS = {
    'grass_block': 'dirt', 'podzol': 'dirt', 'mycelium': 'dirt',
    'stone': 'cobblestone', 'deepslate': 'cobbled_deepslate', 'clay': 'clay_ball',
    **{prefix + ore + '_ore': drop for prefix in ('', 'deepslate_')
       for ore, drop in (('coal', 'coal'), ('iron', 'raw_iron'),
                         ('copper', 'raw_copper'), ('gold', 'raw_gold'),
                         ('diamond', 'diamond'), ('emerald', 'emerald'),
                         ('redstone', 'redstone'), ('lapis', 'lapis_lazuli'))},
}
CROPS = {'wheat': ('wheat', 1, 'wheat_seeds', 7),
         'beetroots': ('beetroot', 1, 'beetroot_seeds', 3),
         'carrots': ('carrot', 3, None, 7), 'potatoes': ('potato', 3, None, 7)}
CONTAINER_BLOCKS = {'minecraft:chest', 'minecraft:trapped_chest', 'minecraft:barrel',
                    'minecraft:shulker_box'}
CONTAINER_BLOCKS |= {f'minecraft:{color}_shulker_box' for color in (
    'white', 'orange', 'magenta', 'light_blue', 'yellow', 'lime', 'pink', 'gray',
    'light_gray', 'cyan', 'purple', 'blue', 'brown', 'green', 'red', 'black')}


def nonzero(counts):
    return {item: count for item, count in sorted(counts.items()) if count}


def stacks(slots, names):
    result = Counter()
    for stack in slots:
        if stack and stack['count']:
            if stack['count'] < 0:
                raise ValueError('negative custody stack')
            result[names[stack['item_id']]] += stack['count']
    return result

def dirt_total(slots, names):
    return sum(stack['count'] for stack in slots
               if stack and stack.get('count')
               and names.get(stack.get('item_id')) == 'minecraft:dirt')


def cut_dirt_total(counts, dirt_ids):
    total = 0
    for item_id, count in (counts or {}).items():
        try:
            item = int(item_id)
        except (TypeError, ValueError):
            continue
        if item in dirt_ids:
            total += int(count)
    return total


def entries_in(entries, dimension=DIMENSION):
    for entry in entries:
        kind, value = next(iter(entry.items()))
        if kind == 'Dimension':
            yield from entries_in(value['entries'], value['dimension'])
        elif dimension == DIMENSION:
            yield kind, value


def batches(archive, start, end):
    """Validate CRC, filename, and the complete contiguous publication interval."""
    frontier = start
    for path in sorted(Path(archive).glob('batch-*.bin')):
        data = path.read_bytes()
        if len(data) < 32:
            raise ValueError(f'truncated WAL header: {path}')
        magic, version, lo, hi, size, crc = struct.unpack('<IIQQII', data[:32])
        if (magic != 0x534F4C4A or version != 1 or size != len(data) - 32
                or zlib.crc32(data[32:]) != crc
                or path.name != f'batch-{lo:020d}-{hi:020d}.bin'):
            raise ValueError(f'invalid WAL frame: {path}')
        if hi <= start or lo > end:
            continue
        if lo != frontier + 1 or hi > end:
            raise ValueError(f'noncontiguous WAL: {frontier} -> {lo}..{hi}')
        frontier = hi
        yield path.name, lo, hi, list(entries_in([json.loads(line) for line in data[32:].splitlines()]))
    if frontier != end:
        raise ValueError(f'incomplete WAL: {frontier}, expected {end}')


def near(position, block, radius):
    return sum((position[i] - (block[i] + (0.5 if i != 1 else 0))) ** 2
               for i in range(3)) <= radius * radius


def mining_cursor(before, after):
    first, last = before['mining_progress'], after['mining_progress']
    identity = ('building', 'revision', 'bounds', 'lane', 'level', 'pass')
    return (first['bounds'] is not None and first['building']
            and all(first[k] == last[k] for k in identity)
            and ((first['cell'] == last['cell'] and last['layer'] == first['layer'] + 1)
                 or (last['cell'] == first['cell'] + 1 and last['layer'] == 0)))


def gathering_event(old, new, block_changes, block_before, states, names, yield_factor):
    """Return one uniquely witnessed harvest, or no credit (never infer a residual)."""
    before, after = old.get('villager'), new.get('villager')
    if not before or not after or old['uuid'] != new['uuid']:
        return None
    delta = stacks(after['inventory'], names)
    delta.subtract(stacks(before['inventory'], names))
    gain = {item: count for item, count in delta.items() if count > 0}
    if not gain:
        return None
    role = after['data']['profession']
    candidates = []
    for block in block_changes:
        position = tuple(block['pos'])
        prior = block_before.get(position)
        if prior is None:
            continue
        previous_name, previous_props = states[prior]
        next_name, next_props = states[block['state']]
        path = previous_name.removeprefix('minecraft:')
        expected = None
        cursor = None
        if role == 'Miner' and mining_cursor(before, after):
            bounds = after['mining_progress']['bounds']
            if (next_name == 'minecraft:air' and previous_name != next_name
                    and all(bounds['min'][i] <= position[i] <= bounds['max'][i] for i in range(3))
                    and near(new['pos'], position, 6)):
                # Native mining::work gathers one base item per physical layer,
                # including clay; this is not construction's drop_count table.
                expected = {'minecraft:' + MINING_DROPS.get(path, path): yield_factor}
                cursor = {'before': before['mining_progress'], 'after': after['mining_progress']}
        elif role == 'Lumberjack':
            first, last = before['lumber_progress'], after['lumber_progress']
            target = first if first['has_target'] else last
            base = target['base']
            layer = first['layer'] if first['has_target'] else 0
            at = (base[0], base[1] + layer, base[2])
            advanced = (not last['has_target'] or
                        (last['base'] == base and last['layer'] == layer + 1))
            if (target['has_target'] and target['building'] and advanced
                    and position == at and path.endswith('_log')
                    and next_name == 'minecraft:air' and near(new['pos'], base, 6)):
                expected = {previous_name: yield_factor}
                cursor = {'before': first, 'after': last}
        elif role == 'Farmer' and path in CROPS:
            item, count, seed, age = CROPS[path]
            if (previous_props.get('age') == str(age) and next_name == previous_name
                    and next_props.get('age') == '0' and near(new['pos'], position, 4)):
                expected = {'minecraft:' + item: count * yield_factor}
                if seed:
                    expected['minecraft:' + seed] = yield_factor
                cursor = {'physical_target': list(position), 'age_before': age, 'age_after': 0}
        if expected is not None and gain == expected:
            candidates.append({'actor': new['uuid'], 'entity_id': new['id'],
                               'profession': role, 'tick': new['tick'],
                               'position': list(position), 'block_before': prior,
                               'block_after': block['state'], 'items': expected,
                               'cursor': cursor})
    return candidates[0] if len(candidates) == 1 else None


def record_projects(projects, entries, filename):
    for kind, value in entries:
        if kind == 'Settlement':
            for project in value['image']['value']['projects']:
                projects[project['structure']] = {'settlement': value['image']['id'],
                                                 'wal': filename, **project}

def authorized_banks(record):
    """Storage points a settlement may credit, from its observed record image.

    Returns None when the image carries neither buildings nor
    bootstrap_storage: the field is unavailable, never inferred.
    """
    if record is None or ('buildings' not in record and 'bootstrap_storage' not in record):
        return None
    points = []
    bootstrap = record.get('bootstrap_storage')
    if bootstrap is not None:
        points.append(tuple(bootstrap))
    buildings = record.get('buildings') or {}
    values = buildings.values() if isinstance(buildings, dict) else buildings
    for building in values:
        if isinstance(building, dict) and building.get('kind') == 'Storage':
            points.extend(tuple(point) for point in building.get('work_points') or [])
    return sorted(set(points))


def carry_dirt_debt(record, dirt_ids):
    """Recorded dirt carry debt by uuid, or None when carry_pending is unavailable."""
    if record is None or 'carry_pending' not in record:
        return None
    debts = {}
    for uuid, owed in (record.get('carry_pending') or {}).items():
        total = sum(int(count) for item_id, count in owed or [] if int(item_id) in dirt_ids)
        if total:
            debts[str(uuid)] = total
    return debts


def observe(before, archive, end, names, states, block_preimages, yield_factor, entity_types):
    if not isinstance(yield_factor, int) or yield_factor < 1:
        raise ValueError('observer requires the recorded integral gathering yield')
    entities = copy.deepcopy(before['dimensions'][DIMENSION]['entities'])
    banks = {tuple(bank['position']): stacks(bank['slots'], names) for bank in before['banks']}
    known_banks = set(banks)
    overflow_pool = {}
    debt_pool = {}
    blocks = dict(block_preimages)
    gathered = Counter()
    events, deposits, rejected, soil_receipts = [], [], [], []
    projects = {}
    for key, value in before['globals'].items():
        if key.startswith('settlement/') and value['dimension'] == DIMENSION:
            record_projects(projects, [('Settlement', {'image': {
                'id': value['value']['id'], 'value': value['value']}})],
                f'checkpoint/{before["checkpoint_tick"]}')
    settlements = {}
    for key, value in before['globals'].items():
        if key.startswith('settlement/') and value['dimension'] == DIMENSION:
            record = value.get('value')
            settlements[str(record.get('id', key.split('/', 1)[1])) if isinstance(record, dict)
                        else key.split('/', 1)[1]] = record if isinstance(record, dict) else None
    dirt_ids = {item for item, name in names.items() if name == 'minecraft:dirt'}
    cut_credits = {key.removeprefix('structure/'): cut_dirt_total(rec.get('cut_credits'), dirt_ids)
                   for key, rec in (before.get('structure_postimages') or {}).items()
                   if key.startswith('structure/')}
    players_dirt = {str(uuid): dirt_total([*(player.get('inventory') or []),
                                            player.get('carried'), *(player.get('grid') or [])], names)
                    for uuid, player in before['dimensions'][DIMENSION].get('players', {}).items()}
    natural = NaturalObserver(before, names, states, entity_types)
    for filename, lo, hi, entries in batches(archive, before['checkpoint_tick'], end):
        # D54's immutable pin publishes one simulation tick per batch. Refuse
        # coalesced frames: postimages cannot prove intra-frame causal ordering.
        if lo != hi:
            raise ValueError(f'causal observer requires single-tick frames: {filename}')
        authorized_start = {sid: authorized_banks(record) for sid, record in settlements.items()}
        debt_start = {sid: carry_dirt_debt(record, dirt_ids) for sid, record in settlements.items()}
        projects_start = dict(projects)
        settlement_frames = {}
        for kind, value in entries:
            if kind == 'Settlement':
                image = value.get('image') or {}
                if image.get('id') is not None:
                    settlements[str(image['id'])] = image.get('value')
                    settlement_frames[str(image['id'])] = image.get('value')
        record_projects(projects, entries, filename)
        natural.consume(entries, filename, hi, blocks)
        changes = [value for kind, value in entries if kind == 'Block']
        bank_gains = {}
        for kind, value in entries:
            if kind == 'BlockEntity':
                point = tuple(value['pos'])
                current = stacks(value['slots'], names)
                diff = current.copy()
                diff.subtract(banks.get(point, Counter()))
                bank_gains[point] = diff
        creation_at = {}
        first_block_entity = {}
        tentative = {}
        for index, (kind, value) in enumerate(entries):
            if kind == 'BlockEntity':
                first_block_entity.setdefault(tuple(value['pos']), index)
            elif kind == 'RemoveBlockEntity':
                tentative[tuple(value['pos'])] = 'minecraft:air'
            elif kind == 'Block':
                point = tuple(value['pos'])
                name = states.get(value['state'], (None,))[0]
                if point in tentative:
                    previous_name = tentative[point]
                else:
                    prior = blocks.get(point)
                    previous_name = states.get(prior, (None,))[0] if prior is not None else None
                if (previous_name is not None and previous_name not in CONTAINER_BLOCKS
                        and name in CONTAINER_BLOCKS):
                    creation_at.setdefault(point, index)
                tentative[point] = name
        creation_points = {point for point, index in creation_at.items()
                           if index < first_block_entity.get(point, len(entries))}
        raw_gains = {point: Counter(gains) for point, gains in bank_gains.items()}
        claimed = set()
        actor_dirt = {}
        player_movement = False
        for kind, value in entries:
            if kind != 'Player':
                continue
            total = dirt_total([*(value.get('inventory') or []), value.get('carried'),
                                *(value.get('grid') or [])], names)
            uuid = str(value.get('uuid'))
            if uuid not in players_dirt:
                player_movement = player_movement or bool(total)
            elif total != players_dirt[uuid]:
                player_movement = True
            players_dirt[uuid] = total
        return_allocations = []
        removed_villagers = []
        for kind, value in entries:
            key = str(value.get('id'))
            if kind == 'Entity':
                old = entities.get(key, {})
                event = gathering_event(old, value, changes, blocks, states, names, yield_factor)
                if event:
                    point = tuple(event['position'])
                    if point in claimed:
                        raise ValueError(f'two gatherers claim the same block: {filename} {point}')
                    claimed.add(point)
                    event['wal'] = filename
                    events.append(event)
                    gathered.update(event['items'])
                first, last = old.get('villager'), value.get('villager')
                if first and last:
                    diff = stacks(last['inventory'], names)
                    diff.subtract(stacks(first['inventory'], names))
                    if diff.get('minecraft:dirt', 0):
                        actor_dirt[value['uuid']] = diff['minecraft:dirt']
                    losses = {item: -count for item, count in diff.items() if count < 0}
                    if losses:
                        destinations = [point for point, gains in bank_gains.items()
                                        if near(value['pos'], point, 2.5)
                                        and all(gains[item] >= count for item, count in losses.items())]
                        if len(destinations) == 1:
                            point = destinations[0]
                            deposits.append({'wal': filename, 'tick': value['tick'], 'actor': value['uuid'],
                                             'storage': list(point), 'items': losses})
                            bank_gains[point].subtract(losses)
                    gains = {item: count for item, count in diff.items() if count > 0}
                    if gains and event is None and last['data']['profession'] in ('Miner', 'Lumberjack', 'Farmer'):
                        rejected.append({'wal': filename, 'actor': value['uuid'], 'items': gains,
                                         'reason': 'no unique block/cursor/yield witness; no production credit'})
                entities[key] = value
            elif kind == 'ItemMotion' and key in entities:
                entities[key].update(value)
            elif kind == 'EntityState' and key in entities:
                entities[key]['state'] = value['state']
            elif kind == 'EntityAppearance' and key in entities:
                entities[key].update({k: v for k, v in value.items() if k != 'id'})
            elif kind == 'RemoveEntity':
                removed = entities.pop(key, None)
                if removed and removed.get('villager'):
                    removed_villagers.append(removed['uuid'])
            elif kind == 'BlockEntity':
                banks[tuple(value['pos'])] = stacks(value['slots'], names)
            elif kind == 'RemoveBlockEntity':
                point = tuple(value['pos'])
                banks.pop(point, None)
                known_banks.discard(point)
        # Soil carry credit never uses Entity.pos geometry (a birth
        # coordinate): it requires this frame's recorded debt paydown, the
        # same actor's carry loss, and a known authorized bank gain.
        cut_deltas = {}
        for kind, value in entries:
            if kind != 'Plugins':
                continue
            domains = (value.get('value') or {}).get('domains') or {}
            for domain_key, postimage in (domains.get('@native-structures') or {}).items():
                if not domain_key.startswith('structure/'):
                    continue
                structure_id = domain_key.removeprefix('structure/')
                if not isinstance(postimage, dict) or 'Present' not in postimage:
                    cut_credits.pop(structure_id, None)
                    continue
                current = cut_dirt_total((postimage['Present'] or {}).get('cut_credits'), dirt_ids)
                previous = cut_credits.get(structure_id, 0)
                if current > previous:
                    cut_deltas[structure_id] = current - previous
                cut_credits[structure_id] = current
        losses = {uuid: -delta for uuid, delta in actor_dirt.items() if delta < 0}
        pools_by_actor = {}
        for (pool_sid, pool_uuid, pool_structure), pool_amount in debt_pool.items():
            if pool_amount > 0:
                pools_by_actor.setdefault(pool_uuid, []).append(
                    (pool_sid, pool_structure, pool_amount))
        sole_loss_by_sid = {}
        for uuid in losses:
            pools = pools_by_actor.get(uuid, [])
            if len(pools) == 1:
                sole_loss_by_sid.setdefault(pools[0][0], []).append(uuid)
        attributed_by_point = Counter()
        attributed_by_actor = {}
        for uuid, loss in losses.items():
            pools = pools_by_actor.get(uuid, [])
            if len(pools) != 1:
                continue
            sid, structure_id, pool_amount = pools[0]
            if (player_movement or sole_loss_by_sid.get(sid) != [uuid]
                    or debt_start.get(sid) is None):
                continue
            end_record = settlement_frames.get(sid)
            end_debt = carry_dirt_debt(end_record, dirt_ids) if end_record is not None else None
            if end_debt is None:
                continue
            paydown = debt_start[sid].get(uuid, 0) - end_debt.get(uuid, 0)
            if paydown <= 0:
                continue
            points = authorized_start.get(sid) or []
            gains = [(point, raw_gains.get(point, Counter()).get('minecraft:dirt', 0))
                     for point in sorted(set(points))
                     if (point in known_banks or point in creation_points)
                     and sum(1 for pts in authorized_start.values() if pts and point in pts) == 1]
            total_gain = sum(amount for _, amount in gains if amount > 0)
            direct_candidates = [candidate for candidate in cut_deltas
                                 if str(projects_start.get(candidate, {}).get('settlement')) == sid]
            if len(direct_candidates) > 1:
                continue
            direct_portion = 0
            if direct_candidates:
                candidate_builder = (projects_start.get(direct_candidates[0], {})
                                     .get('builder') or [None])[0]
                if candidate_builder == uuid:
                    continue
                candidate_gain = actor_dirt.get(candidate_builder, 0) if candidate_builder else 0
                if (candidate_gain < 0
                        or candidate_gain > cut_deltas[direct_candidates[0]]):
                    continue
                direct_portion = cut_deltas[direct_candidates[0]] - candidate_gain
            eligible = min(loss, pool_amount, paydown)
            if eligible <= 0 or eligible + direct_portion != total_gain:
                continue
            remaining = eligible
            for point, amount in gains:
                if amount <= 0 or remaining <= 0:
                    continue
                portion = min(amount, remaining)
                remaining -= portion
                attributed_by_point[point] += portion
                attributed_by_actor[uuid] = attributed_by_actor.get(uuid, 0) + portion
                soil_receipts.append({
                    'kind': 'carry_return', 'wal': filename, 'tick': hi,
                    'settlement': sid, 'actor': uuid, 'storage': list(point),
                    'structure': structure_id, 'dirt': portion, 'deposit_dirt': loss,
                    'paydown_dirt': paydown, 'debt_dirt': pool_amount,
                    'authorized': True, 'baseline_unknown': False,
                    'ambiguous': False, 'reasons': []})
            key = (sid, uuid, structure_id)
            debt_pool[key] -= eligible
            if not debt_pool[key]:
                del debt_pool[key]
            return_allocations.append((sid, uuid, structure_id, eligible))
        authorized_union = {point for points in authorized_start.values() if points
                            for point in points}
        bank_dirt_loss = any(gains.get('minecraft:dirt', 0) < 0
                             for gains in raw_gains.values())
        direct_gains = {}
        for point, gains in raw_gains.items():
            direct = gains.copy()
            direct['minecraft:dirt'] -= attributed_by_point.get(point, 0)
            direct_gains[point] = direct
        pending_overflow = []
        bound_settlements = set()
        settlement_accepted = {}
        for point, gains in sorted(direct_gains.items()):
            amount = gains.get('minecraft:dirt', 0)
            if amount <= 0:
                continue
            at = [sid for sid, points in authorized_start.items()
                  if points is not None and point in points]
            if len(at) != 1:
                continue
            sid = at[0]
            bound = None
            bound_builder = None
            builder_gain = 0
            candidates = [structure_id for structure_id in cut_deltas
                          if str(projects_start.get(structure_id, {}).get('settlement')) == str(sid)]
            positive_actors = [uuid for uuid, delta in actor_dirt.items() if delta > 0]
            unaccounted_loss = any(delta < 0 and attributed_by_actor.get(uuid, 0) < -delta
                                   for uuid, delta in actor_dirt.items())
            if len(candidates) == 1:
                candidate = candidates[0]
                bound_builder = (projects_start.get(candidate, {}).get('builder') or [None])[0]
                builder_gain = actor_dirt.get(bound_builder, 0) if bound_builder else 0
                direct_sid = sum(
                    max(direct_gains[pt].get('minecraft:dirt', 0), 0)
                    for pt in (authorized_start.get(sid) or [])
                    if pt in direct_gains and (pt in known_banks or pt in creation_points)
                    and sum(1 for pts in authorized_start.values() if pts and pt in pts) == 1)
                if (builder_gain >= 0 and direct_sid + builder_gain == cut_deltas[candidate]
                        and set(positive_actors) <= {bound_builder}
                        and not unaccounted_loss):
                    bound = candidate
                    if bound_builder and builder_gain > 0 and sid not in bound_settlements:
                        pending_overflow.append((candidate, bound_builder, builder_gain, sid))
                        bound_settlements.add(sid)
            baseline_unknown = point not in known_banks and point not in creation_points
            reasons = []
            if player_movement:
                reasons.append('player_dirt_movement_in_frame')
            if any(points is None for points in authorized_start.values()):
                reasons.append('authorized_banks_unavailable_in_frame')
            if len(positive_actors) > 1:
                reasons.append('multiple_actor_dirt_gains_in_frame')
            if bank_dirt_loss:
                reasons.append('bank_dirt_loss_in_frame')
            if unaccounted_loss:
                reasons.append('unaccounted_actor_dirt_loss_in_frame')
            if baseline_unknown:
                reasons.append('bank_preimage_unknown_in_frame')
            if any(other != point and other_gains.get('minecraft:dirt', 0) > 0
                   and other not in authorized_union
                   for other, other_gains in raw_gains.items()):
                reasons.append('unauthorized_bank_dirt_gain_in_frame')
            settlement_accepted[sid] = (settlement_accepted.get(sid, True)
                                        and not reasons and not baseline_unknown)
            soil_receipts.append({
                'kind': 'direct', 'wal': filename, 'tick': hi, 'settlement': sid,
                'actor': positive_actors[0] if len(positive_actors) == 1 else None,
                'structure': bound, 'cut_dirt': cut_deltas.get(bound, 0) if bound else 0,
                'storage': list(point), 'dirt': amount, 'debt_dirt': None,
                'authorized': True, 'baseline_unknown': baseline_unknown,
                'ambiguous': bool(reasons), 'reasons': reasons})
        # Any observed carry loss not attributed to a provenanced return
        # reduces outstanding overflow provenance; later unrelated gains
        # never replenish it (only accepted same-frame cut evidence does).
        for uuid, loss in losses.items():
            unattributed = loss - attributed_by_actor.get(uuid, 0)
            if unattributed <= 0:
                continue
            keys = [key for key in overflow_pool if key[1] == uuid]
            if len(keys) == 1:
                overflow_pool[keys[0]] -= min(unattributed, overflow_pool[keys[0]])
                if not overflow_pool[keys[0]]:
                    del overflow_pool[keys[0]]
            elif keys:
                for key in keys:
                    del overflow_pool[key]
        for uuid in removed_villagers:
            for key in [key for key in overflow_pool if key[1] == uuid]:
                del overflow_pool[key]
        for sid, record in settlement_frames.items():
            if record is None:
                debt_pool = {key: amount for key, amount in debt_pool.items() if key[0] != sid}
                continue
            debts = carry_dirt_debt(record, dirt_ids)
            if debts is None:
                debt_pool = {key: amount for key, amount in debt_pool.items() if key[0] != sid}
                continue
            old = debt_start.get(sid) or {}
            final_projects = {p.get('structure'): p for p in record.get('projects') or []}
            for uuid in set(old) | set(debts):
                increase = debts.get(uuid, 0) - old.get(uuid, 0)
                decrease = old.get(uuid, 0) - debts.get(uuid, 0)
                if increase > 0:
                    released = []
                    for structure_id, started in projects_start.items():
                        if str(started.get('settlement')) != sid:
                            continue
                        started_builder = started.get('builder')
                        if not started_builder or str(started_builder[0]) != uuid:
                            continue
                        finished = final_projects.get(structure_id)
                        if (finished is None or not finished.get('builder')
                                or str(finished['builder'][0]) != uuid):
                            released.append(structure_id)
                    if len(released) == 1:
                        structure_id = released[0]
                        credit = min(increase, overflow_pool.get((structure_id, uuid), 0))
                        if credit:
                            pool_key = (structure_id, uuid)
                            overflow_pool[pool_key] -= credit
                            if not overflow_pool[pool_key]:
                                del overflow_pool[pool_key]
                            debt_key = (sid, uuid, structure_id)
                            debt_pool[debt_key] = debt_pool.get(debt_key, 0) + credit
                elif decrease > 0:
                    allocated = sum(amount for allocated_sid, allocated_uuid, _, amount
                                    in return_allocations
                                    if allocated_sid == sid and allocated_uuid == uuid)
                    residual = decrease - allocated
                    if residual > 0:
                        keys = [key for key in debt_pool if key[0] == sid and key[1] == uuid]
                        if len(keys) == 1:
                            debt_pool[keys[0]] -= min(residual, debt_pool[keys[0]])
                            if not debt_pool[keys[0]]:
                                del debt_pool[keys[0]]
                        else:
                            for key in keys:
                                del debt_pool[key]
        for structure_id, builder_uuid, amount, overflow_sid in pending_overflow:
            if not settlement_accepted.get(overflow_sid, False):
                continue
            pool_key = (structure_id, builder_uuid)
            overflow_pool[pool_key] = overflow_pool.get(pool_key, 0) + amount
        for point in creation_points:
            banks.setdefault(point, Counter())
            known_banks.add(point)
        for block in changes:
            blocks[tuple(block['pos'])] = block['state']
    settlement_banks = {sid: ([list(point) for point in points] if points is not None else None)
                        for sid, record in settlements.items()
                        for points in (authorized_banks(record),)}
    return {'gathered': nonzero(gathered), 'other_consumed': nonzero(natural.consumed),
            'other_produced': nonzero(natural.produced), 'natural_production': natural.births,
            'gathering': events, 'deposits': deposits, 'ground_expiry': natural.expiry,
            'rejected_actor_gains': rejected, 'frontier': end, 'project_structures': projects,
            'soil_bank_receipts': soil_receipts, 'settlement_banks': settlement_banks,
            'known_banks': [list(point) for point in sorted(known_banks)],
            'settlement_debt_available': {sid: record is not None and 'carry_pending' in record
                                          for sid, record in settlements.items()}}


def full_balance(construction, observer):
    before, after = construction['before'], construction['after']
    causal = construction['journaled']
    items = set(before['total']) | set(after['total'])
    for counts in [*causal.values(), observer['gathered'], observer['other_consumed'], observer['other_produced']]:
        items.update(counts)
    rows, residual = {}, {}
    for item in sorted(items):
        row = {'before': before['total'].get(item, 0), 'after': after['total'].get(item, 0),
               'gathering': observer['gathered'].get(item, 0),
               'other_produced': observer['other_produced'].get(item, 0),
               'construction_cut': causal['cut'].get(item, 0),
               'crafting': causal['crafting'].get(item, 0),
               'construction_consumed': causal['consumed'].get(item, 0),
               'other_consumed': observer['other_consumed'].get(item, 0)}
        row['delta'] = row['after'] - row['before']
        row['unexplained'] = (row['delta'] - row['gathering'] - row['construction_cut']
                              - row['crafting'] - row['other_produced'] + row['construction_consumed'] + row['other_consumed'])
        rows[item] = row
        if row['unexplained']:
            residual[item] = row['unexplained']
    return {'status': 'FAIL' if residual or construction['construction_kinds_on_ground'] else 'PASS',
            'before': before, 'after': after, 'per_item': rows, 'unexplained_delta': residual,
            'structure_records': construction['structure_records'],
            'construction_kinds_on_ground': construction['construction_kinds_on_ground'],
            'journaled': causal, 'causal_observer': observer}


def warehouse_proof(building, projects, records, after_audit, after_custody, names, observed=None):
    """Resolve the stable structure ID, not its transformed preparation origin.

    Soil surplus is proven only by frame-witnessed receipts at authorized
    settlement banks (observed postimages), never by an empty builder carry
    or an arbitrary bank increase. Direct receipts additionally require the
    same frame's structure cut credit to equal the bank gain plus the bound
    builder's overflow gain; unbound bank gains are unproven. A fully
    consumed cut needs no receipt.
    """
    matches = [p for p in projects.values()
               if p['blueprint'] == 'storage' and p['origin'] == building['min']]
    if len(matches) != 1:
        return {'status': 'FAIL', 'building': building, 'error': 'no unique journaled storage project identity'}
    project = matches[0]
    key = 'structure/' + project['structure']
    record = records[key]
    dirt = next(item for item, name in names.items() if name == 'minecraft:dirt')
    def dirt_consumed(other):
        return sum(row['quantity'] for row in other['snapshot']['consumed']
                   if row['resource'] == 'minecraft:dirt')
    cut = record['cut_credits'].get(str(dirt), 0)
    consumed = dirt_consumed(record)
    surplus = max(cut - consumed, 0)
    bound = project.get('builder')
    builder = bound[0] if bound else None
    carry = after_custody['carries'].get(builder, {}) if builder else {}
    receiving = [bank for bank in after_audit['banks']
                 if all(building['min'][i] <= bank['position'][i] <= building['max'][i] for i in range(3))
                 and any(slot and slot['count'] for slot in bank['slots'])]
    evidence = observed if observed is not None else after_audit
    receipts = evidence.get('soil_bank_receipts') if isinstance(evidence, dict) else None
    settlement_banks = evidence.get('settlement_banks') if isinstance(evidence, dict) else None
    debt_available = evidence.get('settlement_debt_available') if isinstance(evidence, dict) else None
    known_banks = evidence.get('known_banks') if isinstance(evidence, dict) else None
    settlement = project.get('settlement')
    eligible, ambiguous, debt_unavailable, insufficient, direct_unbound, bank_unknown = [], [], [], [], [], []
    for receipt in receipts or []:
        if settlement is None or str(receipt.get('settlement')) != str(settlement):
            continue
        kind = receipt.get('kind')
        if receipt.get('baseline_unknown'):
            bank_unknown.append(receipt)
            continue
        if kind == 'direct':
            if receipt.get('structure') != project['structure']:
                direct_unbound.append(receipt)
                continue
        elif kind == 'carry_return':
            if receipt.get('structure') != project['structure']:
                continue
        else:
            continue
        if receipt.get('ambiguous') or not receipt.get('authorized', True):
            ambiguous.append(receipt)
        elif kind == 'carry_return' and receipt.get('debt_dirt') is None:
            available = debt_available.get(str(settlement)) if isinstance(debt_available, dict) else None
            (debt_unavailable if available is not True else insufficient).append(receipt)
        elif kind == 'carry_return' and receipt['debt_dirt'] < receipt.get('dirt', 0):
            insufficient.append(receipt)
        else:
            eligible.append(receipt)
    witnessed = sum(receipt.get('dirt', 0) for receipt in eligible)
    unavailable = []
    if receipts is None:
        unavailable.append('soil_bank_receipts')
    if not isinstance(settlement_banks, dict) or str(settlement) not in settlement_banks \
            or settlement_banks.get(str(settlement)) is None:
        unavailable.append('authorized_banks')
    if not isinstance(debt_available, dict) or str(settlement) not in debt_available \
            or debt_available.get(str(settlement)) is not True:
        unavailable.append('carry_pending')
    if not isinstance(known_banks, (list, tuple, set)):
        unavailable.append('bank_preimage')
    if surplus == 0:
        returned, reason = True, 'soil_fully_consumed'
    elif carry.get('minecraft:dirt', 0):
        returned, reason = False, 'soil_surplus_still_in_builder_carry'
    elif witnessed >= surplus:
        returned, reason = True, 'soil_surplus_witnessed_at_authorized_bank'
    elif bank_unknown:
        returned, reason = False, 'soil_surplus_unproven_bank_preimage_unknown'
        if 'bank_preimage' not in unavailable:
            unavailable.append('bank_preimage')
    elif debt_unavailable:
        returned, reason = False, 'soil_surplus_unproven_carry_debt_unavailable'
        if 'carry_pending' not in unavailable:
            unavailable.append('carry_pending')
    elif direct_unbound:
        returned, reason = False, 'soil_surplus_unproven_no_same_frame_cut_credit'
        unavailable.append('same_frame_structure_cut_credit')
    elif ambiguous:
        returned, reason = False, 'soil_surplus_unproven_ambiguous_concurrent_change'
    elif witnessed or insufficient:
        returned, reason = False, 'soil_surplus_unproven_insufficient_witnessed_destination'
    else:
        returned, reason = False, 'soil_surplus_unproven_no_authorized_bank_witness'
    checks = {'committed': record['snapshot']['state'] == 'committed',
              'receiving_stock': bool(receiving), 'real_soil_cut': cut > 0,
              'soil_surplus_returned': returned}
    return {'status': 'PASS' if all(checks.values()) else 'FAIL', 'checks': checks,
            'project': project, 'structure_key': key, 'structure_origin': record['snapshot']['origin'],
            'building': building, 'soil_cut': cut, 'soil_consumed': consumed,
            'soil_surplus': surplus, 'soil_reason': reason,
            'soil_witnessed_dirt': witnessed, 'soil_receipts': eligible,
            'soil_unavailable_fields': unavailable,
            'builder_carry': carry, 'receiving_banks': receiving}


def audit_growth(before, after, names, out, binary, config, source_world, probe_world, reconcile):
    """Gate finalizer; probe the immutable baseline, never the mutated final world."""
    archive = out / 'journal-witness'
    end = after['dimensions'][DIMENSION]['tick']
    positions = {tuple(value['pos']) for _, _, _, entries in batches(archive, before['checkpoint_tick'], end)
                 for kind, value in entries if kind == 'Block'}
    preimages = {}
    if positions:
        physical = probe_world(binary, config, source_world, positions, out / 'gathering-preimages.json')
        if not physical['source_unchanged'] or physical['checkpoint_tick'] != before['checkpoint_tick']:
            raise ValueError('gathering preimages do not match the immutable accounting baseline')
        preimages = {(r['x'], r['y'], r['z']): r['state'] for r in physical['blocks']}
    registry = Path(__file__).resolve().parents[2] / 'data/vanilla/reports/blocks.json'
    states = {state['id']: (name, state.get('properties', {}))
              for name, block in json.loads(registry.read_text()).items() for state in block['states']}
    import tomllib
    acceleration = tomllib.loads(config.read_text())['test_acceleration']['gathering_yield']
    if int(acceleration) != acceleration:
        raise ValueError('D54 observer requires an integral configured yield')
    registries = json.loads((registry.parent / 'registries.json').read_text())
    entity_types = {entry['protocol_id']: name
                    for name, entry in registries['minecraft:entity_type']['entries'].items()}
    observer = observe(before, archive, end, names, states, preimages, int(acceleration), entity_types)
    observer['block_registry_sha256'] = hashlib.sha256(registry.read_bytes()).hexdigest()
    observer['configured_gathering_yield'] = acceleration
    (out / 'gathering-receipts.json').write_text(json.dumps(observer, indent=2) + '\n')
    result = full_balance(reconcile(before, after, names, required_items={'minecraft:dirt'}), observer)
    run = json.loads((out / 'run.json').read_text())
    stores = []
    if run['snapshots']:
        initial_stores = {tuple(b['min']) for town in run['snapshots'][0]['settlements']
                          for b in town['buildings'] if b['kind'] == 'storage'}
        stores = [b for town in run['snapshots'][-1]['settlements'] for b in town['buildings']
                  if b['kind'] == 'storage' and tuple(b['min']) not in initial_stores]
    result['warehouse_proofs'] = [warehouse_proof(b, projects=observer['project_structures'],
        records=result['structure_records'], after_audit=after, after_custody=result['after'], names=names,
        observed=observer)
        for b in stores]
    return result
