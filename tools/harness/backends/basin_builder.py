"""Client-observed construction by one resident from a roofed water basin."""
from __future__ import annotations

import math
import uuid

from . import scene_shot, settlement_map_qa, village_autonomy_qa as village

NAMES = ('Иван', 'Анна', 'Пётр', 'Мария', 'Алексей', 'Ольга', 'Михаил', 'Елена',
         'Николай', 'Наталья', 'Сергей', 'Татьяна', 'Дмитрий', 'Ирина', 'Андрей',
         'Дарья', 'Василий', 'Софья', 'Павел', 'Вера', 'Фёдор', 'Надежда', 'Борис', 'Любовь')


def _name(identity):
    value = 0
    for byte in uuid.UUID(identity).bytes:
        value = (value * 31 + byte) & ((1 << 64) - 1)
    return NAMES[value % len(NAMES)]


def _residents(probe):
    result = probe.call('minecraft_list_entities', {'radius': 128, 'limit': 256})
    if result.get('truncated') is not False or not isinstance(result.get('entities'), list):
        raise RuntimeError('resident snapshot missing or truncated')
    return [e for e in result['entities'] if e.get('entity_type') == 'minecraft:villager']


def _project(probe, shots, artifact, label):
    state = village._project_status(probe, lambda: shots.append(
        scene_shot.capture_native(probe, artifact, label)))
    projects = [p for p in village._project_progress(state) if p['blueprint'] == 'house']
    if len(projects) > 1:
        raise RuntimeError(f'multiple House projects: {projects!r}')
    return projects[0] if projects else None


def execute(probe, artifact, steps, client):
    shots = scene_shot.execute(probe, artifact, steps, client)
    probe.wait(lambda _state: len(_residents(probe)) >= 1,
               'basin_summoned_resident_received', timeout_seconds=30)
    residents = _residents(probe)
    if len(residents) != 1 or not residents[0].get('entity_uuid'):
        raise RuntimeError(f'fixture requires exactly one received villager: {residents!r}')
    builder = residents[0]['entity_uuid']
    probe.fixture(f'settlement bind basinqa {builder}')
    before = None
    for index in range(12):
        probe.call('minecraft_wait_ticks', {'ticks': 100})
        project = _project(probe, shots, artifact, f'basin-admission-{index}')
        if project and project['builder'] == _name(builder):
            before = project
            break
    if before is None:
        raise RuntimeError('single resident was not assigned to the House project')
    origin = before['origin']
    x, y, z = origin[0] - 15, 200, origin[2] - 15
    for command in (
        'tick freeze',
        f'fill {x-1} {y} {z-1} {x+1} {y+4} {z+1} minecraft:air',
        f'fill {x-1} {y} {z-1} {x+1} {y} {z+1} minecraft:acacia_wood',
        f'setblock {x} {y-1} {z} minecraft:acacia_wood',
        f'setblock {x} {y} {z} minecraft:water',
        f'fill {x-1} {y+3} {z-1} {x+1} {y+3} {z+1} minecraft:acacia_leaves[persistent=true]',
        f'tp {builder} {x+0.5} {y+0.6} {z+0.5}',
        'tick step 1',
        'say basin_fixture_done',
    ):
        probe.fixture(command)
    shots.extend(scene_shot.execute(probe, artifact, [{'wait_chat': 'basin_fixture_done'}], client))
    def resident_received(_state):
        return any(e.get('entity_uuid') == builder and x <= e['x'] < x+1
                   and y <= e['y'] < y+1 and z <= e['z'] < z+1 for e in _residents(probe))
    probe.wait(resident_received, 'basin_teleported_builder_received', timeout_seconds=30)
    residents = _residents(probe)
    initial = next((e for e in residents if e.get('entity_uuid') == builder), None)
    probe.report['basin_initial'] = {'project': before, 'resident': initial, 'basin': [x, y, z]}
    probe.check('basin_assigned_builder_initially_trapped_geometry', initial is not None
                and x <= initial['x'] < x+1 and y <= initial['y'] < y+1 and z <= initial['z'] < z+1)
    shots.append(scene_shot.capture_native(probe, artifact, 'basin-initial'))
    before = _project(probe, shots, artifact, 'basin-project-before')
    if not before or before['builder'] != _name(builder):
        raise RuntimeError('the resident is no longer assigned after fixture setup')
    ox, oy, oz = origin
    def scan_site():
        cells = {}
        for low in range(oy-2, oy+11, 4):
            cells.update(settlement_map_qa._world(probe, [
                ox-2, low, oz-2, ox+16, min(low+3, oy+10), oz+16,
            ]))
        return cells
    blocks = scan_site()
    samples = []
    reached = False
    advanced = False
    for index in range(15):
        fence = f'basin_sprint_fence_{index}'
        probe.fixture(f'say {fence}')
        shots.extend(scene_shot.execute(probe, artifact, [{'wait_chat': fence}], client))
        probe.fixture('tick sprint 200')
        def completed(state):
            lines = village._recent_chat(state, 20)
            marker = next((i for i, line in enumerate(lines) if fence in line), None)
            return marker is not None and any('Sprint completed with' in line for line in lines[:marker])
        probe.wait(completed, f'basin_sprint_{index}_completed', timeout_seconds=120)
        residents = _residents(probe)
        resident = next((e for e in residents if e.get('entity_uuid') == builder), None)
        if resident is None:
            raise RuntimeError('assigned Builder disappeared from client entity stream')
        project = _project(probe, shots, artifact, f'basin-project-{index}')
        if project is None or project['origin'] != origin:
            raise RuntimeError('tracked House project disappeared')
        after = scan_site()
        changed = [p for p, block in after.items() if blocks.get(p) != block]
        near = min((math.dist((resident['x'], resident['y'], resident['z']),
                              (p[0]+0.5, p[1], p[2]+0.5)) for p in changed), default=None)
        reached |= near is not None and near <= 4.0 and not (x <= resident['x'] < x+1 and z <= resident['z'] < z+1)
        advanced |= reached and project['builder'] == _name(builder) and project['done'] > before['done']
        samples.append({'resident': resident, 'project': project, 'changed_cells': changed, 'nearest_change': near})
        probe.report['basin_samples'] = samples
        if advanced:
            break
    probe.check('basin_builder_reached_site_and_project_advanced', reached and advanced)
    shots.append(scene_shot.capture_native(probe, artifact, 'basin-final'))
    return shots
