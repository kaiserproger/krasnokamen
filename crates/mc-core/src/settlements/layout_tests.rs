use super::*;
use crate::settlements::SettlementId;
use crate::settlements::allocator::tests::block;
use crate::settlements::buildings::{BuildingId, BuildingKind};
use crate::settlements::construction::tests::{fixture, open_plan};

/// The construction fixture's bell.
const ANCHOR: [i32; 3] = [8, 201, 8];

#[test]
fn street_grid_reserves_roads_verges_lots_and_an_open_plaza() {
    for offset in [-1, 0, 1] {
        for along in [-40, 0, 13, 40] {
            assert_eq!(cell(ANCHOR, 8 + offset, along), Cell::Road);
            assert_eq!(cell(ANCHOR, along, 8 + PERIOD + offset), Cell::Road);
        }
    }
    // The square around the bell stays open, verges included.
    assert_eq!(cell(ANCHOR, 12, 12), Cell::Plaza);
    assert_eq!(cell(ANCHOR, 10, 12), Cell::Plaza);
    assert_eq!(cell(ANCHOR, 10, 13), Cell::Verge);
    // East of the avenue: verge, two lot rows of the deepest blueprint with
    // the one-column gap between them (the outer row's door column included),
    // the ring road with its verges, and the wall line on the outer verge.
    assert_eq!(cell(ANCHOR, 10, 20), Cell::Verge);
    for x in 11..=33 {
        assert_eq!(cell(ANCHOR, x, 20), Cell::Lot, "{x}");
    }
    assert_eq!(cell(ANCHOR, 34, 20), Cell::Verge);
    for x in 35..=37 {
        assert_eq!(cell(ANCHOR, x, 20), Cell::Road, "{x}");
    }
    // The wall line sits 30 columns out, i.e. 38 blocks from the bell:
    // docs/settlements/construction.md states the settlement wall distance.
    assert_eq!(cell(ANCHOR, 38, 20), Cell::Wall);
    assert_eq!(cell(ANCHOR, 39, 20), Cell::Lot);
}

#[test]
fn stretches_partition_every_road_column_and_own_one_verge_lamp() {
    let mut owner = HashMap::new();
    for x in -40..=60 {
        for z in -40..=60 {
            let found = tile(ANCHOR, x, z);
            if cell(ANCHOR, x, z) != Cell::Road {
                assert_eq!(found, None, "{x} {z}");
                continue;
            }
            let found = found.unwrap_or_else(|| panic!("road {x} {z} has no stretch"));
            assert!(
                (found.min[0]..=found.max[0]).contains(&x)
                    && (found.min[1]..=found.max[1]).contains(&z),
                "{x} {z} outside {found:?}"
            );
            owner.insert((x, z), found);
        }
    }
    let stretches: HashSet<Tile> = owner.values().copied().collect();
    let mut lamps = HashSet::new();
    for stretch in &stretches {
        for x in stretch.min[0]..=stretch.max[0] {
            for z in stretch.min[1]..=stretch.max[1] {
                if let Some(found) = owner.get(&(x, z)) {
                    assert_eq!(found, stretch, "stretches overlap at {x} {z}");
                }
            }
        }
        for [x, z] in lamp_columns(ANCHOR, stretch) {
            assert!(lamps.insert([x, z]), "shared lamp {x} {z} {stretch:?}");
            assert!(lamp_at(ANCHOR, x, z), "{stretch:?}");
            assert!(
                matches!(cell(ANCHOR, x, z), Cell::Verge | Cell::Plaza),
                "{stretch:?}"
            );
        }
    }
    // The crossing at the bell owns both diagonal plaza lamps; stretches run
    // eight to fourteen blocks.
    assert!(lamps.contains(&[10, 10]));
    assert!(lamps.contains(&[6, 6]));
    assert!(stretches.iter().all(|stretch| {
        let length = (stretch.max[0] - stretch.min[0]).max(stretch.max[1] - stretch.min[1]) + 1;
        (8..=14).contains(&length)
    }));
}

#[test]
fn walk_reaches_every_loaded_street_and_stops_at_water() {
    let (mut state, id, _) = fixture();
    open_plan(&mut state);
    let loaded_roads = |network: &Network<'_>| {
        let mut reached = 0;
        for x in -16..32 {
            for z in -16..32 {
                if cell(ANCHOR, x, z) == Cell::Road {
                    assert!(network.index.contains_key(&(x, z)), "{x} {z}");
                    reached += 1;
                }
            }
        }
        reached
    };
    {
        let record = state.settlements.get(id).unwrap();
        let network = Network::walk(&state, record);
        assert!(loaded_roads(&network) > 0);
        let report = report(&state, record);
        assert!(report.contains("Cut off: 0 by terrain"), "{report}");
        assert!(report.contains("Objective: "), "{report}");
    }
    // A sealed pool across the avenue south of the plaza.
    let water = block(&state, "minecraft:water", &[]);
    for x in 7..=9 {
        for y in 197..=199 {
            state.world.set_block(x, y, 20, state.registry.states.stone);
        }
        state.world.set_block(x, 200, 20, water);
    }
    state.world.fold_overlay();
    let record = state.settlements.get(id).unwrap();
    let network = Network::walk(&state, record);
    assert!(network.index.contains_key(&(8, 19)));
    assert!(!network.index.contains_key(&(8, 20)), "never walk on water");
    assert!(
        network.index.contains_key(&(8, 21)),
        "the dry verge bypasses the pool"
    );
    assert!(report(&state, record).contains("Cut off: 3 by terrain"));
    // Flood the shoulders too: no dry crossing remains, so the far road
    // must still be cut off. Verge traversal never weakens fluid refusal.
    for x in [6, 10] {
        state.world.set_block(x, 200, 20, water);
    }
    state.world.fold_overlay();
    let record = state.settlements.get(id).unwrap();
    let network = Network::walk(&state, record);
    for z in 20..32 {
        assert!(!network.index.contains_key(&(8, z)), "{z}");
    }
    let report = report(&state, record);
    // Three pool columns plus the avenue beyond it up to the loaded edge.
    assert!(report.contains("Cut off: 36 by terrain"), "{report}");
}

/// Each road side places a blueprint with its front edge on the door step
/// two blocks from the road, the entrance lined up with the road column, and
/// the footprint wholly on lot columns.
#[test]
fn lots_line_the_entrance_up_with_the_road_across_the_verge() {
    let (mut state, id, _) = fixture();
    open_plan(&mut state);
    let record = state.settlements.get(id).unwrap();
    let mut network = Network::walk(&state, record);
    let fronts = network.frontage();
    for (name, road, normal, origin, rotation) in [
        ("storage", [9, 200, 16], [1, 0], [11, 200, 13], 1),
        ("storage", [16, 200, 7], [0, -1], [13, 200, 1], 0),
        ("storage", [-1, 200, 9], [0, 1], [-6, 200, 11], 2),
        ("storage", [7, 200, 0], [-1, 0], [1, 200, -5], 3),
        ("house", [9, 200, 16], [1, 0], [11, 200, 13], 1),
        ("farm", [16, 200, 7], [0, -1], [13, 200, -4], 0),
    ] {
        assert!(fronts.contains(&(road, normal)), "{road:?}");
        let blueprint = blueprints::get(&state.registry, name).unwrap();
        let lot = network
            .lot(blueprint, road, normal)
            .unwrap_or_else(|| panic!("{name} at {road:?}"));
        assert_eq!((lot.origin, lot.rotation), (origin, rotation), "{name}");
        let turn = Rotation::from_quarter_turns(rotation);
        let entrance = blueprint.level(1).unwrap().rotated(turn).entrance;
        let at = [
            origin[0] + i32::from(entrance[0]),
            origin[2] + i32::from(entrance[2]),
        ];
        if normal[0] == 0 {
            assert_eq!(at[0], road[0], "{name}");
        } else {
            assert_eq!(at[1], road[2], "{name}");
        }
        // The door faces the road: out of the entrance toward it.
        assert_eq!(
            COMPASS[(front(blueprint).unwrap() + usize::from(rotation)) % 4],
            [-normal[0], -normal[1]],
            "{name}"
        );
        let [sx, _, sz] = blueprint.footprint(turn).map(i32::from);
        let door = [road[0] + 2 * normal[0], road[2] + 2 * normal[1]];
        assert!(
            (origin[0]..origin[0] + sx).contains(&door[0])
                && (origin[2]..origin[2] + sz).contains(&door[1]),
            "{name}: the door step is the front edge"
        );
    }
    // Plaza road columns front nothing.
    assert!(
        fronts
            .iter()
            .all(|(at, _)| { (at[0] - ANCHOR[0]).abs().max((at[2] - ANCHOR[2]).abs()) > PLAZA })
    );
}

/// The descent alone does not establish access. Every door also needs a way
/// back to the bell and a landing that clears the two-block lintel.
#[test]
fn road_verge_and_floor_steps_are_what_a_villager_walks() {
    let (mut state, id, _) = fixture();
    open_plan(&mut state);
    let (air, stone) = (state.registry.states.air, state.registry.states.stone);
    // Down two blocks to the verge and two more to the door column.
    for y in 199..=200 {
        state.world.set_block(10, y, 16, air);
    }
    state.world.set_block(10, 198, 16, stone);
    for y in 197..=200 {
        state.world.set_block(11, y, 16, air);
    }
    state.world.set_block(11, 196, 16, stone);
    state.world.fold_overlay();
    let blueprint = blueprints::get(&state.registry, "storage").unwrap();
    let record = state.settlements.get(id).unwrap();
    let mut network = Network::walk(&state, record);
    assert!(network.frontage().contains(&([9, 200, 16], [1, 0])));
    assert_eq!(
        network.lot(blueprint, [9, 200, 16], [1, 0]),
        None,
        "two successive drops strand the returning villager"
    );
    for x in [10, 11] {
        state.world.set_block(x, 199, 16, stone);
    }
    state.world.fold_overlay();
    let mut network = Network::walk(&state, state.settlements.get(id).unwrap());
    let lot = network
        .lot(blueprint, [9, 200, 16], [1, 0])
        .expect("a level landing one step down");
    assert_eq!((lot.origin, lot.rotation), ([11, 199, 13], 1));
    // A two-block rise across the verge is not.
    let (mut state, id, _) = fixture();
    open_plan(&mut state);
    for y in 201..=202 {
        state.world.set_block(10, y, 16, stone);
    }
    state.world.fold_overlay();
    let blueprint = blueprints::get(&state.registry, "storage").unwrap();
    let record = state.settlements.get(id).unwrap();
    let mut network = Network::walk(&state, record);
    assert_eq!(network.lot(blueprint, [9, 200, 16], [1, 0]), None);
}

#[path = "layout_road_tests.rs"]
mod roads;

/// A column beyond eight blocks of the bell's elevation is found from the
/// reached column next to it: a hillside village's streets climb.
#[test]
fn a_street_climbs_past_the_bell_elevation_band_one_block_at_a_time() {
    let (mut state, id, _) = fixture();
    open_plan(&mut state);
    let stone = state.registry.states.stone;
    // The avenue east of the plaza rises one block per column from x = 9.
    for x in 9..=24 {
        for z in 7..=9 {
            for y in 201..=200 + (x - 8) {
                state.world.set_block(x, y, z, stone);
            }
        }
    }
    state.world.fold_overlay();
    let record = state.settlements.get(id).unwrap();
    let network = Network::walk(&state, record);
    assert!(
        network.cells.iter().any(|at| at[0] == 24 && at[1] == 216),
        "the avenue reaches the column 16 blocks above the bell's floor"
    );
    assert!(matches!(
        sample(&state, record, 24, 8, false),
        Column::Blocked
    ));
}

/// A player-certified house (no blueprint placement on record) on the lots
/// east of the avenue, two stretches south of the plaza.
fn certified_house(state: &mut TickState, id: SettlementId) {
    let record = state.settlements.get_mut(id).unwrap();
    record.building_sequence += 1;
    let building = BuildingId((id.0 << 32) | record.building_sequence);
    record.buildings.insert(
        building,
        Building {
            id: building,
            settlement: id,
            kind: BuildingKind::House,
            level: 1,
            bounds: ScriptWorldBounds::new([11, 200, 25], [15, 204, 30]).unwrap(),
            work_points: Vec::new(),
            revision: 1,
            natural_zone: false,
        },
    );
}

/// The map shows the street work the planner owes: only on the walk from the
/// plaza to a standing building, the unpaved stretches and missing lamps.
#[test]
fn street_features_owe_work_on_the_walks_to_standing_buildings() {
    use construction::carry_release_tests::item;
    use construction::tests::complete;
    use mc_data::ItemStack;

    let (mut state, id, builder) = fixture();
    open_plan(&mut state);
    let grass = block(&state, "minecraft:grass_block", &[]);
    for x in 7..=9 {
        for z in 13..=23 {
            state.world.set_block(x, 200, z, grass);
        }
    }
    state.world.fold_overlay();
    let features = |state: &TickState| {
        street_features(state, state.settlements.get(id).unwrap())
            .into_iter()
            .map(|(kind, bounds)| (kind, bounds.min, bounds.max))
            .collect::<Vec<_>>()
    };
    assert!(features(&state).is_empty(), "no building, no street work");
    certified_house(&mut state, id);
    // Only the grass columns need paving. The walk starts at the bell's
    // crossing (its own corner post), then traverses both avenue stretches.
    let owed = [
        (ROAD, [7, 200, 13], [9, 200, 23]),
        (LAMP, [10, 201, 10], [10, 203, 10]),
        (LAMP, [6, 201, 6], [6, 203, 6]),
        (LAMP, [10, 201, 19], [10, 203, 19]),
        (LAMP, [10, 201, 28], [10, 203, 28]),
    ];
    assert_eq!(features(&state), owed);
    // The opposite frontage owes the same work, and serving both at once
    // must not charge for any post twice.
    let town = state.settlements.get_mut(id).unwrap();
    town.buildings.values_mut().next().unwrap().bounds =
        ScriptWorldBounds::new([1, 200, 25], [5, 204, 30]).unwrap();
    assert_eq!(features(&state), owed);
    certified_house(&mut state, id);
    assert_eq!(features(&state), owed);

    // Pay for one post at a time. Each must disappear from the map only
    // when built, leaving the other posts due on the same shared route.
    construction::tick(&mut state);
    assert_eq!(
        state.settlements.get(id).unwrap().projects[0].blueprint,
        ROAD
    );
    complete(&mut state, id, builder);
    let fence = item(&state, "minecraft:oak_fence");
    let torch = item(&state, "minecraft:torch");
    for i in 1..owed.len() {
        assert_eq!(runs(&state, id, LAMP), owed[i..]);
        let slots = &mut state.block_entities.get_mut(&(1, 201, 1)).unwrap().slots;
        slots[0] = ItemStack::new(fence, 2);
        slots[1] = ItemStack::new(torch, 1);
        // The direct-work driver may end outside the active chest chunk.
        state.entities.set_pos(builder, [1.5, 201.0, 2.5]);
        construction::tick(&mut state);
        let project = &state.settlements.get(id).unwrap().projects[0];
        assert_eq!(
            (project.blueprint.as_str(), project.origin),
            (LAMP, owed[i].1)
        );
        complete(&mut state, id, builder);
        let slots = &state.block_entities[&(1, 201, 1)].slots;
        assert!(slots[0].is_empty() && slots[1].is_empty());
        let [x, y, z] = owed[i].1;
        let post = |dy| block_path(&state, state.world.block_at(x, y + dy, z).unwrap()).unwrap();
        assert_eq!(
            [post(0), post(1), post(2)],
            ["oak_fence", "oak_fence", "torch"]
        );
    }
    assert_eq!(features(&state), [(PAVED, [7, 200, 13], [9, 200, 23])]);
}

/// The street features of one kind as `(kind, min, max)` rectangles (the
/// avenue's first stretch is x 7..9, z 10..23).
fn runs(
    state: &TickState,
    id: SettlementId,
    wanted: &str,
) -> Vec<(&'static str, [i32; 3], [i32; 3])> {
    street_features(state, state.settlements.get(id).unwrap())
        .into_iter()
        .filter(|(kind, _)| *kind == wanted)
        .map(|(kind, bounds)| (kind, bounds.min, bounds.max))
        .collect()
}

fn covers(features: &[(&'static str, [i32; 3], [i32; 3])], x: i32, z: i32) -> bool {
    features
        .iter()
        .any(|(_, min, max)| (min[0]..=max[0]).contains(&x) && (min[2]..=max[2]).contains(&z))
}

/// A finished road is a map feature of its own: the reached columns whose
/// surface is a dirt path, on every stretch (a building or not). A gap in the
/// paving (stone left as it is) splits it in two rectangles; none spans the gap.
#[test]
fn paved_road_is_exact_runs_that_never_span_a_gap() {
    let (mut state, id, _) = fixture();
    open_plan(&mut state);
    let path = block(&state, "minecraft:dirt_path", &[]);
    for x in 7..=9 {
        for z in (10..=12).chain(18..=23) {
            state.world.set_block(x, 200, z, path);
        }
    }
    state.world.fold_overlay();
    assert_eq!(
        runs(&state, id, PAVED),
        [
            (PAVED, [7, 200, 10], [9, 200, 12]),
            (PAVED, [7, 200, 18], [9, 200, 23]),
        ]
    );
    assert!(
        runs(&state, id, ROAD).is_empty(),
        "no building, no road work"
    );
}

/// A column of water inside the band is never drawn as road, though paved
/// columns on both sides of it are reached around it.
#[test]
fn paved_road_is_not_drawn_over_a_blocked_column() {
    let (mut state, id, _) = fixture();
    open_plan(&mut state);
    let path = block(&state, "minecraft:dirt_path", &[]);
    let water = block(&state, "minecraft:water", &[]);
    for x in 7..=9 {
        for z in 10..=23 {
            state.world.set_block(x, 200, z, path);
        }
    }
    for z in 15..=16 {
        state.world.set_block(8, 200, z, water);
    }
    state.world.fold_overlay();
    let paved = runs(&state, id, PAVED);
    for z in [14, 17] {
        assert!(covers(&paved, 8, z), "(8, {z}) is paved: {paved:?}");
    }
    for z in [15, 16] {
        assert!(!covers(&paved, 8, z), "(8, {z}) is water: {paved:?}");
        assert!(covers(&paved, 7, z) && covers(&paved, 9, z), "{paved:?}");
    }
}

/// A stretch part paved, part still owed paving shows both, on disjoint
/// columns: the paved columns are not painted as planned, nor the planned as paved.
#[test]
fn part_paved_part_planned_stretch_shows_each_on_its_own_columns() {
    let (mut state, id, _) = fixture();
    open_plan(&mut state);
    let path = block(&state, "minecraft:dirt_path", &[]);
    let grass = block(&state, "minecraft:grass_block", &[]);
    for x in 7..=9 {
        for z in 13..=16 {
            state.world.set_block(x, 200, z, path);
        }
        for z in 17..=23 {
            state.world.set_block(x, 200, z, grass);
        }
    }
    state.world.fold_overlay();
    certified_house(&mut state, id);
    assert_eq!(
        runs(&state, id, PAVED),
        [(PAVED, [7, 200, 13], [9, 200, 16])]
    );
    assert_eq!(runs(&state, id, ROAD), [(ROAD, [7, 200, 17], [9, 200, 23])]);
}

/// The perimeter tiles the square wall line exactly once, holds a gatehouse
/// on every column of the four roads through the bell, and leaves every lot
/// inside it.
#[test]
fn perimeter_closes_the_square_wall_line_with_a_gatehouse_on_each_road() {
    let spans = perimeter_spans(ANCHOR);
    let mut owner = HashMap::new();
    for span in &spans {
        for x in span.min[0]..=span.max[0] {
            for z in span.min[1]..=span.max[1] {
                assert_eq!(owner.insert((x, z), span.kind), None, "{x} {z} owned twice");
            }
        }
        let length = (span.max[0] - span.min[0]).max(span.max[1] - span.min[1]) + 1;
        assert!(length <= 11, "{span:?}");
    }
    let mut line = HashSet::new();
    for x in ANCHOR[0] - 40..=ANCHOR[0] + 40 {
        for z in ANCHOR[2] - 40..=ANCHOR[2] + 40 {
            let on_line = (x - ANCHOR[0]).abs().max((z - ANCHOR[2]).abs()) == RING;
            if on_line {
                line.insert((x, z));
            }
            // No lot or verge is on the line: every non-road column of it is
            // wall. The two roads through the bell cross it in a gatehouse;
            // the other crossing roads get plain wall.
            if cell(ANCHOR, x, z) == Cell::Lot {
                assert!(!on_line, "{x} {z}");
            }
            if on_line && cell(ANCHOR, x, z) != Cell::Road {
                assert_eq!(cell(ANCHOR, x, z), Cell::Wall, "{x} {z}");
            }
            if cell(ANCHOR, x, z) == Cell::Road && on_line {
                let through_bell = (x - ANCHOR[0]).abs() <= 1 || (z - ANCHOR[2]).abs() <= 1;
                assert_eq!(
                    owner[&(x, z)],
                    if through_bell { GATE } else { PERIMETER },
                    "road crossing {x} {z}"
                );
            }
            assert!(
                !(on_line && lamp_at(ANCHOR, x, z)),
                "lamp on the wall line {x} {z}"
            );
        }
    }
    assert_eq!(line.len(), 8 * RING as usize);
    assert_eq!(owner.keys().copied().collect::<HashSet<_>>(), line);
    assert_eq!(spans.iter().filter(|span| span.kind == GATE).count(), 4);
    for gate in spans.iter().filter(|span| span.kind == GATE) {
        // Seven columns, centred on the road through the bell.
        let (along, across) = if gate.min[0] == gate.max[0] {
            (1, 0)
        } else {
            (0, 1)
        };
        assert_eq!(gate.max[along] - gate.min[along], 6, "{gate:?}");
        assert_eq!(gate.min[along] + 3, ANCHOR[2 * along]);
        assert_eq!(gate.min[across].abs_diff(ANCHOR[2 * across]), RING as u32);
    }
}

/// The plaza corners a well may use are open plaza columns. Only the bell
/// crossing owns a lamp column there: its northwest plaza lamp opposite the
/// southeast crossing lamp; a well built before that lamp blocks it instead.
#[test]
fn well_corners_are_open_plaza_squares_without_a_lamp() {
    let mut plaza_lamps = Vec::new();
    for span in well_spans(ANCHOR) {
        assert_eq!(span.kind, WELL);
        for x in span.min[0]..=span.max[0] {
            for z in span.min[1]..=span.max[1] {
                assert_eq!(cell(ANCHOR, x, z), Cell::Plaza, "{x} {z}");
                if lamp_at(ANCHOR, x, z) {
                    plaza_lamps.push([x, z]);
                }
            }
        }
    }
    assert_eq!(plaza_lamps, vec![[ANCHOR[0] - 2, ANCHOR[2] - 2]]);
}

/// Owner D27.4: a player's log standing on a street column (hiding its ground)
/// or at head height over it is the village's inside the territory: the
/// prepared street finds the same ground and may clear the log. Without forest
/// preparation the column stays blocked, and outside the territory the
/// player's history keeps the log protected.
#[test]
fn a_player_log_on_a_street_column_is_village_property_inside_the_territory_only() {
    for rise in [1, 2] {
        let (mut state, id, _) = fixture();
        open_plan(&mut state);
        let (x, z) = (8, 20);
        let record = state.settlements.get(id).unwrap();
        let Column::Ground { y, .. } = sample(&state, record, x, z, true) else {
            panic!("the bare plan column is ground");
        };
        let at = [x, y + rise, z];
        assert!(record.contains(at));
        let log = block(&state, "minecraft:oak_log", &[]);
        state.world.set_block(at[0], at[1], at[2], log);
        state.world.fold_overlay();
        state.block_log = crate::settlements::forestry::tests::player_history(&state, at, 0);
        let record = state.settlements.get(id).unwrap();
        assert!(
            matches!(sample(&state, record, x, z, false), Column::Blocked),
            "rise {rise}: a log is not street headroom without forest preparation"
        );
        assert!(
            matches!(
                sample(&state, record, x, z, true),
                Column::Ground { y: ground, .. } if ground == y
            ),
            "rise {rise}: inside the territory the player's log is the village's"
        );
        let record = state.settlements.get_mut(id).unwrap();
        record.anchor = [x + 1_000, record.anchor[1], z];
        record.radius = 8;
        let record = state.settlements.get(id).unwrap();
        assert!(!record.contains(at));
        assert!(
            !crate::settlements::forestry::Clearance::street(record, true)
                .clearable(&state, at, None),
            "rise {rise}: outside the territory the player's log stays protected"
        );
    }
}
