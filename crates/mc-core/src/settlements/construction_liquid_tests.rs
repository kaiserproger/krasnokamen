//! D10 liquid lot preparation and execution safety. Two layers are covered:
//! the S2 tick-order liveness (a settlement executor write schedules the fluid
//! ticks its replaced source's flow needs) and the S1 admission/interface
//! (closed bowl, source-first plan order, lava-only drain gate, stand veto).
use std::collections::BTreeSet;

use super::preparation::liquid;
use super::site_refusals::{self, Reason};
use super::tests::fixture;
use super::*;
use crate::settlements::allocator::tests::block;

/// The storage blueprint's lot at `[3, 201, 3]`, with a one-deep water pool in
/// its footprint dug at `ground = 200` and the ring left solid.
fn pool_lot() -> (
    TickState,
    SettlementId,
    [i32; 3],
    [u8; 3],
    BTreeSet<[i32; 2]>,
) {
    let (mut state, id, _slot) = fixture();
    // A loaded flat plan: stone ground at 200 (plus a 199 row for the pool
    // bottoms) and air above, so both `check` and `planned_cells` can run.
    super::tests::open_plan(&mut state);
    let stone = state.registry.states.stone;
    for x in 0..16 {
        for z in 0..16 {
            state.world.set_block(x, 199, z, stone);
        }
    }
    state.world.fold_overlay();
    let blueprint = blueprints::get(&state.registry, "storage").expect("storage blueprint");
    let size = blueprint.footprint(Rotation::from_quarter_turns(0));
    let origin = [3, 201, 3];
    let floors = site_refusals::floor_columns(blueprint, 0);
    let source = state.registry.states.water_levels[0];
    for x in origin[0]..origin[0] + i32::from(size[0]) {
        for z in origin[2]..origin[2] + i32::from(size[2]) {
            state.world.set_block(x, 200, z, source);
        }
    }
    state.world.fold_overlay();
    (state, id, origin, size, floors)
}

fn check_lot(
    state: &TickState,
    id: SettlementId,
    origin: [i32; 3],
    size: [u8; 3],
    floors: &BTreeSet<[i32; 2]>,
) -> Result<site_refusals::Cost, Reason> {
    let record = state.settlements.get(id).expect("fixture settlement");
    site_refusals::check(
        state,
        record,
        origin,
        size,
        record.founding.as_ref(),
        &mut Default::default(),
        Some(floors),
    )
}

#[test]
fn closed_bowl_admits_a_pool_and_prices_its_liquid_cells_once() {
    let (state, id, origin, size, floors) = pool_lot();
    let cost = check_lot(&state, id, origin, size, &floors).expect("closed pool is a legal lot");
    let columns = u32::from(size[0]) * u32::from(size[2]);
    assert_eq!(
        cost.liquid, columns,
        "one fluid fill cell per footprint column"
    );
    assert_eq!(cost.water, columns);
    assert_eq!(cost.lava, 0);
    // A fluid fill is a liquid cell, never also a dry fill: the only dry fill
    // cells left are the floor rows of columns the blueprint does not author.
    let unfloored = columns - u32::try_from(floors.len()).expect("floor columns fit u32");
    assert_eq!(
        cost.fill, unfloored,
        "no fluid cell is counted as a dry fill"
    );
    assert_eq!(cost.total(), cost.cut + cost.fill + cost.liquid);
}

/// Review of a77b63253, liquid paths the levelling reaches. A closed water bowl
/// five blocks deep under a dry authored floor is a legal lot now (the depth
/// limit that used to refuse it first is lifted inside the territory): each
/// fluid fill cell is priced once as a liquid cell, never as a dry fill.
#[test]
fn a_deep_closed_water_bowl_under_a_dry_floor_is_admitted_and_priced_once() {
    let (mut state, id, origin, size, floors) = pool_lot();
    let stone = state.registry.states.stone;
    let water = state.registry.states.water_levels[0];
    let columns = u32::from(size[0]) * u32::from(size[2]);
    for x in origin[0]..origin[0] + i32::from(size[0]) {
        for z in origin[2]..origin[2] + i32::from(size[2]) {
            state.world.set_block(x, 195, z, stone);
            for y in 196..=200 {
                state.world.set_block(x, y, z, water);
            }
        }
    }
    enclose_bowl(
        &mut state,
        [origin[0], 195, origin[2]],
        max_of(origin, size),
    );
    state.world.fold_overlay();
    let cost =
        check_lot(&state, id, origin, size, &floors).expect("a closed deep bowl is a legal lot");
    assert_eq!(cost.liquid, columns * 5, "five fluid fill cells per column");
    assert_eq!(cost.water, columns * 5);
    assert_eq!(cost.lava, 0);
}

/// The premise of the liquid bound's comment: no shipped blueprint footprint
/// exceeds 121 columns, so with the eight-row fill a shipped lot stays under the
/// 1024-cell cap. (A validator-legal 13×11 blueprint would not; it is refused as
/// `LiquidBeyondBound`, pinned on the struct by `the_liquid_bound_refuses`.)
#[test]
fn no_shipped_blueprint_footprint_reaches_the_liquid_bound() {
    let band = crate::settlements::construction::SITE_BAND as usize;
    let registry = &fixture().0.registry;
    for blueprint in blueprints::all(registry) {
        for turn in 0..4 {
            let [width, _, depth] = blueprint
                .footprint(Rotation::from_quarter_turns(turn))
                .map(usize::from);
            assert!(
                width * depth * band < liquid::MAX_LIQUID_CELLS,
                "{} {width}x{depth}",
                blueprint.id
            );
        }
    }
}

/// `LiquidAccess` is still named when a lot's door column holds water, even
/// with a dry support under the water: that support is not a place to stand.
#[test]
fn a_wet_door_column_is_still_a_liquid_access_refusal() {
    let (mut state, id, _) = fixture();
    super::tests::open_plan(&mut state);
    let (stone, water) = (
        state.registry.states.stone,
        state.registry.states.water_levels[0],
    );
    for y in 196..=199 {
        state.world.set_block(11, y, 16, stone);
    }
    for y in 200..=201 {
        state.world.set_block(11, y, 16, water);
    }
    state.world.fold_overlay();
    let record = state.settlements.get(id).unwrap();
    let blueprint = blueprints::get(&state.registry, "storage").unwrap();
    let mut network = layout::Network::walk(&state, record);
    assert_eq!(network.lot(blueprint, [9, 200, 16], [1, 0]), None);
    assert!(liquid::door_fluid(
        &state,
        [9, 200, 16],
        [1, 0],
        record.anchor[1]
    ));
}

#[test]
fn an_open_bowl_refuses_the_lot() {
    let (mut state, id, origin, size, floors) = pool_lot();
    let air = state.registry.states.air;
    // One ring cell at the pool's own level is air: the water could leave.
    state.world.set_block(origin[0] - 1, 200, origin[2], air);
    state.world.fold_overlay();
    assert_eq!(
        check_lot(&state, id, origin, size, &floors),
        Err(Reason::LiquidOpenShell)
    );
}

#[test]
fn mixed_liquids_refuse() {
    let (state, _id, origin, size, _floors) = pool_lot();
    let liquids = liquid::Liquids {
        water: 1,
        lava: 1,
        ..Default::default()
    };
    assert_eq!(
        liquid::finish(
            &state,
            &liquids,
            origin,
            max_of(origin, size),
            origin[1] - 2,
            &[]
        ),
        Err(Reason::MixedLiquids)
    );
    // A preserved water source (waterlogged/bubble) counts as water for mixing.
    let preserved = liquid::Liquids {
        lava: 1,
        preserved_water: true,
        ..Default::default()
    };
    assert_eq!(
        liquid::finish(
            &state,
            &preserved,
            origin,
            max_of(origin, size),
            origin[1] - 2,
            &[]
        ),
        Err(Reason::MixedLiquids)
    );
}

#[test]
fn a_preserved_water_supply_alone_refuses() {
    let (state, _id, origin, size, _floors) = pool_lot();
    let liquids = liquid::Liquids {
        preserved_water: true,
        ..Default::default()
    };
    assert_eq!(
        liquid::finish(
            &state,
            &liquids,
            origin,
            max_of(origin, size),
            origin[1] - 2,
            &[]
        ),
        Err(Reason::LiquidInWork)
    );
}

#[test]
fn the_liquid_bound_refuses() {
    let (state, _id, origin, size, _floors) = pool_lot();
    let liquids = liquid::Liquids {
        water: liquid::MAX_LIQUID_CELLS as u32 + 1,
        ..Default::default()
    };
    assert_eq!(
        liquid::finish(
            &state,
            &liquids,
            origin,
            max_of(origin, size),
            origin[1] - 2,
            &[]
        ),
        Err(Reason::LiquidBeyondBound)
    );
}

#[test]
fn a_waterlogged_supply_in_the_work_volume_is_not_a_fill_target() {
    let (mut state, id, origin, _size, _floors) = pool_lot();
    let at = [origin[0], origin[1] - 1, origin[2]];
    let fence = block(&state, "minecraft:oak_fence", &[("waterlogged", "true")]);
    state.world.set_block(at[0], at[1], at[2], fence);
    state.world.fold_overlay();
    let mut liquids = liquid::Liquids::default();
    let mut cost = site_refusals::Cost::default();
    liquid::scan_column(
        &state,
        state.settlements.get(id).unwrap(),
        &mut liquids,
        &mut cost,
        [at[0], at[2]],
        at[1] - 1,
        origin[1],
        false,
    )
    .expect("a waterlogged block is reported, not written");
    assert!(
        liquids.preserved_water,
        "contained water is a preserved supply"
    );
    assert_eq!(liquids.total(), 0);
}

#[test]
fn plan_order_puts_sources_first_top_down() {
    let (mut state, _id, _origin, _size, _floors) = pool_lot();
    let air = state.registry.states.air;
    let source = state.registry.states.water_levels[0];
    let flowing = state.registry.states.water_levels[1];
    state.world.set_block(0, 200, 0, source);
    state.world.set_block(0, 201, 0, source);
    state.world.set_block(1, 200, 0, flowing);
    state.world.set_block(1, 201, 0, air);
    state.world.fold_overlay();
    let cell = |at: [i32; 3], plan: u32| executor::PlannedCell {
        portion: executor::PortionKind::Fill,
        at,
        state: plan,
        resource: None,
        quantity: 0,
    };
    let mut cells = vec![
        cell([1, 200, 0], state.registry.states.dirt),
        cell([0, 200, 0], state.registry.states.dirt),
        cell([0, 201, 0], state.registry.states.dirt),
        cell([1, 201, 0], state.registry.states.dirt),
    ];
    liquid::order(&state, &mut cells);
    let order: Vec<[i32; 3]> = cells.iter().map(|cell| cell.at).collect();
    assert_eq!(
        order,
        vec![[0, 201, 0], [0, 200, 0], [1, 200, 0], [1, 201, 0]],
        "sources first, top-down inside the column, the rest keeps its order"
    );
}

#[test]
fn the_gate_waits_out_only_lava() {
    let (mut state, _id, _origin, _size, _floors) = pool_lot();
    let air = state.registry.states.air;
    let dirt = state.registry.states.dirt;
    let lava_source = state.registry.states.lava_levels[0];
    let lava_flow = state.registry.states.lava_levels[1];
    let water_flow = state.registry.states.water_levels[1];
    let clear =
        |state: &mut TickState, at: [i32; 3]| state.world.set_block(at[0], at[1], at[2], air);
    for at in [[4, 210, 4], [5, 210, 4], [6, 210, 4], [7, 210, 4]] {
        clear(&mut state, at);
    }
    state.world.set_block(5, 210, 4, lava_flow);
    state.world.set_block(6, 210, 4, lava_source);
    state.world.set_block(7, 210, 4, water_flow);
    state.world.fold_overlay();
    assert_eq!(
        liquid::write_wait(&state, [5, 210, 4], dirt),
        Some("lava_draining"),
        "a flowing lava cell is waited out, never written"
    );
    assert_eq!(
        liquid::write_wait(&state, [6, 210, 4], dirt),
        None,
        "a lava source is the fill click itself"
    );
    assert_eq!(
        liquid::write_wait(&state, [7, 210, 4], dirt),
        None,
        "water has no drain gate"
    );
    // Air write beside lava frees the cell the flow would enter.
    assert_eq!(
        liquid::write_wait(&state, [4, 210, 4], air),
        Some("lava_neighbour")
    );
    assert_eq!(liquid::write_wait(&state, [4, 210, 4], dirt), None);
    clear(&mut state, [5, 210, 4]);
    state.world.set_block(4, 210, 4, air);
    state.world.fold_overlay();
    assert_eq!(liquid::write_wait(&state, [4, 210, 4], air), None);
}

#[test]
fn the_stand_veto_refuses_lava_in_the_columns_three_rows() {
    let (mut state, _id, _origin, _size, _floors) = pool_lot();
    let lava = state.registry.states.lava_levels[0];
    assert!(liquid::stand_safe(&state, [10, 201, 10]));
    // Feet row beside the stand.
    state.world.set_block(11, 201, 10, lava);
    state.world.fold_overlay();
    assert!(!liquid::stand_safe(&state, [10, 201, 10]));
    // Head row diagonally in front of the stand.
    state
        .world
        .set_block(11, 202, 10, state.registry.states.air);
    state.world.set_block(10, 202, 10, lava);
    state.world.fold_overlay();
    assert!(!liquid::stand_safe(&state, [10, 201, 10]));
}

#[test]
fn the_liquid_stage_is_the_work_volume_sources_only() {
    let (mut state, _id, _origin, _size, _floors) = pool_lot();
    let air = state.registry.states.air;
    let source = state.registry.states.water_levels[0];
    let flowing = state.registry.states.water_levels[1];
    state.world.set_block(0, 200, 0, source);
    state.world.set_block(1, 200, 0, flowing);
    state.world.set_block(2, 200, 0, air);
    state.world.fold_overlay();
    let cell = |at: [i32; 3], plan: u32| executor::PlannedCell {
        portion: executor::PortionKind::Fill,
        at,
        state: plan,
        resource: None,
        quantity: 0,
    };
    let cells = vec![
        cell([0, 200, 0], state.registry.states.dirt),
        cell([1, 200, 0], state.registry.states.dirt),
        cell([2, 200, 0], state.registry.states.dirt),
        cell([3, 200, 0], air),
    ];
    assert_eq!(
        liquid::stage_cells(&state, &cells),
        vec![0],
        "only a real source needs the stage before clear"
    );
}

/// A real one-block-high retaining shell around the fixture's work volume.
fn enclose_bowl(state: &mut TickState, min: [i32; 3], max: [i32; 3]) {
    let stone = state.registry.states.stone;
    for x in min[0] - 1..=max[0] + 1 {
        for z in min[2] - 1..=max[2] + 1 {
            if x < min[0] || x > max[0] || z < min[2] || z > max[2] {
                for y in min[1]..=max[1] {
                    state.world.set_block(x, y, z, stone);
                }
            }
        }
    }
}

/// A one-cell material-free settlement plan at `at`, the shape a road tile
/// takes, so the next admission is exactly one placement.
fn one_cell_project(
    state: &TickState,
    id: SettlementId,
    at: [i32; 3],
) -> (Project, ScriptWorldBounds, Vec<executor::PlannedCell>) {
    let cells = vec![executor::PlannedCell {
        portion: executor::PortionKind::Build,
        at,
        state: state.registry.states.dirt,
        resource: None,
        quantity: 0,
    }];
    let bounds = ScriptWorldBounds::new(at, at).expect("one-cell bounds");
    let project = Project {
        settlement: id,
        blueprint: layout::ROAD.into(),
        level: 1,
        origin: [at[0], at[1] - 1, at[2]],
        rotation: 0,
        building: None,
        structure: String::new(),
        ordered: true,
        builder: None,
        order_seq: None,
    };
    (project, bounds, cells)
}

/// Place a lava source at the next planned cell and the flow it feeds beside
/// it, then let one settlement tick place that cell.
fn lava_source_and_flow_after_one_settlement_write() -> (TickState, [i32; 3], [i32; 3]) {
    let (mut state, id, _slot) = fixture();
    let at = [3, 201, 3];
    let flow = [4, 201, 3];
    let (project, _, cells) = one_cell_project(&state, id, at);
    let bounds = ScriptWorldBounds::new(at, flow).expect("source and draining flow volume");
    let source = state.registry.states.lava_levels[0];
    let flowing = state.registry.states.lava_levels[1];
    state.world.set_block(at[0], at[1], at[2], source);
    state.world.set_block(flow[0], flow[1], flow[2], flowing);
    enclose_bowl(&mut state, at, flow);
    state.world.fold_overlay();
    // The structure image is taken here, so the lava is part of the certified
    // footprint and the next advance is not a `footprint_changed` pause.
    assert!(begin_cells(&mut state, project, bounds, cells));
    // The fixture builder already stands outside the footprint within reach of
    // the cell, so one admission is one placement.
    state.tick = 3000;
    state.tick_budget.reset(state.tick);
    super::super::tick(&mut state, &mut crate::boundary::ChangeSet::default());
    (state, at, flow)
}

#[test]
fn executor_write_over_a_lava_source_schedules_the_flow_it_fed() {
    use crate::boundary::BlockPos;
    use crate::fluids::{Fluid, hydro};
    let (state, at, flow) = lava_source_and_flow_after_one_settlement_write();
    // The write really happened and replaced the source, so the flow beside it
    // is the one the source used to feed.
    assert!(
        state
            .plugin_block_writes
            .iter()
            .any(|(pos, _)| [pos.x, pos.y, pos.z] == at),
        "the settlement tick must write the planned cell"
    );
    assert_ne!(
        state.world.block_at(at[0], at[1], at[2]),
        Some(state.registry.states.lava_levels[0]),
        "the planned write replaces the lava source"
    );
    let [x, y, z] = flow;
    let neighbour = BlockPos { x, y, z };
    let above = BlockPos {
        x: at[0],
        y: at[1] + 1,
        z: at[2],
    };
    assert_eq!(
        hydro::free(&state, neighbour, Fluid::Lava),
        Some(hydro::BUCKET)
    );
    assert_eq!(
        hydro::free(&state, above, Fluid::Lava),
        Some(7 * hydro::LAYER)
    );
    assert!(state.fluid_ticks.queued_around(neighbour));
    assert!(state.fluid_ticks.queued_around(above));
}

/// Replace the whole footprint at `y` with one fluid state (no authored floor
/// test setup): every column then looks like a one-deep pool.
fn fill_footprint(state: &mut TickState, origin: [i32; 3], size: [u8; 3], block: u32) {
    for x in origin[0]..origin[0] + i32::from(size[0]) {
        for z in origin[2]..origin[2] + i32::from(size[2]) {
            state.world.set_block(x, 200, z, block);
        }
    }
    state.world.fold_overlay();
}

/// Owner D27.4: a player-attributed fluid fill cell is the village's property
/// inside the territory; outside it (a founding site of a settlement whose
/// territory lies far away) it is never a fill target.
#[test]
fn a_player_attributed_fluid_below_the_floor_refuses_outside_the_territory_only() {
    let (mut state, id, origin, size, floors) = pool_lot();
    let at = [origin[0], origin[1] - 1, origin[2]];
    state.block_log = crate::settlements::forestry::tests::player_history(&state, at, 0);
    assert!(state.block_log.player_touched(at));
    assert!(state.settlements.get(id).unwrap().contains(at));
    let before = state.world.block_at(at[0], at[1], at[2]);
    let slots = state.block_entities[&(1, 201, 1)].slots.clone();
    assert!(
        check_lot(&state, id, origin, size, &floors).is_ok(),
        "inside the territory a player's water cell is an ordinary fill target"
    );
    let record = state.settlements.get_mut(id).unwrap();
    record.anchor = [origin[0] + 1_000, origin[1], origin[2]];
    record.radius = 8;
    let expedition = FoundingExpedition {
        destination: [
            origin[0] - 1,
            origin[1] + i32::from(size[1]) - 6,
            origin[2] - 1,
        ],
        household: String::new(),
    };
    let record = state.settlements.get(id).unwrap();
    assert!(!record.contains(at));
    assert_eq!(
        site_refusals::check(
            &state,
            record,
            origin,
            size,
            Some(&expedition),
            &mut Default::default(),
            Some(&floors),
        ),
        Err(Reason::ProtectedObstruction),
        "outside the territory a player-attributed water cell is never a fill target"
    );
    assert_eq!(state.world.block_at(at[0], at[1], at[2]), before);
    assert_eq!(state.block_entities[&(1, 201, 1)].slots, slots);
}

/// Owner D27.4: a resume re-proves the certified envelope without reading
/// block history inside the working settlement's territory; outside it a
/// player-attributed cell in the envelope keeps refusing the resume.
#[test]
fn a_resume_reads_player_history_outside_the_territory_only() {
    let (mut state, id, origin, size, _floors) = pool_lot();
    let project = Project {
        settlement: id,
        blueprint: "storage".into(),
        level: 1,
        origin,
        rotation: 0,
        building: None,
        structure: String::new(),
        ordered: false,
        builder: None,
        order_seq: None,
    };
    let (site, cells) =
        super::preparation::planned_cells(&state, &project, "oak", &mut Default::default())
            .expect("the pool lot plans");
    let proof = liquid::proof(&state, &cells, site.min[1]).expect("a liquid plan has a proof");
    let at = proof.cells[0];
    state.block_log = crate::settlements::forestry::tests::player_history(&state, at, 0);
    assert!(state.block_log.player_touched(at));
    let footprint = size.map(i32::from);
    let mut record = state.settlements.get(id).unwrap().clone();
    assert!(record.contains(at));
    assert!(
        liquid::revalidate(&state, Some(&record), &proof, origin, footprint).is_ok(),
        "inside the territory the player's water cell is the village's"
    );
    record.anchor = [origin[0] + 1_000, origin[1], origin[2]];
    record.radius = 8;
    assert!(
        matches!(
            liquid::revalidate(&state, Some(&record), &proof, origin, footprint),
            Err(mc_script::ScriptOperationFailure::Blocked)
        ),
        "outside the territory a player's block in the envelope refuses the resume"
    );
}

#[test]
fn a_tree_in_the_ring_does_not_close_the_bowl() {
    let (mut state, id, origin, size, floors) = pool_lot();
    let log = block(&state, "minecraft:oak_log", &[]);
    state.world.set_block(origin[0] - 1, 200, origin[2], log);
    state.world.fold_overlay();
    assert_eq!(
        check_lot(&state, id, origin, size, &floors),
        Err(Reason::LiquidOpenShell),
        "a ring tree is felled by this same plan, so it is not a wall"
    );
}

#[test]
fn a_cave_under_a_neighbouring_column_opens_the_bowl() {
    let (mut state, id, origin, size, floors) = pool_lot();
    let air = state.registry.states.air;
    let stone = state.registry.states.stone;
    // Support stays at 200 with a pocket at 199, while the pool floors are 199:
    // the fluid could flow sideways and descend under the ring.
    state.world.set_block(origin[0], 200, origin[2], stone);
    state.world.set_block(origin[0], 199, origin[2], air);
    state.world.fold_overlay();
    assert_eq!(
        check_lot(&state, id, origin, size, &floors),
        Err(Reason::LiquidOpenShell)
    );
}

#[test]
fn a_combustible_ring_is_not_a_retaining_shell_for_lava() {
    let (mut state, id, origin, size, floors) = pool_lot();
    let lava = state.registry.states.lava_levels[0];
    fill_footprint(&mut state, origin, size, lava);
    let planks = block(&state, "minecraft:oak_planks", &[]);
    state.world.set_block(origin[0] - 1, 200, origin[2], planks);
    state.world.fold_overlay();
    assert_eq!(
        check_lot(&state, id, origin, size, &floors),
        Err(Reason::CombustibleShell)
    );
    // The same ring holds water: water does not ignite it.
    let water = state.registry.states.water_levels[0];
    fill_footprint(&mut state, origin, size, water);
    state.world.fold_overlay();
    assert!(
        check_lot(&state, id, origin, size, &floors).is_ok(),
        "a wooden ring is a legal bowl for water"
    );
}

#[test]
fn a_fluid_on_an_unfloored_floor_row_is_one_paid_fill() {
    let (mut state, id, origin, size, floors) = pool_lot();
    // A column the blueprint does not floor: its floor row may be a fluid cell,
    // and the plan writes exactly one paid fill cell there.
    let column = origin[0]..origin[0] + i32::from(size[0]);
    let unfloored = column
        .flat_map(|x| (origin[2]..origin[2] + i32::from(size[2])).map(move |z| [x, z]))
        .find(|[x, z]| !floors.contains(&[x - origin[0], z - origin[2]]))
        .expect("a storage lot keeps unfloored columns");
    let at = [unfloored[0], origin[1], unfloored[1]];
    let air = state.registry.states.air;
    let stone = state.registry.states.stone;
    let water = state.registry.states.water_levels[0];
    // A dry support under a one-deep pond whose surface is the floor row.
    state.world.set_block(at[0], at[1] - 1, at[2], stone);
    state.world.set_block(at[0], at[1], at[2], water);
    // Leave the rest of the footprint dry so only this column is liquid.
    for x in origin[0]..origin[0] + i32::from(size[0]) {
        for z in origin[2]..origin[2] + i32::from(size[2]) {
            if [x, z] != unfloored {
                state.world.set_block(x, 200, z, stone);
                state.world.set_block(x, 201, z, air);
            }
        }
    }
    // A solid one-cell ring up to the fluid's own top.
    let max: [i32; 3] = std::array::from_fn(|axis| origin[axis] + i32::from(size[axis]) - 1);
    for x in origin[0] - 1..=max[0] + 1 {
        for z in origin[2] - 1..=max[2] + 1 {
            let ring =
                x == origin[0] - 1 || x == max[0] + 1 || z == origin[2] - 1 || z == max[2] + 1;
            if ring {
                state.world.set_block(x, 200, z, stone);
                state.world.set_block(x, 201, z, stone);
            }
        }
    }
    state.world.fold_overlay();
    let cost = check_lot(&state, id, origin, size, &floors).expect("fluid on the floor row");
    assert!(cost.liquid >= 1, "the floor-row fluid is a liquid cell");
    assert!(cost.water >= 1);
    let project = Project {
        settlement: id,
        blueprint: "storage".into(),
        level: 1,
        origin,
        rotation: 0,
        building: None,
        structure: String::new(),
        ordered: false,
        builder: None,
        order_seq: None,
    };
    let (_, cells) =
        super::preparation::planned_cells(&state, &project, "oak", &mut Default::default())
            .expect("the lot plans");
    let fill = cells
        .iter()
        .find(|cell| cell.at == at)
        .expect("the floor-row fluid is in the plan");
    assert_eq!(fill.state, state.registry.states.dirt);
    assert_eq!(fill.resource.as_deref(), Some("minecraft:dirt"));
    assert_eq!(fill.quantity, 1, "one paid fill block");
}

fn max_of(origin: [i32; 3], size: [u8; 3]) -> [i32; 3] {
    std::array::from_fn(|axis| origin[axis] + i32::from(size[axis]) - 1)
}

/// A material-free settlement plan over `cells`, the shape a road tile takes.
fn begin_plan(
    state: &mut TickState,
    id: SettlementId,
    cells: Vec<([i32; 3], u32, Option<&str>)>,
) -> String {
    let mut min = cells[0].0;
    let mut max = cells[0].0;
    let mut planned: Vec<_> = cells
        .into_iter()
        .map(|(at, plan, resource)| {
            for axis in 0..3 {
                min[axis] = min[axis].min(at[axis]);
                max[axis] = max[axis].max(at[axis]);
            }
            executor::PlannedCell {
                portion: if plan == state.registry.states.air {
                    executor::PortionKind::Cut
                } else {
                    executor::PortionKind::Build
                },
                at,
                state: plan,
                resource: resource.map(str::to_owned),
                quantity: u32::from(resource.is_some()),
            }
        })
        .collect();
    planned.sort_by_key(|cell| cell.portion);
    let bounds = ScriptWorldBounds::new(min, max).expect("plan bounds");
    let project = Project {
        settlement: id,
        blueprint: layout::ROAD.into(),
        level: 1,
        origin: [min[0], min[1] - 1, min[2]],
        rotation: 0,
        building: None,
        structure: String::new(),
        ordered: false,
        builder: None,
        order_seq: None,
    };
    assert!(
        begin_cells(state, project, bounds, planned),
        "plan is admitted"
    );
    state
        .settlements
        .get(id)
        .unwrap()
        .projects
        .last()
        .unwrap()
        .structure
        .clone()
}

fn plan_stages(state: &TickState, id: SettlementId, handle: &str) -> Vec<String> {
    executor::status(state, id, handle)
        .expect("plan status")
        .stages
        .iter()
        .map(|stage| stage.stage.clone())
        .collect()
}

#[test]
fn a_source_fill_stage_runs_before_clear() {
    let (mut state, id, _slot) = fixture();
    let source = state.registry.states.water_levels[0];
    let plant = block(&state, "minecraft:short_grass", &[]);
    let fill = [3, 201, 3];
    let clear = [5, 201, 3];
    state.world.set_block(fill[0], fill[1], fill[2], source);
    state.world.set_block(clear[0], clear[1], clear[2], plant);
    state.world.fold_overlay();
    let air = state.registry.states.air;
    let dirt = state.registry.states.dirt;
    let handle = begin_plan(&mut state, id, vec![(fill, dirt, None), (clear, air, None)]);
    assert_eq!(
        plan_stages(&state, id, &handle),
        vec!["liquid".to_owned(), "cut".to_owned()],
        "a source fill runs in its own stage before the cut portion"
    );
}

#[test]
fn flowing_lava_blocks_the_write_and_wakes_once() {
    let (mut state, id, slot) = fixture();
    let at = [3, 201, 3];
    let flowing = state.registry.states.lava_levels[1];
    state.world.set_block(at[0], at[1], at[2], flowing);
    enclose_bowl(&mut state, at, at);
    state.world.fold_overlay();
    let dirt = state.registry.states.dirt;
    begin_plan(&mut state, id, vec![(at, dirt, None)]);
    let writes = state.plugin_block_writes.len();
    super::tests::attempt(&mut state, id, slot);
    assert_eq!(
        state.plugin_block_writes.len(),
        writes,
        "a flowing lava cell is never written"
    );
    assert_eq!(state.world.block_at(at[0], at[1], at[2]), Some(flowing));
    assert!(
        state.fluid_ticks.queued_around(crate::boundary::BlockPos {
            x: at[0],
            y: at[1],
            z: at[2],
        }),
        "the waiting gate wakes the orphan flow"
    );
}

#[test]
fn water_is_written_without_a_gate() {
    let (mut state, id, slot) = fixture();
    let at = [3, 201, 3];
    let water = state.registry.states.water_levels[1];
    state.world.set_block(at[0], at[1], at[2], water);
    let stone = state.registry.states.stone;
    for x in 2..=4 {
        for z in 2..=4 {
            if [x, 201, z] != at {
                state.world.set_block(x, 201, z, stone);
            }
        }
    }
    state.world.fold_overlay();
    let dirt = state.registry.states.dirt;
    begin_plan(&mut state, id, vec![(at, dirt, None)]);
    super::tests::attempt(&mut state, id, slot);
    assert_eq!(
        state.world.block_at(at[0], at[1], at[2]),
        Some(dirt),
        "water has no drain gate and is filled immediately"
    );
    assert_eq!(state.world.block_at(at[0], at[1] + 1, at[2]), Some(water));
}

#[test]
fn paid_fill_replans_hidden_stock_before_fetch_and_again_before_placement() {
    use crate::boundary::BlockPos;
    use crate::fluids::{Fluid, hydro};
    use mc_script::ScriptOperationFailure::Blocked;

    let (mut state, id, slot) = fixture();
    let at = [3, 201, 3];
    let from = BlockPos { x: 3, y: 201, z: 3 };
    let to = BlockPos { y: 202, ..from };
    enclose_bowl(&mut state, at, at);
    let dirt = state.registry.states.dirt;
    let item = state
        .registry
        .items
        .id_of(&mc_data::Identifier::parse("minecraft:dirt").unwrap())
        .unwrap();
    state.block_entities.get_mut(&(1, 201, 1)).unwrap().slots[0] = mc_data::ItemStack::new(item, 1);
    let handle = begin_plan(&mut state, id, vec![(at, dirt, Some("minecraft:dirt"))]);
    super::tests::bind_project(&mut state, id, &handle, slot);
    let builder = state.entities.row(slot).uuid;
    let fetch = |state: &mut TickState| {
        executor::fetch(
            state,
            builder,
            &handle,
            executor::Pickup::bank([1, 201, 1]),
            item,
        )
    };
    let carry = |state: &TickState| {
        state
            .entities
            .row(slot)
            .villager
            .as_ref()
            .unwrap()
            .inventory
            .iter()
            .flatten()
            .filter(|stack| stack.item_id == item)
            .map(|stack| stack.count)
            .sum::<i32>()
    };
    let before = executor::status(&state, id, &handle).unwrap();
    let stock = state.block_entities[&(1, 201, 1)].slots.clone();
    hydro::write(&mut state, from, Fluid::Water, 5999, &mut Vec::new());
    hydro::write(&mut state, to, Fluid::Water, 42002, &mut Vec::new());
    assert_eq!(fetch(&mut state), Err(Blocked));
    assert_eq!(state.block_entities[&(1, 201, 1)].slots, stock);
    assert_eq!(carry(&state), 0);
    assert_eq!(executor::status(&state, id, &handle).unwrap(), before);
    assert_eq!(hydro::free(&state, to, Fluid::Water), Some(42002));

    // One unit makes room for the entire film, then arrives again on the
    // walk from storage. None of these capacity changes alters a block ID.
    hydro::write(&mut state, to, Fluid::Water, 42001, &mut Vec::new());
    fetch(&mut state).unwrap();
    assert_eq!(carry(&state), 1);
    assert!(state.block_entities[&(1, 201, 1)].slots[0].is_empty());
    hydro::write(&mut state, to, Fluid::Water, 42002, &mut Vec::new());
    assert_eq!(
        executor::advance(&mut state, id, &handle, builder),
        Err(Blocked)
    );
    assert_eq!(carry(&state), 1);
    assert_eq!(executor::status(&state, id, &handle).unwrap(), before);
    assert!(state.plugin_block_writes.is_empty());
    assert_eq!(hydro::free(&state, from, Fluid::Water), Some(5999));
    assert_eq!(hydro::free(&state, to, Fluid::Water), Some(42002));

    hydro::write(&mut state, to, Fluid::Water, 42001, &mut Vec::new());
    assert!(executor::advance(&mut state, id, &handle, builder).unwrap());
    assert_eq!(carry(&state), 0);
    assert_eq!(state.world.block_at(from.x, from.y, from.z), Some(dirt));
    assert_eq!(state.world.hydro.cells.get(from), None);
    assert_eq!(hydro::free(&state, to, Fluid::Water), Some(hydro::BUCKET));
    assert!(
        state
            .plugin_block_writes
            .contains(&(to, state.registry.states.water_levels[0]))
    );
    let done = executor::status(&state, id, &handle).unwrap();
    assert_eq!(done.state, mc_script::ScriptStructureState::Committed);
    assert_eq!(done.watermark, 1);
    assert_eq!(done.consumed[0].quantity, 1);
}

fn unfunded_wood_plan(state: &mut TickState, id: SettlementId, count: i32) -> String {
    let planks = block(state, "minecraft:oak_planks", &[]);
    let cells = (0..count)
        .map(|index| {
            (
                [5 + index % 8, 201, 5 + index / 8],
                planks,
                Some("minecraft:oak_planks"),
            )
        })
        .collect();
    begin_plan(state, id, cells)
}

/// GO #6: a non-wood physical withdrawal does not consume wood, so an
/// unrelated future wood bill that cannot be funded must not refuse it.
#[test]
fn an_unfunded_future_wood_bill_does_not_refuse_a_physical_dirt_haul() {
    let (mut state, id, slot) = fixture();
    super::tests::open_plan(&mut state);
    let dirt = state.registry.states.dirt;
    let dirt_item = state
        .registry
        .items
        .id_of(&mc_data::Identifier::parse("minecraft:dirt").unwrap())
        .unwrap();
    let planks_item = state
        .registry
        .items
        .id_of(&mc_data::Identifier::parse("minecraft:oak_planks").unwrap())
        .unwrap();
    let handle = begin_plan(
        &mut state,
        id,
        vec![([3, 201, 3], dirt, Some("minecraft:dirt"))],
    );
    let neighbour = unfunded_wood_plan(&mut state, id, 9);
    assert_ne!(handle, neighbour);
    {
        let chest = state.block_entities.get_mut(&(1, 201, 1)).unwrap();
        chest.slots[0] = mc_data::ItemStack::new(planks_item, 8);
        chest.slots[1] = mc_data::ItemStack::new(dirt_item, 37);
    }
    super::tests::bind_project(&mut state, id, &handle, slot);
    let builder = state.entities.row(slot).uuid;
    let stock = state.block_entities[&(1, 201, 1)].slots.clone();
    assert!(
        crate::settlements::construction_crafting::reserve_wood(
            &state,
            &[(planks_item, 9)],
            std::slice::from_ref(&stock),
        )
        .is_err(),
        "setup: the neighbour's nine planks cannot be reserved from eight"
    );
    let fetched = executor::fetch(
        &mut state,
        builder,
        &handle,
        executor::Pickup::bank([1, 201, 1]),
        dirt_item,
    );
    assert!(fetched.is_ok(), "dirt haul refused: {fetched:?}");
    let stock = &state.block_entities[&(1, 201, 1)].slots;
    let count = |item: u32| {
        stock
            .iter()
            .filter(|stack| stack.item_id == item)
            .map(|stack| stack.count)
            .sum::<i32>()
    };
    assert_eq!(count(dirt_item), 36, "the physical dirt left storage");
    assert_eq!(count(planks_item), 8, "no wood was consumed");
    let carried = state
        .entities
        .row(slot)
        .villager
        .as_ref()
        .unwrap()
        .inventory
        .iter()
        .flatten()
        .filter(|stack| stack.item_id == dirt_item)
        .map(|stack| stack.count)
        .sum::<i32>();
    assert_eq!(carried, 1, "dirt reached the bound builder");
}

/// The same unfunded reservation still prevents a generic recipe from
/// consuming the wood it could not reserve.
#[test]
fn an_unfunded_future_wood_bill_still_protects_stock_from_generic_recipe_crafting() {
    use mc_script::ScriptOperationFailure::InsufficientItems;
    let (mut state, id, slot) = fixture();
    super::tests::open_plan(&mut state);
    let chest_state = block(&state, "minecraft:chest", &[]);
    let chest_item = state
        .registry
        .items
        .id_of(&mc_data::Identifier::parse("minecraft:chest").unwrap())
        .unwrap();
    let planks_item = state
        .registry
        .items
        .id_of(&mc_data::Identifier::parse("minecraft:oak_planks").unwrap())
        .unwrap();
    let handle = begin_plan(
        &mut state,
        id,
        vec![([3, 201, 3], chest_state, Some("minecraft:chest"))],
    );
    let neighbour = unfunded_wood_plan(&mut state, id, 9);
    assert_ne!(handle, neighbour);
    state.block_entities.get_mut(&(1, 201, 1)).unwrap().slots[0] =
        mc_data::ItemStack::new(planks_item, 8);
    super::tests::bind_project(&mut state, id, &handle, slot);
    let builder = state.entities.row(slot).uuid;
    let stock = state.block_entities[&(1, 201, 1)].slots.clone();
    assert!(
        crate::settlements::construction_crafting::reserve_wood(
            &state,
            &[(planks_item, 9)],
            std::slice::from_ref(&stock),
        )
        .is_err(),
        "setup: the neighbour's nine planks cannot be reserved from eight"
    );
    let fetched = executor::fetch(
        &mut state,
        builder,
        &handle,
        executor::Pickup::bank([1, 201, 1]),
        chest_item,
    );
    assert_eq!(fetched, Err(InsufficientItems));
    assert_eq!(
        state.block_entities.get(&(1, 201, 1)).unwrap().slots,
        stock,
        "the eight planks stayed in storage"
    );
    assert!(
        state
            .entities
            .row(slot)
            .villager
            .as_ref()
            .unwrap()
            .inventory
            .iter()
            .all(|stack| stack.is_none()),
        "nothing was carried"
    );
}

#[test]
fn a_funded_fill_charges_once() {
    let (mut state, id, slot) = fixture();
    let a = [3, 201, 3];
    let b = [6, 201, 3];
    let dirt_item = state
        .registry
        .items
        .id_of(&mc_data::Identifier::parse("minecraft:dirt").expect("dirt id"))
        .expect("dirt item");
    let chest = state.block_entities.get_mut(&(1, 201, 1)).expect("chest");
    chest.slots[0] = mc_data::ItemStack::new(dirt_item, 2);
    let dirt = state.registry.states.dirt;
    let handle = begin_plan(
        &mut state,
        id,
        vec![
            (a, dirt, Some("minecraft:dirt")),
            (b, dirt, Some("minecraft:dirt")),
        ],
    );
    let stored = |state: &TickState| {
        state.block_entities[&(1, 201, 1)]
            .slots
            .iter()
            .filter(|stack| !stack.is_empty() && stack.item_id == dirt_item)
            .map(|stack| stack.count)
            .sum::<i32>()
    };
    for _ in 0..16 {
        super::tests::attempt(&mut state, id, slot);
    }
    assert_eq!(state.world.block_at(a[0], a[1], a[2]), Some(dirt));
    assert_eq!(state.world.block_at(b[0], b[1], b[2]), Some(dirt));
    assert_eq!(
        stored(&state),
        0,
        "exactly one storage block per paid fill cell"
    );
    assert!(
        executor::status(&state, id, &handle).is_ok(),
        "the plan is complete or still tracked without a second charge"
    );
}

#[test]
fn a_preserved_supply_in_a_paid_liquid_cell_refuses_the_next_step_without_a_pause() {
    let (mut state, id, slot) = fixture();
    let a = [3, 201, 3];
    let b = [6, 201, 3];
    let dirt_item = state
        .registry
        .items
        .id_of(&mc_data::Identifier::parse("minecraft:dirt").unwrap())
        .unwrap();
    let source = state.registry.states.water_levels[0];
    let flowing = state.registry.states.water_levels[1];
    let dirt = state.registry.states.dirt;
    state.world.set_block(a[0], a[1], a[2], source);
    state.world.set_block(b[0], b[1], b[2], flowing);
    enclose_bowl(&mut state, a, b);
    state.world.fold_overlay();
    let handle = begin_plan(
        &mut state,
        id,
        vec![
            (a, dirt, Some("minecraft:dirt")),
            (b, dirt, Some("minecraft:dirt")),
        ],
    );
    super::tests::bind_project(&mut state, id, &handle, slot);
    let uuid = state.entities.row(slot).uuid;
    state.block_entities.get_mut(&(1, 201, 1)).unwrap().slots[0] = mc_data::ItemStack::EMPTY;
    state
        .entities
        .row_mut(slot)
        .villager
        .as_mut()
        .unwrap()
        .inventory[0] = Some(mc_data::ItemStack::new(dirt_item, 2));
    executor::advance(&mut state, id, &handle, uuid).unwrap();
    assert_eq!(state.world.block_at(a[0], a[1], a[2]), Some(dirt));
    let fence = block(&state, "minecraft:oak_fence", &[("waterlogged", "true")]);
    state.world.set_block(a[0], a[1], a[2], fence);
    state.world.fold_overlay();
    let before = serde_json::to_value(&state.plugins).unwrap();
    let stock = state.block_entities[&(1, 201, 1)].slots.clone();
    let carry = state
        .entities
        .row(slot)
        .villager
        .as_ref()
        .unwrap()
        .inventory
        .clone();
    let writes = state.plugin_block_writes.len();
    assert_eq!(
        executor::advance(&mut state, id, &handle, uuid),
        Err(mc_script::ScriptOperationFailure::Blocked)
    );
    assert_eq!(serde_json::to_value(&state.plugins).unwrap(), before);
    assert_eq!(state.block_entities[&(1, 201, 1)].slots, stock);
    assert_eq!(
        state
            .entities
            .row(slot)
            .villager
            .as_ref()
            .unwrap()
            .inventory,
        carry
    );
    assert_eq!(state.plugin_block_writes.len(), writes);
    assert_eq!(state.world.block_at(a[0], a[1], a[2]), Some(fence));
    assert_eq!(state.world.block_at(b[0], b[1], b[2]), Some(flowing));
    let snapshot = executor::status(&state, id, &handle).unwrap();
    assert_eq!(snapshot.watermark, 1);
    assert_eq!(snapshot.state, mc_script::ScriptStructureState::Running);
    assert_eq!(snapshot.pause_reason, None);
}

/// Owner D27.4: the per-advance envelope re-proof reads no player history
/// inside the working settlement's territory, so a player-attributed fluid
/// fill cell there is filled; outside the territory it refuses the step.
#[test]
fn each_advance_reads_player_history_in_the_envelope_outside_the_territory_only() {
    for inside in [true, false] {
        let (mut state, id, slot) = fixture();
        let a = [3, 201, 3];
        let b = [6, 201, 3];
        let dirt_item = state
            .registry
            .items
            .id_of(&mc_data::Identifier::parse("minecraft:dirt").unwrap())
            .unwrap();
        let source = state.registry.states.water_levels[0];
        let flowing = state.registry.states.water_levels[1];
        let dirt = state.registry.states.dirt;
        state.world.set_block(a[0], a[1], a[2], source);
        state.world.set_block(b[0], b[1], b[2], flowing);
        enclose_bowl(&mut state, a, b);
        state.world.fold_overlay();
        let handle = begin_plan(
            &mut state,
            id,
            vec![
                (a, dirt, Some("minecraft:dirt")),
                (b, dirt, Some("minecraft:dirt")),
            ],
        );
        super::tests::bind_project(&mut state, id, &handle, slot);
        let uuid = state.entities.row(slot).uuid;
        state
            .entities
            .row_mut(slot)
            .villager
            .as_mut()
            .unwrap()
            .inventory[0] = Some(mc_data::ItemStack::new(dirt_item, 2));
        executor::advance(&mut state, id, &handle, uuid).unwrap();
        assert_eq!(state.world.block_at(a[0], a[1], a[2]), Some(dirt));
        state.block_log = crate::settlements::forestry::tests::player_history(&state, b, 0);
        assert!(state.block_log.player_touched(b));
        if !inside {
            let record = state.settlements.get_mut(id).unwrap();
            record.anchor = [b[0] + 1_000, b[1], b[2]];
            record.radius = 8;
        }
        assert_eq!(state.settlements.get(id).unwrap().contains(b), inside);
        let step = executor::advance(&mut state, id, &handle, uuid);
        if inside {
            assert!(
                step.is_ok(),
                "inside the territory the player's water cell is filled: {step:?}"
            );
            assert_eq!(state.world.block_at(b[0], b[1], b[2]), Some(dirt));
        } else {
            assert_eq!(
                step,
                Err(mc_script::ScriptOperationFailure::Blocked),
                "outside the territory the player's water cell refuses the step"
            );
            assert_eq!(state.world.block_at(b[0], b[1], b[2]), Some(flowing));
        }
    }
}

#[test]
fn a_committed_liquid_plan_rechecks_the_bowl_before_real_repair() {
    let (mut state, id, slot) = fixture();
    let a = [3, 201, 3];
    let b = [6, 201, 3];
    let dirt = state.registry.states.dirt;
    let water = state.registry.states.water_levels[0];
    let dirt_item = state
        .registry
        .items
        .id_of(&mc_data::Identifier::parse("minecraft:dirt").unwrap())
        .unwrap();
    state.world.set_block(a[0], a[1], a[2], water);
    enclose_bowl(&mut state, a, b);
    state.world.fold_overlay();
    let handle = begin_plan(
        &mut state,
        id,
        vec![
            (a, dirt, Some("minecraft:dirt")),
            (b, dirt, Some("minecraft:dirt")),
        ],
    );
    super::tests::bind_project(&mut state, id, &handle, slot);
    let uuid = state.entities.row(slot).uuid;
    state.block_entities.get_mut(&(1, 201, 1)).unwrap().slots[0] = mc_data::ItemStack::EMPTY;
    state
        .entities
        .row_mut(slot)
        .villager
        .as_mut()
        .unwrap()
        .inventory[0] = Some(mc_data::ItemStack::new(dirt_item, 2));
    executor::advance(&mut state, id, &handle, uuid).unwrap();
    assert!(executor::advance(&mut state, id, &handle, uuid).unwrap());
    assert_eq!(
        executor::status(&state, id, &handle).unwrap().state,
        mc_script::ScriptStructureState::Committed
    );
    state.world.set_block(a[0], a[1], a[2], water);
    state
        .world
        .set_block(b[0], b[1], b[2], state.registry.states.air);
    state.world.set_block(2, 201, 3, state.registry.states.air);
    state.world.fold_overlay();
    let before = serde_json::to_value(&state.plugins).unwrap();
    let writes = state.plugin_block_writes.len();
    assert_eq!(
        executor::recover(&mut state, id, &handle),
        Err(mc_script::ScriptOperationFailure::Blocked)
    );
    assert_eq!(serde_json::to_value(&state.plugins).unwrap(), before);
    assert_eq!(state.plugin_block_writes.len(), writes);
    assert_eq!(
        executor::status(&state, id, &handle).unwrap().pause_reason,
        None
    );
    enclose_bowl(&mut state, a, b);
    state
        .world
        .set_block(a[0], a[1], a[2], state.registry.states.air);
    state.world.set_block(b[0], b[1], b[2], dirt);
    state.world.fold_overlay();
    assert!(executor::recover(&mut state, id, &handle).unwrap());
    assert_eq!(
        executor::status(&state, id, &handle)
            .unwrap()
            .stages
            .last()
            .unwrap()
            .stage,
        "repair"
    );
    assert_eq!(
        state.world.block_at(a[0], a[1], a[2]),
        Some(state.registry.states.air)
    );
    assert_eq!(
        state
            .entities
            .row(slot)
            .villager
            .as_ref()
            .unwrap()
            .inventory[0],
        None
    );
    crate::plugin_structures::validate(&state).unwrap();
    state
        .entities
        .row_mut(slot)
        .villager
        .as_mut()
        .unwrap()
        .inventory[0] = Some(mc_data::ItemStack::new(dirt_item, 1));
    assert!(executor::advance(&mut state, id, &handle, uuid).unwrap());
    assert_eq!(state.world.block_at(a[0], a[1], a[2]), Some(dirt));
    assert_eq!(
        executor::status(&state, id, &handle)
            .unwrap()
            .consumed
            .iter()
            .map(|material| material.quantity)
            .sum::<u64>(),
        3
    );
    crate::plugin_structures::validate(&state).unwrap();
}

#[test]
fn a_wait_is_named_for_a_clear_cell_beside_lava() {
    let (mut state, id, slot) = fixture();
    let at = [3, 201, 3];
    let lava = state.registry.states.lava_levels[0];
    let stone = state.registry.states.stone;
    state.world.set_block(at[0] - 1, at[1], at[2], lava);
    state.world.set_block(at[0], at[1], at[2], stone);
    state.world.fold_overlay();
    let air = state.registry.states.air;
    let handle = begin_plan(&mut state, id, vec![(at, air, None)]);
    let project = state.settlements.get(id).unwrap().projects[0].clone();
    assert_eq!(
        crate::villager::building::wait_reason(&state, slot, &project, at),
        "lava_neighbour",
        "clearing beside lava names the neighbour wait"
    );
    let _ = handle;
}

#[test]
fn a_repeated_wait_schedules_once() {
    let (mut state, id, slot) = fixture();
    let at = [3, 201, 3];
    let flowing = state.registry.states.lava_levels[1];
    state.world.set_block(at[0], at[1], at[2], flowing);
    enclose_bowl(&mut state, at, at);
    state.world.fold_overlay();
    let dirt = state.registry.states.dirt;
    begin_plan(&mut state, id, vec![(at, dirt, None)]);
    let image = |state: &mut TickState| {
        let mut entries = Vec::new();
        state
            .fluid_ticks
            .journal(&mut entries, state.tick, 0)
            .unwrap();
        entries.len()
    };
    super::tests::attempt(&mut state, id, slot);
    assert_eq!(image(&mut state), 1, "the first wait schedules one tick");
    state.tick += 7;
    super::tests::attempt(&mut state, id, slot);
    assert_eq!(image(&mut state), 0, "a repeated wait schedules nothing");
    state.tick += 7;
    super::tests::attempt(&mut state, id, slot);
    assert_eq!(
        image(&mut state),
        0,
        "a third wait on a later tick wakes nothing"
    );
}

#[test]
fn a_new_water_source_beside_an_air_target_refuses_without_a_pause() {
    let (mut state, id, slot) = fixture();
    let at = [3, 201, 3];
    let source_at = [2, 201, 3];
    state
        .world
        .set_block(at[0], at[1], at[2], state.registry.states.stone);
    let air = state.registry.states.air;
    let handle = begin_plan(&mut state, id, vec![(at, air, None)]);
    let uuid = state.entities.row(slot).uuid;
    super::tests::bind_project(&mut state, id, &handle, slot);
    let water = state.registry.states.water_levels[0];
    state
        .world
        .set_block(source_at[0], source_at[1], source_at[2], water);
    state.world.fold_overlay();
    let before = serde_json::to_value(&state.plugins).unwrap();
    let stock = state.block_entities[&(1, 201, 1)].slots.clone();
    let writes = state.plugin_block_writes.len();
    assert_eq!(
        executor::advance(&mut state, id, &handle, uuid),
        Err(mc_script::ScriptOperationFailure::Blocked)
    );
    assert_eq!(serde_json::to_value(&state.plugins).unwrap(), before);
    assert_eq!(state.block_entities[&(1, 201, 1)].slots, stock);
    assert_eq!(state.plugin_block_writes.len(), writes);
    assert_eq!(
        state.world.block_at(at[0], at[1], at[2]),
        Some(state.registry.states.stone)
    );
    assert_eq!(
        state
            .world
            .block_at(source_at[0], source_at[1], source_at[2]),
        Some(water)
    );
    assert_eq!(
        executor::status(&state, id, &handle).unwrap().pause_reason,
        None
    );
}

#[test]
fn a_broken_liquid_ring_or_support_refuses_the_next_step_without_a_pause() {
    for break_support in [false, true] {
        let (mut state, id, slot) = fixture();
        let paid = [3, 201, 3];
        let next = [4, 201, 3];
        let wet = [6, 201, 3];
        let water = state.registry.states.water_levels[1];
        let stone = state.registry.states.stone;
        let dirt = state.registry.states.dirt;
        state.world.set_block(wet[0], wet[1], wet[2], water);
        for x in 2..=7 {
            for z in 2..=4 {
                if !(3..=6).contains(&x) || z != 3 {
                    state.world.set_block(x, 201, z, stone);
                }
            }
        }
        state.world.fold_overlay();
        let dirt_item = state
            .registry
            .items
            .id_of(&mc_data::Identifier::parse("minecraft:dirt").unwrap())
            .unwrap();
        state.block_entities.get_mut(&(1, 201, 1)).unwrap().slots[0] =
            mc_data::ItemStack::new(dirt_item, 3);
        let handle = begin_plan(
            &mut state,
            id,
            vec![
                (paid, dirt, Some("minecraft:dirt")),
                (next, dirt, Some("minecraft:dirt")),
                (wet, dirt, Some("minecraft:dirt")),
            ],
        );
        let uuid = state.entities.row(slot).uuid;
        super::tests::bind_project(&mut state, id, &handle, slot);
        state.block_entities.get_mut(&(1, 201, 1)).unwrap().slots[0] = mc_data::ItemStack::EMPTY;
        state
            .entities
            .row_mut(slot)
            .villager
            .as_mut()
            .unwrap()
            .inventory[0] = Some(mc_data::ItemStack::new(dirt_item, 3));
        executor::advance(&mut state, id, &handle, uuid).unwrap();
        assert_eq!(state.world.block_at(paid[0], paid[1], paid[2]), Some(dirt));
        let broken = if break_support {
            [wet[0], wet[1] - 1, wet[2]]
        } else {
            [2, 201, 3]
        };
        state
            .world
            .set_block(broken[0], broken[1], broken[2], state.registry.states.air);
        state.world.fold_overlay();
        let before = serde_json::to_value(&state.plugins).unwrap();
        let carry = state
            .entities
            .row(slot)
            .villager
            .as_ref()
            .unwrap()
            .inventory
            .clone();
        let stock = state.block_entities[&(1, 201, 1)].slots.clone();
        let writes = state.plugin_block_writes.len();
        assert_eq!(
            executor::advance(&mut state, id, &handle, uuid),
            Err(mc_script::ScriptOperationFailure::Blocked),
            "break_support={break_support}"
        );
        assert_eq!(serde_json::to_value(&state.plugins).unwrap(), before);
        assert_eq!(
            state
                .entities
                .row(slot)
                .villager
                .as_ref()
                .unwrap()
                .inventory,
            carry
        );
        assert_eq!(state.block_entities[&(1, 201, 1)].slots, stock);
        assert_eq!(state.plugin_block_writes.len(), writes);
        assert_eq!(state.world.block_at(paid[0], paid[1], paid[2]), Some(dirt));
        assert_eq!(
            state.world.block_at(next[0], next[1], next[2]),
            Some(state.registry.states.air)
        );
        assert_eq!(state.world.block_at(wet[0], wet[1], wet[2]), Some(water));
        let snapshot = executor::status(&state, id, &handle).unwrap();
        assert_eq!(snapshot.completed_work_units, 1);
        assert_eq!(snapshot.state, mc_script::ScriptStructureState::Running);
        assert_eq!(snapshot.pause_reason, None);
    }
}
