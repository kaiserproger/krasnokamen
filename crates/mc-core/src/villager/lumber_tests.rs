use super::mining_tests::{block, fixture, storage};
use super::{VillagerState, lumber, mining};
use crate::boundary::{BlockPos, ChangeSet};
use crate::entities::EntitySlot;
use crate::settlements::buildings::{Building, BuildingId, BuildingKind};
use crate::tick::TickState;
use mc_data::ItemStack;
use mc_script::ScriptWorldBounds;
use mc_villager::{Activity, VillagerProfession};

#[path = "lumber_mixed_cut_tests.rs"]
mod mixed_cut;

/// Oak tree on dirt: trunk `height` logs at 201.., leaf ring at the crown.
fn tree(state: &mut TickState, x: i32, z: i32, height: i32) {
    let log = block(state, "oak_log");
    let leaves = block(state, "oak_leaves");
    tree_with(state, x, z, height, log, leaves);
}

fn tree_with(state: &mut TickState, x: i32, z: i32, height: i32, log: u32, leaves: u32) {
    state.world.set_block(x, 200, z, block(state, "dirt"));
    for y in 201..201 + height {
        state.world.set_block(x, y, z, log);
    }
    let top = 201 + height - 1;
    for (dx, dz) in [(1, 0), (-1, 0), (0, 1), (0, -1)] {
        state.world.set_block(x + dx, top, z + dz, leaves);
    }
    state.world.set_block(x, top + 1, z, leaves);
}

fn path(state: &TickState, x: i32, y: i32, z: i32) -> String {
    let id = state.world.block_at(x, y, z).unwrap();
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

fn follow(state: &mut TickState, slot: EntitySlot, target: BlockPos) {
    state.entities.set_pos(
        slot,
        [
            f64::from(target.x) + 0.5,
            f64::from(target.y),
            f64::from(target.z) + 0.5,
        ],
    );
}

fn count(v: &VillagerState, item: u32) -> i32 {
    v.inventory
        .iter()
        .flatten()
        .filter(|stack| stack.item_id == item)
        .map(|stack| stack.count)
        .sum()
}

/// Player-placed leaf state: vanilla `persistent=true` over the default states.
fn persistent_leaves(state: &TickState) -> u32 {
    let id = mc_data::Identifier::parse("minecraft:oak_leaves").unwrap();
    let leaves = state.registry.blocks.block(&id).unwrap();
    let mut props = state
        .registry
        .blocks
        .by_id(leaves.default)
        .unwrap()
        .properties
        .clone();
    for (name, value) in &mut props {
        if name == "persistent" {
            *value = "true".to_owned();
        }
    }
    state
        .registry
        .blocks
        .by_name_and_props(&id, &props)
        .unwrap()
        .0
}

/// Same trunk as [`tree`] but the whole crown is hand-placed decoration.
fn decorative_tree(state: &mut TickState, x: i32, z: i32, height: i32) {
    tree(state, x, z, height);
    let placed = persistent_leaves(state);
    let top = 201 + height - 1;
    for (dx, dz) in [(1, 0), (-1, 0), (0, 1), (0, -1)] {
        state.world.set_block(x + dx, top, z + dz, placed);
    }
    state.world.set_block(x, top + 1, z, placed);
}

/// Certify one more footprint over `(x, z)` in the villager's settlement.
fn certify_shed(state: &mut TickState, v: &VillagerState, x: i32, z: i32) {
    let settlement = v.settlement.unwrap();
    let id = BuildingId((settlement.0 << 32) | 99);
    state
        .settlements
        .get_mut(settlement)
        .unwrap()
        .buildings
        .insert(
            id,
            Building {
                id,
                settlement,
                kind: BuildingKind::Storage,
                level: 1,
                bounds: ScriptWorldBounds::new([x - 1, 195, z - 1], [x + 1, 207, z + 1]).unwrap(),
                work_points: vec![],
                revision: 1,
                natural_zone: false,
            },
        );
}

/// Search until the natural tree routes; the search itself never breaks.
fn acquire(
    state: &mut TickState,
    slot: EntitySlot,
    v: &mut VillagerState,
    changes: &mut ChangeSet,
) {
    let mut tick = 0u64;
    while !v.lumber_progress.has_target && tick < 80 {
        state.tick = tick * 20;
        tick += 1;
        if let Some(target) = lumber::work(state, slot, v, changes) {
            follow(state, slot, target);
        }
    }
    assert!(
        v.lumber_progress.has_target,
        "scan must find the natural tree"
    );
}

#[test]
fn test_acceleration_scales_native_lumber_yield() {
    for (factor, expected) in [(1.0, 1), (4.0, 4)] {
        let (mut state, slot, mut v) = fixture(BuildingKind::LumberCamp);
        state.test_acceleration.gathering_yield = factor;
        tree(&mut state, 10, 10, 5);
        let mut changes = ChangeSet::default();
        acquire(&mut state, slot, &mut v, &mut changes);
        state.tick += 20;
        lumber::work(&mut state, slot, &mut v, &mut changes);
        assert_eq!(changes.blocks.len(), 1);
        assert_eq!(
            v.inventory
                .iter()
                .flatten()
                .map(|stack| stack.count)
                .sum::<i32>(),
            expected
        );
    }
}

/// Seed 24: the radius sweep sent the worker 85 blocks away with a mature tree
/// five blocks away, exhausting the workday on travel instead of funding a house.
#[test]
fn lumberjack_searches_near_worker_before_cross_village_sweep() {
    let (mut state, slot, mut v) = fixture(BuildingKind::LumberCamp);
    tree(&mut state, 1, 10, 5);
    tree(&mut state, 10, 12, 5);
    state.entities.set_pos(slot, [12.5, 201.0, 12.5]);
    let mut changes = ChangeSet::default();
    acquire(&mut state, slot, &mut v, &mut changes);
    assert_eq!(v.lumber_progress.base, [10, 201, 12]);
    assert!(
        changes.blocks.is_empty(),
        "selection must not harvest remotely"
    );
}

/// Seed 24, run 20261124T020538: the natural camp's certified zone was one
/// felled tree column, so the sweep left the village (a worker stood 91 blocks
/// from its camp at [125,76,-179]) while the settlement had no wood. The owner
/// design is "a lumberjack plants and harvests within its zone": with no tree
/// in reach the worker must sow the camp's own zone, not trek for the next one.
#[test]
fn lumberjack_sows_its_own_zone_when_the_sweep_finds_no_tree() {
    let (mut state, slot, mut v) = fixture(BuildingKind::LumberCamp);
    crate::settlements::construction::tests::open_plan(&mut state);
    let settlement = v.settlement.unwrap();
    let record = state.settlements.get_mut(settlement).unwrap();
    // Radius 7 around the worker at [8, 8] gives a 1..15 column circle: every
    // column is in the loaded fixture chunk and the circle (225 columns) is larger
    // than one 128-column slice, so the first slice cannot wrap.
    record.radius = 7;
    state.entities.set_pos(slot, [8.5, 201.0, 8.5]);
    let camp = record
        .buildings
        .values_mut()
        .find(|b| b.kind == BuildingKind::LumberCamp)
        .unwrap();
    camp.natural_zone = true;
    camp.bounds = ScriptWorldBounds::new([1, 200, 1], [5, 201, 5]).unwrap();
    // Vacant soil inside the certified zone, no tree anywhere in reach.
    state.world.set_block(2, 200, 2, block(&state, "dirt"));
    let sapling = state
        .registry
        .items
        .id_of(&mc_data::Identifier::parse("minecraft:oak_sapling").unwrap())
        .unwrap();
    v.inventory[0] = Some(ItemStack::new(sapling, 3));
    let mut changes = ChangeSet::default();
    crate::settlements::construction::tests::fresh_site_budget(&mut state);
    state.tick = 0;
    lumber::work(&mut state, slot, &mut v, &mut changes);
    assert_eq!(
        path(&state, 2, 201, 2),
        "air",
        "the first slice can never sow (review D123Civ6 blocker 1)"
    );
    let mut attempts = 1;
    while path(&state, 2, 201, 2) == "air" && attempts < 8 {
        state.tick = attempts * 20;
        attempts += 1;
        crate::settlements::construction::tests::fresh_site_budget(&mut state);
        lumber::work(&mut state, slot, &mut v, &mut changes);
    }
    assert!(v.lumber_progress.swept, "the sweep had to wrap first");
    assert_eq!(
        path(&state, 2, 201, 2),
        "oak_sapling",
        "the camp's zone must be sown after a full sweep found no tree"
    );
    assert_eq!(count(&v, sapling), 2, "one carried sapling is spent");
    assert!(
        state
            .settlements
            .get(settlement)
            .unwrap()
            .planted_trees
            .contains(&[2, 201, 2]),
        "the sown root is a protected planted tree"
    );
}

/// With a tree inside the swept slice the worker cuts it and never sows, even
/// though it carries a sapling and the zone has vacant soil.
#[test]
fn a_tree_in_the_sweep_is_cut_instead_of_sowing_the_zone() {
    let (mut state, slot, mut v) = fixture(BuildingKind::LumberCamp);
    crate::settlements::construction::tests::open_plan(&mut state);
    let settlement = v.settlement.unwrap();
    let record = state.settlements.get_mut(settlement).unwrap();
    record.radius = 7;
    state.entities.set_pos(slot, [8.5, 201.0, 8.5]);
    let camp = record
        .buildings
        .values_mut()
        .find(|b| b.kind == BuildingKind::LumberCamp)
        .unwrap();
    camp.natural_zone = true;
    camp.bounds = ScriptWorldBounds::new([6, 200, 6], [10, 201, 10]).unwrap();
    state.world.set_block(7, 200, 7, block(&state, "dirt"));
    let sapling = state
        .registry
        .items
        .id_of(&mc_data::Identifier::parse("minecraft:oak_sapling").unwrap())
        .unwrap();
    v.inventory[0] = Some(ItemStack::new(sapling, 3));
    // Ring 7 of the sweep from [8, 8]: index >= 169 of 225, well past the first
    // 128-column slice, so a partial-slice sowing would have fired here.
    tree(&mut state, 1, 8, 5);
    let mut changes = ChangeSet::default();
    let mut found = None;
    for tick in 0..10 {
        state.tick = tick * 20;
        crate::settlements::construction::tests::fresh_site_budget(&mut state);
        if let Some(target) = lumber::work(&mut state, slot, &mut v, &mut changes) {
            found = Some(target);
            break;
        }
        assert_eq!(
            path(&state, 7, 201, 7),
            "air",
            "a tree in the sweep must be cut, not preceded by sowing"
        );
    }
    assert_eq!(found, Some(BlockPos { x: 1, y: 201, z: 8 }));
    assert_eq!(count(&v, sapling), 3, "no sapling was spent on the zone");
}

/// The last ring corner (slot total-1) can lie in an unloaded chunk; the wrap must
/// be recorded there too, or `swept` is never set and the zone is never sown
/// (review D123Civ7 blocker; the seed-24 village has radius 136 against
/// simulation_distance 6).
#[test]
fn a_wrap_on_an_unloaded_last_corner_still_counts_as_a_full_sweep() {
    let (mut state, slot, mut v) = fixture(BuildingKind::LumberCamp);
    crate::settlements::construction::tests::open_plan(&mut state);
    let settlement = v.settlement.unwrap();
    let record = state.settlements.get_mut(settlement).unwrap();
    // Origin [0, 0], reach 16: the last slot is the ring corner [-16, -15], in
    // chunk (-1, -1), which the fixture leaves unloaded.
    record.anchor = [0, 201, 0];
    record.radius = 16;
    state.entities.set_pos(slot, [0.5, 201.0, 0.5]);
    let total = lumber::columns_total(16);
    let last = lumber::column_at([0, 0], total - 1);
    assert_eq!(last, [-16, -15]);
    assert!(
        !state
            .world
            .is_active(last[0].div_euclid(16), last[1].div_euclid(16)),
        "the fixture must leave the last corner unloaded"
    );
    // `work` resets the whole progress when the camp id changes, so the cursor has
    // to sit in a progress already bound to this camp.
    let camp_id = state
        .settlements
        .get(settlement)
        .unwrap()
        .buildings
        .values()
        .find(|b| b.kind == BuildingKind::LumberCamp)
        .unwrap()
        .id
        .0;
    v.lumber_progress = lumber::Progress {
        building: camp_id,
        revision: 1,
        cursor: total - 1,
        search_origin: Some([0, 0]),
        ..lumber::Progress::default()
    };
    let mut changes = ChangeSet::default();
    crate::settlements::construction::tests::fresh_site_budget(&mut state);
    state.tick = 0;
    lumber::work(&mut state, slot, &mut v, &mut changes);
    assert!(
        v.lumber_progress.swept,
        "the wrap on the unloaded corner must still mark the sweep complete"
    );
}

#[test]
fn lumberjack_restarts_nearby_search_after_harvest() {
    let (mut state, slot, mut v) = fixture(BuildingKind::LumberCamp);
    tree(&mut state, 10, 10, 5);
    tree(&mut state, 8, 12, 5);
    tree(&mut state, 11, 1, 5);
    state.entities.set_pos(slot, [12.5, 201.0, 10.5]);
    let mut changes = ChangeSet::default();
    lumber::work(&mut state, slot, &mut v, &mut changes);
    assert_eq!(v.lumber_progress.base, [10, 201, 10]);
    for tick in 1..=5 {
        state.tick = tick * 20;
        lumber::work(&mut state, slot, &mut v, &mut changes);
    }
    assert!(!v.lumber_progress.has_target, "first trunk was harvested");
    state.tick = 120;
    lumber::work(&mut state, slot, &mut v, &mut changes);
    assert_eq!(v.lumber_progress.base, [8, 201, 12]);
}

/// The narrow server-side handoff from a free adult to useful construction
/// stock. Keep the client seed-24 replay separate from this controlled grove.
#[test]
fn free_adult_walks_from_forestry_assignment_to_house_funding() {
    use crate::settlements::{allocator, bind, blueprints, buildings, construction};

    let (mut state, settlement, _) = construction::tests::fixture();
    // Exercise the natural work-to-meet transition as well as daytime
    // delivery: a useful load must be in storage before the next shift.
    state.day_time = 8_550;
    let chest = (1, 201, 1);
    buildings::certify(
        &mut state,
        settlement,
        BuildingKind::Storage,
        ScriptWorldBounds::new([0, 200, 0], [2, 203, 2]).unwrap(),
    )
    .unwrap();
    state
        .world
        .set_block(4, 201, 8, block(&state, "stonecutter"));
    buildings::certify(
        &mut state,
        settlement,
        BuildingKind::Workshop(VillagerProfession::Mason),
        ScriptWorldBounds::new([3, 200, 7], [5, 203, 9]).unwrap(),
    )
    .unwrap();

    let (first, second, farther) = ([10, 201, 8], [12, 201, 8], [1, 201, 14]);
    for [x, _, z] in [first, second, farther] {
        tree(&mut state, x, z, 5);
    }
    let camp = buildings::certify_zone(
        &mut state,
        settlement,
        BuildingKind::LumberCamp,
        ScriptWorldBounds::new([9, 200, 8], [10, 205, 8]).unwrap(),
        [9, 201, 8],
    )
    .unwrap();
    let start = [5.5, 201.0, 8.5];
    let worker = allocator::tests::villager(&mut state, start);
    let entity = state.entities.body(worker).id;
    bind(&mut state, settlement, entity).unwrap();
    state.world.fold_overlay();

    // Seed the other materials from the actual House L1 bill. Only the ten
    // logs from the two nearby trunks are missing; neither carry nor movement
    // is ever supplied by the fixture.
    let oak = mining::item_id(&state, "oak_log").unwrap();
    let materials = &blueprints::get(&state.registry, "house")
        .unwrap()
        .level(1)
        .unwrap()
        .materials;
    let slots = &mut state.block_entities.get_mut(&chest).unwrap().slots;
    for (index, (item, quantity)) in materials
        .iter()
        .flat_map(|&(item, quantity)| {
            let stocked = if item == oak { quantity - 10 } else { quantity };
            (0..stocked)
                .step_by(64)
                .map(move |offset| (item, (stocked - offset).min(64) as i32))
        })
        .enumerate()
    {
        slots[index] = ItemStack::new(item, quantity);
    }
    let stock = |state: &TickState| {
        state.block_entities[&chest]
            .slots
            .iter()
            .filter(|stack| stack.item_id == oak)
            .map(|stack| stack.count)
            .sum::<i32>()
    };
    let initial_stock = stock(&state);
    let order = construction::request_build(&mut state, settlement, "house").unwrap();
    assert!(matches!(order, construction::OrderOutcome::Queued { .. }));
    assert!(!construction::has_funded_candidate(&state, settlement));

    let (mut assigned, mut chose_first, mut felled_first, mut chose_second) =
        (None, None, None, None);
    let mut funding_load = None;
    for _ in 0..680 {
        crate::tick::run_tick(&mut state, &[]);
        let v = state.entities.row(worker).villager.as_ref().unwrap();
        let progress = &v.lumber_progress;
        if assigned.is_none() && v.job_site.is_some() {
            assert_eq!(
                buildings::building_for_job(&state, v).map(|b| b.id),
                Some(camp)
            );
            assigned = Some(state.tick);
        }
        if progress.has_target && chose_first.is_none() {
            assert!(assigned.is_some());
            assert_eq!(v.data.profession, VillagerProfession::Lumberjack);
            assert_eq!(progress.base, first);
            assert_eq!(path(&state, first[0], first[1], first[2]), "oak_log");
            chose_first = Some(state.tick);
        }
        if felled_first.is_none() && count(v, oak) == 5 {
            assert!(chose_first.is_some());
            assert_eq!(path(&state, first[0], 205, first[2]), "air");
            assert_ne!(state.entities.pos(worker), start);
            felled_first = Some(state.tick);
        }
        if felled_first.is_some()
            && chose_second.is_none()
            && progress.has_target
            && progress.base != first
        {
            assert_eq!(progress.base, second, "restart near the harvested tree");
            assert_eq!(
                stock(&state),
                initial_stock,
                "first trunk cannot fund the house"
            );
            chose_second = Some(state.tick);
        }
        if funding_load.is_none() && count(v, oak) == 10 {
            assert!(chose_second.is_some());
            assert!(construction::candidate_funded_by_delivery(
                &state,
                settlement,
                &v.inventory
            ));
            funding_load = Some(state.tick);
        }
        if stock(&state) > initial_stock {
            assert!(funding_load.is_some());
            assert_eq!(path(&state, second[0], 205, second[2]), "air");
            assert_eq!(path(&state, farther[0], farther[1], farther[2]), "oak_log");
            assert_eq!(count(v, oak), 0);
            assert_eq!(stock(&state), initial_stock + 10);
            assert!(construction::has_funded_candidate(&state, settlement));
            println!(
                "forestry: assigned={}, first_target={}, first_trunk={}, second_target={}, \
                 funding_load={}, house_funded={}, day_time={}, storage_oak={initial_stock}->{}",
                assigned.unwrap(),
                chose_first.unwrap(),
                felled_first.unwrap(),
                chose_second.unwrap(),
                funding_load.unwrap(),
                state.tick,
                state.day_time,
                stock(&state)
            );
            return;
        }
    }
    let v = state.entities.row(worker).villager.as_ref().unwrap();
    panic!(
        "no funded house after the work shift: assigned={assigned:?}, first_target={chose_first:?}, \
         first_trunk={felled_first:?}, second_target={chose_second:?}, funding_load={funding_load:?}, \
         carried={}, storage={}, position={:?}, progress={:?}",
        count(v, oak),
        stock(&state),
        state.entities.pos(worker),
        v.lumber_progress
    );
}

#[test]
fn lumberjack_routes_then_cuts_full_trunk_and_replants_matching_sapling() {
    let (mut state, slot, mut v) = fixture(BuildingKind::LumberCamp);
    // Harvest/replant fixture: the tree is outside the planned access strips.
    let town = state.settlements.get_mut(v.settlement.unwrap()).unwrap();
    town.anchor = [1, 201, 3];
    tree(&mut state, 10, 10, 5);
    let mut changes = ChangeSet::default();
    // Incremental scan over the simulated columns only: the planted column is
    // reached within a few attempts with nothing broken before the walk.
    let mut calls = 0u64;
    let route = loop {
        state.tick = calls * 20;
        calls += 1;
        if let Some(target) = lumber::work(&mut state, slot, &mut v, &mut changes) {
            break target;
        }
        assert!(changes.blocks.is_empty(), "search never breaks");
        assert!(calls < 40, "bounded scan must reach the planted tree");
    };
    assert!(calls <= 3, "found after {calls} attempts");
    assert_eq!(
        route,
        BlockPos {
            x: 10,
            y: 201,
            z: 10
        }
    );
    assert!(v.lumber_progress.has_target);
    assert_eq!(v.lumber_progress.height, 5);
    for tick in calls..calls + 60 {
        state.tick = tick * 20;
        let before = changes.blocks.len();
        if let Some(target) = lumber::work(&mut state, slot, &mut v, &mut changes) {
            assert!(
                changes.blocks.len() - before <= 1,
                "one-block mutation budget"
            );
            follow(&mut state, slot, target);
        }
        if !v.lumber_progress.has_target {
            break;
        }
    }
    assert!(!v.lumber_progress.has_target);
    let air = state.registry.states.air;
    assert_eq!(
        changes.blocks.iter().filter(|c| c.state == air).count(),
        5,
        "whole trunk across ticks"
    );
    assert_eq!(changes.blocks.len(), 6, "five cuts plus the replant");
    assert_eq!(
        changes.blocks.last().unwrap().position,
        BlockPos {
            x: 10,
            y: 201,
            z: 10
        }
    );
    for y in 202..206 {
        assert_eq!(path(&state, 10, y, 10), "air");
    }
    assert_eq!(path(&state, 10, 201, 10), "oak_sapling");
    assert!(
        state
            .settlements
            .get(v.settlement.unwrap())
            .unwrap()
            .planted_trees
            .contains(&[10, 201, 10])
    );
    assert_eq!(path(&state, 11, 205, 10), "oak_leaves", "crowns stay up");
    let oak = mining::item_id(&state, "oak_log").unwrap();
    assert_eq!(count(&v, oak), 5, "every trunk block collected");
    let settlement = v.settlement.unwrap();
    let rows = crate::settlements::persistence::checkpoint_rows(&state, state.tick).unwrap();
    state.settlements = Default::default();
    crate::settlements::persistence::hydrate_dimension(
        &mut state,
        &rows,
        &Default::default(),
        settlement.0,
    )
    .unwrap();
    // Model the planted oak after growth, with a matching deterministic
    // baseline: only the recovered sapling origin may prevent site clearing.
    crate::settlements::forestry::tests::grown_world(&mut state, vec![[10, 201, 10]], "oak");
    // The settlement's own planting stays protected even inside its territory.
    assert!(!crate::settlements::forestry::clearable(
        &state,
        [10, 201, 10],
        true
    ));
    assert!(!crate::settlements::forestry::clearable(
        &state,
        [11, 205, 10],
        true
    ));
}
#[test]
fn lumberjack_drops_tree_target_when_radius_shrinks_or_camp_unbinds() {
    let (mut state, slot, mut v) = fixture(BuildingKind::LumberCamp);
    tree(&mut state, 10, 10, 5);
    let mut changes = ChangeSet::default();
    let mut tick = 0u64;
    while !v.lumber_progress.has_target && tick < 80 {
        state.tick = tick * 20;
        tick += 1;
        if let Some(target) = lumber::work(&mut state, slot, &mut v, &mut changes) {
            follow(&mut state, slot, target);
        }
    }
    assert!(v.lumber_progress.has_target);
    // Routing to the base was already proven by the loop's `follow`; do not
    // call `work` again here: beside the tree it would fell the base log and
    // the restored scan would find no mature tree.
    let cursor = v.lumber_progress.cursor;
    let settlement = v.settlement.unwrap();
    state.settlements.get_mut(settlement).unwrap().radius = 1;
    state.tick = tick * 20;
    assert_eq!(lumber::work(&mut state, slot, &mut v, &mut changes), None);
    assert!(!v.lumber_progress.has_target);
    assert_eq!(v.lumber_progress.cursor, cursor);
    // Restored radius finds the same tree again and cuts the whole column.
    state.settlements.get_mut(settlement).unwrap().radius = 16;
    while !v.lumber_progress.has_target && tick < 200 {
        state.tick = tick * 20;
        tick += 1;
        if let Some(target) = lumber::work(&mut state, slot, &mut v, &mut changes) {
            follow(&mut state, slot, target);
        }
    }
    assert!(v.lumber_progress.has_target);
    v.settlement = None;
    v.job_site = None;
    assert_eq!(lumber::work(&mut state, slot, &mut v, &mut changes), None);
    assert!(!v.lumber_progress.has_target);
    assert_eq!(v.lumber_progress.layer, 0);
}

#[test]
fn lumberjack_scan_is_bounded_per_attempt_and_wraps_radius() {
    let (mut state, slot, mut v) = fixture(BuildingKind::LumberCamp);
    let mut changes = ChangeSet::default();
    // A saved worker-centred sweep covers the settlement even from its edge.
    // Only chunk (0, 0) simulates; inactive columns consume the skip budget.
    let radius = state.settlements.get(v.settlement.unwrap()).unwrap().radius;
    let total = ((radius + 5) * 2 + 1).pow(2);
    state.tick = 0;
    assert_eq!(lumber::work(&mut state, slot, &mut v, &mut changes), None);
    let first = v.lumber_progress.cursor;
    assert!(first > 0 && first < total);
    assert!(changes.blocks.is_empty());
    // The cursor wraps the square without leaving it.
    v.lumber_progress.cursor = total - 10;
    state.tick = 60;
    assert_eq!(lumber::work(&mut state, slot, &mut v, &mut changes), None);
    assert!(v.lumber_progress.cursor < total);
    assert!(changes.blocks.is_empty());
}

/// Seed 87122 replay: 29 mature trees stood inside the simulated chunks, yet the
/// lumberjack found none in thousands of ticks because the sweep spent one
/// column per tick on 61k mostly unsimulated columns and 15 height bands. A
/// village-sized radius must reach a tree beyond the camp within a few attempts.
#[test]
fn lumberjack_finds_a_simulated_tree_in_a_village_sized_radius_within_a_few_attempts() {
    let (mut state, slot, mut v) = fixture(BuildingKind::LumberCamp);
    tree(&mut state, 10, 10, 5);
    let settlement = v.settlement.unwrap();
    state.settlements.get_mut(settlement).unwrap().radius = 123;
    let mut changes = ChangeSet::default();
    let mut attempts = 0u64;
    let route = loop {
        state.tick = attempts * 20;
        attempts += 1;
        if let Some(target) = lumber::work(&mut state, slot, &mut v, &mut changes) {
            break target;
        }
        assert!(
            attempts < 12,
            "the simulated tree must be found, not skipped"
        );
    };
    assert_eq!(
        route,
        BlockPos {
            x: 10,
            y: 201,
            z: 10
        }
    );
}

#[test]
fn lumberjack_delivers_substack_that_funds_first_storage() {
    let (mut state, slot, mut v) = fixture(BuildingKind::LumberCamp);
    let oak = mining::item_id(&state, "oak_log").unwrap();
    let cobble = mining::item_id(&state, "cobblestone").unwrap();
    let chest = block(&state, "chest");
    state.world.set_block(4, 201, 3, chest);
    let mut slots = vec![ItemStack::EMPTY; 27];
    slots[0] = ItemStack::new(cobble, 52);
    state.block_entities.insert(
        (4, 201, 3),
        crate::tick::BlockEntityState {
            slots,
            furnace: None,
        },
    );
    state
        .settlements
        .get_mut(v.settlement.unwrap())
        .unwrap()
        .bootstrap_storage = Some([4, 201, 3]);
    v.inventory[0] = Some(ItemStack::new(oak, 40));
    lumber::work(&mut state, slot, &mut v, &mut ChangeSet::default());
    assert_eq!(
        v.inventory[0].as_ref().unwrap().count,
        40,
        "an incomplete bill stays in carry"
    );
    v.inventory[0] = Some(ItemStack::new(oak, 60));
    lumber::work(&mut state, slot, &mut v, &mut ChangeSet::default());
    assert!(
        v.inventory[0].is_none(),
        "a fully fundable first storage must not wait for a 64-log stack"
    );
    assert!(
        state.block_entities[&(4, 201, 3)]
            .slots
            .iter()
            .any(|s| s.item_id == oak && s.count == 60)
    );
}

#[test]
fn lumberjack_delivers_substack_that_funds_next_building_after_storage() {
    let (mut state, slot, mut v) = fixture(BuildingKind::LumberCamp);
    storage(&mut state, &v, [4, 201, 3]);
    let id = v.settlement.unwrap();
    state.settlements.get_mut(id).unwrap().owner = None;
    let oak = mining::item_id(&state, "oak_log").unwrap();
    let cobble = mining::item_id(&state, "cobblestone").unwrap();
    let coal = mining::item_id(&state, "coal").unwrap();
    let slots = &mut state.block_entities.get_mut(&(4, 201, 3)).unwrap().slots;
    slots[0] = ItemStack::new(cobble, 64);
    slots[1] = ItemStack::new(cobble, 64);
    slots[2] = ItemStack::new(coal, 4);
    assert!(!crate::settlements::construction::has_funded_candidate(
        &state, id
    ));
    v.inventory[0] = Some(ItemStack::new(oak, 37));
    lumber::work(&mut state, slot, &mut v, &mut ChangeSet::default());
    assert!(
        v.inventory[0].is_none(),
        "wood that funds the next project must be delivered during the work shift"
    );
    assert!(crate::settlements::construction::has_funded_candidate(
        &state, id
    ));
    assert_eq!(
        state.block_entities[&(4, 201, 3)]
            .slots
            .iter()
            .filter(|s| s.item_id == oak)
            .map(|s| s.count)
            .sum::<i32>(),
        37,
        "the real carry moved to storage without adding stock"
    );
}

#[test]
fn lumberjack_completes_trunk_and_replants_across_stack_haul() {
    let (mut state, slot, mut v) = fixture(BuildingKind::LumberCamp);
    let town = state.settlements.get_mut(v.settlement.unwrap()).unwrap();
    town.anchor = [1, 201, 3];
    tree(&mut state, 10, 10, 5);
    let oak = mining::item_id(&state, "oak_log").unwrap();
    v.inventory[0] = Some(ItemStack::new(oak, 60));
    storage(&mut state, &v, [12, 201, 12]);
    let mut changes = ChangeSet::default();
    let mut tick = 0u64;
    while tick < 160 && (v.lumber_progress.has_target || changes.blocks.is_empty()) {
        state.tick = tick * 20;
        tick += 1;
        let before = changes.blocks.len();
        if let Some(target) = lumber::work(&mut state, slot, &mut v, &mut changes) {
            assert!(
                changes.blocks.len() - before <= 1,
                "one-block mutation budget"
            );
            follow(&mut state, slot, target);
        }
    }
    assert!(!v.lumber_progress.has_target);
    assert!(!v.lumber_progress.returning);
    let air = state.registry.states.air;
    assert_eq!(
        changes.blocks.iter().filter(|c| c.state == air).count(),
        5,
        "whole trunk cut across the deposit trip"
    );
    assert_eq!(changes.blocks.len(), 6, "five cuts plus the replant");
    assert_eq!(path(&state, 10, 201, 10), "oak_sapling");
    let chest = state.block_entities.get(&(12, 201, 12)).unwrap();
    assert_eq!(
        chest.slots.iter().map(|s| s.count).sum::<i32>(),
        64,
        "the stack-triggered trip drains all carried resources"
    );
    assert_eq!(
        chest
            .slots
            .iter()
            .filter(|s| !s.is_empty())
            .map(|s| s.count)
            .sum::<i32>(),
        64
    );
    assert_eq!(count(&v, oak), 1, "last trunk block after the trip");
}

#[test]
fn lumberjack_delivers_a_stack_sized_mixed_wood_load_during_work() {
    let (mut state, slot, mut v) = fixture(BuildingKind::LumberCamp);
    let birch = mining::item_id(&state, "birch_log").unwrap();
    let oak = mining::item_id(&state, "oak_log").unwrap();
    let bread = mining::item_id(&state, "bread").unwrap();
    v.inventory[0] = Some(ItemStack::new(birch, 61));
    v.inventory[1] = Some(ItemStack::new(oak, 6));
    v.inventory[2] = Some(ItemStack::new(bread, 3));
    let target = BlockPos {
        x: 12,
        y: 201,
        z: 12,
    };
    storage(&mut state, &v, [target.x, target.y, target.z]);
    state.tick = 21;
    let (output, _trace) = mixed_cut::capture_audit();
    let mut changes = ChangeSet::default();
    assert_eq!(
        lumber::work(&mut state, slot, &mut v, &mut changes),
        Some(target),
        "mixed wood must not wait for one species to fill a stack"
    );
    assert!(v.lumber_progress.returning);
    assert!(
        output.lock().unwrap().is_empty(),
        "a route is not a delivery"
    );
    follow(&mut state, slot, target);
    lumber::work(&mut state, slot, &mut v, &mut changes);
    assert!(!v.lumber_progress.returning);
    assert_eq!(count(&v, bread), 3, "the worker keeps its ration");
    assert_eq!(count(&v, birch), 0);
    assert_eq!(count(&v, oak), 0);
    let chest = &state.block_entities[&(target.x, target.y, target.z)];
    for (item, expected) in [(birch, 61), (oak, 6)] {
        assert_eq!(
            chest
                .slots
                .iter()
                .filter(|s| s.item_id == item)
                .map(|s| s.count)
                .sum::<i32>(),
            expected,
            "the physical delivery conserves each wood species"
        );
    }
    let audit = output.lock().unwrap();
    let text = std::str::from_utf8(&audit).unwrap();
    let witness = format!(
        "settlement_mixed_log_haul_deposited settlement={} worker={} logs=67 tick=21",
        v.settlement.unwrap().0,
        state.entities.row(slot).uuid
    );
    assert!(
        text.contains(&witness),
        "missing committed mixed haul: {text}"
    );
}

/// No manual `follow`: the work shift must suffice to carry the reported
/// 61+6 split to a distant chest even when neither stack is full.
#[test]
fn lumberjack_walks_the_mixed_load_to_storage_before_the_shift_ends() {
    let (mut state, slot, mut v) = fixture(BuildingKind::LumberCamp);
    let birch = mining::item_id(&state, "birch_log").unwrap();
    let oak = mining::item_id(&state, "oak_log").unwrap();
    let bread = mining::item_id(&state, "bread").unwrap();
    storage(&mut state, &v, [12, 201, 12]);
    state.entities.set_pos(slot, [4.5, 201.0, 3.5]);
    v.inventory[0] = Some(ItemStack::new(birch, 61));
    v.inventory[1] = Some(ItemStack::new(oak, 6));
    v.inventory[2] = Some(ItemStack::new(bread, 3));
    state.entities.row_mut(slot).villager = Some(v);
    state.world.fold_overlay();
    let mut hauling = false;
    for _ in 0..600 {
        crate::tick::run_tick(&mut state, &[]);
        let worker = state.entities.row(slot).villager.as_ref().unwrap();
        hauling |= worker.lumber_progress.returning && count(worker, birch) == 61;
        if count(worker, birch) == 0 && count(worker, oak) == 0 {
            break;
        }
    }
    let worker = state.entities.row(slot).villager.as_ref().unwrap();
    assert!(hauling, "the loaded worker never headed home");
    let [x, _, z] = state.entities.pos(slot);
    assert!(x > 9.0 && z > 9.0, "worker short of the chest: {x}, {z}");
    assert_eq!(count(worker, bread), 3);
    assert!((2_000..9_000).contains(&state.day_time));
    assert_eq!(worker.data.profession, VillagerProfession::Lumberjack);
    assert!(!worker.lumber_progress.returning);
    for (item, expected) in [(birch, 61), (oak, 6)] {
        assert_eq!(count(worker, item), 0);
        let stored: i32 = state.block_entities[&(12, 201, 12)]
            .slots
            .iter()
            .filter(|stack| stack.item_id == item)
            .map(|stack| stack.count)
            .sum();
        assert_eq!(stored, expected);
    }
}

#[test]
fn lumberjack_deposits_at_day_end_and_resumes_trunk_cursor() {
    let (mut state, slot, mut v) = fixture(BuildingKind::LumberCamp);
    let town = state.settlements.get_mut(v.settlement.unwrap()).unwrap();
    town.anchor = [1, 201, 3];
    tree(&mut state, 10, 10, 4);
    let mut changes = ChangeSet::default();
    let mut tick = 0u64;
    while changes.blocks.len() < 2 && tick < 80 {
        state.tick = tick * 20;
        tick += 1;
        if let Some(target) = lumber::work(&mut state, slot, &mut v, &mut changes) {
            follow(&mut state, slot, target);
        }
    }
    assert_eq!(changes.blocks.len(), 2);
    assert_eq!(v.lumber_progress.layer, 2);
    storage(&mut state, &v, [3, 201, 5]);
    state.day_time = 9000;
    v.activity = Activity::Meet;
    state.tick = tick * 20;
    tick += 1;
    assert_eq!(
        lumber::work(&mut state, slot, &mut v, &mut changes),
        Some(BlockPos { x: 3, y: 201, z: 5 }),
        "day end routes to storage"
    );
    follow(&mut state, slot, BlockPos { x: 3, y: 201, z: 5 });
    assert_eq!(lumber::work(&mut state, slot, &mut v, &mut changes), None);
    assert!(v.inventory.iter().all(Option::is_none));
    assert!(v.lumber_progress.has_target);
    assert_eq!(v.lumber_progress.layer, 2, "cursor survives the trip");
    let chest = state.block_entities.get(&(3, 201, 5)).unwrap();
    assert_eq!(
        chest.slots.iter().map(|s| s.count).sum::<i32>(),
        2,
        "day-end produce reached storage"
    );
    state.day_time = 3000;
    v.activity = Activity::Work;
    while v.lumber_progress.has_target && tick < 200 {
        state.tick = tick * 20;
        tick += 1;
        if let Some(target) = lumber::work(&mut state, slot, &mut v, &mut changes) {
            follow(&mut state, slot, target);
        }
    }
    assert!(!v.lumber_progress.has_target);
    assert_eq!(changes.blocks.len(), 5, "four trunk cuts plus the replant");
    assert_eq!(path(&state, 10, 201, 10), "oak_sapling");
    let oak = mining::item_id(&state, "oak_log").unwrap();
    assert_eq!(count(&v, oak), 2);
}

#[test]
fn lumberjack_honors_hours_griefing_state_and_camp_binding() {
    for reason in 0..5 {
        let (mut state, slot, mut v) = fixture(BuildingKind::LumberCamp);
        tree(&mut state, 10, 10, 5);
        match reason {
            0 => {
                state.day_time = 1000;
                v.activity = Activity::Idle;
            }
            1 => v.activity = Activity::Panic,
            2 => v.age = -10,
            3 => v.sleeping = true,
            _ => {
                state
                    .gamerules
                    .insert("mob_griefing".into(), "false".into());
            }
        }
        let mut changes = ChangeSet::default();
        for tick in 0..5 {
            state.tick = tick * 20;
            assert_eq!(lumber::work(&mut state, slot, &mut v, &mut changes), None);
        }
        assert!(changes.blocks.is_empty(), "reason {reason}");
        assert!(!v.lumber_progress.has_target, "reason {reason}");
    }
    // Sleeping lumberjacks never deposit, even full beside storage.
    {
        let (mut state, slot, mut v) = fixture(BuildingKind::LumberCamp);
        let cobble = mining::item_id(&state, "cobblestone").unwrap();
        v.inventory = std::array::from_fn(|_| Some(ItemStack::new(cobble, 64)));
        storage(&mut state, &v, [3, 201, 5]);
        v.sleeping = true;
        let mut changes = ChangeSet::default();
        state.tick = 20;
        assert_eq!(lumber::work(&mut state, slot, &mut v, &mut changes), None);
        assert!(v.inventory.iter().all(Option::is_some));
        assert!(
            state
                .block_entities
                .get(&(3, 201, 5))
                .unwrap()
                .slots
                .iter()
                .all(|s| s.count == 0)
        );
    }
    // Wrong profession or wrong camp kind never works.
    {
        let (mut state, slot, mut v) = fixture(BuildingKind::LumberCamp);
        tree(&mut state, 10, 10, 5);
        v.data.profession = VillagerProfession::Miner;
        let mut changes = ChangeSet::default();
        for tick in 0..3 {
            state.tick = tick * 20;
            assert_eq!(lumber::work(&mut state, slot, &mut v, &mut changes), None);
        }
        assert!(changes.blocks.is_empty());
    }
    {
        let (mut state, slot, mut v) = fixture(BuildingKind::Mine);
        v.data.profession = VillagerProfession::Lumberjack;
        let mut changes = ChangeSet::default();
        for tick in 0..3 {
            state.tick = tick * 20;
            assert_eq!(lumber::work(&mut state, slot, &mut v, &mut changes), None);
        }
        assert!(changes.blocks.is_empty());
    }
}

#[test]
fn lumberjack_searches_hillsides_and_finishes_tall_trunks_with_matching_replants() {
    for (stem, sapling, base_y, height) in [
        ("spruce", "spruce_sapling", 211, 40),
        ("mangrove", "mangrove_propagule", 201, 5),
    ] {
        let (mut state, slot, mut v) = fixture(BuildingKind::LumberCamp);
        let town = state.settlements.get_mut(v.settlement.unwrap()).unwrap();
        town.anchor = [1, 201, 3];
        town.radius = 16;
        let log = block(&state, &format!("{stem}_log"));
        let leaves = block(&state, &format!("{stem}_leaves"));
        state
            .world
            .set_block(10, base_y - 1, 10, block(&state, "dirt"));
        for y in base_y..base_y + height {
            state.world.set_block(10, y, 10, log);
        }
        state.world.set_block(10, base_y + height, 10, leaves);
        let mut changes = ChangeSet::default();
        let mut target = None;
        for attempt in 0..8 {
            state.tick = attempt * 20;
            target = lumber::work(&mut state, slot, &mut v, &mut changes);
            if target.is_some() {
                break;
            }
        }
        follow(
            &mut state,
            slot,
            target.expect("the full-height sweep finds the tree"),
        );
        for tick in 10..height as u64 + 12 {
            state.tick = tick * 20;
            lumber::work(&mut state, slot, &mut v, &mut changes);
        }
        assert!(!v.lumber_progress.has_target);
        assert_eq!(
            changes
                .blocks
                .iter()
                .filter(|b| b.state == state.registry.states.air)
                .count(),
            height as usize
        );
        assert_eq!(path(&state, 10, base_y, 10), sapling);
        let item = mining::item_id(&state, &format!("{stem}_log")).unwrap();
        assert_eq!(count(&v, item), height);
    }
}

#[test]
fn lumberjack_ignores_decorative_persistent_leaves() {
    let (mut state, slot, mut v) = fixture(BuildingKind::LumberCamp);
    decorative_tree(&mut state, 10, 10, 5);
    let mut changes = ChangeSet::default();
    for tick in 0..40 {
        state.tick = tick * 20;
        assert_eq!(lumber::work(&mut state, slot, &mut v, &mut changes), None);
    }
    assert!(
        !v.lumber_progress.has_target,
        "decorative crown is not a tree"
    );
    assert!(changes.blocks.is_empty(), "search never breaks");
    // The sweep ran: the cursor left its start and is a valid column slot.
    assert_ne!(v.lumber_progress.cursor, 0);
    assert!(v.lumber_progress.cursor < 33 * 33);
}

#[test]
fn lumberjack_skips_natural_tree_inside_certified_building_at_search() {
    let (mut state, slot, mut v) = fixture(BuildingKind::LumberCamp);
    tree(&mut state, 10, 10, 5);
    certify_shed(&mut state, &v, 10, 10);
    let mut changes = ChangeSet::default();
    for tick in 0..40 {
        state.tick = tick * 20;
        assert_eq!(lumber::work(&mut state, slot, &mut v, &mut changes), None);
    }
    assert!(
        !v.lumber_progress.has_target,
        "shed footprint protects the tree"
    );
    assert!(changes.blocks.is_empty(), "search never breaks");
}

#[test]
fn lumberjack_stops_mid_trunk_when_building_certified_over_target() {
    let (mut state, slot, mut v) = fixture(BuildingKind::LumberCamp);
    tree(&mut state, 10, 10, 5);
    let mut changes = ChangeSet::default();
    acquire(&mut state, slot, &mut v, &mut changes);
    let mut tick = 80u64;
    for _ in 0..2 {
        state.tick = tick * 20;
        tick += 1;
        let before = changes.blocks.len();
        let target =
            lumber::work(&mut state, slot, &mut v, &mut changes).expect("routing to trunk");
        assert_eq!(changes.blocks.len(), before + 1, "one layer per attempt");
        follow(&mut state, slot, target);
    }
    assert_eq!(v.lumber_progress.layer, 2);
    // A player certifies a shed over the stump: no further breaks.
    certify_shed(&mut state, &v, 10, 10);
    let breaks = changes.blocks.len();
    for _ in 0..5 {
        state.tick = tick * 20;
        tick += 1;
        assert_eq!(lumber::work(&mut state, slot, &mut v, &mut changes), None);
    }
    assert!(!v.lumber_progress.has_target);
    assert_eq!(changes.blocks.len(), breaks, "certification stops logging");
}

#[test]
fn lumberjack_stops_mid_trunk_when_crown_turns_persistent() {
    let (mut state, slot, mut v) = fixture(BuildingKind::LumberCamp);
    tree(&mut state, 10, 10, 5);
    let mut changes = ChangeSet::default();
    acquire(&mut state, slot, &mut v, &mut changes);
    let mut tick = 80u64;
    for _ in 0..2 {
        state.tick = tick * 20;
        tick += 1;
        let before = changes.blocks.len();
        let target =
            lumber::work(&mut state, slot, &mut v, &mut changes).expect("routing to trunk");
        assert_eq!(changes.blocks.len(), before + 1, "one layer per attempt");
        follow(&mut state, slot, target);
    }
    assert_eq!(v.lumber_progress.layer, 2);
    // A player replaces the wild crown with decorative persistent leaves.
    let placed = persistent_leaves(&state);
    let top = 201 + 5 - 1;
    for (dx, dz) in [(1, 0), (-1, 0), (0, 1), (0, -1)] {
        state.world.set_block(10 + dx, top, 10 + dz, placed);
    }
    state.world.set_block(10, top + 1, 10, placed);
    let breaks = changes.blocks.len();
    for _ in 0..5 {
        state.tick = tick * 20;
        tick += 1;
        assert_eq!(lumber::work(&mut state, slot, &mut v, &mut changes), None);
    }
    assert!(!v.lumber_progress.has_target);
    assert_eq!(
        changes.blocks.len(),
        breaks,
        "decorative crown stops logging"
    );
}

#[test]
fn lumberjack_protects_its_own_certified_camp_footprint_too() {
    let (mut state, slot, mut v) = fixture(BuildingKind::LumberCamp);
    tree(&mut state, 4, 4, 5);
    let mut changes = ChangeSet::default();
    for tick in 0..40 {
        state.tick = tick * 20;
        assert_eq!(lumber::work(&mut state, slot, &mut v, &mut changes), None);
    }
    assert!(!v.lumber_progress.has_target);
    assert!(
        changes.blocks.is_empty(),
        "the worker's camp is also a certified building"
    );
}

#[test]
fn lumberjack_harvests_own_natural_zone_but_keeps_built_camp_posts_protected() {
    let (mut state, slot, mut v) = fixture(BuildingKind::LumberCamp);
    tree(&mut state, 9, 9, 4);
    tree(&mut state, 3, 3, 4);
    let settlement = v.settlement.unwrap();
    let zone = crate::settlements::buildings::certify_zone(
        &mut state,
        settlement,
        BuildingKind::LumberCamp,
        ScriptWorldBounds::new([7, 200, 7], [13, 208, 13]).unwrap(),
        [8, 201, 8],
    )
    .unwrap();
    v.job_site = Some(BlockPos { x: 8, y: 201, z: 8 });
    v.job_site_dimension = state.dimension.name().into();
    let oak = mining::item_id(&state, "oak_log").unwrap();
    let mut changes = ChangeSet::default();
    for tick in 0..300 {
        state.tick = tick * 20;
        if let Some(target) = lumber::work(&mut state, slot, &mut v, &mut changes) {
            follow(&mut state, slot, target);
        }
        if count(&v, oak) == 4 {
            break;
        }
    }
    assert_eq!(v.lumber_progress.building, zone.0);
    assert_eq!(
        count(&v, oak),
        4,
        "the designated natural grove supplies real logs"
    );
    assert_eq!(
        path(&state, 3, 201, 3),
        "oak_log",
        "built camp posts stay protected"
    );
    assert_eq!(path(&state, 3, 204, 3), "oak_log");
}

#[test]
fn natural_grove_search_starts_near_its_certified_source_in_a_large_village() {
    let (mut state, slot, mut v) = fixture(BuildingKind::LumberCamp);
    // The full-height sweep also sees the generator's own trees far below the
    // fixture's flat ground; this test is about the sweep order, so remove them.
    for x in 0..16 {
        for z in 0..16 {
            for y in 60..190 {
                state.world.set_block(x, y, z, state.registry.states.stone);
            }
        }
    }
    tree(&mut state, 10, 10, 5);
    let settlement = v.settlement.unwrap();
    let record = state.settlements.get_mut(settlement).unwrap();
    record.radius = 136;
    let camp = record
        .buildings
        .values_mut()
        .find(|b| b.kind == BuildingKind::LumberCamp)
        .unwrap();
    camp.natural_zone = true;
    camp.bounds = ScriptWorldBounds::new([9, 200, 9], [11, 206, 11]).unwrap();
    camp.work_points = vec![[9, 201, 10]];
    v.job_site = Some(BlockPos {
        x: 9,
        y: 201,
        z: 10,
    });
    let mut changes = ChangeSet::default();
    let mut route = None;
    for attempt in 0..12 {
        state.tick = attempt * 20;
        route = lumber::work(&mut state, slot, &mut v, &mut changes);
        if route.is_some() {
            break;
        }
    }
    assert_eq!(
        route,
        Some(BlockPos {
            x: 10,
            y: 201,
            z: 10
        }),
        "the known grove must not wait behind tens of thousands of unloaded radius columns"
    );
    assert!(
        changes.blocks.is_empty(),
        "finding a source does not teleport or cut remotely"
    );
}

/// At radius 136 the QA village's lumberjack picked a tree one chunk beyond
/// the simulated area, walked to its border and froze there with the target
/// held for the rest of the run. Loaded-but-inactive columns are not targets.
#[test]
fn lumberjack_never_targets_trees_in_loaded_chunks_that_do_not_simulate() {
    let (mut state, slot, mut v) = fixture(BuildingKind::LumberCamp);
    state
        .world
        .ensure_blocking(&rustc_hash::FxHashMap::from_iter([(
            crate::boundary::ChunkPos { x: -1, z: 0 },
            0,
        )]));
    // Scanned first (row x = -3) but outside every ticket's simulated area.
    tree(&mut state, -3, 8, 5);
    tree(&mut state, 10, 10, 5);
    assert!(state.world.has_chunk(-1, 0) && !state.world.is_active(-1, 0));
    assert!(state.world.is_active(0, 0));
    let mut changes = ChangeSet::default();
    let mut route = None;
    for attempt in 0..60 {
        state.tick = attempt * 20;
        route = lumber::work(&mut state, slot, &mut v, &mut changes);
        if route.is_some() {
            break;
        }
    }
    assert_eq!(
        route,
        Some(BlockPos {
            x: 10,
            y: 201,
            z: 10
        }),
        "the simulated tree, never the frozen-border one"
    );
}

#[test]
fn deferred_tree_route_eventually_releases_the_lumberjack_for_another_tree() {
    let (mut state, slot, mut villager) = fixture(BuildingKind::LumberCamp);
    tree(&mut state, 10, 10, 4);
    tree(&mut state, 12, 12, 4);
    let mut changes = ChangeSet::default();
    acquire(&mut state, slot, &mut villager, &mut changes);
    assert_eq!(villager.lumber_progress.base, [10, 201, 10]);
    state.entities.set_pos(slot, [3.5, 201.0, 3.5]);
    // A deferred navigation search is neither a path nor a definitive failure.
    // Repeated real work decisions must eventually let the sweep continue.
    villager.navigation_search_failed = false;
    let mut released = false;
    for _ in 0..=120 {
        state.tick += 20;
        lumber::work(&mut state, slot, &mut villager, &mut changes);
        if !villager.lumber_progress.has_target {
            released = true;
            break;
        }
    }
    assert!(
        released,
        "a deferred route must not monopolize all later workdays"
    );
    state.tick += 20;
    let next = lumber::work(&mut state, slot, &mut villager, &mut changes).unwrap();
    assert_eq!([next.x, next.y, next.z], [12, 201, 12]);
    follow(&mut state, slot, next);
    state.tick += 20;
    lumber::work(&mut state, slot, &mut villager, &mut changes);
    assert_eq!(
        count(&villager, mining::item_id(&state, "oak_log").unwrap()),
        1
    );
}
