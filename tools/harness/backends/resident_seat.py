"""Compare a resident's submitted mesh with its received stair seat and released body."""

import json
import math


def _villager(rows):
    resident, = (row for row in rows if row['entity_type'] == 'minecraft:villager')
    return resident


def _mesh_top(artifact, shot, resident):
    frame = json.loads((artifact / 'screenshots' / f'{shot}.json').read_text())
    extraction = frame['entity_extraction']
    if frame['offscreen_only'] or extraction['submitted'] != 1 or extraction['crowd']:
        raise ValueError(f'{shot}: expected one windowed, non-crowd body submission')
    if not any(row['entity_id'] == resident['entity_id'] and row['entity_type'] == 'minecraft:villager'
               for row in extraction['entities']):
        raise ValueError(f'{shot}: the submitted body was not the sampled resident')
    mesh, = (layer for layer in extraction['entity_layer_geometry'] if layer['material'] == 'EntityCutout')
    if mesh['indices'] <= 0:
        raise ValueError(f'{shot}: no resident mesh vertices')
    return frame['origin'][1] + mesh['max'][1], mesh['indices']


def check_resident_seat(probe, artifact):
    seated = json.loads((artifact / 'seated-passenger.json').read_text())['entities']
    released = json.loads((artifact / 'released-passenger.json').read_text())['entities']
    resident, after = _villager(seated), _villager(released)
    marker, = (row for row in seated if row['entity_type'] == 'minecraft:armor_stand'
               and row['passenger_ids'] == [resident['entity_id']])
    probe.check('received_invisible_stair_marker', bool(marker['received_metadata']['0']['value'] & 32)
                and bool(marker['received_metadata']['15']['value'] & 16))
    probe.check('collision_safe_body_above_seat', math.isclose(resident['y'] - marker['y'], 0.5, abs_tol=0.001))
    probe.check('resident_bounds_at_received_seat', math.isclose(resident['bounding_box']['min_y'], marker['y'],
                                                               abs_tol=0.001))
    probe.check('same_resident_released_from_marker',
                all(resident[key] == after[key] for key in ('entity_uuid', 'entity_id', 'generation'))
                and all(row['entity_id'] != marker['entity_id'] for row in released))
    probe.check('released_bounds_at_received_body', math.isclose(after['bounding_box']['min_y'], after['y'],
                                                                abs_tol=0.001))

    seated_top, seated_indices = _mesh_top(artifact, 'stair-seat', resident)
    released_top, released_indices = _mesh_top(artifact, 'stair-release', after)
    probe.check('same_resident_mesh_retained', seated_indices == released_indices)
    # The same adult rig gives a height reference independent of the captured sitting pose.
    # Allow head-angle movement, but not the half-block body-to-marker translation.
    height_delta = (seated_top - marker['y']) - (released_top - after['y'])
    probe.report['seat_geometry'] = {'body_y': resident['y'], 'marker_y': marker['y'], 'seated_top': seated_top,
                                     'released_body_y': after['y'], 'released_top': released_top,
                                     'head_height_delta': height_delta}
    probe.check('resident_mesh_uses_received_seat', abs(height_delta) <= 0.2)
