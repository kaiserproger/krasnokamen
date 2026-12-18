use super::tests::{attempt, complete, fixture, fund, open_plan, request_started};
use super::*;
use crate::settlements::allocator::tests::block;
use crate::settlements::buildings::{Building, BuildingId, BuildingKind};
use crate::villager::building;

fn street(state: &TickState, id: SettlementId) -> Option<FundedSite> {
    street_site(
        state,
        state.settlements.get(id).unwrap(),
        &executor::source_images(state, id),
    )
}

fn stock(state: &mut TickState, name: &str, slot: usize, count: i32) -> u32 {
    let item = state
        .registry
        .items
        .id_of(&mc_data::Identifier::parse(name).unwrap())
        .unwrap();
    state.block_entities.get_mut(&(1, 201, 1)).unwrap().slots[slot] =
        mc_data::ItemStack::new(item, count);
    item
}

fn ledge(state: &mut TickState, id: SettlementId) {
    open_plan(state);
    let town = state.settlements.get_mut(id).unwrap();
    town.building_sequence += 1;
    let house = BuildingId((id.0 << 32) | town.building_sequence);
    town.buildings.insert(
        house,
        Building {
            id: house,
            settlement: id,
            kind: BuildingKind::House,
            level: 1,
            bounds: ScriptWorldBounds::new([11, 202, 25], [15, 206, 30]).unwrap(),
            work_points: Vec::new(),
            revision: 1,
            natural_zone: false,
        },
    );
    for x in 6..=10 {
        for z in 17..32 {
            for y in 201..=202 {
                state.world.set_block(x, y, z, state.registry.states.stone);
            }
        }
    }
    state.world.fold_overlay();
}

#[test]
fn street_supports_and_stairs_are_held_hauled_and_debited_once() {
    let (mut state, id, builder) = fixture();
    ledge(&mut state, id);
    assert!(street(&state, id).is_none(), "no free cliff crossing");
    let stairs = stock(&mut state, "minecraft:cobblestone_stairs", 0, 6);
    assert!(
        street(&state, id).is_none(),
        "stairs alone do not pay for their foundations"
    );
    let cobble = stock(&mut state, "minecraft:cobblestone", 1, 3);
    let site = street(&state, id).expect("fully funded flight");
    assert_eq!(site.project.blueprint, layout::ROAD);
    let bill = cell_bill(&state, &site.cells).unwrap();
    assert_eq!(bill.len(), 2);
    assert!(bill.contains(&(stairs, 6)) && bill.contains(&(cobble, 3)));
    assert!(begin_cells(
        &mut state,
        site.project,
        site.bounds,
        site.cells
    ));
    assert!(
        street(&state, id).is_none(),
        "no second job over an active grade"
    );
    attempt(&mut state, id, builder); // fetch, not a placement
    let project = state.settlements.get(id).unwrap().projects[0].clone();
    let first = executor::next_cell(&state, id, &project.structure)
        .unwrap()
        .unwrap();
    assert_eq!(
        state.world.block_at(first[0], first[1], first[2]),
        Some(state.registry.states.air)
    );
    state.entities.set_pos(
        builder,
        [f64::from(first[0]) + 0.5, 201.0, f64::from(first[2]) + 0.5],
    );
    assert!(
        !building::ready_for_admission(&state, builder, &project, first),
        "a paid tread cannot be placed through the builder"
    );
    state.entities.set_pos(builder, [8.5, 201.0, 13.5]);
    assert!(building::ready_for_admission(
        &state, builder, &project, first
    ));
    attempt(&mut state, id, builder);
    let partial = executor::status(&state, id, &project.structure).unwrap();
    assert_eq!(partial.completed_work_units, 1);
    assert!(!partial.consumed.is_empty());
    crate::plugin_structures::validate(&state).unwrap();

    // Rehydrate the persisted project, ledger and carry in a fresh terrain
    // fixture, just as the construction fencing tests do. Only the writes
    // that actually reached the world before the checkpoint are replayed.
    let rows = crate::settlements::persistence::checkpoint_rows(&state, state.tick).unwrap();
    let next = executor::next_cell(&state, id, &project.structure).unwrap();
    let (mut restored, restored_id, slot) = fixture();
    assert_eq!(restored_id, id);
    ledge(&mut restored, id);
    restored.tick = state.tick;
    restored.settlements = crate::settlements::Registry::default();
    crate::settlements::persistence::hydrate_dimension(
        &mut restored,
        &rows,
        &crate::journal::Replay::default(),
        id.0,
    )
    .unwrap();
    for (key, value) in state.plugins.domain_entries("@native-structures") {
        restored
            .plugins
            .set_domain("@native-structures", key, value.clone());
    }
    restored.entities.row_mut(slot).villager = state.entities.row(builder).villager.clone();
    restored.entities.set_pos(slot, state.entities.pos(builder));
    crate::settlements::rebuild_counts(&mut restored);
    restored.block_entities.get_mut(&(1, 201, 1)).unwrap().slots =
        state.block_entities[&(1, 201, 1)].slots.clone();
    for (position, block) in &state.plugin_block_writes {
        restored
            .world
            .set_block(position.x, position.y, position.z, *block);
    }
    restored.world.fold_overlay();
    let mut state = restored;
    crate::plugin_structures::validate(&state).unwrap();
    assert_eq!(
        executor::status(&state, id, &project.structure).unwrap(),
        partial
    );
    assert_eq!(
        executor::next_cell(&state, id, &project.structure).unwrap(),
        next
    );
    assert!(street(&state, id).is_none());
    complete(&mut state, id, slot);
    crate::plugin_structures::validate(&state).unwrap();
    let done = executor::status(&state, id, &project.structure).unwrap();
    assert_eq!(done.state, mc_script::ScriptStructureState::Committed);
    assert!(done.remaining.is_empty());
    assert!(
        state.block_entities[&(1, 201, 1)]
            .slots
            .iter()
            .all(|s| s.is_empty())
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
            .flatten()
            .all(|s| s.item_id != stairs && s.item_id != cobble)
    );
    let town = state.settlements.get(id).unwrap();
    let house = town.buildings.values().next().unwrap();
    assert!(
        layout::Network::walk(&state, town)
            .access_column(house)
            .is_some()
    );
    assert!(street(&state, id).is_none(), "no repeated material demand");
}

#[test]
fn paid_lamps_light_the_walkable_road_at_night() {
    let (mut state, id, builder) = fixture();
    ledge(&mut state, id);
    stock(&mut state, "minecraft:cobblestone_stairs", 0, 6);
    stock(&mut state, "minecraft:cobblestone", 1, 3);
    let fence = stock(&mut state, "minecraft:oak_fence", 2, 32);
    let torch = stock(&mut state, "minecraft:torch", 3, 16);
    let mut lamps = 0;
    for _ in 0..32 {
        let Some(site) = street(&state, id) else {
            break;
        };
        if site.project.blueprint == layout::LAMP {
            lamps += 1;
        }
        assert!(begin_cells(
            &mut state,
            site.project,
            site.bounds,
            site.cells
        ));
        state
            .entities
            .row_mut(builder)
            .villager
            .as_mut()
            .unwrap()
            .data
            .profession = Profession::Builder;
        state.entities.set_pos(builder, [1.5, 201.0, 2.5]);
        complete(&mut state, id, builder);
    }
    assert!(lamps > 0, "street planner must build paid lamps");
    let slots = &state.block_entities[&(1, 201, 1)].slots;
    assert!(
        slots
            .iter()
            .filter(|s| s.item_id == fence)
            .map(|s| s.count)
            .sum::<i32>()
            < 32
    );
    assert!(
        slots
            .iter()
            .filter(|s| s.item_id == torch)
            .map(|s| s.count)
            .sum::<i32>()
            < 16
    );
    state.world.fold_overlay();
    state.day_time = 18_000;
    let town = state.settlements.get(id).unwrap();
    let house = town.buildings.values().next().unwrap();
    assert!(
        layout::Network::walk(&state, town)
            .access_column(house)
            .is_some(),
        "road remains passable"
    );
    let avenue = (8..=25).flat_map(|z| (7..=9).map(move |x| (x, z)));
    let crossing = (7..=9).flat_map(|z| (4..=12).map(move |x| (x, z)));
    for (x, z) in avenue.chain(crossing) {
        let y = (200..=203)
            .rev()
            .find(|&y| state.world.block_at(x, y, z) != Some(state.registry.states.air))
            .unwrap()
            + 1;
        let light = state.world.light_at(x, y, z).unwrap().1;
        assert!(light > 0, "dark road at {x} {y} {z}, lamps={lamps}");
    }
}

#[test]
fn road_cannot_use_cobblestone_promised_to_active_storage() {
    let (mut state, id, _) = fixture();
    ledge(&mut state, id);
    fund(&mut state, "storage", 1);
    request_started(&mut state, id, "storage");
    stock(&mut state, "minecraft:cobblestone_stairs", 25, 6);
    let images = executor::source_images(&state, id);
    let record = state.settlements.get(id).unwrap();
    let work = layout::Network::walk(&state, record)
        .graded_work(false, |_| true)
        .expect("an independent physical flight");
    let bill = cell_bill(&state, &work.cells).unwrap();
    assert!(crate::settlements::construction_crafting::can_fund(
        &state, &bill, &images
    ));
    assert!(!jointly_fundable(&state, id, &bill));
    assert!(
        street(&state, id).is_none(),
        "active stock is not available to the street"
    );
    stock(&mut state, "minecraft:cobblestone", 26, 3);
    let admitted = street(&state, id).expect("extra stock covers both projects");
    assert_eq!(admitted.project.blueprint, layout::ROAD);
    assert_eq!(cell_bill(&state, &admitted.cells).unwrap(), bill);
}

#[test]
fn a_late_container_blocks_the_road_before_any_debit() {
    let (mut state, id, builder) = fixture();
    ledge(&mut state, id);
    stock(&mut state, "minecraft:cobblestone_stairs", 0, 6);
    stock(&mut state, "minecraft:cobblestone", 1, 3);
    let site = street(&state, id).unwrap();
    assert!(begin_cells(
        &mut state,
        site.project,
        site.bounds,
        site.cells
    ));
    attempt(&mut state, id, builder);
    let project = state.settlements.get(id).unwrap().projects[0].clone();
    let [x, y, z] = executor::next_cell(&state, id, &project.structure)
        .unwrap()
        .unwrap();
    let chest = block(&state, "minecraft:chest", &[]);
    state.world.set_block(x, y, z, chest);
    state.block_entities.insert(
        (x, y, z),
        crate::tick::BlockEntityState {
            slots: vec![mc_data::ItemStack::EMPTY; 27],
            furnace: None,
        },
    );
    state.world.fold_overlay();
    state.entities.set_pos(builder, [8.5, 201.0, 13.5]);
    let carry = state
        .entities
        .row(builder)
        .villager
        .as_ref()
        .unwrap()
        .carry_slots();
    attempt(&mut state, id, builder);
    assert_eq!(state.world.block_at(x, y, z), Some(chest));
    assert_eq!(
        state
            .entities
            .row(builder)
            .villager
            .as_ref()
            .unwrap()
            .carry_slots(),
        carry
    );
    assert!(
        executor::status(&state, id, &project.structure)
            .unwrap()
            .consumed
            .is_empty()
    );
    assert_eq!(
        executor::next_cell(&state, id, &project.structure).unwrap(),
        Some([x, y, z])
    );
}

#[test]
fn inset_house_door_reaches_the_avenue_only_across_a_clear_threshold() {
    let (mut state, id, builder) = fixture();
    open_plan(&mut state);
    fund(&mut state, "house", 1);
    request_started(&mut state, id, "house");
    complete(&mut state, id, builder);
    let town = state.settlements.get(id).unwrap();
    let house = town
        .buildings
        .values()
        .find(|b| b.kind == BuildingKind::House)
        .unwrap();
    let (blueprint, origin, rotation) = placement(&state, id, house).unwrap();
    let [x, z] = layout::door_outside(blueprint, origin, rotation).unwrap();
    let floor = origin[1];
    assert_eq!(layout::cell(town.anchor, x, z), layout::Cell::Lot);
    assert!(
        x < house.bounds.min[0],
        "the landing is outside the certified hull"
    );
    let building = house.id;
    let access = |state: &TickState| {
        let town = state.settlements.get(id).unwrap();
        layout::Network::walk(state, town).access_column(&town.buildings[&building])
    };
    let avenue = [x - 2, floor, z];
    assert_eq!(access(&state), Some(avenue));
    let air = state.registry.states.air;
    let support = state.world.block_at(x, floor, z).unwrap();
    state
        .world
        .set_block(x, floor + 2, z, state.registry.states.stone);
    assert_eq!(access(&state), None, "a low obstruction blocks the porch");
    state.world.set_block(x, floor + 2, z, air);
    state.world.set_block(x, floor, z, air);
    assert_eq!(access(&state), None, "no step over a missing floor");
    state.world.set_block(x, floor, z, support);
    assert_eq!(access(&state), Some(avenue));
}

#[test]
fn a_reached_road_is_not_a_blocked_storage_door_and_the_landing_is_repaired() {
    let (mut state, id, slot) = fixture();
    open_plan(&mut state);
    fund(&mut state, "storage", 1);
    request_started(&mut state, id, "storage");
    complete(&mut state, id, slot);
    let town = state.settlements.get(id).unwrap();
    let storage = town
        .buildings
        .values()
        .find(|b| b.kind == BuildingKind::Storage)
        .unwrap()
        .clone();
    let (blueprint, origin, rotation) = placement(&state, id, &storage).unwrap();
    let [x, z] = layout::door_outside(blueprint, origin, rotation).unwrap();
    let access = |state: &TickState| {
        layout::Network::walk(state, state.settlements.get(id).unwrap()).access_column(&storage)
    };
    let front = access(&state).expect("street through the finished door");
    let floor = origin[1];
    for y in floor - 1..=floor {
        state.world.set_block(x, y, z, state.registry.states.air);
    }
    state
        .world
        .set_block(x, floor - 2, z, state.registry.states.stone);
    state.world.fold_overlay();
    assert!(
        access(&state).is_none(),
        "the return jump out of the pit is impossible"
    );
    let town = state.settlements.get(id).unwrap();
    let work = layout::Network::walk(&state, town)
        .graded_work(false, |_| true)
        .unwrap();
    assert_eq!(work.cells.len(), 2);
    for (i, support) in work.cells.iter().enumerate() {
        assert_eq!(support.at, [x, floor - 1 + i as i32, z]);
        assert_eq!(support.resource.as_deref(), Some("minecraft:cobblestone"));
        state.world.set_block(x, support.at[1], z, support.state);
    }
    state.world.fold_overlay();
    assert_eq!(access(&state), Some(front));
    let wall = block(&state, "minecraft:bricks", &[]);
    state.world.set_block(x, floor + 2, z, wall);
    state.world.fold_overlay();
    assert!(
        access(&state).is_none(),
        "a low obstruction blocks the actual doorway"
    );
    let town = state.settlements.get(id).unwrap();
    assert!(
        layout::Network::walk(&state, town)
            .graded_work(false, |_| true)
            .is_none()
    );
    assert_eq!(state.world.block_at(x, floor + 2, z), Some(wall));
}
