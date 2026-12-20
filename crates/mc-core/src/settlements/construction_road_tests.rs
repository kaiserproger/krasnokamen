use super::tests::{
    attempt, complete, fixture, fund, open_plan, plan_until_project, request_started,
};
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

fn block_name(state: &TickState, x: i32, y: i32, z: i32) -> String {
    let block = state.world.physics_block_at(x, y, z).expect("loaded block");
    state
        .registry
        .blocks
        .by_id(mc_world::BlockStateId(block))
        .expect("known block")
        .block
        .id
        .path()
        .to_owned()
}

fn flat_stone(state: &mut TickState) {
    state
        .world
        .ensure_blocking(&rustc_hash::FxHashMap::from_iter((0..=3).flat_map(|x| {
            (0..=3).map(move |z| (crate::boundary::ChunkPos { x, z }, 0))
        })));
    let stone = state.registry.states.stone;
    let air = state.registry.states.air;
    for x in 0..=48 {
        for z in 0..=48 {
            state.world.set_block(x, 200, z, stone);
            for y in 201..=206 {
                if (x, z, y) != (1, 1, 201) {
                    state.world.set_block(x, y, z, air);
                }
            }
        }
    }
    state.world.fold_overlay();
}

fn house_at(state: &mut TickState, id: SettlementId, min: [i32; 3], max: [i32; 3]) {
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
            bounds: ScriptWorldBounds::new(min, max).unwrap(),
            work_points: Vec::new(),
            revision: 1,
            natural_zone: false,
        },
    );
}

#[test]
fn served_streets_light_road_plaza_and_entrance_cells_through_the_night() {
    let (mut state, id, builder) = fixture();
    flat_stone(&mut state);
    open_plan(&mut state);
    // One house faces the avenue; the other two front the south and east ring
    // roads, whose outer verge is the wall line. The last fronts the east
    // street at the ring crossing, so that intersection is served too.
    house_at(&mut state, id, [11, 200, 20], [15, 204, 24]);
    house_at(&mut state, id, [20, 200, 29], [24, 204, 33]);
    house_at(&mut state, id, [29, 200, 20], [33, 204, 24]);
    house_at(&mut state, id, [42, 200, 11], [44, 204, 15]);
    stock(&mut state, "minecraft:oak_fence", 2, 64);
    stock(&mut state, "minecraft:torch", 3, 32);
    let mut lamps = Vec::new();
    for _ in 0..64 {
        let Some(site) = street(&state, id) else {
            break;
        };
        if site.project.blueprint == layout::LAMP {
            lamps.push(site.project.origin);
        } else {
            assert_eq!(
                site.project.blueprint,
                layout::ROAD,
                "flat streets need no grade"
            );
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
    assert!(street(&state, id).is_none(), "all owed street work is done");
    assert!(
        lamps.contains(&[6, 201, 6]),
        "the plaza's opposite corner post is owed: {lamps:?}"
    );
    assert!(
        lamps.contains(&[19, 201, 34]),
        "the south ring stretch's post moved to the inner verge: {lamps:?}"
    );
    assert!(
        lamps.contains(&[34, 201, 19]),
        "the east ring stretch's post moved to the inner verge: {lamps:?}"
    );

    state.world.fold_overlay();
    state.day_time = 18_000;
    let record = state.settlements.get(id).unwrap();
    let anchor = record.anchor;
    let network = layout::Network::walk(&state, record);
    let served = network.served();
    let light = |x, y, z| state.world.light_at(x, y, z).expect("loaded light").1;
    for tile in &served {
        for x in tile.min[0]..=tile.max[0] {
            for z in tile.min[1]..=tile.max[1] {
                if layout::cell(anchor, x, z) != layout::Cell::Road {
                    continue;
                }
                assert!(light(x, 201, z) > 0, "dark served road at {x} 201 {z}");
            }
        }
    }
    let air = state.registry.states.air;
    let plaza = layout::PLAZA;
    for x in anchor[0] - plaza..=anchor[0] + plaza {
        for z in anchor[2] - plaza..=anchor[2] + plaza {
            if layout::cell(anchor, x, z) == layout::Cell::Plaza
                && state.world.block_at(x, 201, z) == Some(air)
            {
                assert!(light(x, 201, z) > 0, "dark plaza cell at {x} 201 {z}");
            }
        }
    }
    let entrances: Vec<[i32; 3]> = (20..=24)
        .map(|z| [10, 201, z])
        .chain((20..=24).map(|x| [x, 201, 34]))
        .chain((20..=24).map(|z| [34, 201, z]))
        .chain((42..=44).map(|x| [x, 201, 10]))
        .collect();
    for [x, y, z] in entrances {
        assert_eq!(
            state.world.block_at(x, y, z),
            Some(air),
            "free landing {x} {z}"
        );
        assert!(light(x, y, z) > 0, "dark entrance landing at {x} {y} {z}");
    }
}

#[test]
fn a_removed_lamp_is_repaired_on_its_handle_with_the_saved_species() {
    let (mut state, id, builder) = fixture();
    flat_stone(&mut state);
    open_plan(&mut state);
    house_at(&mut state, id, [11, 200, 20], [15, 204, 24]);
    stock(&mut state, "minecraft:birch_fence", 2, 16);
    stock(&mut state, "minecraft:torch", 3, 8);
    let mut handle = None;
    let mut origins = Vec::new();
    for _ in 0..8 {
        let Some(site) = street(&state, id) else {
            break;
        };
        assert_eq!(site.project.blueprint, layout::LAMP);
        origins.push(site.project.origin);
        assert!(begin_cells(
            &mut state,
            site.project,
            site.bounds,
            site.cells
        ));
        if handle.is_none() {
            handle = Some(
                state.settlements.get(id).unwrap().projects[0]
                    .structure
                    .clone(),
            );
        }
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
    let handle = handle.expect("the avenue owes lights");
    assert_eq!(origins.first(), Some(&[10, 201, 10]));
    assert!(origins.contains(&[6, 201, 6]), "{origins:?}");
    assert!(origins.contains(&[10, 201, 19]), "{origins:?}");
    assert!(street(&state, id).is_none(), "all owed lamps stand");
    assert_eq!(block_name(&state, 10, 201, 10), "birch_fence");
    assert_eq!(block_name(&state, 10, 202, 10), "birch_fence");
    assert_eq!(block_name(&state, 10, 203, 10), "torch");
    let paid = executor::status(&state, id, &handle).unwrap();

    let air = state.registry.states.air;
    for y in 201..=203 {
        state.world.set_block(10, y, 10, air);
    }
    state.world.fold_overlay();
    let item = |name: &str| {
        state
            .registry
            .items
            .id_of(&mc_data::Identifier::parse(name).unwrap())
            .unwrap()
    };
    let oak = item("minecraft:oak_fence");
    let birch = item("minecraft:birch_fence");
    let torch = item("minecraft:torch");
    {
        let slots = &mut state.block_entities.get_mut(&(1, 201, 1)).unwrap().slots;
        slots.fill(mc_data::ItemStack::EMPTY);
        slots[0] = mc_data::ItemStack::new(oak, 4);
        slots[1] = mc_data::ItemStack::new(birch, 4);
        slots[2] = mc_data::ItemStack::new(torch, 2);
    }
    let site = street(&state, id).expect("the missing paid lamp is offered for repair");
    assert_eq!(site.project.blueprint, layout::LAMP);
    assert_eq!(
        site.project.structure, handle,
        "repair keeps the original handle"
    );
    assert_eq!(site.project.origin, [10, 201, 10]);
    let bill = cell_bill(&state, &site.cells).unwrap();
    assert_eq!(bill.len(), 2, "{bill:?}");
    assert!(
        bill.contains(&(birch, 2)) && bill.contains(&(torch, 1)),
        "{bill:?}"
    );
    assert!(!bill.iter().any(|(item, _)| *item == oak), "{bill:?}");

    state
        .entities
        .row_mut(builder)
        .villager
        .as_mut()
        .unwrap()
        .data
        .profession = Profession::Builder;
    state.entities.set_pos(builder, [1.5, 201.0, 2.5]);
    plan_until_project(&mut state, id);
    assert_eq!(state.settlements.get(id).unwrap().projects.len(), 1);
    assert_eq!(
        state.settlements.get(id).unwrap().projects[0].structure,
        handle
    );
    for _ in 0..64 {
        plan(&mut state, id);
    }
    assert_eq!(
        state.settlements.get(id).unwrap().projects.len(),
        1,
        "an active repair is not duplicated"
    );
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
    assert_eq!(block_name(&state, 10, 201, 10), "birch_fence");
    assert_eq!(block_name(&state, 10, 202, 10), "birch_fence");
    assert_eq!(block_name(&state, 10, 203, 10), "torch");
    let stocks = |state: &TickState| {
        let slots = &state.block_entities[&(1, 201, 1)].slots;
        let count = |item| {
            slots
                .iter()
                .filter(|s| s.item_id == item)
                .map(|s| s.count)
                .sum::<i32>()
        };
        (count(oak), count(birch), count(torch))
    };
    assert_eq!(stocks(&state), (4, 2, 1), "saved species charged once");
    let done = executor::status(&state, id, &handle).unwrap();
    assert_eq!(done.state, mc_script::ScriptStructureState::Committed);
    assert!(done.watermark > paid.watermark);
    crate::plugin_structures::validate(&state).unwrap();
    assert!(street(&state, id).is_none(), "repaired lamp stays standing");

    // Losing only the torch repairs only the torch on the same handle; the
    // saved fences remain untouched and unpaid.
    state.world.set_block(10, 203, 10, air);
    state.world.fold_overlay();
    let site = street(&state, id).expect("a missing torch is owed a repair");
    assert_eq!(site.project.structure, handle);
    assert_eq!(cell_bill(&state, &site.cells).unwrap(), vec![(torch, 1)]);
    state
        .entities
        .row_mut(builder)
        .villager
        .as_mut()
        .unwrap()
        .data
        .profession = Profession::Builder;
    state.entities.set_pos(builder, [1.5, 201.0, 2.5]);
    plan_until_project(&mut state, id);
    complete(&mut state, id, builder);
    assert_eq!(block_name(&state, 10, 201, 10), "birch_fence");
    assert_eq!(block_name(&state, 10, 202, 10), "birch_fence");
    assert_eq!(block_name(&state, 10, 203, 10), "torch");
    assert_eq!(stocks(&state), (4, 2, 0), "only the torch is charged");
    crate::plugin_structures::validate(&state).unwrap();
    assert!(street(&state, id).is_none());
}
