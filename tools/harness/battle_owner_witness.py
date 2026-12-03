"""Evidence consumers for private owner battle legs. No instrumented live emitters.

MCPR packet timestamps witness receipt of a swing but not which interpolated
pose the renderer used. PNGs and command-time brackets are retained; a live
shot is never assigned an atomic render phase by guessing from packet age.
"""
from __future__ import annotations

from concurrent.futures import ThreadPoolExecutor
import importlib.util
import json
import math
from pathlib import Path
import re
import struct
import subprocess
import threading
import uuid
import zipfile

from . import runtime, wal_frame
from .battle_owner_acceptance import HUSK, NUMBER, digest, pin_path, require, write_json
from .wire import read_varint_bytes as varint


def preimage(run, name, candidate):
    path = run.binary(name)
    pin = run.result['inputs'][name]
    require(digest(path) != digest(candidate) and re.fullmatch(r'[0-9a-f]{64}', pin.get('reversal_sha256', ''))
            and pin.get('preimage_of_sha256') == digest(candidate),
            f'{name}: supply distinct candidate/preimage pins and the candidate and fix-only reversal hashes')
    return path


def recording_start(camera):
    # The ctl falls through to Horizon's engine control commands.
    camera.ctl('studio', 'record', 'start', 'owner-battle')
    status = camera.ctl('studio', 'record', 'status')
    require(status.get('active') and not status.get('error'), 'Horizon studio recording did not start')


def recording_stop(camera):
    reply = camera.ctl('studio', 'record', 'stop', timeout=60)
    path = Path(reply['path'])
    if not path.is_absolute():
        path = camera.game / path
    path = path.resolve(strict=True)
    require(path.is_relative_to(camera.root) and path.is_file(), f'non-private Studio recording: {path}')
    camera.evidence['recording'] = {'path': str(path), 'sha256': digest(path)}
    return path


def packets(run):
    return json.loads((run.vanilla / 'reports' / 'packets.json').read_text())['play']['clientbound']


def read_recording(path, ids, watched, remaining):
    """Read only packet evidence needed for roster identity and actual swings."""
    names = ('add_entity', 'remove_entities', 'custom_payload', 'swing_animation', 'move_entity_pos',
             'move_entity_pos_rot')
    ids = {ids[f'minecraft:{name}']['protocol_id']: name for name in names}
    live_ids, ticks, moves, swings = {}, [], [], []
    seen = set()
    current_tick = None
    with zipfile.ZipFile(path) as archive:
        meta = json.loads(archive.read('metaData.json'))
        require(meta['protocol'] == 777 and meta['fileFormat'] == 'MCPR', f'{path}: unexpected replay protocol')
        with archive.open('recording.tmcpr') as stream:
            earlier = -1
            while header := stream.read(8):
                require(len(header) == 8, f'{path}: truncated MCPR header')
                ms, length = struct.unpack('>II', header)
                require(earlier <= ms and 0 < length <= 16 * 1024**2, f'{path}: invalid packet framing')
                earlier = ms
                frame = stream.read(length)
                require(len(frame) == length, f'{path}: truncated packet')
                packet_id, at = varint(frame)
                name = ids.get(packet_id)
                if name == 'custom_payload':
                    size, offset = varint(frame, at)
                    if frame[offset:offset + size] == b'krasnokamen:tick':
                        require(length - offset - size == 16, f'{path}: invalid server tick marker')
                        current_tick, _wall = struct.unpack_from('>QQ', frame, offset + size)
                        require(not ticks or ticks[-1][1] < current_tick, f'{path}: out-of-order server tick marker')
                        remaining(1)
                        ticks.append((ms, current_tick))
                elif name == 'add_entity':
                    wire, offset = varint(frame, at)
                    identity = str(uuid.UUID(bytes=frame[offset:offset + 16]))
                    live_ids[wire] = identity
                    if identity in watched:
                        seen.add(identity)
                elif name == 'remove_entities':
                    count, offset = varint(frame, at)
                    for _ in range(count):
                        wire, offset = varint(frame, offset)
                        live_ids.pop(wire, None)
                elif name in ('swing_animation', 'move_entity_pos', 'move_entity_pos_rot'):
                    wire, offset = varint(frame, at)
                    identity = live_ids.get(wire)
                    if identity not in watched or current_tick is None:
                        continue
                    if name == 'swing_animation':
                        hand, offset = varint(frame, offset)
                        kind, offset = varint(frame, offset)
                        duration, offset = varint(frame, offset)
                        require(offset == length and hand in (0, 1) and kind in (0, 1, 2) and
                                (duration > 0 or kind == 0),
                                f'{path}: invalid swing packet')
                        swings.append({'uuid': identity, 'wire_id': wire, 'server_tick': current_tick,
                                       'ms': ms, 'hand': hand, 'kind': kind, 'duration_ticks': duration})
                    else:
                        _properties, offset = varint(frame, offset)
                        dx, _dy, dz = struct.unpack_from('>hhh', frame, offset)
                        if dx or dz:
                            moves.append({'uuid': identity, 'server_tick': current_tick, 'ms': ms,
                                          'dx': dx / 4096, 'dz': dz / 4096})
    require(ticks, f'{path}: no actual server tick markers; cannot correlate packet evidence')
    return {'ticks': ticks, 'swings': swings, 'movement': moves, 'observed_uuids': sorted(seen)}


def frame_burst(camera, finished, rows):
    """Capture sequential real frames with local tick and recording-time brackets."""
    for index in range(256):
        if finished.is_set():
            return
        before = camera.ctl('studio', 'record', 'status')['elapsed_ms']
        view = camera.ctl('state')
        shot = camera.shot(camera.root / f'frame-{index:03d}.png')
        after = camera.ctl('studio', 'record', 'status')['elapsed_ms']
        rows.append({'client_tick': view['ticks'], 'camera': view['player'], 'ray': view['looking_at'],
                     'elapsed_ms_bracket': [before, after], **shot})


def review_rows(common, traces, frames):
    """Pair the same packet and UUID observations; this is not renderer phase."""
    def key(s):
        return s['uuid'], s['server_tick'], s['hand'], s['duration_ticks']

    by_swing = [{key(s): s for s in trace['swings'] if s['kind'] == 2} for trace in traces]
    reviews = []
    for match in common:
        paired = []
        for rows, starts in zip(frames, by_swing):
            start = starts[match]
            lo = start['ms'] - 200
            hi = start['ms'] + (start['duration_ticks'] + 4) * 50
            visible = [
                {'client_tick': row['client_tick'], 'frame': row['path'],
                 'relative_to_packet_ms': [a - start['ms'], b - start['ms']]}
                for row in rows
                if row['ray']['kind'] == 'entity' and row['ray']['entity']['id'] == start['wire_id']
                for a, b in [row['elapsed_ms_bracket']] if lo <= b and a <= hi
            ]
            paired.append({'swing_packet': start, 'ray_matched_frames': visible})
        if all(p['ray_matched_frames'] for p in paired):
            reviews.append(dict(zip(('candidate', 'preimage'), paired)))
    return reviews


def stab(run):
    control = preimage(run, 'HORIZON_PREIMAGE', run.client)
    with run.leg('stab', recorders=('CamFix', 'CamOld')) as leg:
        leg.terrain()
        cameras = [leg.client('candidate', 'CamFix', run.client), leg.client('preimage', 'CamOld', control)]
        for camera in cameras:
            recording_start(camera)
        roster = leg.stage(cameras[0])
        pose = leg.scene['stab_camera']
        for camera in cameras:
            camera.pose(pose['body'], pose['target'], ready=True)
        leg.start_frozen()
        # First observe the approach. The remaining bounded interval covers
        # contact with both cameras in the same location on the same server.
        leg.step(cameras[0], 130)
        frames = [[], []]
        finished = threading.Event()
        with ThreadPoolExecutor(max_workers=2) as pool:
            jobs = [pool.submit(frame_burst, camera, finished, rows) for camera, rows in zip(cameras, frames)]
            try:
                leg.step(cameras[0], leg.scene['budgets']['stab_battle_ticks'] - 130)
            finally:
                finished.set()
                try:
                    for job in jobs:
                        job.result()
                finally:
                    for camera, rows in zip(cameras, frames):
                        write_json(camera.root / 'frames.json', rows)
        leg.result['end'] = leg.cmd('battle pause', r'Battle paused tick=\d+').group()
        evidence = []
        for camera, rows in zip(cameras, frames):
            trace = read_recording(recording_stop(camera), packets(run), roster, run.remaining)
            write_json(camera.root / 'wire.json', trace)
            evidence.append(trace)
            require(rows, f'{camera.name}: no moving battle frames')
        first, second = evidence
        def keys(trace):
            moving = {(m['uuid'], m['server_tick']) for m in trace['movement']}
            return {(s['uuid'], s['server_tick'], s['hand'], s['duration_ticks']) for s in trace['swings']
                    if s['kind'] == 2 and s['hand'] == 0 and
                    any((s['uuid'], s['server_tick'] + delta) in moving for delta in range(-5, 6))}

        # A camera on the outside of the blue spear lane looks in from the
        # expected weapon flank. Retain target/ray evidence; do not equate
        # screen visibility, arm rotation or gait phase with packet delivery.
        common = sorted(keys(first) & keys(second))
        leg.result['matched_moving_stab_packets'] = common
        require(common, 'no common actual-roster moving STAB start at a shared server tick')
        review = review_rows(common, evidence, frames)
        write_json(leg.root / 'packet-frame-correlation.json', review)
    return {'status': 'unproven', 'matched_moving_stab_starts': len(common),
            'ray_matched_review_windows': len(review),
            'error': 'stock screenshot reply has no atomic remote UUID/body-yaw/swing-progress witness; '
                     'recorded frames and packet starts retained, not labelled idle/windup/thrust/recovery matches'}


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


def live_rows(leg, camera, identities, *, mounted=False, saved=None):
    """Server UUID and held item, plus Horizon's matching observed wire body."""
    rows = {}
    for identity in identities:
        pos = list(map(float, re.findall(NUMBER, leg.data(identity, 'Pos'))))
        kind = 'minecraft:horse' if mounted else HUSK
        mainhand = None if mounted else leg.data(identity, 'equipment.mainhand')
        body = (pos[0] + 4, pos[1] + .8, pos[2] - 3)
        camera.pose(body, (pos[0], pos[1] + 1, pos[2]), ready=True)
        visible = [row for row in camera.entities(12, kind)
                   if math.dist(row['pos'], pos) < .25 and leg.resolve_entity(row, kind) == identity]
        require(len(visible) == 1, f'{identity}: client did not observe the matching UUID at the server position')
        rows[identity] = {'pos': pos, 'wire_id': visible[0]['id'], 'mainhand': mainhand, 'client_entity': visible[0]}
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


def run_archer_leg(run, name, world, server, decoder, fixture, subject, ticks, *,
                   record=False, require_survivor=True):
    tracked = {subject['uuid']: subject}
    with run.leg(name, stopped_world=world, server=server, recorders=('CamSpec',) if record else ()) as leg:
        leg.result['fixture'] = fixture
        leg.terrain()
        camera = leg.client('candidate', 'CamSpec', run.client)
        roster = leg.roster()
        require(set(tracked).issubset(roster), 'tracked archer UUID missing from restored actual roster')
        leg.result['live_before'] = live_rows(leg, camera, tracked, saved=tracked)
        if record:
            recording_start(camera)
        leg.start_frozen(strict_ground=False)
        leg.step(camera, ticks)
        leg.result['end'] = leg.cmd('battle pause', r'Battle paused tick=\d+').group()
        if record:
            camera.ctl('wait', 4)
            trace = read_recording(recording_stop(camera), packets(run), set(tracked), run.remaining)
            write_json(leg.root / 'wire.json', trace)
            start = int(re.search(r'tick=(\d+)', leg.result['start'])[1])
            end = int(re.search(r'tick=(\d+)', leg.result['end'])[1])
            require(set(tracked).issubset(trace['observed_uuids']) and trace['ticks'][0][1] <= start and
                    trace['ticks'][-1][1] >= end and
                    sum(start <= tick <= end for _, tick in trace['ticks']) == end - start + 1,
                    'recording does not cover the tracked archer and the complete server tick window')
            leg.result['recorded_swings'] = trace['swings']
        if require_survivor:
            leg.result['live_after'] = live_rows(leg, camera, tracked)
        leg.result['simulated_ticks'] = ticks
    decoded, proof = decode(run, decoder, leg.world, leg.root / 'stopped-battle.json')
    leg.result['stopped'] = proof
    write_json(leg.root / 'evidence.json', leg.result)
    return decoded, leg


def archer(run):
    control = preimage(run, 'ARCHER_PREIMAGE', run.server)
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
    baseline, left = run_archer_leg(run, 'archer-preimage', world, control, decoder, fixture, subject, 80, record=True)
    reg_old, old = members(baseline, 103)
    old_before, old_after = (left.result[key][uid] for key in ('live_before', 'live_after'))
    require(reg_old['spec']['order'] == 'Hold' and old[uid]['fighter']['arrows'] == 0 and
            old[uid]['fighter']['weapon'] == 'Bow' and bow(old_before['mainhand']) and bow(old_after['mainhand']) and
            math.dist(old_after['pos'], old_before['pos']) < .25 and not left.result['recorded_swings'],
            'preimage did not reproduce spent bow/idle Hold')
    switched, right = run_archer_leg(run, 'archer-advance', world, run.server, decoder, fixture, subject, 80)
    reg_new, new = members(switched, 103)
    new_live = fighting(new)
    new_before, new_after = (right.result[key][uid] for key in ('live_before', 'live_after'))
    require(reg_new['spec']['order'] == 'Advance' and uid in new_live and
            all(m['fighter']['arrows'] == 0 and m['fighter']['weapon'] == 'Sword' for m in new_live.values()) and
            bow(new_before['mainhand']) and sword(new_after['mainhand']) and
            toward(new_before['pos'], new_after['pos'], enemy) > 1.0,
            'candidate did not turn the dry Hold line into advancing sword fighters')
    # Continue a private copy of the actual post-transition checkpoint. The
    # same tracked UUID must emit a main-hand sword-cycle swing in melee.
    _, melee = run_archer_leg(run, 'archer-melee', right.world, run.server, decoder, right.result['stopped'], new[uid]['body'],
                             run.scene['budgets']['archer_battle_ticks'] - 80, record=True, require_survivor=False)
    swings = [s for s in melee.result['recorded_swings'] if s['uuid'] == uid and s['hand'] == 0 and
              s['kind'] == 1 and s['duration_ticks'] == 21]
    require(swings and sword(melee.result['live_before'][uid]['mainhand']), 'same archer did not produce a sword swing')
    return {'status': 'passed', 'regiment': 103, 'uuid': uid, 'sword_swings': swings, 'source': fixture}


def run_cavalry_leg(run, name, server, decoder, world, fixture, subjects, enemies, saved):
    (broken_id, rider, horse), (intact, other, other_horse) = subjects
    ticks = run.scene['budgets']['cavalry_battle_ticks']
    with run.leg(name, stopped_world=world, server=server) as leg:
        leg.result['fixture'] = fixture
        leg.terrain()
        camera = leg.client('candidate', 'CamSpec', run.client)
        require({rider, horse, other, other_horse}.issubset(leg.roster()), 'rider/control absent from the real roster')
        before = leg.result['live_before'] = {
            **live_rows(leg, camera, [rider, other], saved=saved),
            **live_rows(leg, camera, [horse, other_horse], mounted=True, saved=saved),
        }
        leg.start_frozen(strict_ground=False)
        leg.step(camera, ticks)
        leg.result['end'] = leg.cmd('battle pause', r'Battle paused tick=\d+').group()
        after = leg.result['live_after'] = live_rows(leg, camera, [horse, other_horse], mounted=True)
        leg.result['simulated_ticks'] = ticks
    final, proof = decode(run, decoder, leg.world, leg.root / 'stopped-battle.json')
    leg.result['stopped'] = proof
    write_json(leg.root / 'evidence.json', leg.result)
    end_broken, end_group = members(final, broken_id)
    end_intact, end_positive = members(final, intact)
    mounts = {e['uuid']: e for e in final['entities'] if e['kind'] == 'minecraft:horse'}
    require(end_broken['morale']['broken'] and end_group[rider]['member']['rallied'] and
            not end_group[rider]['member']['routing'] and end_broken['spec']['order'] == 'Advance' and
            not end_intact['morale']['broken'] and end_intact['spec']['order'] == 'Advance' and other in end_positive and
            rider in mounts[horse]['riders'] and other in mounts[other_horse]['riders'],
            'mounted broken/rallied and intact Advance conditions did not persist to the end of the window')
    return {uid: {'directed': toward(before[uid]['pos'], after[uid]['pos'], enemy),
                  'horizontal': math.hypot(after[uid]['pos'][0] - before[uid]['pos'][0],
                                           after[uid]['pos'][2] - before[uid]['pos'][2])}
            for uid, enemy in zip((horse, other_horse), enemies)}


def cavalry(run):
    control = preimage(run, 'CAVALRY_PREIMAGE', run.server)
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
    formation = initial['image']['battle']['formation']
    positive = None
    for reg in formation['regiments']:
        if reg['spec']['order'] != 'Advance' or reg['morale']['broken'] or reg['enemy'] is None:
            continue
        other_id = reg['spec']['id']
        _, cohort = members(initial, other_id)
        options = set(fighting(cohort)) & horses.keys()
        if options:
            other = min(options, key=lambda uid: (math.dist(horses[uid]['pos'], reg['enemy']), uid))
            positive = other_id, other, reg['enemy']
            break
    require(positive is not None, 'missing intact mounted Advance positive control in the same fixture')
    intact, other, other_enemy = positive
    horse, other_horse = (horses[uid]['uuid'] for uid in (rider, other))
    require(horse != other_horse, 'cavalry controls use the same horse')
    subjects = ((broken_id, rider, horse), (intact, other, other_horse))
    enemies = (regiment['enemy'], other_enemy)
    ids = {rider, horse, other, other_horse}
    saved = {e['uuid']: e for e in initial['entities'] if e['uuid'] in ids}
    baseline = run_cavalry_leg(run, 'cavalry-preimage', control, decoder, world, fixture, subjects, enemies, saved)
    candidate = run_cavalry_leg(run, 'cavalry-candidate', run.server, decoder, world, fixture, subjects, enemies, saved)
    require(baseline[horse]['horizontal'] <= .25 and baseline[other_horse]['directed'] > .5 and
            all(v['directed'] > .5 for v in candidate.values()),
            f'expected stalled preimage rider and positive intact controls: {baseline=}, {candidate=}')
    return {'status': 'passed', 'ticks': run.scene['budgets']['cavalry_battle_ticks'],
            'rider_to_horse': {rider: horse, other: other_horse}, 'intact_regiment': intact,
            'directed_blocks': {'preimage': baseline, 'candidate': candidate}}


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
                if row['dimension'] == 'Overworld':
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
        if tick is not None and tick != 0 and (not candidates or tick != candidates[-1][3]):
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
