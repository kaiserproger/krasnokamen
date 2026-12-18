//! Clearing stands must let the builder advance the cell it walked to.
use super::building::{self, PREPARATION_REACH, REACH, preparation_stand};
use super::mining::near;
use crate::boundary::{BlockPos, ChunkPos};
use crate::plugin_structures::settlement_builds as executor;
use crate::settlements::{buildings, construction, layout};
use crate::tick::{TickState, navigation};
use mc_script::{ScriptStructureState, ScriptWorldBounds};
use mc_villager::VillagerProfession as Profession;

fn block(state: &TickState, name: &str) -> u32 {
    state
        .registry
        .blocks
        .block(&mc_data::Identifier::parse(name).unwrap())
        .unwrap()
        .default
        .0
}

/// Seed-24 civilization run gh1mr776: Lumber camp L1 (origin 113,72,-226) stopped
/// at clear cell 47, short grass at [121,76,-225] above the already cleared pit
/// floor (footing [121,73,-225]). The builder stood on the hill at
/// (121.5,76,-227.5), three blocks above and three rows south of that footing;
/// the nearest stand to itself was where it stood, out of felling reach, so it
/// never moved and never advanced for 42,000 ticks while holding the slot.
#[test]
fn clearing_stand_on_a_hill_edge_is_within_felling_reach_of_the_pit_footing() {
    let (mut state, id, builder) = crate::settlements::construction::tests::fixture();
    let dirt = block(&state, "minecraft:dirt");
    // Pit floor stays at the fixture ground (footing y 201); rows z 4-6 are a
    // hill three blocks higher (footing y 204), like z -229..-227 at seed 24.
    for x in 0..16 {
        for z in 4..=6 {
            for y in 201..=203 {
                state.world.set_block(x, y, z, dirt);
            }
        }
    }
    let next = [6, 204, 8];
    let grass = block(&state, "minecraft:short_grass");
    state.world.set_block(next[0], next[1], next[2], grass);
    state.world.fold_overlay();
    state.entities.set_pos(builder, [6.5, 204.0, 5.5]);
    // The fixture registered no project, so this stand sees no lot and the
    // settlement anchor's floor, as the settlement-wide lookup did.
    let project = crate::settlements::construction::Project {
        settlement: id,
        blueprint: "lumber_camp".into(),
        level: 1,
        origin: [0, 201, 0],
        rotation: 0,
        building: None,
        structure: "fixture-site".into(),
        ordered: false,
        builder: None,
        order_seq: None,
    };
    let base = crate::settlements::forestry::footing_of(&state, id, &project.structure, next)
        .expect("pit footing");
    assert_eq!((base.x, base.y, base.z), (6, 201, 8));
    assert!(
        !near(&state, builder, base, PREPARATION_REACH),
        "the hill edge itself is out of felling reach, as at seed 24"
    );
    let stand = preparation_stand(&state, builder, &project, next, base).expect("a stand exists");
    state.entities.set_pos(
        builder,
        [
            f64::from(stand.x) + 0.5,
            f64::from(stand.y),
            f64::from(stand.z) + 0.5,
        ],
    );
    assert!(
        near(&state, builder, base, PREPARATION_REACH),
        "after walking to its chosen stand {stand:?} the builder must reach footing {base:?}"
    );
}

// One stone corner needs no paving: 32 soil cells and one cut.
fn avenue_soil() -> impl Iterator<Item = (i32, i32)> {
    (7..=9)
        .flat_map(|x| (13..=23).map(move |z| (x, z)))
        .filter(|&xz| xz != (7, 13))
}

/// A certified workshop gives the planner a reason to pave the avenue from the bell.
fn road_beside_pen() -> (
    TickState,
    crate::settlements::SettlementId,
    crate::entities::EntitySlot,
) {
    let (mut state, id, worker) = construction::tests::fixture();
    construction::tests::open_plan(&mut state);
    state
        .tickets
        .insert("road".into(), (ChunkPos { x: 0, z: 1 }, 0));
    state.refresh_active_chunks(0);
    let soil = block(&state, "minecraft:grass_block");
    let grass = block(&state, "minecraft:short_grass");
    let fence = block(&state, "minecraft:oak_fence");
    let composter = block(&state, "minecraft:composter");
    for (x, z) in avenue_soil() {
        state.world.set_block(x, 200, z, soil);
    }
    state.world.set_block(8, 201, 21, grass);
    for z in 18..=22 {
        state.world.set_block(6, 201, z, fence);
    }
    state.world.set_block(12, 201, 26, composter);
    state.world.fold_overlay();
    buildings::certify(
        &mut state,
        id,
        buildings::BuildingKind::Workshop(Profession::Farmer),
        ScriptWorldBounds::new([11, 200, 25], [15, 204, 30]).unwrap(),
    )
    .unwrap();
    let resident = state.entities.row_mut(worker).villager.as_mut().unwrap();
    resident.data.profession = Profession::Miner;
    (state, id, worker)
}

#[test]
fn borrowed_builder_walks_into_work_reach_and_paves_the_grassy_road_beside_a_fence() {
    let (mut state, id, worker) = road_beside_pen();
    let target = BlockPos {
        x: 8,
        y: 201,
        z: 21,
    };
    let cell = [target.x, target.y, target.z];
    let site = ScriptWorldBounds::new(cell, cell).unwrap();
    let start = state.entities.pos(worker);
    let uuid = state.entities.row(worker).uuid;
    assert!(!near(&state, worker, target, REACH));

    // The planner, not the fixture, selects the road and borrows its builder.
    crate::tick::run_tick(&mut state, &[]);
    let project = state.settlements.get(id).unwrap().projects[0].clone();
    assert_eq!(project.blueprint, layout::ROAD);
    assert_eq!(project.level, 1);
    assert_eq!(project.builder, Some((uuid, Some(Profession::Miner))));
    let handle = &project.structure;
    let plan = executor::status(&state, id, handle).unwrap();
    assert_eq!(
        (
            plan.current_stage_index,
            plan.completed_work_units,
            plan.watermark
        ),
        (0, 0, 0)
    );
    assert_eq!(plan.stages[0].stage, executor::PortionKind::Cut.name());
    assert_eq!(plan.stages[0].work_units, 1);
    assert_eq!(executor::next_cell(&state, id, handle).unwrap(), Some(cell));
    assert!(executor::area_held(&state, site));
    assert_eq!(
        building::wait_reason(&state, worker, &project, cell),
        "worksite_unreached"
    );

    let grass = block(&state, "minecraft:short_grass");
    assert_eq!(state.world.block_at(8, 201, 21), Some(grass));
    let mut walk = None;
    for _ in 0..200 {
        let resident = state.entities.row(worker).villager.as_ref().unwrap();
        if walk.is_none()
            && navigation::distance(start, state.entities.pos(worker)) > 1.0
            && resident.navigation_target == Some(target)
            && !resident.navigation_path.is_empty()
            && building::project_route(&state, worker, &project, resident)
            && !near(&state, worker, target, REACH)
        {
            walk = Some((
                state.tick,
                state.entities.pos(worker),
                resident.navigation_path.len(),
            ));
        }
        crate::tick::run_tick(&mut state, &[]);
        if state.world.block_at(8, 201, 21) != Some(grass) {
            break;
        }
    }
    let cut = executor::status(&state, id, handle).unwrap();
    let pos = state.entities.pos(worker);
    let distance = navigation::distance(pos, navigation::centre(target)).sqrt();
    eprintln!(
        "road={handle} start={start:?} walk={walk:?} cut_tick={} pos={pos:?} distance={distance} stage={} receipts={}",
        state.tick, cut.current_stage_index, cut.watermark
    );
    assert!(walk.is_some(), "no committed road route outside work reach");
    assert_eq!(
        state.world.block_at(8, 201, 21),
        Some(state.registry.states.air)
    );
    assert_eq!((cut.current_stage_index, cut.watermark), (1, 1));
    // The ordinary cut need not wait for the four-block tree-felling stand.
    assert!(PREPARATION_REACH < distance && distance <= REACH);
    assert_eq!(
        state.world.block_at(8, 200, 21),
        Some(block(&state, "minecraft:grass_block"))
    );

    for _ in 0..400 {
        crate::tick::run_tick(&mut state, &[]);
        if state.settlements.get(id).unwrap().projects.is_empty() {
            break;
        }
    }
    let done = executor::status(&state, id, handle).unwrap();
    assert_eq!(done.state, ScriptStructureState::Committed, "{done:?}");
    assert_eq!(done.watermark, 33);
    assert!(done.consumed.is_empty());
    let path = block(&state, "minecraft:dirt_path");
    for (x, z) in avenue_soil() {
        assert_eq!(
            state.world.block_at(x, 200, z),
            Some(path),
            "unpaid paving at {x},{z}"
        );
    }
    let fence = block(&state, "minecraft:oak_fence");
    for z in 18..=22 {
        assert_eq!(state.world.block_at(6, 201, z), Some(fence));
    }
    assert!(state.settlements.get(id).unwrap().projects.is_empty());
    assert!(!executor::area_held(&state, site));
    let resident = state.entities.row(worker).villager.as_ref().unwrap();
    assert_eq!(resident.data.profession, Profession::Miner);
    eprintln!(
        "road={handle} tick={} state={:?} receipts={} released={:?}",
        state.tick, done.state, done.watermark, resident.data.profession
    );
}

/// Grass now uses ordinary work reach. A remaining branch over the pit still
/// needs the four-block felling rule, with a real site and a walking builder.
#[test]
fn a_hill_builder_walks_into_felling_reach_and_stores_the_overhanging_log() {
    use crate::plugin_structures::settlement_builds as executor;
    use crate::settlements::construction::tests::{bind_project, fixture, start};

    let (mut state, id, builder) = fixture();
    let dirt = block(&state, "minecraft:dirt");
    for x in 5..=7 {
        for z in 4..=6 {
            for y in 201..=203 {
                state.world.set_block(x, y, z, dirt);
            }
        }
    }
    let log = block(&state, "minecraft:birch_log");
    state.world.set_block(6, 204, 8, log);
    state.world.fold_overlay();
    state.entities.set_pos(builder, [6.5, 204.0, 5.5]);
    start(&mut state, id, "lumber_camp", 1, None);
    let handle = state.settlements.get(id).unwrap().projects[0]
        .structure
        .clone();
    bind_project(&mut state, id, &handle, builder);
    let next = executor::next_cell(&state, id, &handle).unwrap().unwrap();
    assert_eq!(next, [6, 204, 8]);
    let base = crate::settlements::forestry::footing_of(&state, id, &handle, next).unwrap();
    assert_eq!(base.y, 201);
    super::building::tick(&mut state, id);
    assert_eq!(state.world.block_at(6, 204, 8), Some(log));

    // The settlement admission precedes brain motion in the same tick. The
    // builder may already be walking to the next cell by the end of it.
    for _ in 0..160 {
        let feet = state.entities.pos(builder);
        let can_fell = near(&state, builder, base, PREPARATION_REACH);
        crate::tick::run_tick(&mut state, &[]);
        if state.world.block_at(6, 204, 8) == Some(state.registry.states.air) {
            assert!(can_fell, "out-of-reach cut from {feet:?} to {base:?}");
            break;
        }
    }
    assert_eq!(
        state.world.block_at(6, 204, 8),
        Some(state.registry.states.air)
    );
    assert_ne!(
        executor::next_cell(&state, id, &handle).unwrap(),
        Some(next)
    );
    let birch = super::mining::item_id(&state, "birch_log").unwrap();
    assert_eq!(
        state.block_entities[&(1, 201, 1)]
            .slots
            .iter()
            .filter(|stack| stack.item_id == birch)
            .map(|stack| stack.count)
            .sum::<i32>(),
        1,
        "the felled branch must enter settlement storage exactly once"
    );
}

/// Seed-24 civilization run ufgbv77d: Road L1 (structure settlement-1-732)
/// held the only project slot at 0/33 for 51,000 ticks on its one clear cell,
/// short grass at [158,73,-249]. Two columns west stood a pen's fence posts
/// ([156,74,-252..-248]); client censuses show the builder parked at
/// (156.3,75.0,-252.5), just north of the corner post and out of felling
/// reach. The nearest stand to it was the top of the post at [156,75,-251]:
/// `footing` counts the 1.5-high fence as ground, but no body stands on it.
#[test]
fn clearing_stand_is_never_the_top_of_a_fence_post() {
    let (mut state, id, builder) = crate::settlements::construction::tests::fixture();
    let fence = block(&state, "minecraft:oak_fence");
    for z in 7..=11 {
        state.world.set_block(8, 201, z, fence);
    }
    let next = [10, 201, 10];
    let grass = block(&state, "minecraft:short_grass");
    state.world.set_block(next[0], next[1], next[2], grass);
    state.world.fold_overlay();
    state.entities.set_pos(builder, [8.3, 201.0, 6.5]);
    // The fixture registered no project, so this stand sees no lot and the
    // settlement anchor's floor, as the settlement-wide lookup did.
    let project = crate::settlements::construction::Project {
        settlement: id,
        blueprint: "lumber_camp".into(),
        level: 1,
        origin: [0, 201, 0],
        rotation: 0,
        building: None,
        structure: "fixture-site".into(),
        ordered: false,
        builder: None,
        order_seq: None,
    };
    let base = crate::settlements::forestry::footing_of(&state, id, &project.structure, next)
        .expect("cell footing");
    assert_eq!((base.x, base.y, base.z), (10, 201, 10));
    assert!(
        !near(&state, builder, base, PREPARATION_REACH),
        "the builder's parking cell is out of felling reach, as at seed 24"
    );
    let stand = preparation_stand(&state, builder, &project, next, base).expect("a stand exists");
    let body = state.entities.body(builder);
    let Some(feet) = crate::tick::navigation::standing(
        &state.world,
        &state.registry,
        stand,
        body.half_width,
        body.height,
    ) else {
        panic!("the builder cannot stand on its chosen stand {stand:?} (a fence top is at y 202)");
    };
    state.entities.set_pos(builder, feet);
    assert!(
        near(&state, builder, base, PREPARATION_REACH),
        "after walking to its chosen stand {stand:?} the builder must reach footing {base:?}"
    );
}
