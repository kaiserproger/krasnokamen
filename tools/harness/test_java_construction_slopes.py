"""Independent block sections, physical custody and completion signals for the Java slope gate."""
from io import StringIO
import unittest

from .backends import java_construction_slopes as slopes
from .growth_accounting import live_carries


def block(name, **properties):
    return {'block_id': 'minecraft:' + name, 'properties': properties, 'fluid': {'empty': True}}


AIR, STONE, GRASS, PATH, WALL = map(block, ['air', 'stone', 'grass_block', 'dirt_path', 'cobblestone'])
WATER = {'block_id': 'minecraft:water', 'properties': {'level': '3'},
         'fluid': {'empty': False, 'fluid_id': 'minecraft:flowing_water', 'source': False, 'amount': 5}}


def section(up, finished):
    """Survey input drawn in courses, without the observer's level, ring, door or price helpers."""
    world, tops = {}, {}
    for first, last, west, east in [(-33, -23, 2, 3), (-22, -19, 2, 2), (-18, -11, 1, 1),
                                    (-10, 10, 0, 0), (11, 18, -1, -1), (19, 22, -2, -2), (23, 35, -2, -3)]:
        for z in range(first, last+1):
            for x in range(-32, 33):
                if min(abs(x), abs(z)) > 4 and max(abs(x), abs(z)) < 26:
                    continue
                top = tops[x, z] = 200 + up*(west if x < 6 else east)
                for y in range(195, 209):
                    world[x, y, z] = STONE if y < top else GRASS if y == top else AIR
    def door(x, z, direction):
        for dy, half in [(1, 'lower'), (2, 'upper')]:
            world[x, tops[x, z]+dy, z] = block('oak_door', half=half, facing=direction,
                                               hinge='left', powered='false', open='false')
    floor = tops[10, -30]
    for x in range(8, 13):
        for z in range(-32, -27):
            for h in range(5):
                if h in (0, 4) or max(abs(x-10), abs(z+30)) == 2:
                    world[x, floor+h, z] = STONE
    door(10, -28, 'south')
    world[9, floor+1, -31] = block('red_bed', part='foot', facing='east')
    world[10, floor+1, -31] = block('red_bed', part='head', facing='east')
    world[10, floor, -27] = PATH
    world[16, floor+1, -30] = block('poppy')
    world[17, floor, -30] = WATER
    for z in (33, 34):
        world[0, tops[0, z], z] = WATER
    world[1, 201, 0] = block('chest')
    for z in (-30, -31):
        top = tops[0, z]
        world[0, top, z] = world[0, top-1, z] = WALL if finished else AIR
    if not finished:
        world[0, 201, 0] = block('short_grass')
        return world
    # Three courses on the ordinary spans and four on the four piers. Twelve low ends
    # carry an extra stone: six transitions east, four west and one on each bank.
    for edge in (-30, 30):
        for i in range(-30, 31):
            for x, z in ((edge, i), (i, edge)):
                if z == -30 and x in (7, 8, 9, 10, 11, 12, 13, 16, 17):
                    continue
                for h in range(1, 5 if -3 <= i <= 3 else 4):
                    world[x, tops[x, z]+h, z] = WALL
        low = (-10, -18, 11, 19) if up == 1 else (-11, -19, 10, 18)
        for z in low:
            world[edge, tops[edge, z]+4, z] = WALL
    for z in ((-22, 23) if up == 1 else (-23, 22)):
        world[30, tops[30, z]+4, z] = WALL
    for z, x in [(-30, 5 if up == 1 else 6), (30, 6 if up == 1 else 5)]:
        world[x, tops[x, z]+4, z] = WALL
    for x in range(15, 19):
        for h in (1, 2, 3):
            world[x, floor+h, -31] = WALL
    for facing, x, z in [('north', 0, -30), ('east', 30, 0), ('west', -30, 0), ('south', 0, 30)]:
        door(x, z, facing)
    for x in (-4, -3, -2):
        for z in (-4, -3, -2):
            world[x, 201, z] = WALL
    world[-3, 201, -3], world[-3, 200, -3] = AIR, WATER
    for d in range(-29, 30):
        for i in (-1, 0, 1):
            world[d, 200, i] = world[i, tops[i, d], d] = PATH
    world[1, 200, 0] = GRASS
    for z in low:
        for x in (-1, 0, 1):
            world[x, tops[x, z]+1, z] = block('cobblestone_stairs', facing='north' if up == 1 else 'south',
                                              half='bottom')
    world[2, 201, 2] = world[2, 202, 2] = block('oak_fence')
    world[2, 203, 2] = block('torch')
    return world


class TerrainTests(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.finished = {sign: section(sign, True) for sign in (-1, 1)}

    def reject(self, pos, bad, sign=1):
        with self.subTest(sign=sign, position=pos, replacement=bad), self.assertRaises(RuntimeError) as error:
            slopes.survey(self.finished[sign] | {pos: bad}, sign, True)
        self.assertIn(str(pos), str(error.exception))

    def test_both_signed_terraces_preserve_the_house_and_charge_lower_panels_only(self):
        for sign, floor, sill in [(1, 203, 202), (-1, 197, 198)]:
            with self.subTest(floor=floor):
                before = slopes.survey(section(sign, False), sign, False)
                self.assertEqual(before['charges'], {})
                after = slopes.survey(self.finished[sign], sign, True)
                self.assertEqual((after['house_floor'], after['sill'], after['columns']), (floor, sill, 235))
                # 745 in the no-pit game test, plus two two-deep paid landings.
                self.assertEqual(after['charges'], {'minecraft:cobblestone': 749, 'minecraft:oak_door': 4,
                                                   'minecraft:cobblestone_stairs': 12,
                                                   'minecraft:oak_fence': 2, 'minecraft:torch': 1})
                self.assertEqual((after['protected_water'], after['ford'], after['wells']), (5, [5, 5], [(-3, -3, 5)]))

    def test_prebuilt_footing_or_wall_is_not_an_empty_site(self):
        world = section(1, False)
        for pos in [(0, 201, -31), (0, 202, -30), (5, 205, -30), (15, 204, -31), (-4, 201, -3)]:
            with self.subTest(position=pos), self.assertRaises(RuntimeError):
                slopes.survey(world | {pos: WALL}, 1, False)

    def test_floating_wall_and_hollow_sill_fail_even_with_intact_lintel(self):
        for pos in [(30, 199, 5), (-30, 200, 12), (0, 201, -30), (0, 201, -31), (0, 200, -31), (0, 202, -30)]:
            self.reject(pos, AIR)

    def test_step_seams_and_both_face_connected_returns_are_mandatory(self):
        for pos in [(5, 206, -30), (-30, 204, -10), (30, 201, 23), (15, 205, -31), (18, 204, -31)]:
            self.reject(pos, AIR)
        self.reject((6, 201, -30), AIR, -1)

    def test_home_threshold_bed_buffer_flower_and_crossing_are_not_free_space(self):
        for pos, bad in [((8, 204, -30), AIR), ((10, 203, -27), GRASS), ((9, 204, -31), AIR),
                         ((7, 204, -30), WALL), ((16, 204, -30), AIR), ((17, 205, -30), WALL),
                         ((0, 201, 0), block('short_grass')), ((0, 200, 0), GRASS), ((-1, 202, -29), STONE),
                         ((0, 201, -10), AIR), ((0, 201, -10), block('cobblestone_stairs', facing='south', half='bottom'))]:
            self.reject(pos, bad)

    def test_mismatched_lower_and_upper_doors_do_not_count_as_a_crossing(self):
        for where, key, value in [((0, 204, -30), 'facing', 'east'), ((0, 204, -30), 'open', 'true'),
                                  ((0, 200, 30), 'hinge', 'right'), ((10, 205, -28), 'half', 'lower')]:
            row = self.finished[1][where]
            with self.subTest(position=where, changed=key), self.assertRaisesRegex(RuntimeError, 'wrong door'):
                slopes.survey(self.finished[1] | {where: row | {'properties': row['properties'] | {key: value}}}, 1, True)

    def test_flowing_water_is_wet_but_not_air_lava_waterlogged_stairs_or_an_unsupported_pool(self):
        self.reject((0, 199, 35), STONE)
        self.reject((0, 200, 35), WALL)
        for pos in [(0, 198, 33), (17, 203, -30), (-3, 200, -3)]:
            for replacement in (AIR, WATER | {'block_id': 'minecraft:cobblestone_stairs'},
                                WATER | {'fluid': WATER['fluid'] | {'amount': 0}},
                                WATER | {'fluid': WATER['fluid'] | {'fluid_id': 'minecraft:lava'}}):
                with self.subTest(position=pos, changed=replacement), self.assertRaises(RuntimeError):
                    slopes.survey(self.finished[1] | {pos: replacement}, 1, True)
            x, y, z = pos
            self.reject((x, y-1, z), AIR)
        self.reject((-4, 201, -3), AIR)

    def test_incomplete_duplicated_outside_and_unloaded_scan_are_not_absence(self):
        left = AIR | {'x': 2, 'y': 198, 'z': 5}
        right = left | {'x': 3}
        page = {'blocks': [left, right]}
        lo, hi = (2, 198, 5), (3, 198, 5)
        self.assertEqual(slopes._page(page, lo, hi)[hi]['block_id'], 'minecraft:air')
        for change in [{'blocks': [left]}, {'blocks': [left, right, right]}, {'blocks': [left, left]},
                       {'blocks': [left, right | {'z': 6}]}, {'blocks': [left, right | {'loaded': False}]},
                       {'next_offset': 2}, {'truncated': True}]:
            with self.subTest(change=change), self.assertRaisesRegex(RuntimeError, 'incomplete Java slice'):
                slopes._page(page | change, lo, hi)


class EvidenceTests(unittest.TestCase):
    def test_server_delta_accounts_for_every_carried_block_and_door(self):
        uid, other = 'builder', 'carrier'
        prefix = 'Villager has the following entity data: '
        before = {'chest': {'minecraft:cobblestone': 768, 'minecraft:oak_door': 4}, 'carries': {}}
        after = {'chest': {'minecraft:cobblestone': 19}, 'carries': {}}
        bill = {'minecraft:cobblestone': 749, 'minecraft:oak_door': 4}
        self.assertEqual(slopes.debit(before, after), bill)
        for item in bill:
            with self.subTest(item=item):
                carried = live_carries({uid: prefix + '[]', other: prefix + f'[{{count: 1, id: "{item}"}}]'})
                self.assertEqual(slopes.debit(before, after | {'carries': carried}), bill | {item: bill[item]-1})
        extra = after | {'chest': {'minecraft:cobblestone': 18}}
        self.assertEqual(slopes.debit(before, extra)['minecraft:cobblestone'], 750)
        self.assertEqual(slopes.debit(before, extra | {'carries': {uid: {'minecraft:cobblestone': 1}}}), bill)

        self.assertEqual(slopes.debit(after, before), {'minecraft:cobblestone': -749, 'minecraft:oak_door': -4})

    def test_missing_or_duplicate_carrier_ground_drop_and_player_custody_prevent_a_debit_claim(self):
        crew = ['builder', 'carrier']
        observer = {'inventory': '[]', 'game_type': 0}
        census = {'observer': observer, 'other_entities': [*crew, 'sheep'], 'items': [{'item_id': 'minecraft:dirt'}]}
        self.assertTrue(slopes.accounted(census, crew))
        for change in [{'other_entities': ['builder', 'sheep']}, {'other_entities': [*crew, 'carrier']},
                       {'observer': observer | {'inventory': '[{count: 1, id: "minecraft:oak_door"}]'}},
                       {'observer': observer | {'game_type': 3}}, {'items': [{'item_id': 'minecraft:cobblestone'}]}]:
            with self.subTest(change=change):
                self.assertFalse(slopes.accounted(census | change, crew))

    def test_idle_text_with_an_active_card_pending_order_or_missing_clock_line_is_not_done(self):
        page = {'title': 'Active projects: 0/8', 'active': [], 'pending': [],
                'lines': ['Pending orders: 0/8', 'Head: none', 'No active project; no queued order']}
        self.assertTrue(slopes.idle(page))
        for change in [{'active': ['Gate L1 · 26/26']}, {'pending': ['House L1']},
                       {'lines': page['lines'][:2]}, {'title': 'Active projects: 1/8'}]:
            with self.subTest(change=change):
                self.assertFalse(slopes.idle(page | change))

    def test_staged_unrelated_or_missing_work_does_not_complete_the_town(self):
        uid = '6c49cd54-3859-4b46-8ecf-4ce4104cf0eb'
        work = [('perimeter', pos) for pos in [(-22, 201, 3), (8, 201, 38), (38, 201, 3), (13, 203, -22)]]
        work += [('perimeter_gate', pos) for pos in [(5, 201, -23), (5, 199, 38), (-22, 201, 5), (38, 201, 5)]]
        work += [('well', (4, 200, 4)), ('road', (7, 200, 7)), ('lamp', (10, 201, 10))]
        lines = [f'INFO settlement_audit: settlement_infra_completed settlement=1 structure=settlement-1-{i} '
                 f'blueprint={kind} origin={list(pos)} builder=Some({uid}) role=Some(None) tick={i+10} game_time={i+9}'
                 for i, (kind, pos) in enumerate(work)]
        def observed(source):
            source = StringIO('\n'.join(source) + '\n')
            return slopes.committed(list(slopes._completions(source, (8, 8))), (8, 8), [uid], 1, 9, 19)
        self.assertTrue(observed(lines))
        for i, line in enumerate(lines):
            with self.subTest(missing=work[i]):
                self.assertFalse(observed(lines[:i] + lines[i+1:]))
        for i, old, new in [(-1, 'infra_completed', 'site_staged'), (-1, 'infra_completed', 'site_withdrawn'),
                            (-1, 'settlement=1', 'settlement=2'), (-1, uid, '0'*36),
                            (-1, 'Some(' + uid + ')', 'None'), (-1, '[10, 201', '[11, 201'),
                            (-1, 'game_time=19', 'game_time=20'), (0, 'game_time=9', 'game_time=8'),
                            (4, '[5, 201, -23]', '[5, 202, -23]'), (4, 'settlement-1-4', 'settlement-1-5'),
                            (1, '[8, 201, 38]', '[38, 201, 38]')]:
            wrong = lines.copy()
            wrong[i] = lines[i].replace(old, new)
            with self.subTest(event=wrong[i]):
                self.assertFalse(observed(wrong))
        self.assertFalse(observed(lines + [lines[4]]))
        self.assertFalse(observed([]))
        # A write split across two sprint acknowledgements is neither lost nor counted twice.
        stream = StringIO(lines[-1].replace('[10, 201', '[210, 201') + '\n' + lines[-1][:-1])
        self.assertEqual(list(slopes._completions(stream, (8, 8))), [])
        start = stream.tell()
        stream.seek(0, 2)
        stream.write('9\n')
        stream.seek(start)
        self.assertEqual([e['game_time'] for e in slopes._completions(stream, (8, 8))], [19])
        self.assertEqual(list(slopes._completions(stream, (8, 8))), [])

    def test_both_sides_both_directions_same_player_on_real_ground_and_server_agreement(self):
        def at(z):
            return {'uuid': 'owner', 'dry': True, 'client': [8.5, 202.9375, z], 'server': [8.5, 202.9375, z]}
        inside, outside = at(-20.5), at(-22.6)
        samples = [inside, outside, inside]
        self.assertTrue(slopes.crossed(samples, 8, 202, -22, 'north'))
        self.assertTrue(slopes.crossed([outside, inside, outside], 8, 202, -22, 'south'))
        lateral = [s | {side: s[side][::-1] for side in ('client', 'server')} for s in samples]
        self.assertTrue(slopes.crossed(lateral, -22, 202, 8, 'west'))
        self.assertFalse(slopes.crossed(lateral, -22, 202, 8, 'east'))
        for other in [inside, at(-21.5), outside | {'dry': False}, outside | {'uuid': 'other'},
                      outside | {'server': inside['server']}, outside | {'server': [8.5, 201, -22.6]}]:
            with self.subTest(sample=other):
                self.assertFalse(slopes.crossed([inside, other, inside], 8, 202, -22, 'north'))
        self.assertFalse(slopes.crossed([s | {'uuid': None} for s in samples], 8, 202, -22, 'north'))
        for pos in ([7.5, 202.9375, -22.6], [8.5, 203.9375, -22.6]):
            with self.subTest(position=pos):
                shifted = outside | {'client': pos, 'server': pos}
                self.assertFalse(slopes.crossed([inside, shifted, inside], 8, 202, -22, 'north'))
        self.assertFalse(slopes.crossed(samples[:2], 8, 202, -22, 'north'))
        self.assertFalse(slopes.crossed([inside, outside, outside], 8, 202, -22, 'north'))
