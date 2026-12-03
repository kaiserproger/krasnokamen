"""Evidence consumers for private owner battle legs. No instrumented live emitters.

Frozen simulation, published WAL and stopped checkpoints witness server state.
An offscreen PNG at a known server tick is not an atomic renderer-phase sample.
"""
from __future__ import annotations

import importlib.util
from itertools import islice
import json
import math
from pathlib import Path
import re
import subprocess

from . import runtime, wal_frame
from .battle_owner_acceptance import HUSK, NUMBER, digest, pin_path, require, write_json
from .backends.battle_recovery import _visit, fold_battle


def preimage(run, name, candidate):
    path = run.binary(name)
    pin = run.result['inputs'][name]
    require(digest(path) != digest(candidate) and re.fullmatch(r'[0-9a-f]{64}', pin.get('reversal_sha256', ''))
            and pin.get('preimage_of_sha256') == digest(candidate),
            f'{name}: supply distinct candidate/preimage pins and the candidate and fix-only reversal hashes')
    return path


class BattleJournal:
    """Read only published, CRC-checked battle images while the world is frozen."""

    def __init__(self, leg, *, after=0):
        self.leg = leg
        self.directory = leg.world / 'journal'
        self.tick = after
        self.image = None

    def at(self, elapsed, observe=None):
        def ready():
            for path in sorted(self.directory.glob('batch-*.bin')):
                span = wal_frame.span(path.name)
                if span is None or span[1] <= self.tick:
                    continue
                self.leg.run.remaining(1)
                frame = wal_frame.read(path)
                for line in frame.payload.splitlines():
                    if b'"Battle' not in line:
                        continue
                    for dimension, entry in _visit(json.loads(line)):
                        if dimension not in ('Overworld', 'minecraft:overworld') or not (
                                'Battle' in entry or 'BattlePatch' in entry):
                            continue
                        self.image = fold_battle(self.image, entry)
                        battle = self.image['battle']
                        if not battle['running']:
                            continue
                        require(frame.lo == frame.hi, 'cannot attribute a battle image to a single server tick')
                        if observe is not None:
                            observe(battle, frame.hi)
                        age = battle['elapsed_ticks']
                        require(age <= elapsed, f'battle advanced past frozen sample: {age} > {elapsed}')
                        if age == elapsed:
                            self.tick = frame.hi
                            return True, (frame.hi, self.image)
                self.tick = frame.hi
            return False, None

        return runtime.wait_for_path_condition(self.directory / 'published', self.leg.run.remaining(60),
                                               ready, self.leg.process)


def action(fighter, name):
    state = fighter['action']
    return state.get(name) if isinstance(state, dict) else None


def fighter_at(battle, wire_id):
    combat = battle['combat']
    try:
        index = combat['ids'].index(wire_id)
    except ValueError:
        return None
    return combat['fighters'][index]


def horizontal_distance(a, b):
    return math.hypot(a[0] - b[0], a[2] - b[2])


def stab_subjects(leg, nearby, previous, battle, roster, target):
    formation = battle['formation']
    blue = {member['id'] for member in formation['members']
            if formation['regiments'][member['regiment']]['spec']['faction'] == 2}
    for entity in sorted(nearby, key=lambda row: math.dist(row['pos'], target)):
        wire = entity['id']
        if wire not in previous or wire not in blue or horizontal_distance(entity['pos'], previous[wire]) <= .05:
            continue
        fighter = fighter_at(battle, wire)
        windup = action(fighter, 'Windup') if fighter is not None else None
        if (not windup or windup['weapon'] != 'Spear' or
                not windup['start'] < battle['elapsed_ticks'] <= windup['start'] + 11):
            continue
        identity = leg.resolve_entity(entity)
        if identity in roster:
            yield identity, wire, windup, previous[wire], entity['pos'], fighter


def stab_pair(leg, cameras, identity, wire, tick, elapsed, fighter):
    pos = list(map(float, re.findall(NUMBER, leg.data(identity, 'Pos'))))
    yaw, pitch = map(float, re.findall(NUMBER, leg.data(identity, 'Rotation')))
    stack = leg.data(identity, 'equipment.mainhand')
    require(re.search(r'\bid:\s*"minecraft:[a-z_]+_spear"', stack), f'{identity}: not holding a spear: {stack}')
    yaw_rad = math.radians(yaw)
    right = (-math.cos(yaw_rad), -math.sin(yaw_rad))
    forward = (-math.sin(yaw_rad), math.cos(yaw_rad))
    x, y, z = pos
    target = (x, y + 1.25, z)
    for flank, longitudinal, height in ((2.7, 1.1, .65), (2.7, -.8, .7), (3.2, .25, 1.25)):
        body = (x + flank * right[0] + longitudinal * forward[0], y + height,
                z + flank * right[1] + longitudinal * forward[1])
        states = [camera.pose(body, target) for camera in cameras]
        rays = [state['looking_at'] for state in states]
        if not all(ray['kind'] == 'entity' and ray['entity']['id'] == wire and
                   math.dist(ray['entity']['pos'], pos) < .25 for ray in rays):
            continue
        views = {}
        for role, camera, state in zip(('candidate', 'preimage'), cameras, states):
            proof = camera.shot(camera.root / f'frame-{elapsed:04d}.png')
            views[role] = {'client_tick_before_shot': state['ticks'], 'camera': state['player'],
                           'ray': state['looking_at'], **proof}
        return {'uuid': identity, 'wire_id': wire, 'server_tick': tick, 'battle_elapsed': elapsed,
                'pos': pos, 'rotation': [yaw, pitch], 'mainhand': stack,
                'server_fighter_action': fighter['action'], 'views': views}


def stab(run):
    control = preimage(run, 'HORIZON_PREIMAGE', run.client)
    with run.leg('stab') as leg:
        leg.terrain()
        cameras = [leg.client('candidate', 'CamFix', run.client), leg.client('preimage', 'CamOld', control)]
        roster = leg.stage(cameras[0])
        pose = leg.scene['stab_camera']
        for camera in cameras:
            camera.pose(pose['body'], pose['target'], ready=True)
        clock = leg.start_frozen()
        cursor = BattleJournal(leg)
        limit = leg.scene['budgets']['stab_battle_ticks']
        samples = leg.result['matched_pairs'] = []
        elapsed = 130
        leg.step(cameras[0], elapsed)
        cursor.at(elapsed)
        previous = {e['id']: e['pos'] for e in cameras[0].entities(26)}
        subject = None
        while elapsed + 4 + 23 <= limit:
            elapsed += 4
            game_time = leg.step(cameras[0], 4)
            tick, image = cursor.at(elapsed)
            nearby = cameras[0].entities(26)
            attempted_pose = False
            for subject in islice(stab_subjects(leg, nearby, previous, image['battle'], roster, pose['target']), 4):
                identity, wire, _, _, _, fighter = subject
                attempted_pose = True
                pair = stab_pair(leg, cameras, identity, wire, tick, elapsed, fighter)
                if pair is not None:
                    samples.append(pair)
                    break
            if samples:
                break
            if attempted_pose:
                for camera in cameras:
                    camera.pose(pose['body'], pose['target'])
            previous = {e['id']: e['pos'] for e in nearby}
        require(samples, 'no moving blue roster spearman with an unobstructed matched windup view in the bounded window')
        identity, wire, windup, previous_pos, observed_pos, _ = subject
        leg.result['approach'] = {'uuid': identity, 'wire_id': wire, 'client_positions': [previous_pos, observed_pos],
                                  'battle_elapsed': [elapsed - 4, elapsed], 'windup': windup}
        require(leg.gametime() == game_time == (clock + elapsed) % (2**31 - 1),
                'simulation advanced during the first matched screenshot pair')
        write_json(leg.root / 'evidence.json', leg.result)
        for sample_elapsed in (windup['start'] + 12, windup['start'] + 24):
            game_time = leg.step(cameras[0], sample_elapsed - elapsed)
            elapsed = sample_elapsed
            tick, image = cursor.at(elapsed)
            fighter = fighter_at(image['battle'], wire)
            require(fighter is not None, f'{identity}: no longer a combatant at battle tick {elapsed}')
            pair = stab_pair(leg, cameras, identity, wire, tick, elapsed, fighter)
            require(pair is not None, f'{identity}: no unobstructed matched weapon-side pair at battle tick {elapsed}')
            samples.append(pair)
            require(leg.gametime() == game_time == (clock + elapsed) % (2**31 - 1),
                    'simulation advanced during the matched screenshot pair')
            write_json(leg.root / 'evidence.json', leg.result)
        require(any(horizontal_distance(samples[0]['pos'], sample['pos']) > .05 for sample in samples[1:]),
                f'{identity}: same roster fighter did not move between matched PNG pairs')
        leg.result['end'] = leg.cmd('battle pause', r'Battle paused tick=\d+').group()
    return {'status': 'unproven', 'matched_png_pairs': len(samples), 'uuid': identity,
            'error': 'matched moving roster PNGs and server combat states retained at exact frozen ticks; '
                     'Horizon does not expose the interpolated arm, weapon, or swing phase rendered in each PNG'}


def decode(run, binary, world, artifact):
    with artifact.open('x') as out, artifact.with_suffix('.log').open('x') as log:
        subprocess.run([str(binary), str(world)], stdout=out, stderr=log, check=True, timeout=run.remaining(60))
    value = json.loads(artifact.read_text())
    return value, {'path': str(artifact), 'sha256': digest(artifact), 'checkpoint_tick': value['checkpoint_tick']}


def stopped(run):
    decoder = run.binary('BATTLE_STATE_DECODER')
    world = pin_path(run.args.stopped_battle_source, 'STOPPED_BATTLE_SOURCE', directory=True)
    note = run.args.stopped_battle_note
    require(note and note.strip(), 'disclose the exact stopped fixture origin/limitations with --stopped-battle-note')
    inventory = run.world_inventory(world)
    receipt_dir = run.out / 'stopped-input'
    receipt_dir.mkdir(exist_ok=True)
    path = receipt_dir / 'battle.json'
    if path.exists():
        state = json.loads(path.read_text())
        claim = {'path': str(path), 'sha256': digest(path), 'checkpoint_tick': state['checkpoint_tick']}
    else:
        state, claim = decode(run, decoder, world, path)
    require(digest(world / 'native/state.redb') == inventory['native/state.redb'] and
            digest(world / 'checkpoint.marker') == inventory['checkpoint.marker'],
            'stopped fixture changed between inventory and checkpoint read')
    require(state['image']['battle']['running'], 'fixture is not a checkpoint of an in-progress battle')
    claim.update(origin=note, world=run.world_receipts[str(world)])
    return decoder, world, state, claim


def members(state, regiment_id):
    image = state['image']
    battle = image['battle']
    formation = battle['formation']
    row = next(((i, r) for i, r in enumerate(formation['regiments']) if r['spec']['id'] == regiment_id), None)
    require(row is not None, f'checkpoint does not contain regiment {regiment_id}')
    index, regiment = row
    fighters = dict(zip(battle['combat']['ids'], battle['combat']['fighters'], strict=True))
    bodies = {e['wire_id']: e for e in state['entities']}
    targets = {wire: target for wire, target, _ in image['columns']}
    removed = set(image['removed'])
    cohort = {}
    for row in formation['members'][regiment['start']:regiment['start'] + regiment['len']]:
        wire = row['id']
        require(row['regiment'] == index, f'wrong regiment for wire entity {wire}')
        if wire in removed:
            continue
        body = bodies[wire]
        identity = body['uuid']
        require(identity not in cohort, f'duplicate soldier {identity}')
        cohort[identity] = {'member': row, 'fighter': fighters[wire], 'body': body, 'target': targets.get(wire)}
    return regiment, cohort


def fighting(cohort):
    return {uid: m for uid, m in cohort.items() if not (m['member']['wounded'] or m['member']['routing'])}


def sword(item):
    return re.search(r'\bid:\s*"minecraft:[a-z_]+_sword"', item) is not None


def bow(item):
    return re.search(r'\bid:\s*"minecraft:bow"', item) is not None


def toward(before, after, enemy):
    dx, dz = enemy[0] - before[0], enemy[2] - before[2]
    length = math.hypot(dx, dz)
    require(length > 0, 'enemy front coincides with subject')
    return ((after[0] - before[0]) * dx + (after[2] - before[2]) * dz) / length


def live_rows(leg, camera, identities, *, wires, mounted=False, saved=None):
    """Server UUID and held item, plus Horizon's matching observed wire body."""
    rows = {}
    for identity in identities:
        pos = list(map(float, re.findall(NUMBER, leg.data(identity, 'Pos'))))
        kind = 'minecraft:horse' if mounted else HUSK
        mainhand = None if mounted else leg.data(identity, 'equipment.mainhand')
        body = (pos[0] + 4, pos[1] + .8, pos[2] - 3)
        camera.pose(body, (pos[0], pos[1] + 1, pos[2]), ready=True)
        camera.ctl('wait', 20)
        nearby = camera.entities(12, kind)
        # A frozen client can retain the preceding tick's interpolated pose.
        # The checkpoint binds UUID to wire ID; reuse that ID only inside this session.
        visible = [row for row in nearby if math.dist(row['pos'], pos) < 1.0 and
                   row['id'] == wires[identity]]
        require(len(visible) == 1, f'{identity}: client did not observe the matching UUID at '
                f'{pos}; nearby {kind} candidates: {nearby}')
        distance = math.dist(visible[0]['pos'], pos)
        rows[identity] = {'pos': pos, 'wire_id': visible[0]['id'], 'mainhand': mainhand,
                          'client_server_distance': distance, 'client_entity': visible[0]}
        if saved is not None:
            checkpoint = saved[identity]
            rotation = list(map(float, re.findall(NUMBER, leg.data(identity, 'Rotation'))))
            yaw, pitch = rotation
            saved_yaw, saved_pitch = checkpoint['rotation']
            held = re.search(r'\bid:\s*"([^"]+)"', mainhand) if mainhand is not None else None
            require(checkpoint['uuid'] == identity and checkpoint['kind'] == kind and
                    math.dist(pos, checkpoint['pos']) < 1e-4 and
                    abs(math.remainder(yaw - saved_yaw, 360)) < 1e-4 and abs(pitch - saved_pitch) < 1e-4 and
                    (held[1] if held else None) == checkpoint['mainhand'],
                    f'{identity}: frozen live pose or mainhand differs from saved checkpoint: '
                    f'{pos=}, {rotation=}, {mainhand=}, {checkpoint=}')
            rows[identity].update(rotation=rotation, saved_checkpoint_entity=checkpoint)
    return rows


def check_dry_bow(leg, cursor, wire, start, elapsed):
    rows = leg.result['dry_bow_ticks'] = []

    def observe(battle, tick):
        age = battle['elapsed_ticks']
        if age <= start:
            return
        fighter = fighter_at(battle, wire)
        regiment = next(r for r in battle['formation']['regiments'] if r['spec']['id'] == 103)
        require(age == start + len(rows) + 1 and regiment['spec']['order'] == 'Hold' and fighter is not None and
                fighter['weapon'] == 'Bow' and fighter['arrows'] == 0 and action(fighter, 'Guard') is not None,
                f'preimage did not stay dry bow/idle Hold at battle tick {age}: {fighter}')
        rows.append({'server_tick': tick, 'battle_elapsed': age, 'order': 'Hold',
                     'weapon': fighter['weapon'], 'arrows': fighter['arrows'], 'action': fighter['action']})

    cursor.at(elapsed, observe)
    require(len(rows) == elapsed - start, 'preimage did not record every bounded battle step')


def find_sword_windup(leg, camera, cursor, wire, start, budget, ignore):
    elapsed = start
    while elapsed - start < budget:
        step = min(5, budget - (elapsed - start))
        leg.step(camera, step)
        elapsed += step
        tick, image = cursor.at(elapsed)
        fighter = fighter_at(image['battle'], wire)
        require(fighter is not None and fighter['weapon'] == 'Sword' and fighter['arrows'] == 0,
                f'tracked archer is no longer a dry sword fighter at battle tick {elapsed}')
        formation = image['battle']['formation']
        regiment = next(i for i, r in enumerate(formation['regiments']) if r['spec']['id'] == 103)
        members = (m['id'] for m in formation['members'] if m['regiment'] == regiment)
        for candidate in members:
            if candidate in ignore:
                continue
            fighter = fighter_at(image['battle'], candidate)
            if fighter is None or fighter['weapon'] != 'Sword' or fighter['arrows'] != 0:
                continue
            windup = action(fighter, 'Windup')
            if windup is not None and windup['weapon'] == 'Sword' and start <= windup['start'] < elapsed <= windup['start'] + 10:
                target = windup['target']
                member = next((m for m in formation['members'] if m['id'] == target), None)
                if (member is None or target in image['removed'] or
                        formation['regiments'][member['regiment']]['spec']['faction'] != 1):
                    continue
                leg.result['located_windup'] = {'server_tick': tick, 'battle_elapsed': elapsed,
                                                'wire_id': candidate, 'action': windup}
                return elapsed - start
    raise ValueError(f'no dry-regiment sword Windup within {budget} simulated battle ticks')


def run_archer_leg(run, name, world, server, decoder, fixture, subject, start, ticks, *,
                   audit_dry_bow=False, seek_windup=False, audit_stall=False, ignore_windups=frozenset()):
    tracked = {subject['uuid']: subject}
    with run.leg(name, stopped_world=world, server=server) as leg:
        leg.result['fixture'] = fixture
        leg.terrain()
        camera = leg.client('candidate', 'CamSpec', run.client)
        require(tracked.keys() <= leg.roster(), 'tracked archer UUID missing from restored actual roster')
        leg.result['live_before'] = live_rows(leg, camera, tracked, saved=tracked,
                                              wires={subject['uuid']: subject['wire_id']})
        leg.start_frozen(strict_ground=False)
        if seek_windup or audit_dry_bow:
            cursor = BattleJournal(leg, after=fixture['checkpoint_tick'])
        if seek_windup:
            ticks = find_sword_windup(leg, camera, cursor, subject['wire_id'], start, ticks, ignore_windups)
        else:
            leg.step(camera, ticks)
        leg.result['end'] = leg.cmd('battle pause', r'Battle paused tick=\d+').group()
        if not seek_windup:
            leg.result['live_after'] = live_rows(leg, camera, tracked,
                                                 wires={subject['uuid']: subject['wire_id']})
        if not seek_windup and (audit_dry_bow or
                                (audit_stall and bow(leg.result['live_after'][subject['uuid']]['mainhand']))):
            if not audit_dry_bow:
                cursor = BattleJournal(leg, after=fixture['checkpoint_tick'])
            check_dry_bow(leg, cursor, subject['wire_id'], start, start + ticks)
        leg.result['simulated_ticks'] = ticks
    decoded, proof = decode(run, decoder, leg.world, leg.root / 'stopped-battle.json')
    decoded_body = next((e for e in decoded['entities'] if e['uuid'] == subject['uuid']), None)
    require(decoded_body is not None and decoded_body['wire_id'] == subject['wire_id'],
            f'{name}: tracked archer UUID changed wire identity')
    leg.result['stopped'] = proof
    write_json(leg.root / 'evidence.json', leg.result)
    require(decoded['image']['battle']['elapsed_ticks'] == start + ticks,
            f'{name}: stopped battle clock does not match the authorized step window')
    return decoded, leg


def stopped_sword_fighter(state, uid):
    _, cohort = members(state, 103)
    row = fighting(cohort).get(uid)
    require(row is not None and row['fighter']['weapon'] == 'Sword' and row['fighter']['arrows'] == 0,
            f'{uid}: stopped checkpoint lost the dry sword fighter')
    return row


def stopped_enemy(state, wire):
    image = state['image']
    formation = image['battle']['formation']
    member = next((m for m in formation['members'] if m['id'] == wire), None)
    require(member is not None and wire not in image['removed'] and
            formation['regiments'][member['regiment']]['spec']['faction'] == 1,
            f'Windup target {wire} is not a surviving opposing roster soldier')
    fighter = fighter_at(image['battle'], wire)
    require(fighter is not None and fighter['slain'] is None,
            f'Windup target {wire} has no living fighter state')
    body = next((e for e in state['entities'] if e['wire_id'] == wire), None)
    require(body is not None, f'no native body for Windup target {wire}')
    return body


def archer(run, *, assertion=None):
    decoder, world, initial, fixture = stopped(run)
    # The owner's red/blue numbering and exact 300-fighter archer regiment
    # are pinned to the disclosed 1500-per-side stopped battle, not guessed
    # from a client camera sample of a mixed group.
    regiment, cohort = members(initial, 103)
    live = fighting(cohort)
    require(regiment['spec']['order'] == 'Hold' and not regiment['morale']['broken'] and len(live) == 300 and
            all(m['fighter']['arrows'] == 0 and m['fighter']['arms']['stowed'][1] == 'BowSword'
                for m in live.values()), 'fixture does not contain the intact all-quivers-empty Hold regiment')
    require(regiment['enemy'] is not None and regiment['gap'] > 6.0, 'no out-of-swap-range enemy front')
    enemy = regiment['enemy']
    bows = [(uid, m) for uid, m in live.items() if m['fighter']['weapon'] == 'Bow' and
            (m['target'] is None or m['target']['distance'] > 6.0)]
    bows.sort(key=lambda pair: math.dist(pair[1]['body']['pos'], enemy))
    require(bows, 'checkpoint has no living bow-in-hand subject')
    uid, subject = bows[0][0], bows[0][1]['body']
    start = initial['image']['battle']['elapsed_ticks']
    def reproduced_stall(state, leg):
        reg_old, old = members(state, 103)
        old_before, old_after = (leg.result[key][uid] for key in ('live_before', 'live_after'))
        return (reg_old['spec']['order'] == 'Hold' and uid in fighting(old) and
                old[uid]['fighter']['arrows'] == 0 and old[uid]['fighter']['weapon'] == 'Bow' and
                bow(old_before['mainhand']) and bow(old_after['mainhand']) and
                math.dist(old_after['pos'], old_before['pos']) < .25 and
                math.dist(old_after['client_entity']['pos'], old_before['client_entity']['pos']) < .25 and
                len(leg.result.get('dry_bow_ticks', ())) == 80)

    if assertion is None:
        control = preimage(run, 'ARCHER_PREIMAGE', run.server)
        baseline, left = run_archer_leg(run, 'archer-preimage', world, control, decoder, fixture, subject, start, 80,
                                        audit_dry_bow=True)
        require(reproduced_stall(baseline, left), 'preimage did not reproduce spent bow/idle Hold')
    switched, right = run_archer_leg(run, 'archer-advance', world, run.server, decoder, fixture, subject, start, 80,
                                     audit_stall=assertion is not None)
    if assertion is not None and reproduced_stall(switched, right):
        run.assertion(assertion, False, 'same dry archer stood in Hold with its bow for 80 battle ticks')
    reg_new, new = members(switched, 103)
    new_live = fighting(new)
    new_before, new_after = (right.result[key][uid] for key in ('live_before', 'live_after'))
    require(reg_new['spec']['order'] in ('Advance', 'Pursue') and uid in new_live and
            all(m['fighter']['arrows'] == 0 and m['fighter']['weapon'] == 'Sword' for m in new_live.values()) and
            bow(new_before['mainhand']) and sword(new_after['mainhand']) and
            toward(new_before['pos'], new_after['pos'], enemy) > 1.0 and
            toward(new_before['client_entity']['pos'], new_after['client_entity']['pos'], enemy) > 1.0,
            'candidate did not turn the dry Hold line into advancing sword fighters')
    # The journal locates a frozen windup; stopped checkpoints prove combat
    # state and server equipment, while Horizon proves matched entity presence.
    budget = run.scene['budgets']['archer_battle_ticks']
    incomplete = []
    for attempt in range(4):
        suffix = '' if attempt == 0 else f'-{attempt + 1}'
        winding, windup_leg = run_archer_leg(
            run, f'archer-windup{suffix}', right.world, run.server, decoder,
            right.result['stopped'], new[uid]['body'], start + 80, budget - 80 - 10,
            seek_windup=True, ignore_windups={row['wire_id'] for row in incomplete})
        located = windup_leg.result['located_windup']
        combat_body = next((e for e in winding['entities'] if e['wire_id'] == located['wire_id']), None)
        require(combat_body is not None, 'located Windup wire has no stopped UUID body')
        combat_uid = combat_body['uuid']
        windup_fighter = stopped_sword_fighter(winding, combat_uid)
        windup = action(windup_fighter['fighter'], 'Windup')
        require(windup == located['action'] and combat_body['mainhand'].endswith('_sword'),
                'stopped sword Windup does not match the located action and server held sword')
        target = stopped_enemy(winding, windup['target'])
        impact_elapsed = windup['start'] + 11  # The sword strikes at start+10; elapsed counts completed ticks.
        recovery_ticks = impact_elapsed - located['battle_elapsed']
        require(0 < recovery_ticks <= 10 and impact_elapsed <= start + budget, 'invalid sword impact step budget')
        recovered, recover_leg = run_archer_leg(
            run, f'archer-recover{suffix}', windup_leg.world, run.server, decoder,
            windup_leg.result['stopped'], combat_body, located['battle_elapsed'], recovery_ticks)
        recover_fighter = stopped_sword_fighter(recovered, combat_uid)
        recovery = action(recover_fighter['fighter'], 'Recover')
        after_target = stopped_enemy(recovered, windup['target'])
        target_fighter = fighter_at(recovered['image']['battle'], windup['target'])
        completed = recovery == {'until': windup['start'] + 21}
        matched = (target['uuid'] == after_target['uuid'] and
                   sword(recover_leg.result['live_after'][combat_uid]['mainhand']))
        if completed and matched:
            break
        stagger = action(recover_fighter['fighter'], 'Stagger')
        require(matched and stagger is not None and
                target_fighter['block'] == [located['wire_id'], windup['start'] + 10],
                f'unexpected post-Windup state: {recover_fighter["fighter"]["action"]}')
        incomplete.append({'wire_id': located['wire_id'], 'uuid': combat_uid,
                           'target_uuid': after_target['uuid'], 'target_block': target_fighter['block'],
                           'post_impact': recover_fighter['fighter']['action']})
    else:
        require(False, f'no located sword Windup completed the expected Recover: {incomplete}')
    if assertion is not None:
        run.assertion(assertion, True, None)
    return {'status': 'passed', 'regiment': 103, 'uuid': uid, 'combat_uuid': combat_uid, 'source': fixture,
            'incomplete_windups': incomplete,
            'sword_combat': {'target_uuid': target['uuid'], 'windup': windup, 'recover': recovery,
                             'impact_battle_tick': impact_elapsed - 1,
                             'windup_checkpoint': windup_leg.result['stopped'],
                             'recover_checkpoint': recover_leg.result['stopped']}}


def run_cavalry_leg(run, name, server, decoder, world, fixture, broken_id, rider, horse, enemy, saved):
    ticks = run.scene['budgets']['cavalry_battle_ticks']
    wires = {uid: saved[uid]['wire_id'] for uid in (rider, horse)}
    with run.leg(name, stopped_world=world, server=server) as leg:
        leg.result['fixture'] = fixture
        leg.terrain()
        camera = leg.client('candidate', 'CamSpec', run.client)
        require({rider, horse}.issubset(leg.roster()), 'rider/horse absent from the real roster')
        before = leg.result['live_before'] = {
            **live_rows(leg, camera, [rider], saved=saved, wires=wires),
            **live_rows(leg, camera, [horse], mounted=True, saved=saved, wires=wires),
        }
        leg.start_frozen(strict_ground=False)
        leg.step(camera, ticks)
        leg.result['end'] = leg.cmd('battle pause', r'Battle paused tick=\d+').group()
        after = leg.result['live_after'] = live_rows(leg, camera, [horse], mounted=True, wires=wires)
        leg.result['simulated_ticks'] = ticks
    final, proof = decode(run, decoder, leg.world, leg.root / 'stopped-battle.json')
    leg.result['stopped'] = proof
    write_json(leg.root / 'evidence.json', leg.result)
    end_broken, end_group = members(final, broken_id)
    mounts = {e['uuid']: e for e in final['entities'] if e['kind'] == 'minecraft:horse'}
    require(end_broken['morale']['broken'] and end_group[rider]['member']['rallied'] and
            not end_group[rider]['member']['routing'] and end_broken['spec']['order'] == 'Advance' and
            rider in mounts[horse]['riders'] and mounts[horse]['wire_id'] == wires[horse],
            'mounted broken/rallied Advance identity or conditions did not persist to the end of the window')
    return {'directed': toward(before[horse]['pos'], after[horse]['pos'], enemy),
            'horizontal': horizontal_distance(before[horse]['pos'], after[horse]['pos']),
            'client_directed': toward(before[horse]['client_entity']['pos'],
                                      after[horse]['client_entity']['pos'], enemy),
            'client_horizontal': horizontal_distance(before[horse]['client_entity']['pos'],
                                                     after[horse]['client_entity']['pos'])}


def cavalry(run, *, assertion=None):
    decoder, world, initial, fixture = stopped(run)
    broken_id = 0
    regiment, broken = members(initial, broken_id)
    horses = {uid: entity for entity in initial['entities'] if entity['kind'] == 'minecraft:horse'
              for uid in entity['riders']}
    rider = '51f2fd12-d5e3-48ae-aeb7-790d5a08ba11'
    require(rider in broken and rider in horses and broken[rider]['member']['rallied'] and
            not broken[rider]['member']['routing'] and regiment['morale']['broken'] and
            regiment['spec']['order'] == 'Advance' and regiment['enemy'] is not None,
            'fixture lacks the identified mounted broken/rallied Advance rider and enemy front')
    horse = horses[rider]['uuid']
    ids = {rider, horse}
    saved = {e['uuid']: e for e in initial['entities'] if e['uuid'] in ids}
    baselines = {}
    if assertion is None:
        control = preimage(run, 'CAVALRY_PREIMAGE', run.server)
        baseline = run_cavalry_leg(run, 'cavalry-preimage', control, decoder, world, fixture,
                                   broken_id, rider, horse, regiment['enemy'], saved)
        require(baseline['horizontal'] <= .25 and baseline['client_horizontal'] <= .25,
                f'expected stalled preimage: {baseline}')
        baselines['preimage'] = baseline
    candidate = run_cavalry_leg(run, 'cavalry-candidate', run.server, decoder, world, fixture,
                                broken_id, rider, horse, regiment['enemy'], saved)
    if assertion is not None and (candidate['horizontal'] <= .25 or candidate['client_horizontal'] <= .25):
        run.assertion(assertion, False, f'same mounted rallied Advance rider stayed stalled: {candidate}')
    require(candidate['directed'] > .5 and candidate['client_directed'] > .5,
            f'expected returning candidate on server and client: {candidate}')
    if assertion is not None:
        run.assertion(assertion, True, None)
    return {'status': 'passed', 'ticks': run.scene['budgets']['cavalry_battle_ticks'],
            'rider_to_horse': {rider: horse},
            'intact_positive_control': 'not present in this stopped fixture; retained in focused real-tick suite',
            'directed_blocks': {**baselines, 'candidate': candidate}}


def archive_class():
    source = runtime.REPO_ROOT / 'tools' / 'battle' / 'run-battle.py'
    spec = importlib.util.spec_from_file_location('owner_battle_archive', source)
    module = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(module)
    return module.WalArchive, source


def recorded_battle_tick(frame):
    def rows(entries):
        for entry in entries:
            if 'Dimension' in entry:
                row = entry['Dimension']
                if row['dimension'] in ('Overworld', 'minecraft:overworld'):
                    yield from rows(row['entries'])
            if 'Battle' in entry:
                yield json.loads(entry['Battle']['value'])
            if 'BattlePatch' in entry and 'header' in entry['BattlePatch']['value']:
                yield entry['BattlePatch']['value']['header']
    snapshots = [row['battle']['formation']['tick'] for row in rows(frame.entries()) if row['battle']['running']]
    require(len(snapshots) <= 1, f'ambiguous overworld battle tick in WAL batch {frame.lo}–{frame.hi}')
    return snapshots[0] if snapshots else None


def wal(run):
    census = run.binary('WAL_CENSUS')
    archive_type, source = archive_class()
    with run.leg('wal') as leg:
        leg.terrain()
        camera = leg.client('candidate', 'CamSpec', run.client)
        leg.stage(camera)
        directory = leg.root / 'wal-archive'
        archive = archive_type(leg.world / 'journal', directory)
        try:
            before = leg.start_frozen()
            after = leg.step(camera, 400)
            leg.result['simulation_clock'] = [before, after]
            # Pausing leaves the simulation frozen and creates the next durable
            # boundary. Keep the published immutable files before stop prunes.
            paused = leg.cmd('battle pause', r'Battle paused tick=(\d+)')
            pause_tick = int(paused[1])
            leg.result['end_pause'] = paused.group()
            runtime.wait_for_path_condition(directory / 'last-batch', run.remaining(35),
                lambda: (any(span[1] >= pause_tick - 1 for path in directory.glob('batch-*.bin')
                             if (span := wal_frame.span(path.name))), None), leg.process)
        finally:
            archive.close()
        require(not archive.errors, f'WAL archive failed: {archive.errors}')
        leg.result['archive_code_sha256'] = digest(source)
    candidates = []
    for path in sorted(directory.glob('batch-*.bin'), reverse=True):
        frame = wal_frame.read(path)
        tick = recorded_battle_tick(frame)
        if tick is not None and (not candidates or tick != candidates[-1][3]):
            candidates.append((frame.identity, frame.lo, frame.hi, tick, path))
            if len(candidates) == 400:
                break
    candidates.reverse()
    require(len(candidates) == 400, f'expected 400 active battle ticks in copied WAL; got {len(candidates)}')
    identity, first, _, first_battle, _ = candidates[0]
    require(all(store == identity and lo == hi == first + i and tick == first_battle + i
                for i, (store, lo, hi, tick, _) in enumerate(candidates)),
            'actual WAL batches do not prove an exact contiguous 400-tick battle window')
    bounds = {'warmup': [first, first + 199], 'measured': [first + 200, first + 399]}
    batches = {path.name: digest(path) for _, _, _, _, path in candidates}
    write_json(leg.root / 'wal-range.json', {'world_identity': [x.hex() for x in identity],
                                          'bounds_inclusive': bounds, 'batches_sha256': batches})
    path = leg.root / 'wal-census.json'
    with path.open('x') as out, path.with_suffix('.log').open('x') as log:
        subprocess.run([str(census), str(directory), str(first)], check=True, stdout=out, stderr=log,
                       timeout=run.remaining(60))
    report = json.loads(path.read_text())
    require(report['format'] == 3 and report['warmup_ticks_inclusive'] == bounds['warmup'] and
            report['measured_ticks_inclusive'] == bounds['measured'] and
            report['identity'] == dict(zip(('store', 'branch', 'palette'), (part.hex() for part in identity))) and
            len(report['ticks']) == 400 and report['measured']['batches'] == 200 and
            report['measured']['frame_bytes'] > 0 and report['measured']['native_readback_records'] > 0,
            'offline WAL census disagrees with the pinned archive, window or readback')
    return {'status': 'passed', 'bounds_inclusive': bounds, 'sha256': digest(path),
            'measured_frame_bytes': report['measured']['frame_bytes'],
            'measured_records': report['measured']['native_readback_records']}
