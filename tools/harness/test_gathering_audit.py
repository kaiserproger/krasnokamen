"""Small CRC-framed fixture logs exercise D54 causal (not residual) credit."""
import copy
import json
from pathlib import Path
import tempfile
import unittest
from unittest.mock import patch

from tools.harness import gathering_audit as audit
from tools.harness import wal_frame
from tools.harness.growth_accounting import reconcile
from tools.harness.retained_storehouse import construction_acceptance


NAMES = {1: 'minecraft:cobblestone', 2: 'minecraft:acacia_log',
         3: 'minecraft:wheat', 4: 'minecraft:wheat_seeds', 5: 'minecraft:egg'}
STATES = {0: ('minecraft:air', {}), 1: ('minecraft:stone', {}),
          2: ('minecraft:acacia_log', {}), 3: ('minecraft:wheat', {'age': '7'}),
          4: ('minecraft:wheat', {'age': '0'}), 5: ('minecraft:chest', {}),
          6: ('minecraft:chest', {'facing': 'north'})}


def actor(identity, profession, position, inventory=()):
    return {'id': identity, 'uuid': f'actor-{identity}', 'pos': position, 'tick': 0,
            'villager': {'data': {'profession': profession}, 'inventory': list(inventory),
                         'mining_progress': {'building': 1, 'revision': 1,
                             'bounds': {'min': [0, 0, 0], 'max': [20, 20, 20]},
                             'lane': 0, 'level': 0, 'pass': 0, 'cell': 0, 'layer': 0},
                         'lumber_progress': {'building': 2, 'has_target': True,
                             'base': [5, 2, 5], 'height': 4, 'layer': 0}}}


def stack(item, count):
    return {'item_id': item, 'count': count}


def write_batch(root, tick, entries):
    payload = b''.join(json.dumps(row).encode() + b'\n' for row in entries)
    frame = wal_frame.encode(tick, tick, payload, (bytes(16), bytes(8), bytes(8)))
    (root / wal_frame.batch_name(tick, tick)).write_bytes(frame)


class GatheringAuditTests(unittest.TestCase):
    def fixture(self, root):
        miner = actor(1, 'Miner', [1.5, 2, 1.5])
        logger = actor(2, 'Lumberjack', [5.5, 2, 5.5])
        farmer = actor(3, 'Farmer', [8.5, 2, 8.5])
        before = {'checkpoint_tick': 0, 'banks': [{'position': [2, 2, 2], 'slots': []}],
                  'globals': {'checkpoint': {
                      'climate': {'game_clock': {'running': {'held_ticks': 0}}},
                      'debt': [{'chunk': [0, 0], 'remaining': 0, 'active': True}]}},
                  'dimensions': {audit.DIMENSION: {'entities': {'1': miner, '2': logger, '3': farmer}}}}
        mined = copy.deepcopy(miner)
        mined['tick'] = 1
        mined['villager']['inventory'] = [stack(1, 4)]
        mined['villager']['mining_progress']['layer'] = 1
        logged = copy.deepcopy(logger)
        logged['tick'] = 1
        logged['villager']['inventory'] = [stack(2, 4)]
        logged['villager']['lumber_progress']['layer'] = 1
        farmed = copy.deepcopy(farmer)
        farmed['tick'] = 1
        farmed['villager']['inventory'] = [stack(3, 4), stack(4, 4)]
        write_batch(root, 1, [{'Block': {'pos': [1, 3, 1], 'state': 0}},
                              {'Block': {'pos': [5, 2, 5], 'state': 0}},
                              {'Block': {'pos': [8, 2, 8], 'state': 4}},
                              *({'Entity': e} for e in (mined, logged, farmed))])
        deposited = copy.deepcopy(mined)
        deposited['tick'] = 2
        deposited['villager']['inventory'] = []
        write_batch(root, 2, [{'BlockEntity': {'pos': [2, 2, 2], 'slots': [stack(1, 4)]}},
                              {'Entity': deposited}])
        preimages = {(1, 3, 1): 1, (5, 2, 5): 2, (8, 2, 8): 3}
        return before, preimages

    def construction(self, missing=0):
        return {'before': {'total': {}},
                'after': {'total': {name: 4 - (missing if name == 'minecraft:cobblestone' else 0)
                                    for name in list(NAMES.values())[:4]}},
                'journaled': {'cut': {}, 'crafting': {}, 'consumed': {}},
                'structure_records': {}, 'construction_kinds_on_ground': {}}

    def observed(self, root):
        before, preimages = self.fixture(root)
        return audit.observe(before, root, 2, NAMES, STATES, preimages, 4, {})

    def test_fixture_log_closes_all_items_with_actor_block_and_storage_receipts(self):
        with tempfile.TemporaryDirectory() as directory:
            result = self.observed(Path(directory))
        self.assertEqual(audit.full_balance(self.construction(), result)['status'], 'PASS')
        self.assertEqual(len(result['gathering']), 3)
        self.assertEqual(result['gathering'][0]['position'], [1, 3, 1])
        self.assertEqual(result['deposits'], [{'wal': 'batch-00000000000000000002-00000000000000000002.bin',
                          'tick': 2, 'actor': 'actor-1', 'storage': [2, 2, 2],
                          'items': {'minecraft:cobblestone': 4}}])

    def test_without_attribution_balance_does_not_close(self):
        with tempfile.TemporaryDirectory() as directory, patch.object(audit, 'gathering_event', return_value=None):
            result = self.observed(Path(directory))
        balance = audit.full_balance(self.construction(), result)
        self.assertEqual(balance['status'], 'FAIL')
        self.assertEqual(balance['unexplained_delta'], self.construction()['after']['total'])

    def test_missing_item_remains_red_with_gathering_enabled(self):
        with tempfile.TemporaryDirectory() as directory:
            result = self.observed(Path(directory))
        balance = audit.full_balance(self.construction(missing=1), result)
        self.assertEqual(balance['status'], 'FAIL')
        self.assertEqual(balance['unexplained_delta'], {'minecraft:cobblestone': -1})

    def test_no_credit_without_block_cursor_or_configured_yield(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            before, preimages = self.fixture(root)
            entries = next(audit.batches(root, 0, 1))[3]
            new = next(value for kind, value in entries if kind == 'Entity')
            old = before['dimensions'][audit.DIMENSION]['entities']['1']
            changes = [v for k, v in entries if k == 'Block']
            self.assertIsNone(audit.gathering_event(old, new, [], preimages, STATES, NAMES, 4))
            self.assertIsNone(audit.gathering_event(old, new, changes, preimages, STATES, NAMES, 1))
            old['villager']['mining_progress'] = copy.deepcopy(new['villager']['mining_progress'])
            self.assertIsNone(audit.gathering_event(old, new, changes, preimages, STATES, NAMES, 4))

    def test_unrelated_item_loss_is_failure_not_an_exemption(self):
        with tempfile.TemporaryDirectory() as directory:
            result = self.observed(Path(directory))
        construction = self.construction()
        construction['before']['total']['minecraft:egg'] = 1
        self.assertEqual(audit.full_balance(construction, result)['unexplained_delta'], {'minecraft:egg': -1})

    def test_another_branch_cannot_supply_a_missing_harvest_tick(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            self.fixture(root)
            path = root / wal_frame.batch_name(2, 2)
            frame = wal_frame.read(path)
            other = (frame.store, b'branch-2', frame.palette)
            path.write_bytes(wal_frame.encode(2, 2, frame.payload, other))
            with self.assertRaisesRegex(ValueError, 'WAL identity changed'):
                list(audit.batches(root, 0, 2))

    def test_archive_gap_and_crc_failure_are_not_silently_skipped(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            self.fixture(root)
            file = next(root.glob('batch-*-00000000000000000001.bin'))
            original = file.read_bytes()
            file.write_bytes(original[:-1] + b'x')
            with self.assertRaisesRegex(wal_frame.TornFrame, 'CRC32'):
                list(audit.batches(root, 0, 2))
            file.unlink()
            with self.assertRaisesRegex(ValueError, 'noncontiguous'):
                list(audit.batches(root, 0, 2))

    def test_natural_ground_expiry_requires_lifetime_not_disappearance(self):
        for age, expected in ((5999, {'minecraft:egg': 1}), (10, {})):
            with self.subTest(age=age), tempfile.TemporaryDirectory() as directory:
                root = Path(directory)
                before, preimages = self.fixture(root)
                drop = {'id': 4, 'uuid': 'drop', 'item': stack(5, 1), 'age': age, 'pos': [1, 2, 1]}
                before['dimensions'][audit.DIMENSION]['entities']['4'] = drop
                write_batch(root, 1, [{'RemoveEntity': {'id': 4, 'tick': 1}}])
                write_batch(root, 2, [])
                result = audit.observe(before, root, 2, NAMES, STATES, preimages, 4, {})
                self.assertEqual(result['other_consumed'], expected)

    def test_sparse_state_age_is_an_expiry_preimage(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            before, preimages = self.fixture(root)
            before['dimensions'][audit.DIMENSION]['entities']['4'] = {
                'id': 4, 'uuid': 'drop', 'item': stack(5, 1), 'age': 0, 'pos': [1, 2, 1]}
            write_batch(root, 1, [{'EntityState': {'id': 4, 'state': {'age': 5999}}}])
            write_batch(root, 2, [{'RemoveEntity': {'id': 4, 'tick': 2}}])
            result = audit.observe(before, root, 2, NAMES, STATES, preimages, 4, {})
            self.assertEqual(result['other_consumed'], {'minecraft:egg': 1})
            self.assertEqual(result['ground_expiry'][0]['observed_age'], 5999)

    def test_catchup_spend_but_not_cancellation_proves_expiry(self):
        for tail, expected in ((800, {'minecraft:egg': 1}), (0, {})):
            with self.subTest(tail=tail), tempfile.TemporaryDirectory() as directory:
                root = Path(directory)
                before, preimages = self.fixture(root)
                before['globals']['checkpoint']['debt'][0]['remaining'] = 1000
                before['dimensions'][audit.DIMENSION]['entities']['4'] = {
                    'id': 4, 'uuid': 'drop', 'item': stack(5, 1), 'age': 5900, 'pos': [1, 2, 1]}
                write_batch(root, 1, [
                    {'SimDebt': {'image': {'chunk': [0, 0], 'remaining': tail, 'active': True}}},
                    {'RemoveEntity': {'id': 4, 'tick': 1}}])
                write_batch(root, 2, [])
                result = audit.observe(before, root, 2, NAMES, STATES, preimages, 4, {})
                self.assertEqual(result['other_consumed'], expected)

    def test_egg_birth_requires_unique_source_timer_reset(self):
        for reset, expected in ((True, {'minecraft:egg': 1}), (False, {})):
            with self.subTest(reset=reset), tempfile.TemporaryDirectory() as directory:
                root = Path(directory)
                before, preimages = self.fixture(root)
                chicken = {'id': 4, 'uuid': 'chicken', 'type_id': 10, 'alive': True,
                           'pos': [2, 2, 2], 'state': {'age': 100, 'entity_life': {'harvest_ticks': 1}}}
                before['dimensions'][audit.DIMENSION]['entities']['4'] = chicken
                write_batch(root, 1, [
                    {'EntityState': {'id': 4, 'state': {
                        'age': 101, 'entity_life': {'harvest_ticks': 7000 if reset else 0}}}},
                    {'Entity': {'id': 5, 'uuid': 'egg', 'type_id': 11, 'tick': 1,
                                'pos': [2, 2, 2], 'age': 0, 'item': stack(5, 1)}}])
                write_batch(root, 2, [])
                result = audit.observe(before, root, 2, NAMES, STATES, preimages, 4, {10: 'minecraft:chicken'})
                self.assertEqual(result['other_produced'], expected)

    def test_death_loot_requires_new_handled_death_and_bounded_quantity(self):
        names = {**NAMES, 6: 'minecraft:rotten_flesh'}
        for count, handled, expected in ((2, False, {'minecraft:rotten_flesh': 2}),
                                          (3, False, {}), (2, True, {})):
            with self.subTest(count=count, handled=handled), tempfile.TemporaryDirectory() as directory:
                root = Path(directory)
                before, preimages = self.fixture(root)
                zombie = {'id': 4, 'uuid': 'zombie', 'type_id': 10, 'alive': True,
                          'pos': [2, 2, 2], 'age': 10,
                          'state': {'age': 10, 'loot': {'death_handled': handled}}}
                before['dimensions'][audit.DIMENSION]['entities']['4'] = zombie
                corpse = copy.deepcopy(zombie)
                corpse['alive'] = False
                corpse['state']['loot']['death_handled'] = True
                write_batch(root, 1, [
                    {'Entity': corpse},
                    {'Entity': {'id': 5, 'uuid': 'loot', 'type_id': 11, 'tick': 1,
                                'pos': [2, 2, 2], 'age': 0, 'item': stack(6, count)}}])
                write_batch(root, 2, [])
                result = audit.observe(before, root, 2, names, STATES, preimages, 4, {10: 'minecraft:zombie'})
                self.assertEqual(result['other_produced'], expected)

    def test_leaf_decay_does_not_credit_two_drops_from_one_block(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            before, preimages = self.fixture(root)
            names = {**NAMES, 6: 'minecraft:birch_sapling'}
            states = {**STATES, 5: ('minecraft:birch_leaves', {})}
            preimages[1, 2, 3] = 5
            write_batch(root, 1, [
                {'Block': {'pos': [1, 2, 3], 'state': 0}},
                *({'Entity': {'id': identity, 'uuid': f'drop-{identity}',
                              'tick': 1, 'age': 0, 'item': stack(6, 1), 'pos': [1.5, 2.5, 3.5]}}
                  for identity in (5, 6))])
            write_batch(root, 2, [])
            result = audit.observe(before, root, 2, names, states, preimages, 4, {})
            self.assertEqual(result['other_produced'], {'minecraft:birch_sapling': 1})

    def test_held_clock_step_but_not_held_wall_tick_ages_ground_items(self):
        for step, expected in ((0, {}), (1, {'minecraft:egg': 1})):
            with self.subTest(step=step), tempfile.TemporaryDirectory() as directory:
                root = Path(directory)
                before, preimages = self.fixture(root)
                before['globals']['checkpoint']['climate']['game_clock'] = {'held': {'game_ticks': 0}}
                before['dimensions'][audit.DIMENSION]['entities']['4'] = {
                    'id': 4, 'uuid': 'drop', 'item': stack(5, 1), 'age': 5999, 'pos': [1, 2, 1]}
                write_batch(root, 1, [
                    {'Climate': {'value': {'game_clock': {'held': {'game_ticks': step}}}}},
                    {'RemoveEntity': {'id': 4, 'tick': 1}}])
                write_batch(root, 2, [])
                result = audit.observe(before, root, 2, NAMES, STATES, preimages, 4, {})
                self.assertEqual(result['other_consumed'], expected)

    def test_sparse_chicken_countdown_reset_is_position_scoped(self):
        for initial, age, following, expected in (
                (9000, 9100, 7000, 2), (9000, 101, 8999, 0), (0, 101, 7000, 0)):
            with self.subTest(initial=initial, following=following), tempfile.TemporaryDirectory() as directory:
                root = Path(directory)
                before, preimages = self.fixture(root)
                entries = []
                for identity in (4, 5):
                    position = [identity, 2, 2]
                    before['dimensions'][audit.DIMENSION]['entities'][str(identity)] = {
                        'id': identity, 'uuid': f'chicken-{identity}', 'type_id': 10, 'alive': True,
                        'pos': position, 'state': {'age': 100, 'entity_life': {'harvest_ticks': initial}}}
                    entries.extend([
                        {'EntityState': {'id': identity, 'state': {
                            'age': age, 'entity_life': {'harvest_ticks': following}}}},
                        {'Entity': {'id': identity + 2, 'uuid': f'egg-{identity}', 'tick': 1,
                                    'pos': position, 'age': 0, 'item': stack(5, 1)}}])
                write_batch(root, 1, entries)
                write_batch(root, 2, [])
                result = audit.observe(before, root, 2, NAMES, STATES, preimages, 4, {10: 'minecraft:chicken'})
                self.assertEqual(result['other_produced'], {'minecraft:egg': expected} if expected else {})

    def test_scute_birth_requires_one_counter_increment_and_one_item(self):
        names = {**NAMES, 6: 'minecraft:armadillo_scute'}
        for drops, count, expected in ((3, 1, {'minecraft:armadillo_scute': 1}), (2, 1, {}), (3, 2, {})):
            with self.subTest(drops=drops, count=count), tempfile.TemporaryDirectory() as directory:
                root = Path(directory)
                before, preimages = self.fixture(root)
                before['dimensions'][audit.DIMENSION]['entities']['4'] = {
                    'id': 4, 'uuid': 'armadillo', 'type_id': 10, 'alive': True,
                    'pos': [2, 2, 2], 'state': {'age': 100, 'entity_life': {'armadillo': {'drops': 2}}}}
                write_batch(root, 1, [
                    {'EntityState': {'id': 4, 'state': {
                        'age': 101, 'entity_life': {'armadillo': {'drops': drops}}}}},
                    {'Entity': {'id': 5, 'uuid': 'scute', 'tick': 1, 'pos': [2, 2, 2],
                                'age': 0, 'item': stack(6, count)}}])
                write_batch(root, 2, [])
                result = audit.observe(before, root, 2, names, STATES, preimages, 4, {10: 'minecraft:armadillo'})
                self.assertEqual(result['other_produced'], expected)

    def test_leaf_decay_has_separate_bounded_stick_and_sapling_budgets(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            before, preimages = self.fixture(root)
            names = {**NAMES, 6: 'minecraft:birch_sapling', 7: 'minecraft:stick'}
            states = {**STATES, 5: ('minecraft:birch_leaves', {})}
            preimages[1, 2, 3] = 5
            write_batch(root, 1, [
                {'Block': {'pos': [1, 2, 3], 'state': 0}},
                *({'Entity': {'id': identity, 'uuid': f'drop-{identity}', 'tick': 1,
                              'age': 0, 'item': stack(item, count), 'pos': [1.5, 2.5, 3.5]}}
                  for identity, item, count in ((5, 7, 2), (6, 6, 1), (7, 7, 1)))])
            write_batch(root, 2, [])
            result = audit.observe(before, root, 2, names, states, preimages, 4, {})
            self.assertEqual(result['other_produced'], {'minecraft:stick': 2, 'minecraft:birch_sapling': 1})

    def test_additional_death_sources_keep_species_quantity_and_position_bounds(self):
        cases = (('drowned', 'rotten_flesh', 2), ('zombie_villager', 'rotten_flesh', 2),
                 ('spider', 'string', 2), ('cat', 'string', 2), ('pig', 'porkchop', 3),
                 ('enderman', 'ender_pearl', 1), ('iron_golem', 'iron_ingot', 5),
                 ('iron_golem', 'poppy', 2))
        for species, item, limit in cases:
            names = {**NAMES, 6: 'minecraft:' + item}
            for count, position in ((limit, [2, 2, 2]), (limit + 1, [2, 2, 2]), (limit, [3, 2, 2])):
                with self.subTest(species=species, item=item, count=count, position=position), tempfile.TemporaryDirectory() as directory:
                    root = Path(directory)
                    before, preimages = self.fixture(root)
                    source = {'id': 4, 'uuid': species, 'type_id': 10, 'alive': True,
                              'pos': [2, 2, 2], 'state': {'age': 10, 'loot': {'death_handled': False}}}
                    before['dimensions'][audit.DIMENSION]['entities']['4'] = source
                    corpse = copy.deepcopy(source)
                    corpse['alive'] = False
                    corpse['state']['loot']['death_handled'] = True
                    write_batch(root, 1, [
                        {'Entity': corpse},
                        {'Entity': {'id': 5, 'uuid': 'loot', 'tick': 1, 'pos': position,
                                    'age': 0, 'item': stack(6, count)}}])
                    write_batch(root, 2, [])
                    result = audit.observe(before, root, 2, names, STATES, preimages, 4, {10: 'minecraft:' + species})
                    self.assertEqual(result['other_produced'],
                                     {names[6]: limit} if count == limit and position == [2, 2, 2] else {})

    def test_warehouse_uses_structure_identity_across_preparation_origin_offset(self):
        building = {'min': [109, 66, 106], 'max': [113, 71, 114]}
        projects = {'storage-1': {'structure': 'storage-1', 'blueprint': 'storage',
                                 'origin': building['min'], 'builder': ['builder', None]}}
        records = {'structure/storage-1': {
            'snapshot': {'origin': [109, 64, 106], 'state': 'committed', 'consumed': []},
            'cut_credits': {'1': 1}}}
        after = {'banks': [{'position': [110, 67, 111], 'slots': [stack(2, 4)]}]}
        proof = audit.warehouse_proof(building, projects, records, after,
                                       {'carries': {}}, {1: 'minecraft:dirt'})
        # A plank-only receiving bank plus an empty carry witness no dirt return.
        self.assertEqual(proof['status'], 'FAIL')
        self.assertEqual(proof.get('soil_reason'),
                         'soil_surplus_unproven_no_authorized_bank_witness')
        self.assertEqual(proof['structure_key'], 'structure/storage-1')
        consumed_records = copy.deepcopy(records)
        consumed_records['structure/storage-1']['snapshot']['consumed'] = [
            {'resource': 'minecraft:dirt', 'quantity': 1}]
        consumed = audit.warehouse_proof(building, projects, consumed_records, after,
                                         {'carries': {}}, {1: 'minecraft:dirt'})
        self.assertEqual(consumed['status'], 'PASS')
        self.assertEqual(consumed.get('soil_reason'), 'soil_fully_consumed')
        carried = audit.warehouse_proof(building, projects, records, after,
                                        {'carries': {'builder': {'minecraft:dirt': 1}}}, {1: 'minecraft:dirt'})
        self.assertEqual(carried['status'], 'FAIL')
        missing = audit.warehouse_proof(building, {}, records, after, {'carries': {}}, {1: 'minecraft:dirt'})
        self.assertEqual(missing['status'], 'FAIL')
    SOIL_NAMES = {1: 'minecraft:dirt', 2: 'minecraft:oak_planks'}
    SOIL_BUILDING = {'min': [109, 66, 106], 'max': [113, 71, 114]}
    PLANKS_AFTER = [{'position': [110, 67, 111], 'slots': [stack(2, 4)]}]

    def soil_fixture(self, root, *, authorized=True, debt=True, known_bank=True,
                     initial_debt=0, shared_point=False):
        builder = actor(7, 'Builder', [2.5, 2, 2.5])
        builder8 = actor(8, 'Builder', [3.5, 2, 3.5])
        project = {'structure': 'storage-1', 'blueprint': 'storage',
                   'origin': self.SOIL_BUILDING['min'], 'builder': ['actor-7', None]}
        project2 = {'structure': 'storage-2', 'blueprint': 'storage',
                    'origin': [120, 66, 120], 'builder': ['actor-8', None]}
        record = {'id': 1, 'projects': [project, project2]}
        if authorized:
            record['buildings'] = {'100': {'kind': 'Storage',
                                           'work_points': [[2, 2, 2], [3, 3, 3]]}}
            record['bootstrap_storage'] = [9, 9, 9]
        if debt:
            record['carry_pending'] = {'actor-7': [[1, initial_debt]]} if initial_debt else {}
        banks = ([{'position': [2, 2, 2], 'slots': []}] if known_bank else [])
        banks += [{'position': [3, 3, 3], 'slots': []},
                  {'position': [110, 67, 111], 'slots': [stack(2, 4)]}]
        globals_ = {'settlement/1': {'dimension': audit.DIMENSION, 'value': record},
                    'checkpoint': {'climate': {
                        'game_clock': {'running': {'held_ticks': 0}}}}}
        if shared_point:
            globals_['settlement/2'] = {'dimension': audit.DIMENSION, 'value': {
                'id': 2, 'projects': [],
                'buildings': {'200': {'kind': 'Storage', 'work_points': [[2, 2, 2]]}},
                'bootstrap_storage': None, 'carry_pending': {}}}
        before = {'checkpoint_tick': 0, 'banks': banks, 'globals': globals_,
                  'dimensions': {audit.DIMENSION: {
                      'entities': {'7': builder, '8': builder8},
                      'players': {
                          'player-1': {'inventory': [stack(1, 1)], 'carried': None, 'grid': []},
                          'player-2': {'inventory': [], 'carried': None, 'grid': []}}}}}
        return before, builder, project, record

    def soil_records(self, cut=1, consumed=0):
        return {'structure/storage-1': {
            'snapshot': {'origin': [109, 64, 106], 'state': 'committed',
                         'consumed': ([{'resource': 'minecraft:dirt', 'quantity': consumed}]
                                      if consumed else [])},
            'cut_credits': {str(1): cut} if cut else {}}}

    def soil_cut_entry(self, cut=1, structure='storage-1'):
        return {'Plugins': {'value': {'domains': {'@native-structures': {
            'structure/' + structure: {'Present': {'cut_credits': {'1': cut}}},
            'ledger': {'Present': {'schema': 2, 'revision': 1}}}}, 'revision': 1}}}

    def soil_balance(self, observer, before_total, after_total, cut=1, consumed=0):
        construction = {'before': {'total': before_total}, 'after': {'total': after_total},
                        'journaled': {'cut': {'minecraft:dirt': cut} if cut else {},
                                      'crafting': {},
                                      'consumed': {'minecraft:dirt': consumed} if consumed else {}},
                        'structure_records': {}, 'construction_kinds_on_ground': {}}
        balances = {'gathered': observer.get('gathered', {}),
                    'other_consumed': observer.get('other_consumed', {}),
                    'other_produced': observer.get('other_produced', {})}
        return audit.full_balance(construction, balances)

    def soil_proof(self, root, frames, *, after_banks, carries=None, authorized=True,
                   debt=True, cut=1, consumed=0, known_bank=True, initial_debt=0,
                   building=None, records=None, projects=None, preimages=None,
                   shared_point=False):
        before, builder, project, record = self.soil_fixture(
            root, authorized=authorized, debt=debt, known_bank=known_bank,
            initial_debt=initial_debt, shared_point=shared_point)
        for tick, entries in frames:
            write_batch(root, tick, entries)
        observer = audit.observe(before, root, len(frames), self.SOIL_NAMES, STATES,
                                 preimages or {}, 4, {})
        if projects is None:
            projects = {'storage-1': {'settlement': 1, 'wal': 'test', **project}}
        after = {'banks': after_banks,
                 'soil_bank_receipts': observer.get('soil_bank_receipts', []),
                 'settlement_banks': observer.get('settlement_banks', {}),
                 'settlement_debt_available': observer.get('settlement_debt_available', {}),
                 'known_banks': observer.get('known_banks', [])}
        proof = audit.warehouse_proof(building or self.SOIL_BUILDING, projects,
                                      records if records is not None else self.soil_records(cut, consumed),
                                      after, {'carries': carries or {}}, self.SOIL_NAMES)
        return proof, observer

    def soil_carry_chain_frames(self, builder, record, *, debt_field=True, paydown=True):
        def variant(first, second, pending):
            value = copy.deepcopy(record)
            projects = copy.deepcopy(record['projects'])
            projects[0]['builder'] = first
            projects[1]['builder'] = second
            value['projects'] = projects
            if debt_field:
                value['carry_pending'] = pending
            elif 'carry_pending' in value:
                del value['carry_pending']
            return value
        gained = copy.deepcopy(builder)
        gained['tick'] = 1
        gained['villager']['inventory'] = [stack(1, 1)]
        held = copy.deepcopy(builder)
        held['tick'] = 2
        held['villager']['inventory'] = [stack(1, 1)]
        returned = copy.deepcopy(builder)
        returned['tick'] = 4
        settlement = lambda value, tick: {'Settlement': {
            'image': {'id': 1, 'value': value}, 'high_water': 1, 'tick': tick}}
        owed = {'actor-7': [[1, 1]]}
        return [(1, [{'BlockEntity': {'pos': [2, 2, 2], 'slots': [stack(1, 1)], 'tick': 1}},
                     self.soil_cut_entry(cut=2),
                     {'Entity': gained},
                     settlement(variant(['actor-7', None], ['actor-8', None], {}), 1)]),
                (2, [{'Entity': held},
                     settlement(variant(None, ['actor-8', None], owed), 2)]),
                (3, [settlement(variant(['actor-8', None], None, owed), 3)]),
                (4, [{'BlockEntity': {'pos': [2, 2, 2], 'slots': [stack(1, 2)], 'tick': 4}},
                     {'Entity': returned},
                     settlement(variant(['actor-8', None], None,
                                        {} if paydown else owed), 4)])]

    def test_soil_cut_on_player_fails_warehouse_despite_balanced_totals(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            before, builder, *_ = self.soil_fixture(root)
            unchanged = copy.deepcopy(builder)
            unchanged['tick'] = 1
            frames = [(1, [self.soil_cut_entry(),
                           {'Player': {'uuid': 'player-2', 'inventory': [stack(1, 1)],
                                       'carried': None, 'grid': []}},
                           {'Entity': unchanged}])]
            proof, observer = self.soil_proof(root, frames, after_banks=self.PLANKS_AFTER)
            balance = self.soil_balance(observer, {'minecraft:dirt': 1, 'minecraft:oak_planks': 4},
                                        {'minecraft:dirt': 2, 'minecraft:oak_planks': 4})
            self.assertEqual(balance['status'], 'PASS')
            combined = construction_acceptance(
                {**balance, 'warehouse_proofs': [proof]},
                {'touched_item_kinds': ['minecraft:dirt'], 'construction_kinds_on_ground': {}})
            self.assertEqual(combined['status'], 'FAIL')
            self.assertEqual(combined.get('soil_unproven_reasons'),
                             ['soil_surplus_unproven_no_authorized_bank_witness'])

    def test_soil_in_unrelated_bank_fails_warehouse(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            before, builder, *_ = self.soil_fixture(root)
            unchanged = copy.deepcopy(builder)
            unchanged['tick'] = 1
            frames = [(1, [{'BlockEntity': {'pos': [20, 20, 20], 'slots': [stack(1, 1)],
                                            'tick': 1}},
                           {'Entity': unchanged}])]
            proof, observer = self.soil_proof(root, frames, after_banks=self.PLANKS_AFTER)
            self.assertEqual(self.soil_balance(
                observer, {'minecraft:oak_planks': 4},
                {'minecraft:dirt': 1, 'minecraft:oak_planks': 4})['status'], 'PASS')
            self.assertEqual(proof['status'], 'FAIL')
            self.assertEqual(proof.get('soil_reason'),
                             'soil_surplus_unproven_no_authorized_bank_witness')

    def test_soil_in_receiving_bank_without_witness_is_unproven(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            after_banks = [{'position': [110, 67, 111],
                            'slots': [stack(1, 1), stack(2, 4)]}]
            proof, observer = self.soil_proof(root, [], after_banks=after_banks)
            self.assertEqual(proof['status'], 'FAIL')
            self.assertEqual(proof.get('soil_reason'),
                             'soil_surplus_unproven_no_authorized_bank_witness')

    def test_ambiguous_authorized_bank_gain_with_player_dirt_fails(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            before, builder, *_ = self.soil_fixture(root)
            unchanged = copy.deepcopy(builder)
            unchanged['tick'] = 1
            frames = [(1, [{'BlockEntity': {'pos': [2, 2, 2], 'slots': [stack(1, 1)],
                                            'tick': 1}},
                           self.soil_cut_entry(),
                           {'Player': {'uuid': 'player-1', 'inventory': [],
                                        'carried': None, 'grid': []}},
                           {'Entity': unchanged}])]
            proof, observer = self.soil_proof(root, frames, after_banks=self.PLANKS_AFTER)
            self.assertEqual(proof['status'], 'FAIL')
            self.assertEqual(proof.get('soil_reason'),
                             'soil_surplus_unproven_ambiguous_concurrent_change')

    def test_direct_cut_to_authorized_bank_is_witnessed(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            before, builder, *_ = self.soil_fixture(root)
            unchanged = copy.deepcopy(builder)
            unchanged['tick'] = 1
            frames = [(1, [{'BlockEntity': {'pos': [2, 2, 2], 'slots': [stack(1, 1)],
                                            'tick': 1}},
                           self.soil_cut_entry(),
                           {'Entity': unchanged}])]
            proof, observer = self.soil_proof(root, frames, after_banks=self.PLANKS_AFTER)
            self.assertEqual(self.soil_balance(
                observer, {'minecraft:oak_planks': 4},
                {'minecraft:dirt': 1, 'minecraft:oak_planks': 4})['status'], 'PASS')
            self.assertEqual(proof['status'], 'PASS')
            self.assertEqual(proof.get('soil_reason'), 'soil_surplus_witnessed_at_authorized_bank')
            self.assertEqual(proof.get('soil_witnessed_dirt'), 1)
            receipts = proof.get('soil_receipts') or [{}]
            self.assertEqual(receipts[0].get('structure'), 'storage-1')
            self.assertEqual(receipts[0].get('cut_dirt'), 1)

    def test_player_deposit_without_same_frame_cut_credit_is_unproven(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            before, builder, *_ = self.soil_fixture(root)
            unchanged = copy.deepcopy(builder)
            unchanged['tick'] = 1
            frames = [(1, [{'BlockEntity': {'pos': [2, 2, 2], 'slots': [stack(1, 1)],
                                            'tick': 1}},
                           {'Player': {'uuid': 'player-1', 'inventory': [],
                                        'carried': None, 'grid': []}},
                           {'Entity': unchanged}]),
                      (2, [self.soil_cut_entry(),
                           {'Player': {'uuid': 'player-2', 'inventory': [stack(1, 1)],
                                        'carried': None, 'grid': []}}])]
            proof, observer = self.soil_proof(root, frames, after_banks=self.PLANKS_AFTER)
            self.assertEqual(self.soil_balance(
                observer, {'minecraft:dirt': 1, 'minecraft:oak_planks': 4},
                {'minecraft:dirt': 2, 'minecraft:oak_planks': 4})['status'], 'PASS')
            self.assertEqual(proof['status'], 'FAIL')
            self.assertEqual(proof.get('soil_reason'),
                             'soil_surplus_unproven_no_same_frame_cut_credit')
            self.assertIn('same_frame_structure_cut_credit',
                          proof.get('soil_unavailable_fields', []))

    def test_carry_overflow_release_rebound_return_is_witnessed(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            before, builder, project, record = self.soil_fixture(root)
            proof, observer = self.soil_proof(
                root, self.soil_carry_chain_frames(builder, record),
                after_banks=self.PLANKS_AFTER, cut=2)
            self.assertEqual(self.soil_balance(
                observer, {'minecraft:oak_planks': 4},
                {'minecraft:dirt': 2, 'minecraft:oak_planks': 4}, cut=2)['status'], 'PASS')
            self.assertEqual(proof['status'], 'PASS')
            self.assertEqual(proof.get('soil_reason'), 'soil_surplus_witnessed_at_authorized_bank')
            self.assertEqual(proof.get('soil_witnessed_dirt'), 2)

    def test_carry_return_without_recorded_debt_field_is_unproven(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            before, builder, project, record = self.soil_fixture(root, debt=False)
            proof, observer = self.soil_proof(
                root, self.soil_carry_chain_frames(builder, record, debt_field=False),
                after_banks=self.PLANKS_AFTER, debt=False, cut=2)
            self.assertEqual(proof['status'], 'FAIL')
            self.assertEqual(proof.get('soil_witnessed_dirt'), 1)
            self.assertIn('carry_pending', proof.get('soil_unavailable_fields', []))

    def test_unknown_bank_preimage_is_unproven(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            before, builder, *_ = self.soil_fixture(root, known_bank=False)
            unchanged = copy.deepcopy(builder)
            unchanged['tick'] = 1
            frames = [(1, [{'BlockEntity': {'pos': [2, 2, 2], 'slots': [stack(1, 1)],
                                            'tick': 1}},
                           self.soil_cut_entry(),
                           {'Entity': unchanged}])]
            proof, observer = self.soil_proof(root, frames, after_banks=self.PLANKS_AFTER,
                                              known_bank=False)
            self.assertEqual(proof['status'], 'FAIL')
            self.assertEqual(proof.get('soil_reason'),
                             'soil_surplus_unproven_bank_preimage_unknown')
            self.assertIn('bank_preimage', proof.get('soil_unavailable_fields', []))

    def test_witnessed_creation_then_direct_is_proven(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            unchanged = actor(7, 'Builder', [2.5, 2, 2.5])
            unchanged['tick'] = 2
            frames = [(1, [{'Block': {'pos': [2, 2, 2], 'state': 5}}]),
                      (2, [{'BlockEntity': {'pos': [2, 2, 2], 'slots': [stack(1, 1)],
                                            'tick': 2}},
                           self.soil_cut_entry(),
                           {'Entity': unchanged}])]
            proof, observer = self.soil_proof(root, frames, after_banks=self.PLANKS_AFTER,
                                              known_bank=False, preimages={(2, 2, 2): 0})
            self.assertEqual(proof['status'], 'PASS')
            self.assertEqual(proof.get('soil_reason'), 'soil_surplus_witnessed_at_authorized_bank')

    def test_chest_state_change_without_noncontainer_preimage_is_unproven(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            unchanged = actor(7, 'Builder', [2.5, 2, 2.5])
            unchanged['tick'] = 2
            frames = [(1, [{'Block': {'pos': [2, 2, 2], 'state': 6}}]),
                      (2, [{'BlockEntity': {'pos': [2, 2, 2], 'slots': [stack(1, 1)],
                                            'tick': 2}},
                           self.soil_cut_entry(),
                           {'Entity': unchanged}])]
            proof, observer = self.soil_proof(root, frames, after_banks=self.PLANKS_AFTER,
                                              known_bank=False, preimages={(2, 2, 2): 5})
            self.assertEqual(proof['status'], 'FAIL')
            self.assertEqual(proof.get('soil_reason'),
                             'soil_surplus_unproven_bank_preimage_unknown')
            self.assertIn('bank_preimage', proof.get('soil_unavailable_fields', []))

    def test_checkpoint_debt_without_overflow_provenance_is_unproven(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            before, builder, project, record = self.soil_fixture(root, initial_debt=1)
            gained = copy.deepcopy(builder)
            gained['tick'] = 1
            gained['villager']['inventory'] = [stack(1, 1)]
            returned = copy.deepcopy(builder)
            returned['tick'] = 2
            settled = copy.deepcopy(record)
            settled['carry_pending'] = {}
            settlement = {'Settlement': {'image': {'id': 1, 'value': settled},
                                          'high_water': 1, 'tick': 2}}
            frames = [(1, [{'Entity': gained}]),
                      (2, [{'BlockEntity': {'pos': [2, 2, 2], 'slots': [stack(1, 1)],
                                            'tick': 2}},
                           {'Entity': returned}, settlement])]
            proof, observer = self.soil_proof(root, frames, after_banks=self.PLANKS_AFTER,
                                              initial_debt=1)
            self.assertEqual(self.soil_balance(
                observer, {'minecraft:oak_planks': 4},
                {'minecraft:dirt': 1, 'minecraft:oak_planks': 4})['status'], 'PASS')
            self.assertEqual(proof['status'], 'FAIL')
            self.assertEqual(proof.get('soil_reason'),
                             'soil_surplus_unproven_no_same_frame_cut_credit')

    def test_return_without_debt_paydown_is_unproven(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            before, builder, project, record = self.soil_fixture(root)
            proof, observer = self.soil_proof(
                root, self.soil_carry_chain_frames(builder, record, paydown=False),
                after_banks=self.PLANKS_AFTER, cut=2)
            self.assertEqual(proof['status'], 'FAIL')
            self.assertEqual(proof.get('soil_witnessed_dirt'), 1)

    def test_overflow_lost_before_release_cannot_be_reborrowed_as_provenance(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            before, builder, project, record = self.soil_fixture(root)
            def variant(first, second, pending):
                value = copy.deepcopy(record)
                projects = copy.deepcopy(record['projects'])
                projects[0]['builder'] = first
                projects[1]['builder'] = second
                value['projects'] = projects
                value['carry_pending'] = pending
                return value
            settlement = lambda value, tick: {'Settlement': {
                'image': {'id': 1, 'value': value}, 'high_water': 1, 'tick': tick}}
            gained = copy.deepcopy(builder)
            gained['tick'] = 1
            gained['villager']['inventory'] = [stack(1, 1)]
            emptied = copy.deepcopy(builder)
            emptied['tick'] = 2
            borrowed = copy.deepcopy(builder)
            borrowed['tick'] = 3
            borrowed['villager']['inventory'] = [stack(1, 1)]
            held = copy.deepcopy(builder)
            held['tick'] = 4
            held['villager']['inventory'] = [stack(1, 1)]
            returned = copy.deepcopy(builder)
            returned['tick'] = 5
            owed = {'actor-7': [[1, 1]]}
            frames = [
                (1, [{'BlockEntity': {'pos': [2, 2, 2], 'slots': [stack(1, 1)], 'tick': 1}},
                     self.soil_cut_entry(cut=2), {'Entity': gained}]),
                (2, [{'Entity': emptied},
                     {'Player': {'uuid': 'player-2', 'inventory': [stack(1, 1)],
                                 'carried': None, 'grid': []}}]),
                (3, [{'BlockEntity': {'pos': [2, 2, 2], 'slots': [], 'tick': 3}},
                     {'Entity': borrowed}]),
                (4, [{'Entity': held},
                     settlement(variant(None, ['actor-8', None], owed), 4)]),
                (5, [{'BlockEntity': {'pos': [2, 2, 2], 'slots': [stack(1, 1)], 'tick': 5}},
                     {'Entity': returned},
                     settlement(variant(['actor-8', None], None, {}), 5)])]
            proof, observer = self.soil_proof(
                root, frames, after_banks=self.PLANKS_AFTER, cut=2)
            balance = self.soil_balance(
                observer, {'minecraft:oak_planks': 4},
                {'minecraft:dirt': 2, 'minecraft:oak_planks': 4}, cut=2)
            self.assertEqual(balance['status'], 'PASS')
            self.assertEqual(proof['status'], 'FAIL')
            self.assertEqual(proof.get('soil_witnessed_dirt'), 1)
            from tools.harness.retained_storehouse import construction_acceptance
            combined = construction_acceptance(
                dict(balance, warehouse_proofs=[proof]),
                {'touched_item_kinds': ['minecraft:dirt'],
                 'construction_kinds_on_ground': {}})
            self.assertEqual(combined['status'], 'FAIL')

    def test_return_with_player_dirt_movement_same_frame_is_unproven(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            before, builder, project, record = self.soil_fixture(root)
            frames = self.soil_carry_chain_frames(builder, record)
            frames[3][1].append({'Player': {'uuid': 'player-1', 'inventory': [],
                                             'carried': None, 'grid': []}})
            proof, observer = self.soil_proof(
                root, frames, after_banks=self.PLANKS_AFTER, cut=2)
            self.assertEqual(proof['status'], 'FAIL')
            self.assertEqual(proof.get('soil_witnessed_dirt'), 1)

    def test_return_to_shared_point_is_unproven(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            before, builder, project, record = self.soil_fixture(root)
            proof, observer = self.soil_proof(
                root, self.soil_carry_chain_frames(builder, record),
                after_banks=self.PLANKS_AFTER, cut=2, shared_point=True)
            self.assertEqual(proof['status'], 'FAIL')
            self.assertEqual(proof.get('soil_witnessed_dirt'), 0)

    def test_return_with_extra_authorized_gain_same_frame_is_unproven(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            before, builder, project, record = self.soil_fixture(root)
            frames = self.soil_carry_chain_frames(builder, record)
            frames[3][1].append({'BlockEntity': {'pos': [3, 3, 3],
                                                  'slots': [stack(1, 1)], 'tick': 4}})
            proof, observer = self.soil_proof(
                root, frames, after_banks=self.PLANKS_AFTER, cut=2)
            self.assertEqual(proof['status'], 'FAIL')
            self.assertEqual(proof.get('soil_witnessed_dirt'), 1)

    def test_indistinguishable_two_structure_cuts_same_frame_unproven(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            first = actor(7, 'Builder', [2.5, 2, 2.5])
            first['tick'] = 1
            second = actor(8, 'Builder', [3.5, 2, 3.5])
            second['tick'] = 1
            frames = [(1, [{'BlockEntity': {'pos': [2, 2, 2], 'slots': [stack(1, 1)],
                                            'tick': 1}},
                           {'BlockEntity': {'pos': [3, 3, 3], 'slots': [stack(1, 1)],
                                            'tick': 1}},
                           self.soil_cut_entry(),
                           self.soil_cut_entry(structure='storage-2'),
                           {'Entity': first}, {'Entity': second}])]
            proof, observer = self.soil_proof(root, frames, after_banks=self.PLANKS_AFTER)
            self.assertEqual(proof['status'], 'FAIL')
            self.assertEqual(proof.get('soil_reason'),
                             'soil_surplus_unproven_no_same_frame_cut_credit')
            self.assertIn('same_frame_structure_cut_credit',
                          proof.get('soil_unavailable_fields', []))

    def test_return_and_independent_direct_cut_same_frame(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            before, builder, project, record = self.soil_fixture(root)
            frames = self.soil_carry_chain_frames(builder, record)
            for entries in (frames[2][1], frames[3][1]):
                for entry in entries:
                    if 'Settlement' in entry:
                        projects = entry['Settlement']['image']['value']['projects']
                        projects[0]['builder'] = None
                        projects[1]['builder'] = ['actor-8', None]
            frame4 = frames[3][1]
            frame4.append({'BlockEntity': {'pos': [3, 3, 3], 'slots': [stack(1, 1)],
                                           'tick': 4}})
            frame4.append(self.soil_cut_entry(structure='storage-2'))
            other = actor(8, 'Builder', [3.5, 2, 3.5])
            other['tick'] = 4
            frame4.append({'Entity': other})
            proof_a, observer = self.soil_proof(
                root, frames, after_banks=self.PLANKS_AFTER, cut=2)
            self.assertEqual(proof_a['status'], 'PASS')
            self.assertEqual(proof_a.get('soil_witnessed_dirt'), 2)
            building_b = {'min': [120, 66, 120], 'max': [124, 71, 128]}
            records_b = {'structure/storage-2': {
                'snapshot': {'origin': [120, 64, 120], 'state': 'committed', 'consumed': []},
                'cut_credits': {'1': 1}}}
            projects_b = {'storage-2': {
                'settlement': 1, 'wal': 'test', 'structure': 'storage-2',
                'blueprint': 'storage', 'origin': [120, 66, 120],
                'builder': ['actor-8', None]}}
            proof_b, _ = self.soil_proof(
                root, frames,
                after_banks=[{'position': [121, 67, 121], 'slots': [stack(2, 4)]}],
                building=building_b, records=records_b, projects=projects_b)
            self.assertEqual(proof_b['status'], 'PASS')
            self.assertEqual(proof_b.get('soil_witnessed_dirt'), 1)

    def test_audit_growth_combined_direct_with_physical_preimage(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            archive = root / 'journal-witness'
            archive.mkdir()
            registry = Path(audit.__file__).resolve().parents[2] / 'data/vanilla/reports/blocks.json'
            chest_id = json.loads(registry.read_text())['minecraft:chest']['states'][0]['id']
            before, builder, project, record = self.soil_fixture(root, known_bank=False)
            before['structure_postimages'] = {}
            for entity in before['dimensions'][audit.DIMENSION]['entities'].values():
                entity['item'] = None
            unchanged = copy.deepcopy(builder)
            unchanged['tick'] = 2
            write_batch(archive, 1, [{'Block': {'pos': [2, 2, 2], 'state': chest_id}}])
            write_batch(archive, 2, [{'BlockEntity': {'pos': [2, 2, 2],
                                                      'slots': [stack(1, 1)], 'tick': 2}},
                                     self.soil_cut_entry(), {'Entity': unchanged}])
            after = copy.deepcopy(before)
            after['checkpoint_tick'] = 2
            after['dimensions'][audit.DIMENSION]['tick'] = 2
            after['banks'] = [{'position': [110, 67, 111], 'slots': [stack(2, 4)]},
                              {'position': [2, 2, 2], 'slots': [stack(1, 1)]}]
            after['structure_postimages'] = {'structure/storage-1': {
                'snapshot': {'origin': [109, 64, 106], 'state': 'committed', 'consumed': [],
                             'stages': [], 'watermark': 2},
                'cut_credits': {'1': 1}, 'crafting_delta': {}}}
            config = root / 'server.toml'
            config.write_text('[test_acceleration]\ngathering_yield = 4.0\n')
            building = dict(self.SOIL_BUILDING, kind='storage')
            (root / 'run.json').write_text(json.dumps({'status': 'failed', 'snapshots': [
                {'settlements': [{'id': 1, 'buildings': []}]},
                {'settlements': [{'id': 1, 'buildings': [building]}]}]}))
            def probe(binary, config_, source, positions, receipt):
                self.assertEqual(positions, {(2, 2, 2)})
                return {'source_unchanged': True, 'checkpoint_tick': 0,
                        'blocks': [{'x': 2, 'y': 2, 'z': 2, 'state': 0}]}
            result = audit.audit_growth(before, after, self.SOIL_NAMES, root, root / 'binary',
                                        config, root / 'source', probe, reconcile)
            self.assertEqual(result['warehouse_proofs'][0]['status'], 'PASS')
            self.assertEqual(result['warehouse_proofs'][0].get('soil_witnessed_dirt'), 1)
            combined = construction_acceptance(
                result, reconcile(before, after, self.SOIL_NAMES,
                                  required_items={'minecraft:dirt'}))
            self.assertEqual(combined['status'], 'PASS')

    def test_fully_consumed_soil_needs_no_bank_witness(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            proof, observer = self.soil_proof(root, [], after_banks=self.PLANKS_AFTER,
                                              consumed=1)
            self.assertEqual(self.soil_balance(observer, {}, {}, consumed=1)['status'], 'PASS')
            self.assertEqual(proof['status'], 'PASS')
            self.assertEqual(proof.get('soil_reason'), 'soil_fully_consumed')

    def test_missing_authorized_banks_field_is_explicitly_unproven(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            before, builder, *_ = self.soil_fixture(root, authorized=False)
            unchanged = copy.deepcopy(builder)
            unchanged['tick'] = 1
            frames = [(1, [{'BlockEntity': {'pos': [2, 2, 2], 'slots': [stack(1, 1)],
                                            'tick': 1}},
                           {'Entity': unchanged}])]
            proof, observer = self.soil_proof(root, frames, after_banks=self.PLANKS_AFTER,
                                              authorized=False)
            self.assertEqual(proof['status'], 'FAIL')
            self.assertEqual(proof.get('soil_reason'),
                             'soil_surplus_unproven_no_authorized_bank_witness')
            self.assertIn('authorized_banks', proof.get('soil_unavailable_fields', []))

    def finalizer_fixture(self, root, entries):
        archive = root / 'journal-witness'
        archive.mkdir()
        write_batch(archive, 1, entries)
        before = {'checkpoint_tick': 0, 'banks': [], 'structure_postimages': {},
                  'globals': {'checkpoint': {'climate': {
                      'game_clock': {'running': {'held_ticks': 0}}}}},
                  'dimensions': {audit.DIMENSION: {'tick': 0, 'entities': {}, 'players': {}}}}
        after = copy.deepcopy(before)
        after['checkpoint_tick'] = after['dimensions'][audit.DIMENSION]['tick'] = 1
        config = root / 'server.toml'
        config.write_text('[test_acceleration]\ngathering_yield = 4.0\n')
        (root / 'run.json').write_text(json.dumps({'status': 'failed', 'snapshots': []}))
        return before, after, config

    def test_finalizer_without_block_frames_never_requests_an_empty_native_probe(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            before, after, config = self.finalizer_fixture(root, [])
            def forbidden_probe(*args):
                self.fail('no Block frames require no physical block preimages')
            result = audit.audit_growth(before, after, NAMES, root, root / 'binary',
                                        config, root / 'source', forbidden_probe, reconcile)
            self.assertEqual(result['warehouse_proofs'], [])
            self.assertEqual(result['causal_observer']['gathering'], [])
            self.assertEqual(json.loads((root / 'run.json').read_text())['status'], 'failed')

    def test_finalizer_without_census_keeps_real_block_preimages_and_no_warehouse_proof(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            before, after, config = self.finalizer_fixture(root, [
                {'Block': {'pos': [1, 2, 3], 'state': 0}}])
            def physical_probe(binary, config, source, positions, receipt):
                self.assertEqual(positions, {(1, 2, 3)})
                return {'source_unchanged': True, 'checkpoint_tick': 0,
                        'blocks': [{'x': 1, 'y': 2, 'z': 3, 'state': 0}]}
            result = audit.audit_growth(before, after, NAMES, root, root / 'binary',
                                        config, root / 'source', physical_probe, reconcile)
            self.assertEqual(result['warehouse_proofs'], [])
            self.assertEqual(json.loads((root / 'run.json').read_text())['status'], 'failed')

    def test_retained_checkpoint_project_survives_first_frame_completion(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            before, preimages = self.fixture(root)
            project = {'structure': 'retained-storage', 'blueprint': 'storage',
                       'origin': [109, 66, 106], 'builder': ['builder', None]}
            before['globals']['settlement/1'] = {
                'dimension': audit.DIMENSION, 'value': {'id': 1, 'projects': [project]}}
            write_batch(root, 1, [{'Settlement': {'image': {'id': 1, 'value': {'projects': []}}}}])
            result = audit.observe(before, root, 2, NAMES, STATES, preimages, 4, {})
            self.assertEqual(result['project_structures']['retained-storage'],
                             {'settlement': 1, 'wal': 'checkpoint/0', **project})

    def test_project_identity_survives_completed_project_removal(self):
        projects = {}
        project = {'structure': 'storage-1', 'blueprint': 'storage',
                   'origin': [109, 66, 106], 'builder': ['builder', None]}
        audit.record_projects(projects, [('Settlement', {'image': {
            'id': 1, 'value': {'projects': [project]}}})], 'creation-frame')
        audit.record_projects(projects, [('Settlement', {'image': {
            'id': 1, 'value': {'projects': []}}})], 'completion-frame')
        self.assertEqual(projects['storage-1'], {'settlement': 1, 'wal': 'creation-frame', **project})


if __name__ == '__main__':
    unittest.main()
