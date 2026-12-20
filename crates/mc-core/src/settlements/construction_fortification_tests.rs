//! The autonomous perimeter wall, its gatehouses and the well
//! (docs/settlements/construction.md#perimeter-gates-and-well).

use super::*;
use crate::boundary::{BlockPos, PlayerInput};
use crate::commands::{GameMode, Weather};
use crate::fluids::{BucketChange, Fluid, hydro};
use crate::settlements::allocator::tests::{test_state, villager};
use crate::settlements::buildings::BuildingKind;
use crate::settlements::construction::tests::{complete, fixture_in};
use crate::settlements::layout::{GATE, PERIMETER, RING, WELL};
use mc_data::ItemStack;
use mc_domain::{ConnectionId, Hand};
use mc_villager::Activity;
use std::collections::{HashSet, VecDeque};

const ANCHOR: [i32; 3] = [8, 201, 8];
const GROUND: i32 = 200;
const BASIN: BlockPos = BlockPos {
    x: 5,
    y: GROUND + 1,
    z: 5,
};

#[path = "construction_fortification_slope_tests.rs"]
mod slopes;

fn item(state: &TickState, name: &str) -> u32 {
    state
        .registry
        .items
        .id_of(&mc_data::Identifier::parse(format!("minecraft:{name}")).unwrap())
        .unwrap()
}

fn block_name(state: &TickState, x: i32, y: i32, z: i32) -> String {
    let id = state.world.physics_block_at(x, y, z).unwrap();
    state
        .registry
        .blocks
        .by_id(mc_world::BlockStateId(id))
        .unwrap()
        .block
        .id
        .path()
        .to_owned()
}

/// A flat plain at `y = 200` wide enough for the whole wall line around the
/// fixture's bell and the road stretches that cross it, ten residents, and a
/// chest stocking the whole fortification: cobblestone for every column and
/// one oak door per gatehouse.
fn town(residents: usize, stocked: bool) -> (TickState, SettlementId, crate::entities::EntitySlot) {
    town_in(test_state(), residents, stocked)
}

fn town_in(
    state: TickState,
    residents: usize,
    stocked: bool,
) -> (TickState, SettlementId, crate::entities::EntitySlot) {
    let (mut state, id, builder) = fixture_in(state);
    state
        .world
        .ensure_blocking(&rustc_hash::FxHashMap::from_iter((-3..=3).flat_map(|x| {
            (-3..=3).map(move |z| (crate::boundary::ChunkPos { x, z }, 0))
        })));
    let grass = crate::settlements::allocator::tests::block(&state, "minecraft:grass_block", &[]);
    for x in -40..=56 {
        for z in -40..=56 {
            state.world.set_block(x, GROUND, z, grass);
            for y in 201..224 {
                if (x, y, z) != (1, 201, 1) {
                    state.world.set_block(x, y, z, state.registry.states.air);
                }
            }
        }
    }
    state.world.fold_overlay();
    for n in 1..residents {
        let slot = villager(&mut state, [4.5 + n as f64 * 0.5, 201.0, 4.5]);
        let entity = state.entities.body(slot).id;
        crate::settlements::bind(&mut state, id, entity).unwrap();
    }
    if stocked {
        let (cobble, door) = (item(&state, "cobblestone"), item(&state, "oak_door"));
        let chest = state.block_entities.get_mut(&(1, 201, 1)).unwrap();
        for slot in 0..14 {
            chest.slots[slot] = ItemStack::new(cobble, 64);
        }
        chest.slots[14] = ItemStack::new(door, 4);
    }
    (state, id, builder)
}

/// SETTLEMENT-WALL-STRETCH-WITHOUT-STAND: a stretch whose still-owed columns
/// have no builder stand beside them is not planned at all, instead of being
/// admitted and cancelled again on every rotation.
#[test]
fn a_wall_stretch_without_a_builder_stand_is_not_planned() {
    let (mut state, id, builder) = town(10, true);
    let water = crate::settlements::allocator::tests::block(&state, "minecraft:water", &[]);
    let span = crate::settlements::layout::perimeter_spans(ANCHOR)
        .into_iter()
        .find(|span| span.kind == PERIMETER)
        .expect("the plan owes wall stretches");
    let x_fixed = span.min[0] == span.max[0];
    let side = if x_fixed {
        (span.min[0] - ANCHOR[0]).signum()
    } else {
        (span.min[1] - ANCHOR[2]).signum()
    };
    // Both inward columns of every column of the stretch become open water, so
    // the builder has nowhere to stand for this piece of the wall.
    for x in span.min[0]..=span.max[0] {
        for z in span.min[1]..=span.max[1] {
            for step in 1..=2 {
                let (wx, wz) = if x_fixed {
                    (x - side * step, z)
                } else {
                    (x, z - side * step)
                };
                state.world.set_block(wx, GROUND, wz, water);
            }
        }
    }
    state.world.fold_overlay();
    // The standless run must be rejected even when the gate beside it
    // already stands and the other wing is eligible for real construction.
    for expected in [WELL, GATE] {
        plan(&mut state, id);
        assert_eq!(
            state.settlements.get(id).unwrap().projects[0].blueprint,
            expected
        );
        finish(&mut state, id, builder);
    }
    let record = state.settlements.get(id).unwrap();
    let planned: Vec<_> = crate::settlements::layout::fortification(&state, record)
        .map(|(kind, work)| (kind, work.bounds.min, work.bounds.max))
        .collect();
    let overlaps = |min: [i32; 3], max: [i32; 3]| {
        min[0] <= span.max[0]
            && max[0] >= span.min[0]
            && min[2] <= span.max[1]
            && max[2] >= span.min[1]
    };
    assert!(
        !planned.iter().any(|&(_, min, max)| overlaps(min, max)),
        "the standless stretch is not admitted: {planned:?}"
    );
    assert!(
        planned.iter().any(|&(kind, _, _)| kind == PERIMETER),
        "the other wall stretches remain planned"
    );
}

/// A finished street or fortification project releases its Builder; the
/// planning tick hires one again before the next project, as `tick` does.
fn finish(state: &mut TickState, id: SettlementId, builder: crate::entities::EntitySlot) {
    let v = state.entities.row_mut(builder).villager.as_mut().unwrap();
    v.data.profession = Profession::Builder;
    v.activity = Activity::Work;
    complete(state, id, builder);
}

/// Plan and finish projects until the planner starts none; the blueprint name
/// of each, in order.
fn build_everything(
    state: &mut TickState,
    id: SettlementId,
    builder: crate::entities::EntitySlot,
) -> Vec<String> {
    let mut order = Vec::new();
    for _ in 0..40 {
        plan(state, id);
        let Some(project) = state.settlements.get(id).unwrap().projects.first().cloned() else {
            break;
        };
        order.push(project.blueprint);
        finish(state, id, builder);
    }
    order
}

/// Every wall and gate column of the ring, as `(x, z, across)` with `across`
/// the signed offset along the side from the road through the bell.
fn ring_columns() -> Vec<(i32, i32, i32)> {
    let mut columns = Vec::new();
    for x in ANCHOR[0] - RING..=ANCHOR[0] + RING {
        for z in ANCHOR[2] - RING..=ANCHOR[2] + RING {
            let (dx, dz) = (x - ANCHOR[0], z - ANCHOR[2]);
            if dx.abs().max(dz.abs()) == RING {
                columns.push((x, z, if dx.abs() == RING { dz } else { dx }));
            }
        }
    }
    columns
}

#[test]
fn ten_residents_wall_the_town_in_with_four_gates_and_one_well() {
    let (mut state, id, builder) = town(10, true);
    let order = build_everything(&mut state, id, builder);
    assert_eq!(order[0], WELL, "the well comes first: {order:?}");
    assert_eq!(order.iter().filter(|kind| *kind == WELL).count(), 1);
    assert_eq!(order.iter().filter(|kind| *kind == GATE).count(), 4);
    assert_eq!(order.iter().filter(|kind| *kind == PERIMETER).count(), 24);
    assert!(
        state.settlements.get(id).unwrap().projects.is_empty(),
        "nothing owed once the wall and well stand"
    );
    // Wall columns are three cobblestone blocks on the ground, gatehouse
    // columns four, with one door in the road's centre column.
    let mut doors = 0;
    for (x, z, across) in ring_columns() {
        let height = if across.abs() <= 3 { 4 } else { 3 };
        for step in 1..=height {
            let name = block_name(&state, x, GROUND + step, z);
            if across == 0 && step <= 2 {
                assert_eq!(name, "oak_door", "{x} {z} {step}");
                doors += usize::from(step == 1);
            } else {
                assert_eq!(name, "cobblestone", "{x} {z} {step}");
            }
        }
        assert_eq!(block_name(&state, x, GROUND + height + 1, z), "air");
    }
    assert_eq!(doors, 4);
    // The original ground seals the basin. Only the eight rim stones,
    // wall masonry and four complete doors have been paid for.
    let ring = 8 * RING * 3 + 4 * (7 - 2);
    assert_eq!(
        stock_and_carry(&state, builder, "cobblestone"),
        14 * 64 - ring - 8
    );
    assert_eq!(stock_and_carry(&state, builder, "oak_door"), 0);
    assert_eq!(stock_and_carry(&state, builder, "water_bucket"), 0);
    assert_eq!(stock_and_carry(&state, builder, "bucket"), 0);
    assert_eq!(block_name(&state, 5, GROUND, 5), "grass_block");
    assert_eq!(hydro::free(&state, BASIN, Fluid::Water), Some(0));
    for (x, z) in [
        (4, 4),
        (5, 4),
        (6, 4),
        (4, 5),
        (6, 5),
        (4, 6),
        (5, 6),
        (6, 6),
    ] {
        assert_eq!(block_name(&state, x, GROUND + 1, z), "cobblestone");
    }
    assert_closed(&state, None);
    plan(&mut state, id);
    assert!(state.settlements.get(id).unwrap().projects.is_empty());
    assert_eq!(hydro::free(&state, BASIN, Fluid::Water), Some(0));
    crate::plugin_structures::validate(&state).unwrap();
}

fn rain(state: &mut TickState, ticks: u16) {
    state.weather = (Weather::Rain, 60_000);
    state.world.hydro.atmosphere.rate = 125; // one paid quantum per column per step
    let mut writes = Vec::new();
    for _ in 0..ticks {
        crate::weather::rain::step(state, &mut writes);
    }
}

/// The generated town's high pad gets no liquid precipitation. Build the
/// same well on a rainy plains pad to exercise the actual weather receiver.
#[test]
fn rain_fills_the_well_and_a_survival_bucket_empties_it_without_reopening_work() {
    let plains = crate::mob_lanes::tests::fixture("minecraft:plains");
    let (mut state, id, builder) = town_in(plains, 10, true);
    let order = build_everything(&mut state, id, builder);
    assert_eq!(order[0], WELL);
    assert_eq!(order.iter().filter(|kind| *kind == WELL).count(), 1);
    let stone = stock_and_carry(&state, builder, "cobblestone");
    state.world.fold_overlay();
    let cloud = state.world.hydro.atmosphere.cloud_q;
    let floor = BlockPos { y: GROUND, ..BASIN };
    let column = [BASIN.x, BASIN.z];
    let paid = crate::weather::rain::debt(&state.world.hydro, column)
        .unwrap()
        .anchor;
    assert_eq!(block_name(&state, 5, GROUND, 5), "grass_block");
    assert!(crate::weather::rains_at(&state, floor));
    assert_eq!(hydro::free(&state, BASIN, Fluid::Water), Some(0));
    for (ticks, expected) in [
        (1, 1),
        (hydro::LAYER - 1, hydro::LAYER),
        (hydro::BUCKET - hydro::LAYER, hydro::BUCKET),
    ] {
        rain(&mut state, ticks);
        let water = hydro::free(&state, BASIN, Fluid::Water).unwrap();
        let debt = crate::weather::rain::debt(&state.world.hydro, column).unwrap();
        let received = debt.anchor - paid;
        assert_eq!(water, expected);
        assert_eq!(received, u64::from(water));
        assert_eq!(state.world.hydro.soil.get(floor), None);
        assert_eq!(debt.q, 0);
        plan(&mut state, id);
        assert!(state.settlements.get(id).unwrap().projects.is_empty());
        assert_eq!(
            BucketChange::draw(&state, BASIN, hydro::BUCKET).is_some(),
            expected == hydro::BUCKET
        );
        eprintln!(
            "rain: paid_q={received}, basin_q={water}, debt_q={}",
            debt.q
        );
    }
    let debit = cloud - state.world.hydro.atmosphere.cloud_q;
    assert!(debit >= u64::from(hydro::BUCKET));
    assert_eq!(block_name(&state, 5, GROUND + 1, 5), "water");
    draw_bucket(&mut state);
    assert_eq!(hydro::free(&state, BASIN, Fluid::Water), Some(0));
    plan(&mut state, id);
    assert!(state.settlements.get(id).unwrap().projects.is_empty());

    // The roof gets the next payment. Inert runoff closes in staggered
    // sweeps, so include the part still owed to this column.
    let roof = GROUND + 5;
    state
        .world
        .set_block(5, roof, 5, state.registry.states.stone);
    rain(&mut state, 200);
    let runoff = state.world.hydro.columns.get(column).unwrap();
    let debt = crate::weather::rain::debt(&state.world.hydro, column).unwrap();
    assert_eq!(runoff.y, roof);
    assert_eq!(runoff.runoff_q + debt.q, 200);
    eprintln!(
        "storm cloud debit_q={debit}; after draw: roof runoff_q={}, owed_q={}",
        runoff.runoff_q, debt.q
    );
    plan(&mut state, id);
    assert!(state.settlements.get(id).unwrap().projects.is_empty());
    assert_eq!(hydro::free(&state, BASIN, Fluid::Water), Some(0));
    assert!(BucketChange::draw(&state, BASIN, hydro::BUCKET).is_none());
    assert_eq!(stock_and_carry(&state, builder, "cobblestone"), stone);
    crate::plugin_structures::validate(&state).unwrap();
}

/// A visitor brings only an empty bucket, after the town is finished.
fn draw_bucket(state: &mut TickState) {
    state.weather = (Weather::Clear, 1_000);
    let connection = ConnectionId(1);
    crate::tick::run_tick(
        state,
        &[PlayerInput::Join {
            connection,
            uuid: uuid::Uuid::from_u128(1),
            name: "visitor".into(),
            permission_level: 0,
        }],
    );
    let actor = state.connections.entity_of(connection).unwrap();
    assert_eq!(state.players[&actor].game_mode, GameMode::Survival);
    let slot = state.entities.slot_of(actor).unwrap();
    state
        .entities
        .set_pos(slot, [5.5, f64::from(BASIN.y + 1), 5.5]);
    let bucket = ItemStack::new(item(state, "bucket"), 1);
    state.players.get_mut(&actor).unwrap().inventory.slots[0] = bucket;
    crate::tick::run_tick(
        state,
        &[PlayerInput::UseItem {
            connection,
            hand: Hand::Main,
            yaw: 0.0,
            pitch: 90.0,
            sequence: 1,
        }],
    );
    assert_eq!(
        state.players[&actor].inventory.slots[0],
        ItemStack::new(item(state, "water_bucket"), 1)
    );
}

/// Even walking through shallow water must not get around a closed gate.
fn assert_closed(state: &TickState, diverted: Option<(i32, i32)>) {
    let mut reached = HashSet::from([(ANCHOR[0], ANCHOR[2])]);
    let mut queue = VecDeque::from([(ANCHOR[0], ANCHOR[2])]);
    while let Some((x, z)) = queue.pop_front() {
        for (dx, dz) in [(1, 0), (-1, 0), (0, 1), (0, -1)] {
            let next = (x + dx, z + dz);
            if reached.contains(&next) || block_name(state, next.0, GROUND + 1, next.1) != "air" {
                continue;
            }
            assert!(
                (next.0 - ANCHOR[0]).abs().max((next.1 - ANCHOR[2]).abs()) <= RING,
                "walked out through a hole at {next:?}"
            );
            reached.insert(next);
            queue.push_back(next);
        }
    }
    assert!(reached.len() > 2000, "the town interior is open");
    assert!(
        reached.iter().all(|&(x, z)| {
            (x - ANCHOR[0]).abs().max((z - ANCHOR[2]).abs()) < RING || diverted == Some((x, z))
        }),
        "a walker reaches dry land on the wall line"
    );
}

/// The former free source is no longer an authored cell. The ledger must
/// accept the paid rim and paired door halves, but refuse unbilled water.
#[test]
fn the_free_water_source_and_door_halves_pass_ledger_validation() {
    let (mut state, id, builder) = town(10, true);
    for expected in [WELL, GATE] {
        plan(&mut state, id);
        let project = state.settlements.get(id).unwrap().projects[0].clone();
        assert_eq!(project.blueprint, expected);
        crate::plugin_structures::validate(&state).unwrap();
        finish(&mut state, id, builder);
        crate::plugin_structures::validate(&state).unwrap();
    }
    assert_eq!(stock_and_carry(&state, builder, "oak_door"), 3);
    let at = [11, GROUND, 5];
    let bounds = ScriptWorldBounds::new(at, at).unwrap();
    let free_water = executor::PlannedCell {
        at,
        state: state.registry.states.water,
        resource: None,
        quantity: 0,
        portion: executor::PortionKind::Build,
    };
    executor::prepare(
        &mut state,
        id,
        WELL.into(),
        bounds,
        bounds,
        vec![free_water],
    )
    .unwrap();
    assert!(crate::plugin_structures::validate(&state).is_err());
}

#[test]
fn a_well_skips_a_field_and_a_roof_without_remodelling_the_plaza() {
    let (mut state, id, builder) = town(10, true);
    let field = crate::settlements::allocator::tests::block(&state, "minecraft:farmland", &[]);
    state.world.set_block(5, GROUND, 5, field);
    let roof = GROUND + 16;
    state
        .world
        .set_block(11, roof, 5, state.registry.states.stone);
    plan(&mut state, id);
    let project = &state.settlements.get(id).unwrap().projects[0];
    assert_eq!(project.blueprint, WELL);
    assert_eq!(project.origin, [4, GROUND, 10]);
    finish(&mut state, id, builder);
    assert_eq!(block_name(&state, 5, GROUND, 5), "farmland");
    assert_eq!(block_name(&state, 11, roof, 5), "stone");
    assert_eq!(block_name(&state, 5, GROUND + 1, 10), "cobblestone");
    assert_eq!(stock_and_carry(&state, builder, "cobblestone"), 14 * 64 - 8);

    // The survey sees a later breach. It does not grant ownership: the
    // finished well is reserved and only walls and gates can reopen.
    let gap = [4, GROUND + 1, 10];
    state
        .world
        .set_block(gap[0], gap[1], gap[2], state.registry.states.air);
    let record = state.settlements.get(id).unwrap();
    let (kind, work) = crate::settlements::layout::fortification(&state, record)
        .next()
        .unwrap();
    assert_eq!(kind, WELL);
    assert_eq!(work.cells.len(), 1);
    assert_eq!(work.cells[0].at, gap);
    plan(&mut state, id);
    assert_eq!(
        state.settlements.get(id).unwrap().projects[0].blueprint,
        GATE
    );
    assert_eq!(block_name(&state, 4, GROUND + 1, 10), "air");
    assert_eq!(stock_and_carry(&state, builder, "cobblestone"), 14 * 64 - 8);
}

#[test]
fn neither_a_hole_nor_a_plug_is_a_well_and_only_the_missing_rim_stone_is_billed() {
    let (mut state, id, builder) = town(10, true);
    let y = GROUND + 1;
    let stone = state.registry.states.cobblestone;
    for (cx, cz) in [(5, 5), (11, 5), (5, 11)] {
        for x in cx - 1..=cx + 1 {
            for z in cz - 1..=cz + 1 {
                if (x, z) != (cx, cz) && (x, z) != (4, 10) {
                    state.world.set_block(x, y, z, stone);
                }
            }
        }
    }
    // Two complete rims, neither usable. The third is an unreserved cup
    // that could catch rain, but a diagonal is missing.
    state
        .world
        .set_block(5, GROUND, 5, state.registry.states.air);
    state.world.set_block(11, y, 5, state.registry.states.stone);
    plan(&mut state, id);
    let project = &state.settlements.get(id).unwrap().projects[0];
    assert_eq!(project.blueprint, WELL);
    assert_eq!(project.origin, [4, GROUND, 10]);
    finish(&mut state, id, builder);
    assert_eq!(block_name(&state, 5, GROUND, 5), "air");
    assert_eq!(block_name(&state, 11, y, 5), "stone");
    assert_eq!(block_name(&state, 4, y, 10), "cobblestone");
    assert_eq!(stock_and_carry(&state, builder, "cobblestone"), 14 * 64 - 1);
    crate::plugin_structures::validate(&state).unwrap();
    plan(&mut state, id);
    assert_eq!(
        state.settlements.get(id).unwrap().projects[0].blueprint,
        GATE
    );
}

#[test]
fn fewer_than_ten_residents_or_no_stock_start_no_fortification() {
    let (mut state, id, _) = town(9, true);
    plan(&mut state, id);
    assert!(state.settlements.get(id).unwrap().projects.is_empty());
    let (mut state, id, _) = town(10, false);
    plan(&mut state, id);
    assert!(state.settlements.get(id).unwrap().projects.is_empty());
}

/// Street paving crosses the wall line on all four axes. Paved first, the road
/// must not keep the gatehouse from standing on it.
#[test]
fn a_gatehouse_stands_on_a_road_that_was_paved_first() {
    let (mut state, id, builder) = town(10, true);
    for (x, z) in [(38, 8), (-22, 8), (8, 38), (8, -22)] {
        let tile = layout::tile(ANCHOR, x, z).unwrap();
        let record = state.settlements.get(id).unwrap();
        let work = layout::Network::walk(&state, record)
            .road_work(&tile)
            .expect("the road is unpaved");
        let project = Project {
            settlement: id,
            blueprint: layout::ROAD.into(),
            level: 1,
            origin: work.bounds.min,
            rotation: tile.axis,
            building: None,
            structure: String::new(),
            ordered: false,
            builder: None,
            order_seq: None,
        };
        assert!(begin_cells(&mut state, project, work.bounds, work.cells));
        finish(&mut state, id, builder);
    }
    let order = build_everything(&mut state, id, builder);
    assert_eq!(
        order.iter().filter(|kind| *kind == GATE).count(),
        4,
        "{order:?}"
    );
    for (x, z) in [(38, 8), (-22, 8), (8, 38), (8, -22)] {
        assert_eq!(block_name(&state, x, GROUND + 1, z), "oak_door", "{x} {z}");
    }
}

#[test]
fn a_column_over_water_stays_a_gap_and_the_rest_of_the_wall_stands() {
    let (mut state, id, builder) = town(10, true);
    let water = crate::settlements::allocator::tests::block(&state, "minecraft:water", &[]);
    state.world.set_block(38, GROUND, 20, water);
    state.world.fold_overlay();
    let order = build_everything(&mut state, id, builder);
    // Two straight runs and one return, none of which owns the water.
    assert_eq!(order.iter().filter(|kind| *kind == PERIMETER).count(), 26);
    assert!(!executor::area_held(
        &state,
        ScriptWorldBounds::new([38, 201, 20], [38, 203, 20]).unwrap()
    ));
    assert_eq!(block_name(&state, 38, GROUND, 20), "water");
    assert_eq!(block_name(&state, 38, GROUND + 1, 20), "air");
    assert_eq!(block_name(&state, 38, GROUND + 1, 19), "cobblestone");
    assert_eq!(block_name(&state, 38, GROUND + 1, 21), "cobblestone");
    for z in 19..=21 {
        for y in 201..=203 {
            assert_eq!(block_name(&state, 39, y, z), "cobblestone");
        }
    }
    // Seven taller columns at each gate, less the two halves of its door.
    // The bend replaces one column with three; the well costs eight stone.
    let ring = 8 * RING * 3 + 4 * (7 - 2);
    assert_eq!(
        stock_and_carry(&state, builder, "cobblestone"),
        14 * 64 - 8 - ring - (3 - 1) * 3
    );
    assert_closed(&state, Some((38, 20)));
}

fn stock_and_carry(state: &TickState, builder: crate::entities::EntitySlot, name: &str) -> i32 {
    let item = item(state, name);
    let hands = &state
        .entities
        .row(builder)
        .villager
        .as_ref()
        .unwrap()
        .inventory;
    state.block_entities[&(1, 201, 1)]
        .slots
        .iter()
        .chain(hands.iter().flatten())
        .filter(|stack| stack.item_id == item)
        .map(|stack| stack.count)
        .sum()
}

#[test]
fn both_faces_of_a_rise_join_across_projects_and_charge_only_missing_stone() {
    let (mut state, id, builder) = town(10, true);
    let z = ANCHOR[2] - RING;
    let (stone, air) = (state.registry.states.stone, state.registry.states.air);
    // A dip in the threshold, a paid block already standing, and a dip
    // immediately before the next stretch climbs onto a four-block bank.
    state.world.set_block(8, 199, z, stone);
    state.world.set_block(8, 200, z, air);
    state
        .world
        .set_block(20, 201, z, state.registry.states.cobblestone);
    state.world.set_block(22, 196, z, stone);
    for y in 197..=200 {
        state.world.set_block(22, y, z, air);
    }
    for x in 23..=25 {
        for y in 201..=204 {
            state.world.set_block(x, y, z, stone);
        }
    }
    state.world.fold_overlay();
    // Six pillars plus the lintel and the sill; eleven wall columns plus
    // eight joining blocks minus the existing one; then the falling face.
    for (kind, cost) in [
        (WELL, 8),
        (GATE, 27),
        (PERIMETER, 40),
        (PERIMETER, 33),
        (PERIMETER, 37),
    ] {
        let before = stock_and_carry(&state, builder, "cobblestone");
        plan(&mut state, id);
        let project = &state.settlements.get(id).unwrap().projects[0];
        assert_eq!(project.blueprint, kind);
        finish(&mut state, id, builder);
        assert_eq!(
            before - stock_and_carry(&state, builder, "cobblestone"),
            cost
        );
    }
    assert_eq!(stock_and_carry(&state, builder, "oak_door"), 3);
    assert_eq!(block_name(&state, 8, 200, z), "cobblestone");
    for y in 201..=202 {
        assert_eq!(block_name(&state, 8, y, z), "oak_door");
        for approach in [z - 1, z + 1] {
            assert_eq!(block_name(&state, 8, y, approach), "air");
        }
    }
    for (x, bottom) in [(22, 197), (23, 205), (24, 205), (25, 205), (26, 201)] {
        for y in bottom..=207 {
            assert_eq!(block_name(&state, x, y, z), "cobblestone", "{x} {y}");
        }
        assert_eq!(block_name(&state, x, 208, z), "air");
    }
    assert!(
        !layout::fortification(&state, state.settlements.get(id).unwrap())
            .flat_map(|(_, work)| work.cells)
            .any(|cell| cell.at[2] == z && (5..=33).contains(&cell.at[0]))
    );
}

#[test]
fn a_gate_uses_the_reached_street_above_and_below_the_bell_band() {
    for direction in [1, -1] {
        let (mut state, id, builder) = town(10, true);
        let (stone, air) = (state.registry.states.stone, state.registry.states.air);
        let north = ANCHOR[2] - RING;
        for z in north - 2..=3 {
            let level = GROUND + direction * (4 - z).min(12);
            for x in 3..=13 {
                for y in level + 1..=GROUND {
                    state.world.set_block(x, y, z, air);
                }
                for y in GROUND.min(level)..=level {
                    state.world.set_block(x, y, z, stone);
                }
            }
        }
        state.world.fold_overlay();
        let floor = GROUND + direction * 12;
        for kind in [WELL, GATE] {
            plan(&mut state, id);
            let project = &state.settlements.get(id).unwrap().projects[0];
            assert_eq!(project.blueprint, kind);
            if kind == GATE {
                assert_eq!(
                    layout::stand(&state, project, [8, floor + 4, north]),
                    Some([8, floor + 1, north + 1])
                );
            }
            finish(&mut state, id, builder);
        }
        assert_eq!(block_name(&state, 8, floor + 1, north), "oak_door");
        assert_eq!(block_name(&state, 8, floor + 2, north), "oak_door");
        for x in 5..=11 {
            assert_eq!(block_name(&state, x, floor + 4, north), "cobblestone");
        }
    }
}

#[test]
fn walls_leave_building_clearance_and_no_islands_between_protected_columns() {
    let (mut state, id, builder) = town(10, true);
    let composter = crate::settlements::allocator::tests::block(&state, "minecraft:composter", &[]);
    let flower = crate::settlements::allocator::tests::block(&state, "minecraft:poppy", &[]);
    let path = layout::paved_state(&state).unwrap();
    let stone = state.registry.states.stone;
    let x = ANCHOR[0] + RING;
    state.world.set_block(40, 201, 18, composter);
    state.world.set_block(x, 201, 26, flower);
    state.world.set_block(x, 200, 30, path);
    // An overhead shelf is not a new ground level for the wall.
    state.world.set_block(x, 205, 14, stone);
    // This street and its wall sit together on a cliff with no way up.
    for sx in 15..=18 {
        for z in -22..=-20 {
            for y in 201..=206 {
                state.world.set_block(sx, y, z, stone);
            }
        }
    }
    // A blocked gate centre must not leave six pillars across the road.
    state.world.set_block(-22, 201, 8, flower);
    state.world.fold_overlay();
    buildings::certify(
        &mut state,
        id,
        BuildingKind::Workshop(Profession::Farmer),
        ScriptWorldBounds::new([38, 200, 16], [42, 204, 20]).unwrap(),
    )
    .unwrap();
    // Reproduce two already funded entrances on opposite sides of the
    // protected district. Exercise both live fronts, not just a design map.
    let record = state.settlements.get(id).unwrap();
    let gates: Vec<_> = layout::fortification(&state, record)
        .filter(|(kind, w)| *kind == GATE && (w.bounds.min[0] == x || w.bounds.min[2] == x))
        .collect();
    assert_eq!(gates.len(), 2);
    for (_, work) in gates {
        let project = Project {
            settlement: id,
            blueprint: GATE.into(),
            level: 1,
            origin: work.bounds.min,
            rotation: 0,
            building: None,
            structure: String::new(),
            ordered: false,
            builder: None,
            order_seq: None,
        };
        assert!(begin_cells(&mut state, project, work.bounds, work.cells));
        finish(&mut state, id, builder);
    }
    let mut cells = HashSet::new();
    for _ in 0..40 {
        let record = state.settlements.get(id).unwrap();
        for (_, work) in layout::fortification(&state, record) {
            let bounds = work.bounds;
            assert!(
                bounds.max[0] < x - 1
                    || bounds.min[0] > x + 5
                    || bounds.max[2] < 15
                    || bounds.min[2] > 21,
                "reserved a building or its setback: {bounds:?}"
            );
            for protected in [[x, 26], [x, 30]] {
                assert!(
                    bounds.max[0] < protected[0]
                        || bounds.min[0] > protected[0]
                        || bounds.max[2] < protected[1]
                        || bounds.min[2] > protected[1],
                    "reserved a protected ring column {protected:?}: {bounds:?}"
                );
            }
            cells.extend(work.cells.into_iter().map(|cell| cell.at));
        }
        plan(&mut state, id);
        if state.settlements.get(id).unwrap().projects.is_empty() {
            break;
        }
        finish(&mut state, id, builder);
    }
    assert_eq!(block_name(&state, x, 201, 14), "cobblestone");
    assert_eq!(block_name(&state, x, 203, 31), "cobblestone");
    assert_eq!(block_name(&state, x, 201, 26), "poppy");
    assert_eq!(block_name(&state, x, 200, 30), "dirt_path");
    assert_eq!(block_name(&state, 40, 201, 18), "composter");
    for z in 15..=21 {
        assert_ne!(block_name(&state, x, 201, z), "cobblestone");
    }
    for z in 15..=21 {
        assert_eq!(
            block_name(&state, x + 6, 201, z),
            "cobblestone",
            "the wall did not route around the building at z={z}"
        );
    }
    for z in [14, 22] {
        for bx in (x + 1)..=(x + 5) {
            assert_eq!(
                block_name(&state, bx, 201, z),
                "cobblestone",
                "the detour arm is open at {bx},{z}"
            );
        }
    }
    for z in [22, 25, 27, 29] {
        assert_eq!(block_name(&state, x, 201, z), "cobblestone");
    }
    assert!(cells.contains(&[x, 201, 14]));
    assert!(cells.contains(&[x, 203, 31]));
    assert!(!cells.iter().any(|&[cx, _, cz]| {
        (37..=43).contains(&cx) && (15..=21).contains(&cz) || (cx == x && matches!(cz, 26 | 30))
    }));
    assert!(!cells.iter().any(|&[cx, y, z]| {
        (cx == x && z == 14 && y >= 205)
            || ((15..=18).contains(&cx) && z == -22)
            || (cx == -22 && (5..=11).contains(&z))
    }));
}

#[test]
fn the_perimeter_routes_outward_around_an_occupied_glass_building() {
    let (mut state, id, builder) = town(10, true);
    let glass = crate::settlements::allocator::tests::block(&state, "minecraft:glass", &[]);
    let x = ANCHOR[0] + RING;
    let bounds = ScriptWorldBounds::new([37, GROUND + 1, 16], [41, GROUND + 4, 20]).unwrap();
    for gx in bounds.min[0]..=bounds.max[0] {
        for gz in bounds.min[2]..=bounds.max[2] {
            for gy in bounds.min[1]..=bounds.max[1] {
                state.world.set_block(gx, gy, gz, glass);
            }
        }
    }
    state.world.fold_overlay();
    build_everything(&mut state, id, builder);
    assert!(
        state.settlements.get(id).unwrap().projects.is_empty(),
        "the perimeter must settle after routing around the glass building"
    );
    for gx in bounds.min[0]..=bounds.max[0] {
        for gz in bounds.min[2]..=bounds.max[2] {
            for gy in bounds.min[1]..=bounds.max[1] {
                assert_eq!(block_name(&state, gx, gy, gz), "glass");
            }
        }
    }
    for z in 15..=21 {
        assert_eq!(block_name(&state, x + 4, 201, z), "cobblestone");
    }
    for z in [15, 21] {
        for bx in (x + 1)..=(x + 3) {
            assert_eq!(block_name(&state, bx, 201, z), "cobblestone");
        }
    }
    for z in 16..=20 {
        assert_ne!(block_name(&state, x, 201, z), "cobblestone");
    }
    assert_eq!(block_name(&state, x, GROUND + 1, 8), "oak_door");
    assert_closed(&state, None);
}

fn start_well_and_gate(
    state: &mut TickState,
    id: SettlementId,
    builder: crate::entities::EntitySlot,
) -> String {
    plan(state, id);
    assert_eq!(
        state.settlements.get(id).unwrap().projects[0].blueprint,
        WELL
    );
    finish(state, id, builder);
    plan(state, id);
    let project = &state.settlements.get(id).unwrap().projects[0];
    assert_eq!(project.blueprint, GATE);
    let handle = project.structure.clone();
    let v = state.entities.row_mut(builder).villager.as_mut().unwrap();
    v.data.profession = Profession::Builder;
    v.activity = Activity::Work;
    handle
}

#[test]
fn a_gate_pays_for_both_landings_and_hangs_its_door_last() {
    use super::tests::attempt;
    use preparation::terrain;
    let (mut state, id, builder) = town(10, true);
    let north = ANCHOR[2] - RING;
    for z in [north, north - 1] {
        state
            .world
            .set_block(8, 198, z, state.registry.states.stone);
        for y in 199..=200 {
            state.world.set_block(8, y, z, state.registry.states.air);
        }
    }
    state.world.fold_overlay();
    let handle = start_well_and_gate(&mut state, id, builder);
    let before = stock_and_carry(&state, builder, "cobblestone");
    let mut saw_partial = false;
    for _ in 0..96 {
        attempt(&mut state, id, builder);
        if block_name(&state, 8, 201, north) == "oak_door" {
            break;
        }
        if !saw_partial && block_name(&state, 7, 204, north) == "cobblestone" {
            saw_partial = true;
            crate::plugin_structures::validate(&state).unwrap();
            assert_eq!(block_name(&state, 11, 204, north), "air");
            let record = state.settlements.get(id).unwrap();
            assert!(
                !layout::fortification(&state, record)
                    .any(|(kind, _)| matches!(kind, GATE | PERIMETER))
            );
            assert_eq!(record.projects[0].structure, handle);
        }
    }
    assert!(saw_partial);
    assert_eq!(block_name(&state, 8, 201, north), "oak_door");
    for x in 5..=11 {
        for y in (if x == 8 { 203 } else { 201 })..=204 {
            assert_eq!(
                block_name(&state, x, y, north),
                "cobblestone",
                "{x} {y} before door"
            );
        }
    }
    for z in [north, north - 1] {
        for y in 199..=200 {
            assert_eq!(block_name(&state, 8, y, z), "cobblestone");
        }
    }
    finish(&mut state, id, builder);
    assert_eq!(before - stock_and_carry(&state, builder, "cobblestone"), 30);
    assert_eq!(stock_and_carry(&state, builder, "oak_door"), 3);
    assert_eq!(block_name(&state, 8, 202, north), "oak_door");
    let route = [north + 1, north, north - 1, north - 2]
        .map(|z| terrain::standing(&state, [8, 201, z]).expect("dry door crossing"));
    for pair in route.windows(2) {
        for (a, b) in [(pair[0], pair[1]), (pair[1], pair[0])] {
            assert!(crate::tick::navigation::walk_edge(
                &state.world,
                &state.registry,
                a,
                b,
                terrain::BODY.0,
                terrain::BODY.1,
                true
            ));
        }
    }
}

#[test]
fn a_single_shelf_is_not_an_exit_and_an_outside_bank_is_not_a_way_over() {
    let (mut state, id, builder) = town(10, true);
    let north = ANCHOR[2] - RING;
    let stone = state.registry.states.stone;
    for y in 198..=200 {
        state
            .world
            .set_block(8, y, north - 2, state.registry.states.air);
    }
    state.world.set_block(8, 197, north - 2, stone);
    for y in 201..=202 {
        state.world.set_block(39, y, 15, stone);
    }
    state.world.fold_overlay();
    start_well_and_gate(&mut state, id, builder);
    finish(&mut state, id, builder);
    assert_eq!(block_name(&state, 38, 201, 8), "oak_door");
    for x in 5..=11 {
        assert_eq!(block_name(&state, x, 201, north), "air");
    }
    plan(&mut state, id);
    finish(&mut state, id, builder);
    for z in 14..=16 {
        for y in 201..=205 {
            assert_eq!(block_name(&state, 38, y, z), "cobblestone");
        }
    }
    assert_eq!(block_name(&state, 39, 202, 15), "stone");
}

#[test]
fn limited_stone_extends_the_joined_end_not_a_distant_cheaper_run() {
    let (mut state, id, builder) = town(10, true);
    let north = ANCHOR[2] - RING;
    // Seven blocks needed in the first eastward column; only six left.
    for y in 201..=204 {
        state
            .world
            .set_block(13, y, north, state.registry.states.stone);
    }
    state.world.fold_overlay();
    start_well_and_gate(&mut state, id, builder);
    finish(&mut state, id, builder);
    let cobble = item(&state, "cobblestone");
    let slots = &mut state.block_entities.get_mut(&(1, 201, 1)).unwrap().slots;
    slots.fill(ItemStack::EMPTY);
    slots[0] = ItemStack::new(cobble, 6);
    plan(&mut state, id);
    let project = &state.settlements.get(id).unwrap().projects[0];
    assert_eq!(project.blueprint, PERIMETER);
    let bounds = layout::project_bounds(&state, project).unwrap();
    assert_eq!((bounds.min, bounds.max), ([3, 201, north], [4, 203, north]));
    finish(&mut state, id, builder);
    assert_eq!(stock_and_carry(&state, builder, "cobblestone"), 0);
    for (x, z, across) in ring_columns() {
        if z == north && (3..=4).contains(&x) {
            for y in 201..=203 {
                assert_eq!(block_name(&state, x, y, z), "cobblestone");
            }
        } else if z != north || across.abs() > 3 {
            assert_ne!(
                block_name(&state, x, 201, z),
                "cobblestone",
                "detached at {x} {z}"
            );
        }
    }
}

#[test]
fn stone_without_a_door_starts_one_abutment_then_pays_only_for_the_missing_gate() {
    let (mut state, id, builder) = town(10, true);
    let north = ANCHOR[2] - RING;
    state.block_entities.get_mut(&(1, 201, 1)).unwrap().slots[14] = ItemStack::EMPTY;
    for kind in [WELL, PERIMETER] {
        plan(&mut state, id);
        assert_eq!(
            state.settlements.get(id).unwrap().projects[0].blueprint,
            kind
        );
        finish(&mut state, id, builder);
    }
    for x in 5..=7 {
        assert_eq!(block_name(&state, x, 204, north), "cobblestone");
    }
    assert_eq!(block_name(&state, 8, 201, north), "air");
    assert_eq!(block_name(&state, 9, 201, north), "air");
    let before = stock_and_carry(&state, builder, "cobblestone");
    assert_eq!(before, 14 * 64 - 8 - 12);
    let door = item(&state, "birch_door");
    state.block_entities.get_mut(&(1, 201, 1)).unwrap().slots[14] = ItemStack::new(door, 1);
    plan(&mut state, id);
    assert_eq!(
        state.settlements.get(id).unwrap().projects[0].blueprint,
        GATE
    );
    finish(&mut state, id, builder);
    assert_eq!(before - stock_and_carry(&state, builder, "cobblestone"), 14);
    assert_eq!(stock_and_carry(&state, builder, "birch_door"), 0);
    for y in 201..=202 {
        assert_eq!(block_name(&state, 8, y, north), "birch_door");
    }
    crate::plugin_structures::validate(&state).unwrap();
}

#[test]
fn paid_gate_repairs_two_breaches_on_the_original_handle_and_preserves_late_storage() {
    use super::tests::attempt;
    let (mut state, id, builder) = town(10, true);
    let north = ANCHOR[2] - RING;
    let handle = start_well_and_gate(&mut state, id, builder);
    finish(&mut state, id, builder);
    let paid = executor::status(&state, id, &handle).unwrap();
    let air = state.registry.states.air;
    for x in [5, 10] {
        for y in 201..=204 {
            state.world.set_block(x, y, north, air);
        }
    }
    for y in 201..=202 {
        state.world.set_block(8, y, north, air);
    }
    state.world.fold_overlay();
    let before = stock_and_carry(&state, builder, "cobblestone");
    let mut replica = crate::plugin_structures::Replica::capture(&mut state);
    plan(&mut state, id);
    assert_eq!(
        state.settlements.get(id).unwrap().projects[0].structure,
        handle
    );
    let opened = executor::status(&state, id, &handle).unwrap();
    assert_eq!(opened.origin, paid.origin);
    assert_eq!(opened.reserved_footprint, paid.reserved_footprint);
    assert_eq!(opened.consumed, paid.consumed);
    assert_eq!(opened.stages.last().unwrap().stage, "repair");
    replica.step(&mut state);
    replica.assert_matches(&state);

    // Even an empty container inserted after admission is not a demolition
    // licence. A later deposit must remain exactly where it was made.
    let chest = crate::settlements::allocator::tests::block(&state, "minecraft:chest", &[]);
    state.world.set_block(5, 201, north, chest);
    state.block_entities.insert(
        (5, 201, north),
        crate::tick::BlockEntityState {
            slots: vec![ItemStack::EMPTY; 27],
            furnace: None,
        },
    );
    let v = state.entities.row_mut(builder).villager.as_mut().unwrap();
    v.data.profession = Profession::Builder;
    v.activity = Activity::Work;
    for _ in 0..4 {
        attempt(&mut state, id, builder);
    }
    let deposit = ItemStack::new(item(&state, "diamond"), 3);
    state
        .block_entities
        .get_mut(&(5, 201, north))
        .unwrap()
        .slots[1] = deposit.clone();
    attempt(&mut state, id, builder);
    assert_eq!(block_name(&state, 5, 201, north), "chest");
    assert_eq!(state.block_entities[&(5, 201, north)].slots[1], deposit);
    assert_eq!(
        executor::status(&state, id, &handle).unwrap().watermark,
        paid.watermark
    );
    assert_eq!(stock_and_carry(&state, builder, "cobblestone"), before);

    // The owner moves the container. Resume the original job, including a
    // durable partial repair; don't recreate it, re-price it or forget it.
    state.block_entities.remove(&(5, 201, north));
    state.world.set_block(5, 201, north, air);
    state.world.fold_overlay();
    for _ in 0..16 {
        attempt(&mut state, id, builder);
        if block_name(&state, 5, 201, north) == "cobblestone" {
            break;
        }
    }
    assert_eq!(block_name(&state, 5, 201, north), "cobblestone");
    assert_eq!(block_name(&state, 8, 201, north), "air");
    replica.step(&mut state);
    replica.assert_matches(&state);
    state.plugins = replica.plugins();
    crate::plugin_structures::validate(&state).unwrap();
    finish(&mut state, id, builder);
    for x in [5, 10] {
        for y in 201..=204 {
            assert_eq!(block_name(&state, x, y, north), "cobblestone");
        }
    }
    for y in 201..=202 {
        assert_eq!(block_name(&state, 8, y, north), "oak_door");
    }
    let done = executor::status(&state, id, &handle).unwrap();
    assert_eq!(done.state, ScriptStructureState::Committed);
    assert_eq!(done.watermark, paid.watermark + 10);
    assert_eq!(before - stock_and_carry(&state, builder, "cobblestone"), 8);
    assert_eq!(stock_and_carry(&state, builder, "oak_door"), 2);
    replica.step(&mut state);
    replica.assert_matches(&state);
    crate::plugin_structures::validate(&state).unwrap();
    // A later loss of just the upper panel costs no second door and
    // replaces the old repair stage instead of replaying its paid cells.
    state.world.set_block(8, 202, north, air);
    state.world.fold_overlay();
    plan(&mut state, id);
    assert_eq!(
        state.settlements.get(id).unwrap().projects[0].structure,
        handle
    );
    finish(&mut state, id, builder);
    assert_eq!(block_name(&state, 8, 202, north), "oak_door");
    assert_eq!(stock_and_carry(&state, builder, "oak_door"), 2);
    assert_eq!(before - stock_and_carry(&state, builder, "cobblestone"), 8);
    crate::plugin_structures::validate(&state).unwrap();
}

#[test]
fn paid_wall_repairs_only_the_original_holes_and_never_a_foreign_column() {
    let (mut state, id, builder) = town(10, true);
    let north = ANCHOR[2] - RING;
    start_well_and_gate(&mut state, id, builder);
    finish(&mut state, id, builder);
    plan(&mut state, id);
    let wall = state.settlements.get(id).unwrap().projects[0].clone();
    assert_eq!(wall.blueprint, PERIMETER);
    finish(&mut state, id, builder);
    let before = stock_and_carry(&state, builder, "cobblestone");
    for x in [14, 19] {
        for y in 201..=203 {
            state
                .world
                .set_block(x, y, north, state.registry.states.air);
        }
    }
    state.world.fold_overlay();
    plan(&mut state, id);
    let repairs = &state.settlements.get(id).unwrap().projects;
    assert_eq!(repairs.len(), 1);
    assert_eq!(repairs[0].structure, wall.structure);
    finish(&mut state, id, builder);
    for x in 12..=22 {
        for y in 201..=203 {
            assert_eq!(block_name(&state, x, y, north), "cobblestone");
        }
    }
    assert_eq!(before - stock_and_carry(&state, builder, "cobblestone"), 6);
    let paid = executor::status(&state, id, &wall.structure).unwrap();
    let protected = crate::settlements::allocator::tests::block(&state, "minecraft:farmland", &[]);
    state.world.set_block(14, 201, north, protected);
    state.world.fold_overlay();
    plan(&mut state, id);
    assert!(
        state
            .settlements
            .get(id)
            .unwrap()
            .projects
            .iter()
            .all(|p| p.structure != wall.structure)
    );
    finish(&mut state, id, builder);
    assert_eq!(block_name(&state, 14, 201, north), "farmland");
    assert_eq!(executor::status(&state, id, &wall.structure).unwrap(), paid);
}

/// The 2026-11-24 perimeter real-client gate (`20261124T125551`) built the well and the streets
/// but never started a wall or gate column in 1580 s with cobblestone and four doors stocked.
/// Drive the same fixture through the real tick and require a fortification project to be
/// admitted: a planner-only test (`build_everything`) cannot see an execution stall.
#[test]
fn a_funded_fortification_starts_under_the_real_tick() {
    let (mut state, id, _builder) = town(10, true);
    let mut history: Vec<(u64, Vec<String>, usize)> = Vec::new();
    let mut started = None;
    for _ in 0..6000 {
        crate::tick::run_tick(&mut state, &[]);
        let record = state.settlements.get(id).unwrap();
        let projects: Vec<String> = record
            .projects
            .iter()
            .map(|project| format!("{} L{}", project.blueprint, project.level))
            .collect();
        if history.last().map(|(_, p, _)| p) != Some(&projects) {
            history.push((state.tick, projects.clone(), record.orders.len()));
        }
        if projects
            .iter()
            .any(|project| project.starts_with(PERIMETER) || project.starts_with(GATE))
        {
            started = Some(state.tick);
            break;
        }
    }
    let stock = state
        .block_entities
        .get(&(1, 201, 1))
        .map(|chest| {
            chest
                .slots
                .iter()
                .filter(|stack| !stack.is_empty())
                .map(|stack| (stack.item_id, stack.count))
                .collect::<Vec<_>>()
        })
        .unwrap_or_default();
    assert!(
        started.is_some(),
        "no wall or gate project in 6000 ticks; history={history:?}; stock={stock:?}; \
         builder={:?}",
        state
            .settlements
            .get(id)
            .unwrap()
            .projects
            .iter()
            .map(|project| (project.blueprint.clone(), project.builder))
            .collect::<Vec<_>>()
    );
}

/// Gate-like reproduction (`20261124T125551`): no native Builder (the gate summons plain
/// residents), stock cobblestone, four doors and wheat seeds, no logs. The gate built the well and
/// three road blocks, then stopped for 1580 s: plain residents (no native Builder) still start
/// the funded list under the real tick.
#[test]
fn plain_residents_start_fortification_under_the_real_tick() {
    let (mut state, id, builder) = town(10, true);
    {
        let v = state.entities.row_mut(builder).villager.as_mut().unwrap();
        v.data.profession = Profession::None;
        v.activity = Activity::Idle;
    }
    let seeds = item(&state, "wheat_seeds");
    state.block_entities.get_mut(&(1, 201, 1)).unwrap().slots[15] = ItemStack::new(seeds, 64);
    let mut started = None;
    for _ in 0..6000 {
        crate::tick::run_tick(&mut state, &[]);
        let record = state.settlements.get(id).unwrap();
        if record.projects.iter().any(|project| {
            project.blueprint.starts_with(PERIMETER)
                || project.blueprint.starts_with(GATE)
                || project.blueprint == WELL
        }) {
            started = Some(state.tick);
            break;
        }
    }
    assert!(
        started.is_some(),
        "no fortification project in 6000 ticks; projects={:?}",
        state
            .settlements
            .get(id)
            .unwrap()
            .projects
            .iter()
            .map(|project| project.blueprint.clone())
            .collect::<Vec<_>>()
    );
}

/// A settlement building whose job site is a natural zone: a certified Mine or LumberCamp
/// (terrain, no placed blocks), as the real world's gate fixture gets for free.
fn certify_natural(state: &mut TickState, id: SettlementId, kind: BuildingKind) {
    use crate::settlements::buildings::{Building, BuildingId};
    let record = state.settlements.get_mut(id).unwrap();
    let bid = BuildingId((id.0 << 32) | (record.building_sequence + 1));
    record.building_sequence += 1;
    record.buildings.insert(
        bid,
        Building {
            id: bid,
            settlement: id,
            kind,
            level: 1,
            bounds: mc_script::ScriptWorldBounds::new([1, 200, 1], [5, 204, 5]).unwrap(),
            work_points: vec![[3, 201, 3]],
            revision: 1,
            natural_zone: true,
        },
    );
}

/// F12: a staffed gatherer of the demanded profession (a certified natural zone plus a resident
/// working its job site) stopped `plan_pass` before the fortification, so the funded wall was
/// never started. The proof is this test (red with `started=[]` on 20261124T145451 before the
/// ordering changed) and the live fixture's `miner lane tick=4206` log; the 1580 s gate run that
/// prompted the fix scanned a 25-column ring, so it could not see the wall line at all and is not
/// the proof. The gatherer keeps out of the optional street work only: the funded fortification
/// list is not held, and another resident builds it.
#[test]
fn a_demanded_staffed_lumberjack_does_not_hold_the_fortification() {
    let (mut state, id, builder) = town(10, true);
    certify_natural(&mut state, id, BuildingKind::LumberCamp);
    {
        let v = state.entities.row_mut(builder).villager.as_mut().unwrap();
        v.data.profession = Profession::Lumberjack;
        v.job_site = Some(crate::boundary::BlockPos { x: 3, y: 201, z: 3 });
        v.activity = Activity::Work;
    }
    let images = executor::source_images(&state, id);
    let demand = {
        let record = state.settlements.get(id).unwrap();
        gatherer_demand(&state, record, &images)
    };
    assert_eq!(
        demand,
        Some(Profession::Lumberjack),
        "the unfunded House bill demands logs, and the camp staffs the Lumberjack"
    );
    assert!(
        has_staffed_gatherer(&state, id, Profession::Lumberjack),
        "the camp's Lumberjack holds the 3 201 3 job site"
    );
    plan(&mut state, id);
    let started: Vec<String> = state
        .settlements
        .get(id)
        .unwrap()
        .projects
        .iter()
        .map(|project| project.blueprint.clone())
        .collect();
    assert!(
        started.iter().any(|blueprint| blueprint == WELL
            || blueprint.starts_with(PERIMETER)
            || blueprint.starts_with(GATE)),
        "a staffed gatherer holds the streets, not the funded fortification: {started:?}"
    );
    // The funded wall is not merely admitted: a resident takes the site, and taking it never
    // rewrites the gatherer's row (docs/settlements/construction.md#builders-and-supplies: miners
    // and lumberjacks are lent only while the settlement has a single project, and the rotation
    // restores them). With one project the gatherer itself may be the one lent, which is the
    // documented rule; `a_second_project_keeps_the_staffed_gatherer_off_the_wall` covers the
    // protection. What the F12 hole broke was admission, and that is what this test pins.
    assign_builder(&mut state, id);
    let bound: Vec<_> = state
        .settlements
        .get(id)
        .unwrap()
        .projects
        .iter()
        .filter_map(|project| project.builder.map(|(uuid, _)| uuid))
        .collect();
    assert!(
        !bound.is_empty(),
        "the funded fortification gets a builder: {started:?}"
    );
    let v = state.entities.row(builder).villager.as_ref().unwrap();
    assert_eq!(
        v.data.profession,
        Profession::Lumberjack,
        "lending keeps the row's profession"
    );
    assert_eq!(
        v.job_site,
        Some(crate::boundary::BlockPos { x: 3, y: 201, z: 3 }),
        "lending keeps the job site"
    );
}

/// The other half of the borrowing rule: from two projects on, an extraction worker is not lent,
/// so the wall site goes to another resident while the staffed gatherer keeps its job.
#[test]
fn a_second_project_keeps_the_staffed_gatherer_off_the_wall() {
    let (mut state, id, builder) = town(10, true);
    certify_natural(&mut state, id, BuildingKind::LumberCamp);
    {
        let v = state.entities.row_mut(builder).villager.as_mut().unwrap();
        v.data.profession = Profession::Lumberjack;
        v.job_site = Some(crate::boundary::BlockPos { x: 3, y: 201, z: 3 });
        v.activity = Activity::Work;
    }
    plan(&mut state, id);
    // A second, unfunded project: `may_borrow` turns false, so the gatherer is never recruited.
    {
        let record = state.settlements.get_mut(id).unwrap();
        access::push_project(
            record,
            Project {
                settlement: id,
                blueprint: "house".into(),
                level: 1,
                origin: [24, 201, 24],
                rotation: 0,
                building: None,
                structure: "second".into(),
                ordered: false,
                builder: None,
                order_seq: None,
            },
        );
    }
    assign_builder(&mut state, id);
    let lumberjack = state.entities.row(builder).uuid;
    let bound: Vec<_> = state
        .settlements
        .get(id)
        .unwrap()
        .projects
        .iter()
        .filter_map(|project| project.builder.map(|(uuid, _)| uuid))
        .collect();
    assert!(
        !bound.contains(&lumberjack),
        "from two projects on the extraction worker is not lent: {bound:?}"
    );
    assert!(
        bound.iter().any(|uuid| *uuid != lumberjack),
        "another resident builds the fortification: {bound:?}"
    );
}
