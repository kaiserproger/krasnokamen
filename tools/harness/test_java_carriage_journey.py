import unittest

from tools.harness.backends.java_carriage_journey import (
    ACCEPTED, BODY_MODEL, DOWNLOADED, HARNESS, HARNESS_MODEL, LOADED, WAGON, WAGON_MODEL,
    _body_wire, _convoy_ok, _display_uuid, _freight_ok, _inventory_holds,
    _inventory_model, _inventory_wire, _items, _leg_ok, _modeled, _pack_ok,
)
from tools.harness.wire import write_varint


def _string(value):
    data = value.encode()
    return write_varint(len(data)) + data


class CarriageJourneyTest(unittest.TestCase):
    def test_two_correct_totals_are_not_delivery_if_parcels_are_swapped_copied_or_stripped(self):
        def parcel(slot, item, count, name):
            return (f'{{Slot: {slot}b, id: "minecraft:{item}", count: {count}, '
                    'components: {"minecraft:custom_name": {text: "' + name + '"}}}')

        diamond = parcel(9, 'diamond', 7, 'Wagon-41')
        emerald = parcel(10, 'emerald', 5, 'Pack-38')
        originals = dict(zip(('wagon', 'donkey'), _items(f'[{diamond}, {emerald}]'), strict=True))
        box = parcel(0, 'diamond', 7, 'Wagon-41')
        pack = parcel(0, 'emerald', 5, 'Pack-38')

        def correct(player, wagon, donkey, delivered):
            return _freight_ok({'player': {'Inventory': f'[{player}]'}, 'wagon': {'Items': f'[{wagon}]'},
                                'donkey': {'Items': f'[{donkey}]'}}, originals, delivered)

        self.assertTrue(correct('', box, pack, ()))
        self.assertFalse(correct('', pack, box, ()))
        self.assertTrue(correct(diamond, '', pack, ('wagon',)))
        self.assertFalse(correct(diamond, box, pack, ('wagon',)))
        both = ('wagon', 'donkey')
        self.assertTrue(correct(f'{emerald}, {diamond}', '', '', both))
        for changed in (diamond.replace('Wagon-41', 'Wagon-42'), diamond.replace('count: 7', 'count: 6'),
                        '{Slot: 9b, id: "minecraft:diamond", count: 7}', f'{diamond}, {diamond}'):
            with self.subTest(changed=changed):
                self.assertFalse(correct(f'{emerald}, {changed}', '', '', both))

    def test_new_play_ids_ok_but_not_recreated_wagon_or_passenger(self):
        ids = {'player': 'driver', 'wagon': '88ed73b7-2576-4573-a83f-287654be9c78', 'donkey': 'draft', 'cow': 'cow'}
        view = {role: {'entity_id': n, 'entity_uuid': uid, 'x': 168.5, 'y': 144, 'z': 181,
                       'passengers': []} for n, (role, uid) in enumerate((ids | {'display': _display_uuid(ids['wagon'])}).items(), 1)}
        view['donkey'].update(z=183.35, passengers=['driver'])
        view['cow']['y'] = 144.7
        self.assertTrue(_convoy_ok(view, ids, True, True))
        reopened = {k: row | {'entity_id': row['entity_id'] + 70} for k, row in view.items()}
        reopened['donkey']['passengers'] = []
        self.assertTrue(_convoy_ok(reopened, ids, False, True))
        for role in ('wagon', 'display', 'cow'):
            with self.subTest(role=role):
                self.assertFalse(_convoy_ok(reopened | {role: reopened[role] | {'entity_uuid': 'replacement'}}, ids, False, True))
        self.assertFalse(_convoy_ok(reopened | {'wagon': reopened['wagon'] | {'passengers': ['cow']}}, ids, False, True))
        reopened['cow'].update(x=170, y=144)
        self.assertFalse(_convoy_ok(reopened, ids, False, True))
        self.assertTrue(_convoy_ok(reopened, ids, False, False))

    def test_driver_packets_cannot_cover_stranded_visual_or_passenger_or_fake_movement(self):
        before = {'player': [168.5, 144.51, 180.35], 'donkey': [168.5, 144, 180.35],
                  'wagon': [168.5, 144, 178], 'display': [168.5, 144, 178], 'cow': [168.5, 144.7, 178]}
        after = {key: [x, y, z + 8] for key, (x, y, z) in before.items()}
        ids = {'player': 1, 'donkey': 2, 'wagon': 11, 'display': -7, 'cow': 22}
        events = [{'kind': 'player_input', 'keys': 1}]
        for i in range(1, 33):
            events.append({'kind': 'move_vehicle', 'pos': [168.5, 144, 180.35 + i / 4]})
            events.extend({'kind': 'move_entity_pos', 'entity': ids[key], 'deltas': [(None, (0, 0, 1024))]}
                          for key in ('wagon', 'display', 'cow'))
        events.append({'kind': 'player_input', 'keys': 0})
        self.assertTrue(_leg_ok(before, after, events, ids))
        for key in ('wagon', 'display', 'cow'):
            self.assertFalse(_leg_ok(before, after | {key: before[key]}, events, ids))
            self.assertFalse(_leg_ok(before, after, [e for e in events if e.get('entity') != ids[key]], ids))
        self.assertFalse(_leg_ok(before, after, events[1:], ids))
        self.assertFalse(_leg_ok(before, after, [events[0], events[-1], *events[1:-1]], ids))
        for bad in ({'kind': 'set_passengers', 'entity': 11, 'passengers': []},
                    {'kind': 'set_passengers', 'entity': 2, 'passengers': [22]},
                    {'kind': 'remove_entities', 'removed': [22]},
                    {'kind': 'player_position'}, {'kind': 'move_minecart_along_track'}):
            self.assertFalse(_leg_ok(before, after, events[:4] + [bad] + events[4:], ids))

    def test_plain_named_stick_is_not_a_harness_and_paper_is_not_a_wagon(self):
        for slot, carrier, model in ((5, HARNESS, HARNESS_MODEL), (3, WAGON, WAGON_MODEL)):
            named = {'item_id': carrier[0], 'count': 1, 'name': model, 'item_model': carrier[0]}
            plain = (f'[{{Slot: {slot}b, id: "{carrier[0]}", count: 1, '
                     f'components: {{"minecraft:custom_name": "{model}"}}}}]')
            registered = plain.replace('minecraft:custom_name', 'minecraft:item_model')
            self.assertFalse(_modeled(named, carrier, model))
            self.assertFalse(_inventory_holds(plain, slot, carrier, model))
            self.assertTrue(_modeled(named | {'item_model': model}, carrier, model))
            self.assertTrue(_inventory_holds(registered, slot, carrier, model))
            ingredient = f'{{Slot: 17b, id: "{carrier[0]}", count: 1}}'
            self.assertTrue(_inventory_holds(registered[:-1] + ', ' + ingredient + ']', slot, carrier, model))
            duplicate = registered[1:].replace(f'Slot: {slot}b', 'Slot: 17b')
            self.assertFalse(_inventory_holds(registered[:-1] + ', ' + duplicate, slot, carrier, model))

    def test_wire_needs_actual_component_correct_carrier_and_inventory_slot(self):
        items = {17: 'minecraft:paper', 21: 'minecraft:stick'}
        model_patch = bytes((1, 17, 1, 0, 10)) + _string(WAGON_MODEL)
        name = WAGON_MODEL.encode()
        name_patch = bytes((1, 17, 1, 0, 6, 8)) + len(name).to_bytes(2, 'big') + name

        def received(patch, slot=3):
            kind = 'set_player_inventory'
            stacks, menu = _inventory_wire(kind, write_varint(slot) + patch, items)
            return [{'kind': kind, 'stacks': stacks, 'menu': menu}]

        self.assertTrue(_inventory_model(received(model_patch), 3, WAGON, WAGON_MODEL))
        self.assertFalse(_inventory_model(received(name_patch), 3, WAGON, WAGON_MODEL))
        self.assertFalse(_inventory_model(received(model_patch, 4), 3, WAGON, WAGON_MODEL))
        self.assertFalse(_inventory_model(received(model_patch[:1] + bytes([21]) + model_patch[2:]), 3, WAGON, WAGON_MODEL))

        raw = write_varint(-17) + bytes((23, 7, 1, 17, 1, 0, 10)) + _string(BODY_MODEL) + bytes((24, 0, 8, 255))
        self.assertEqual(_body_wire(raw, items, interaction=False), {'entity': -17, 'context': 8,
                         'stack': {'item': 'minecraft:paper', 'count': 1, 'model': BODY_MODEL}})
        with self.assertRaises(ValueError):
            _body_wire(write_varint(-17) + bytes((23, 0, 0, 255)), items, interaction=False)

    def test_pack_success_requires_exact_required_offer_and_no_early_models(self):
        url, sha1 = 'http://127.0.0.1:26150/carriages.zip', '1' * 40
        offer = {'kind': 'resource_pack_push', 'id': 'ours', 'url': url, 'sha1': sha1, 'required': True}
        accepted = {'kind': 'resource_pack', 'id': 'ours', 'action': ACCEPTED}
        downloaded = accepted | {'action': DOWNLOADED}
        loaded = accepted | {'action': LOADED}
        kit = {'kind': 'set_player_inventory', 'stacks': [[3, {'item': 'minecraft:paper', 'count': 1, 'model': WAGON_MODEL}]]}
        body = {'kind': 'set_entity_data', 'stack': {'item': 'minecraft:paper', 'count': 1, 'model': BODY_MODEL}}
        self.assertTrue(_pack_ok([offer, accepted, downloaded, loaded, kit, body], url, sha1))
        for rows in ([offer, downloaded, loaded], [offer, accepted, downloaded], [offer, accepted, loaded | {'id': 'other'}],
                     [offer | {'required': False}, accepted, loaded], [offer | {'sha1': '0' * 40}, accepted, loaded],
                     [offer | {'url': url + '?other'}, accepted, loaded], [offer, offer, accepted, loaded],
                     [accepted, offer, loaded], [offer, accepted, accepted | {'action': 1}],
                     [offer, accepted, kit, loaded], [offer, accepted, body, loaded]):
            with self.subTest(rows=rows):
                self.assertFalse(_pack_ok(rows, url, sha1))


if __name__ == '__main__':
    unittest.main()
