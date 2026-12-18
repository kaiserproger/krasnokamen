use super::tests::{
    attempt, complete, fixture, fund, open_plan, plan_until_project, start, upgrade_started,
};
use super::*;
use crate::entities::EntitySlot;

#[test]
fn broken_placed_house_cell_is_rebuilt_before_completion_even_after_restart() {
    for restart in [false, true] {
        let (mut state, id, slot) = fixture();
        start(&mut state, id, "house", 1, None);
        fund(&mut state, "house", 1);
        let project = state.settlements.get(id).unwrap().projects[0].clone();
        let (cell, expected) = first_cell(&state, "house", "oak_log");
        for _ in 0..4096 {
            if state.world.block_at(cell[0], cell[1], cell[2]) == Some(expected) {
                break;
            }
            attempt(&mut state, id, slot);
        }
        assert_eq!(
            state.world.block_at(cell[0], cell[1], cell[2]),
            Some(expected)
        );
        assert!(!state.settlements.get(id).unwrap().projects.is_empty());
        let log = state
            .registry
            .items
            .id_of(&mc_data::Identifier::parse("minecraft:oak_log").unwrap())
            .unwrap();
        let slots = &mut state.block_entities.get_mut(&(1, 201, 1)).unwrap().slots;
        let spare = slots.iter_mut().find(|stack| stack.is_empty()).unwrap();
        *spare = mc_data::ItemStack::new(log, 1);
        state
            .world
            .set_block(cell[0], cell[1], cell[2], state.registry.states.air);
        for _ in 0..4096 {
            let snapshot = executor::status(&state, id, &project.structure).unwrap();
            if snapshot
                .stages
                .get(snapshot.current_stage_index as usize)
                .is_some_and(|stage| stage.stage == "repair")
            {
                break;
            }
            attempt(&mut state, id, slot);
        }
        let snapshot = executor::status(&state, id, &project.structure).unwrap();
        assert_eq!(
            snapshot
                .stages
                .get(snapshot.current_stage_index as usize)
                .map(|stage| stage.stage.as_str()),
            Some("repair"),
            "the broken cell must be re-queued before the project completes"
        );
        assert_eq!(
            executor::next_cell(&state, id, &project.structure).unwrap(),
            Some(cell)
        );
        crate::plugin_structures::validate(&state).unwrap();
        // With no replacement log, the existing shortage path reports the
        // repair and does not place for free.
        let saved_stock = state.block_entities[&(1, 201, 1)].slots.clone();
        let saved_carry = state
            .entities
            .row(slot)
            .villager
            .as_ref()
            .unwrap()
            .inventory
            .clone();
        for stack in &mut state.block_entities.get_mut(&(1, 201, 1)).unwrap().slots {
            if stack.item_id == log {
                *stack = mc_data::ItemStack::EMPTY;
            }
        }
        for stack in &mut state
            .entities
            .row_mut(slot)
            .villager
            .as_mut()
            .unwrap()
            .inventory
        {
            if stack.as_ref().is_some_and(|item| item.item_id == log) {
                *stack = None;
            }
        }
        assert_eq!(
            executor::missing(&state, id, &project.structure)
                .unwrap()
                .get("minecraft:oak_log"),
            Some(&1)
        );
        attempt(&mut state, id, slot);
        assert_eq!(
            state.world.block_at(cell[0], cell[1], cell[2]),
            Some(state.registry.states.air)
        );
        assert!(!state.settlements.get(id).unwrap().projects.is_empty());
        state.block_entities.get_mut(&(1, 201, 1)).unwrap().slots = saved_stock;
        state
            .entities
            .row_mut(slot)
            .villager
            .as_mut()
            .unwrap()
            .inventory = saved_carry;

        if restart {
            let rows = super::super::persistence::checkpoint_rows(&state, state.tick).unwrap();
            let ledger: Vec<(String, serde_json::Value)> = state
                .plugins
                .domain_entries("@native-structures")
                .map(|(key, value)| (key.to_owned(), value.clone()))
                .collect();
            let carry = state.entities.row(slot).villager.clone();
            let (mut restored, restored_id, restored_slot) = fixture();
            assert_eq!(restored_id, id);
            restored.settlements = super::super::Registry::default();
            super::super::persistence::hydrate_dimension(
                &mut restored,
                &rows,
                &crate::journal::Replay::default(),
                id.0,
            )
            .unwrap();
            for (key, value) in ledger {
                restored
                    .plugins
                    .set_domain("@native-structures", &key, value);
            }
            restored.entities.row_mut(restored_slot).villager = carry;
            crate::settlements::rebuild_counts(&mut restored);
            restored.block_entities.get_mut(&(1, 201, 1)).unwrap().slots =
                state.block_entities[&(1, 201, 1)].slots.clone();
            for (position, block) in &state.plugin_block_writes {
                restored
                    .world
                    .set_block(position.x, position.y, position.z, *block);
            }
            restored
                .world
                .set_block(cell[0], cell[1], cell[2], restored.registry.states.air);
            state = restored;
        }
        let stock = |state: &TickState| -> i32 {
            state.block_entities[&(1, 201, 1)]
                .slots
                .iter()
                .chain(
                    state
                        .entities
                        .row(slot)
                        .villager
                        .as_ref()
                        .unwrap()
                        .inventory
                        .iter()
                        .flatten(),
                )
                .filter(|stack| stack.item_id == log)
                .map(|stack| stack.count)
                .sum()
        };
        let before = stock(&state);
        assert!(before >= 1);
        for _ in 0..4096 {
            if state.world.block_at(cell[0], cell[1], cell[2]) == Some(expected) {
                break;
            }
            attempt(&mut state, id, slot);
        }
        assert_eq!(stock(&state), before - 1, "repair must debit one real log");
        complete(&mut state, id, slot);
        assert_eq!(
            state.world.block_at(cell[0], cell[1], cell[2]),
            Some(expected),
            "restart={restart}"
        );
        assert!(state.settlements.get(id).unwrap().projects.is_empty());
    }
}

fn first_cell(state: &TickState, blueprint: &str, path: &str) -> ([i32; 3], u32) {
    let level = blueprints::get(&state.registry, blueprint)
        .unwrap()
        .level(1)
        .unwrap()
        .rotated(Rotation::from_quarter_turns(0));
    let (offset, block) = level
        .blocks
        .iter()
        .find(|(_, block)| state.registry.blocks.by_id(*block).unwrap().block.id.path() == path)
        .unwrap();
    (level.world([3, 200, 3], *offset), block.0)
}

#[test]
fn farmland_drying_and_wheat_growth_during_native_work_do_not_pause_construction() {
    let (mut state, id, slot) = fixture();
    start(&mut state, id, "farm", 1, None);
    fund(&mut state, "farm", 1);
    let project = state.settlements.get(id).unwrap().projects[0].clone();
    let (soil, soil_state) = first_cell(&state, "farm", "farmland");
    let (crop, crop_state) = first_cell(&state, "farm", "wheat");
    for _ in 0..4096 {
        if state.world.block_at(soil[0], soil[1], soil[2]) == Some(soil_state)
            && state.world.block_at(crop[0], crop[1], crop[2]) == Some(crop_state)
        {
            break;
        }
        attempt(&mut state, id, slot);
    }
    assert!(
        !state.settlements.get(id).unwrap().projects.is_empty(),
        "evolution occurs mid-build"
    );
    assert_eq!(
        state.world.block_at(crop[0], crop[1], crop[2]),
        Some(crop_state)
    );
    let dry = mc_plants::properties::with_prop(&state.registry.blocks, soil_state, "moisture", "0")
        .unwrap();
    let grown =
        mc_plants::properties::with_prop(&state.registry.blocks, crop_state, "age", "1").unwrap();
    state.world.set_block(soil[0], soil[1], soil[2], dry);
    state.world.set_block(crop[0], crop[1], crop[2], grown);
    let before = executor::status(&state, id, &project.structure).unwrap();
    attempt(&mut state, id, slot);
    attempt(&mut state, id, slot);
    let after = executor::status(&state, id, &project.structure).unwrap();
    assert_ne!(after.state, ScriptStructureState::Paused);
    assert!(
        after.revision > before.revision,
        "canonical work advances after state evolution"
    );
    complete(&mut state, id, slot);
    crate::plugin_structures::validate(&state).unwrap();
}

/// A player, unlike a Farmer, can harvest without replanting. Break paid
/// wheat while the builder still owns the project, with no spare seed bill.
#[test]
fn a_survival_wheat_harvest_leaves_the_builder_free_for_a_house() {
    use crate::boundary::{BlockPos, PlayerInput};
    use mc_domain::{ConnectionId, DigAction};

    let (mut state, player) = crate::farming_tests::setup();
    open_plan(&mut state);
    let (mut state, id, builder) = super::tests::fixture_in(state);
    start(&mut state, id, "farm", 1, None);
    fund(&mut state, "farm", 1);
    let farm = state.settlements.get(id).unwrap().projects[0]
        .structure
        .clone();
    let ([x, y, z], planted) = first_cell(&state, "farm", "wheat");
    for _ in 0..4096 {
        if state.world.block_at(x, y, z) == Some(planted) {
            break;
        }
        attempt(&mut state, id, builder);
    }
    // Publish the builder's queued writes on their own tick: the same
    // cell cannot also be broken by a player in that commit.
    crate::tick::run_tick(
        &mut state,
        &[PlayerInput::ConfirmTeleport {
            connection: ConnectionId(1),
            teleport_id: 1,
        }],
    );
    assert_eq!(state.world.block_at(x, y, z), Some(planted));
    assert!(executor::next_cell(&state, id, &farm).unwrap().is_some());
    let mature =
        mc_plants::properties::with_prop(&state.registry.blocks, planted, "age", "7").unwrap();
    state.world.set_block(x, y, z, mature);
    state.world.fold_overlay();
    // The central path between the two rows, in reach of the wheat.
    let slot = state.entities.slot_of(player).unwrap();
    state
        .entities
        .set_pos(slot, [6.5, f64::from(y), f64::from(z) + 0.5]);
    crate::tick::run_tick(
        &mut state,
        &[PlayerInput::Dig {
            connection: ConnectionId(1),
            position: BlockPos { x, y, z },
            action: DigAction::Start,
            face: 1,
            sequence: 1,
        }],
    );
    let air = state.registry.states.air;
    assert_eq!(state.world.block_at(x, y, z), Some(air));
    let wheat = item_id(&state, "minecraft:wheat");
    assert!(state.entities.slots().any(|slot| {
        state
            .entities
            .row(slot)
            .item
            .as_ref()
            .is_some_and(|stack| stack.item_id == wheat && stack.count == 1)
    }));
    let support = state.world.block_at(x, y - 1, z).unwrap();
    assert!(state.registry.farming.is_farmland(support));

    let seeds = item_id(&state, "minecraft:wheat_seeds");
    for _ in 0..4096 {
        if state.settlements.get(id).unwrap().projects.is_empty()
            || (stock(&state, builder, seeds) == 0
                && executor::next_material(&state, id, &farm)
                    .unwrap()
                    .is_some_and(|(item, _)| item == seeds))
        {
            break;
        }
        attempt(&mut state, id, builder);
    }
    let status = executor::status(&state, id, &farm).unwrap();
    assert!(
        status.stages.iter().all(|stage| stage.stage != "repair"),
        "harvesting must not create a new construction bill: {:?}",
        status.remaining
    );
    assert_eq!(status.state, ScriptStructureState::Committed);
    assert!(state.settlements.get(id).unwrap().projects.is_empty());
    assert_eq!(stock(&state, builder, seeds), 0);
    assert_eq!(state.world.block_at(x, y, z), Some(air));
    assert_eq!(state.world.block_at(x, y - 1, z), Some(support));
    fund(&mut state, "house", 1);
    super::tests::request_started(&mut state, id, "house");
    let projects = &state.settlements.get(id).unwrap().projects;
    assert_eq!(projects.len(), 1);
    assert_eq!(projects[0].blueprint, "house");
    crate::plugin_structures::validate(&state).unwrap();
}

/// A certified Farmer instead replants in one write. Neither construction
/// scan may take its yield or turn the existing certificate back into a job.
#[test]
fn a_certified_farmers_harvest_keeps_the_crop_and_the_completed_farm() {
    use crate::boundary::{BlockPos, ChangeSet};
    use crate::settlements::allocator;

    let (mut state, id, builder) = fixture();
    start(&mut state, id, "farm", 1, None);
    fund(&mut state, "farm", 1);
    let farm = state.settlements.get(id).unwrap().projects[0]
        .structure
        .clone();
    complete(&mut state, id, builder);
    let ([x, y, z], planted) = first_cell(&state, "farm", "wheat");
    assert_eq!(state.world.block_at(x, y, z), Some(planted));
    let mature = allocator::tests::block(&state, "minecraft:wheat", &[("age", "7")]);
    let young = allocator::tests::block(&state, "minecraft:wheat", &[("age", "0")]);
    state.world.set_block(x, y, z, mature);
    state.world.fold_overlay();
    let farmer = allocator::tests::villager(&mut state, [6.5, f64::from(y), f64::from(z) + 0.5]);
    let entity = state.entities.body(farmer).id;
    crate::settlements::bind(&mut state, id, entity).unwrap();
    let buildings = &state.settlements.get(id).unwrap().buildings;
    let [jx, jy, jz] = buildings.values().next().unwrap().work_points[0];
    let v = state.entities.row_mut(farmer).villager.as_mut().unwrap();
    v.job_site = Some(BlockPos {
        x: jx,
        y: jy,
        z: jz,
    });
    v.data.profession = Profession::Farmer;
    let crop = BlockPos { x, y, z };
    let mut replanted = false;
    for _ in 0..600 {
        let mut changes = ChangeSet::default();
        state.tick_budget.reset(state.tick);
        allocator::tick(&mut state, &mut changes);
        crate::villager::brain::tick(&mut state, &mut changes);
        state.tick += 1;
        for change in changes.blocks.iter().filter(|b| b.position == crop) {
            assert!(
                !replanted,
                "expected one atomic write to the harvested crop"
            );
            assert_eq!(change.state, young);
            replanted = true;
        }
        if replanted {
            break;
        }
    }
    assert!(replanted, "certified farmer left the ripe wheat standing");
    assert!(!executor::recover(&mut state, id, &farm).unwrap());
    assert!(!executor::reopen_emptied(&mut state, id, &farm).unwrap());
    assert_eq!(state.world.block_at(x, y, z), Some(young));
    for item in ["minecraft:wheat", "minecraft:wheat_seeds"] {
        assert_eq!(stock(&state, farmer, item_id(&state, item)), 1, "{item}");
    }
    assert_eq!(
        executor::status(&state, id, &farm).unwrap().state,
        ScriptStructureState::Committed
    );
    assert!(state.settlements.get(id).unwrap().projects.is_empty());
    crate::plugin_structures::validate(&state).unwrap();
}

/// A crop cell emptied while its farmland support stands (watermark 215
/// of the 225-cell farm, structure `settlement-1-229`) must not reopen a
/// repair stage: a `wheat_seeds` stage no stock could fund held the
/// settlement's only construction slot for 39 000 ticks, so no House was
/// ever admitted. This is not attributed to a resident harvest — the
/// native farmer replants a mature crop atomically to age 0 on the same
/// farmland, so an air crop cell reached this derivation some other way.
/// The support-below-crop cases are the three tests after this one.
#[test]
fn a_harvested_farm_crop_does_not_reopen_a_repair_stage() {
    let (mut state, id, slot) = fixture();
    start(&mut state, id, "farm", 1, None);
    fund(&mut state, "farm", 1);
    let (crop, crop_state) = first_cell(&state, "farm", "wheat");
    for _ in 0..4096 {
        if state.world.block_at(crop[0], crop[1], crop[2]) == Some(crop_state) {
            break;
        }
        attempt(&mut state, id, slot);
    }
    assert_eq!(
        state.world.block_at(crop[0], crop[1], crop[2]),
        Some(crop_state),
        "the farm's crops are built"
    );
    // The crop cell is emptied before the completion pass; its support stands.
    state
        .world
        .set_block(crop[0], crop[1], crop[2], state.registry.states.air);
    complete(&mut state, id, slot);
    assert!(
        state.settlements.get(id).unwrap().projects.is_empty(),
        "a harvested crop must not keep construction open"
    );
    assert_eq!(
        state.world.block_at(crop[0], crop[1], crop[2]),
        Some(state.registry.states.air),
        "construction never re-plants a crop"
    );
    crate::plugin_structures::validate(&state).unwrap();
}

/// Build farm L1 until the crop and its farmland support stand, replace
/// the support with `support_block` and the crop with air, then run the
/// project to its end. Returns the state, the support cell, its authored
/// farmland state, and the crop cell.
fn farm_with_support_replaced(
    support_block: &str,
) -> (TickState, SettlementId, EntitySlot, [i32; 3], u32, [i32; 3]) {
    let (mut state, id, slot) = fixture();
    start(&mut state, id, "farm", 1, None);
    fund(&mut state, "farm", 1);
    let (crop, crop_state) = first_cell(&state, "farm", "wheat");
    let (_soil, soil_state) = first_cell(&state, "farm", "farmland");
    let support = [crop[0], crop[1] - 1, crop[2]];
    for _ in 0..4096 {
        if state.world.block_at(crop[0], crop[1], crop[2]) == Some(crop_state)
            && state.world.block_at(support[0], support[1], support[2]) == Some(soil_state)
        {
            break;
        }
        attempt(&mut state, id, slot);
    }
    assert_eq!(
        state.world.block_at(support[0], support[1], support[2]),
        Some(soil_state),
        "the crop's real farmland support is built"
    );
    assert_eq!(
        state.world.block_at(crop[0], crop[1], crop[2]),
        Some(crop_state),
        "the farm's crop is built"
    );
    let replaced = block_id(&state, support_block);
    state
        .world
        .set_block(support[0], support[1], support[2], replaced);
    state
        .world
        .set_block(crop[0], crop[1], crop[2], state.registry.states.air);
    complete(&mut state, id, slot);
    (state, id, slot, support, soil_state, crop)
}

/// Matched original support state of the retained 215/225 farm
/// (`settlement-1-229`, seed-24): the authored farmland support reads
/// `grass_block` and the authored crop directly above it reads air.
/// This is not a native harvest, which replants atomically to wheat
/// age 0 on farmland in one `set_block` (`villager/harvest.rs`), and it
/// is not `a_harvested_farm_crop_does_not_reopen_a_repair_stage`, where
/// the crop is air over real farmland. Dead support is construction's
/// own authored floor cell: the build placed farmland over this soil,
/// so completion must repair the floor (free soil work) instead of
/// certifying grass-and-air as a farm. The crop stays farm work and is
/// never re-planted by construction.
#[test]
fn a_farm_floor_back_to_grass_with_air_crop_is_repaired_not_certified_as_is() {
    let (state, id, _slot, support, soil_state, crop) =
        farm_with_support_replaced("minecraft:grass_block");
    assert!(
        state.settlements.get(id).unwrap().projects.is_empty(),
        "the farm completes after its floor repair"
    );
    assert_eq!(
        state.world.block_at(support[0], support[1], support[2]),
        Some(soil_state),
        "authored farmland back to grass must be repaired like the build placed it"
    );
    assert_eq!(
        state.world.block_at(crop[0], crop[1], crop[2]),
        Some(state.registry.states.air),
        "construction never re-plants a crop"
    );
    crate::plugin_structures::validate(&state).unwrap();
}

/// Same matched support state with the other soil the floor reverts to
/// when farmland dries back to dirt: repaired like the grass case.
#[test]
fn a_farm_floor_back_to_dirt_with_air_crop_is_repaired_not_certified_as_is() {
    let (state, id, _slot, support, soil_state, crop) =
        farm_with_support_replaced("minecraft:dirt");
    assert!(
        state.settlements.get(id).unwrap().projects.is_empty(),
        "the farm completes after its floor repair"
    );
    assert_eq!(
        state.world.block_at(support[0], support[1], support[2]),
        Some(soil_state),
        "authored farmland back to dirt must be repaired like the build placed it"
    );
    assert_eq!(
        state.world.block_at(crop[0], crop[1], crop[2]),
        Some(state.registry.states.air),
        "construction never re-plants a crop"
    );
    crate::plugin_structures::validate(&state).unwrap();
}

/// A solid obstruction that is not soil the build hoed (stone) keeps
/// its place under the same solid-foreign rule as a house cell: the
/// repair derivation neither overwrites it nor charges for it.
#[test]
fn a_farm_floor_under_a_stone_obstruction_is_not_overwritten() {
    let (state, id, _slot, support, _soil_state, crop) =
        farm_with_support_replaced("minecraft:stone");
    let stone = block_id(&state, "minecraft:stone");
    assert_eq!(
        state.world.block_at(support[0], support[1], support[2]),
        Some(stone),
        "a solid foreign obstruction is never replaced by repair"
    );
    assert_eq!(
        state.world.block_at(crop[0], crop[1], crop[2]),
        Some(state.registry.states.air),
        "construction never re-plants a crop"
    );
    assert!(
        state.settlements.get(id).unwrap().projects.is_empty(),
        "the solid-foreign rule still completes the project, as for a house cell"
    );
    crate::plugin_structures::validate(&state).unwrap();
}

#[test]
fn foreign_replacement_of_a_completed_cell_does_not_pause_pending_portions() {
    let (mut state, id, slot) = fixture();
    start(&mut state, id, "house", 1, None);
    fund(&mut state, "house", 1);
    let project = state.settlements.get(id).unwrap().projects[0].clone();
    let (plank, plank_state) = first_cell(&state, "house", "oak_planks");
    for _ in 0..4096 {
        if state.world.block_at(plank[0], plank[1], plank[2]) == Some(plank_state) {
            break;
        }
        attempt(&mut state, id, slot);
    }
    assert!(!state.settlements.get(id).unwrap().projects.is_empty());
    let before = executor::status(&state, id, &project.structure).unwrap();
    let writes = state.plugin_block_writes.len();
    state
        .world
        .set_block(plank[0], plank[1], plank[2], state.registry.states.stone);
    // Evidence is local to pending cells; a replaced completed cell neither
    // rewinds payment nor freezes unrelated work.
    for _ in 0..8 {
        attempt(&mut state, id, slot);
        assert_ne!(
            executor::status(&state, id, &project.structure)
                .unwrap()
                .state,
            ScriptStructureState::Paused
        );
    }
    let continued = executor::status(&state, id, &project.structure).unwrap();
    assert!(continued.watermark > before.watermark);
    assert!(state.plugin_block_writes.len() > writes);
    complete(&mut state, id, slot);
    assert_eq!(
        state.world.block_at(plank[0], plank[1], plank[2]),
        Some(state.registry.states.stone),
        "recovery never rewrites cells that were already placed"
    );
    crate::plugin_structures::validate(&state).unwrap();
}

fn block_id(state: &TickState, name: &str) -> u32 {
    state
        .registry
        .blocks
        .block(&mc_data::Identifier::parse(name).unwrap())
        .unwrap()
        .default
        .0
}

fn item_id(state: &TickState, name: &str) -> u32 {
    state
        .registry
        .items
        .id_of(&mc_data::Identifier::parse(name).unwrap())
        .unwrap()
}

/// Items of one kind in the settlement chest and the Builder's carry.
fn stock(state: &TickState, slot: EntitySlot, item: u32) -> i64 {
    let chest = state.block_entities.get(&(1, 201, 1)).unwrap().slots.iter();
    let carry = state
        .entities
        .row(slot)
        .villager
        .as_ref()
        .unwrap()
        .inventory
        .iter()
        .flatten();
    chest
        .chain(carry)
        .filter(|stack| stack.item_id == item)
        .map(|stack| i64::from(stack.count))
        .sum()
}

fn add_spare(state: &mut TickState, item: u32, count: i32) {
    let slots = &mut state.block_entities.get_mut(&(1, 201, 1)).unwrap().slots;
    let free = slots.iter().position(|stack| stack.is_empty()).unwrap();
    slots[free] = mc_data::ItemStack::new(item, count);
}

/// Run the project to its end. The project closing (the certificate) while a
/// `(cell, authored block)` pair holds anything else fails the test.
fn complete_authored(
    state: &mut TickState,
    id: SettlementId,
    slot: EntitySlot,
    cells: &[([i32; 3], u32)],
) {
    for _ in 0..8192 {
        if state.settlements.get(id).unwrap().projects.is_empty() {
            for (at, authored) in cells {
                assert_eq!(
                    state.world.block_at(at[0], at[1], at[2]),
                    Some(*authored),
                    "the project closed while {at:?} holds a foreign block"
                );
            }
            return;
        }
        attempt(state, id, slot);
    }
    panic!(
        "construction did not finish: {:?}",
        project_status(state, id)
    );
}

#[test]
fn a_solid_foreign_block_in_a_placed_cell_keeps_its_place_and_the_certificate() {
    let (mut state, id, slot) = fixture();
    start(&mut state, id, "house", 1, None);
    fund(&mut state, "house", 1);
    let (log, log_state) = first_cell(&state, "house", "oak_log");
    for _ in 0..4096 {
        if state.world.block_at(log[0], log[1], log[2]) == Some(log_state) {
            break;
        }
        attempt(&mut state, id, slot);
    }
    let diamond = block_id(&state, "minecraft:diamond_block");
    state.world.set_block(log[0], log[1], log[2], diamond);
    complete(&mut state, id, slot);
    assert_eq!(
        state.world.block_at(log[0], log[1], log[2]),
        Some(diamond),
        "a player's solid block is never replaced"
    );
    assert_eq!(state.settlements.get(id).unwrap().buildings.len(), 1);
}

#[test]
fn a_placed_cell_broken_to_air_is_replaced_before_the_house_certifies() {
    let (mut state, id, slot) = fixture();
    start(&mut state, id, "house", 1, None);
    fund(&mut state, "house", 1);
    let (log, log_state) = first_cell(&state, "house", "oak_log");
    let log_item = item_id(&state, "minecraft:oak_log");
    add_spare(&mut state, log_item, 2);
    let before = stock(&state, slot, log_item);
    for _ in 0..4096 {
        if state.world.block_at(log[0], log[1], log[2]) == Some(log_state) {
            break;
        }
        attempt(&mut state, id, slot);
    }
    assert!(
        !state.settlements.get(id).unwrap().projects.is_empty(),
        "the log is placed mid-build"
    );
    state
        .world
        .set_block(log[0], log[1], log[2], state.registry.states.air);
    complete_authored(&mut state, id, slot, &[(log, log_state)]);
    assert_eq!(
        state.settlements.get(id).unwrap().buildings.len(),
        1,
        "the repaired house is certified"
    );
    let spent = before - stock(&state, slot, log_item);
    let bill = blueprints::get(&state.registry, "house")
        .unwrap()
        .level(1)
        .unwrap()
        .materials
        .iter()
        .find(|(item, _)| *item == log_item)
        .map_or(0, |(_, count)| i64::from(*count));
    assert_eq!(
        spent,
        bill + 1,
        "the bill plus one log for the broken cell: nothing is created or lost"
    );
    crate::plugin_structures::validate(&state).unwrap();
}

#[test]
fn a_cell_broken_after_the_last_placement_is_replaced_instead_of_stalling_the_project() {
    // The breaker's stall: the project held 250/250 with the cell air, never finishing.
    let (mut state, id, slot) = fixture();
    start(&mut state, id, "house", 1, None);
    fund(&mut state, "house", 1);
    let project = state.settlements.get(id).unwrap().projects[0].clone();
    let (log, log_state) = first_cell(&state, "house", "oak_log");
    let log_item = item_id(&state, "minecraft:oak_log");
    add_spare(&mut state, log_item, 2);
    let air = state.registry.states.air;
    for _ in 0..8192 {
        let status = executor::status(&state, id, &project.structure).unwrap();
        let stage = status.stages.get(status.current_stage_index as usize);
        if stage.is_some_and(|stage| {
            status.current_stage_index as usize + 1 == status.stages.len()
                && status.completed_work_units + 1 == stage.work_units
        }) {
            // The next placement is the last one: the project is about to be committed.
            assert_eq!(
                state.world.block_at(log[0], log[1], log[2]),
                Some(log_state)
            );
            state.world.set_block(log[0], log[1], log[2], air);
            break;
        }
        attempt(&mut state, id, slot);
    }
    assert!(!state.settlements.get(id).unwrap().projects.is_empty());
    complete_authored(&mut state, id, slot, &[(log, log_state)]);
    assert_eq!(state.settlements.get(id).unwrap().buildings.len(), 1);
    crate::plugin_structures::validate(&state).unwrap();
}

#[test]
fn a_second_break_during_the_repair_requeues_the_repair_stage() {
    let (mut state, id, slot) = fixture();
    start(&mut state, id, "house", 1, None);
    fund(&mut state, "house", 1);
    let project = state.settlements.get(id).unwrap().projects[0].clone();
    let (log, log_state) = first_cell(&state, "house", "oak_log");
    let (plank, plank_state) = first_cell(&state, "house", "oak_planks");
    for name in ["minecraft:oak_log", "minecraft:oak_planks"] {
        let item = item_id(&state, name);
        add_spare(&mut state, item, 4);
    }
    for _ in 0..4096 {
        if state.world.block_at(log[0], log[1], log[2]) == Some(log_state)
            && state.world.block_at(plank[0], plank[1], plank[2]) == Some(plank_state)
        {
            break;
        }
        attempt(&mut state, id, slot);
    }
    let air = state.registry.states.air;
    state.world.set_block(log[0], log[1], log[2], air);
    for _ in 0..4096 {
        attempt(&mut state, id, slot);
        let status = executor::status(&state, id, &project.structure).unwrap();
        if status
            .stages
            .last()
            .is_some_and(|stage| stage.stage == "repair")
        {
            assert_eq!(status.state, ScriptStructureState::Running);
            break;
        }
    }
    // The repair cell is not placed yet; break another, already placed cell.
    state.world.set_block(plank[0], plank[1], plank[2], air);
    complete_authored(
        &mut state,
        id,
        slot,
        &[(log, log_state), (plank, plank_state)],
    );
    let stages = executor::status(&state, id, &project.structure)
        .unwrap()
        .stages;
    assert_eq!(
        stages
            .iter()
            .filter(|stage| stage.stage == "repair")
            .count(),
        1,
        "one repair stage, requeued"
    );
    crate::plugin_structures::validate(&state).unwrap();
}

#[test]
fn an_upgrade_repairs_an_inherited_perimeter_cell_emptied_mid_build() {
    // Gate 20261124T231255 (house.L2_upgrade): the level-2 certificate inspects the whole level
    // box, and its min-x wall is an *unchanged level-1 wall* — not in the level-2 plan's diff. A
    // survival player emptied exactly such a cell mid-upgrade, so `finish_project` refused
    // `missing=enclosure: 0/1` every tick and the project never closed. The repair scan must cover
    // the level image the previous level authored, not only this record's own cells.
    let (mut state, id, slot) = fixture();
    open_plan(&mut state);
    fund(&mut state, "house", 1);
    start(&mut state, id, "house", 1, None);
    complete(&mut state, id, slot);
    let building = *state
        .settlements
        .get(id)
        .unwrap()
        .buildings
        .keys()
        .next()
        .unwrap();
    assert_eq!(
        state.settlements.get(id).unwrap().buildings[&building].level,
        1
    );
    fund(&mut state, "house", 2);
    start(&mut state, id, "house", 2, Some(building));
    let project = state.settlements.get(id).unwrap().projects[0].clone();
    assert_eq!(project.level, 2, "the upgrade is planned before the break");
    let blueprint = blueprints::get(&state.registry, "house").expect("house blueprint");
    let bounds = blueprint
        .level(2)
        .expect("level 2")
        .rotated(Rotation::from_quarter_turns(project.rotation))
        .bounds(project.origin);
    let (_, planned) = planned_cells(&state, &project, "oak", &mut Default::default())
        .expect("the level-2 increment plans");
    // The level-1 corner log stands on the level-2 certificate, and level 2's image keeps it, so
    // no cell of the level-2 diff owns it: the emptied cell is the upgrade's inherited one.
    let previous = executor::previous_committed(&state, id, "house", project.origin)
        .expect("the executed chain reads");
    let (at, expected) = previous
        .iter()
        .filter(|(at, _)| !planned.iter().any(|cell| cell.at == **at))
        .find_map(|(at, state_id)| {
            (state
                .registry
                .blocks
                .by_id(mc_world::BlockStateId(*state_id))
                .expect("known block")
                .block
                .id
                .path()
                == "oak_log")
                .then_some((*at, *state_id))
        })
        .expect("level 2 inherits a level-1 oak log its own plan does not place");
    assert!(
        at[0] >= bounds.min[0]
            && at[0] <= bounds.max[0]
            && at[1] >= bounds.min[1]
            && at[1] <= bounds.max[1]
            && at[2] >= bounds.min[2]
            && at[2] <= bounds.max[2],
        "the inherited cell {at:?} is on the level-2 certificate {bounds:?}"
    );
    assert_eq!(
        state.world.block_at(at[0], at[1], at[2]),
        Some(expected),
        "level 1 placed the inherited cell"
    );
    assert_eq!(
        state
            .registry
            .blocks
            .by_id(mc_world::BlockStateId(expected))
            .expect("known block")
            .block
            .id
            .path(),
        "oak_log",
        "the inherited cell is the level-1 corner log"
    );
    // The repair pays the cell's material again: one spare log keeps the repair fundable.
    let log = item_id(&state, "minecraft:oak_log");
    add_spare(&mut state, log, 2);
    // Break it one work unit before the level-2 plan's last placement, the shape the gate hit: no
    // plan cell is left to place, so only a repair of the inherited shell can close the project.
    let mut broke = false;
    for _ in 0..8192 {
        let status =
            executor::status(&state, id, &project.structure).expect("the structure record");
        let stage = status.stages.get(status.current_stage_index as usize);
        if stage.is_some_and(|stage| {
            status.current_stage_index as usize + 1 == status.stages.len()
                && status.completed_work_units + 1 == stage.work_units
        }) {
            assert_eq!(
                state.world.block_at(at[0], at[1], at[2]),
                Some(expected),
                "the inherited cell still stands before the last placement"
            );
            state
                .world
                .set_block(at[0], at[1], at[2], state.registry.states.air);
            state.world.fold_overlay();
            broke = true;
            break;
        }
        attempt(&mut state, id, slot);
    }
    assert!(broke, "the level-2 plan runs to its last placement");
    assert!(
        crate::settlements::buildings::inspect(&state, BuildingKind::House, 2, bounds).is_err(),
        "the emptied inherited cell is what the level-2 certificate inspects"
    );
    complete_authored(&mut state, id, slot, &[(at, expected)]);
    assert_eq!(
        state.settlements.get(id).unwrap().buildings[&building].level,
        2,
        "the repaired level-2 house certifies"
    );
    let plan_bill: i64 = planned
        .iter()
        .filter(|cell| cell.resource.as_deref() == Some("minecraft:oak_log"))
        .map(|cell| i64::from(cell.quantity))
        .sum();
    // The ledger's charge is the authoritative cost: the plan's own bill plus the one log the
    // emptied inherited cell pays again (stock may net carries and returned leftovers).
    let consumed: i64 = executor::status(&state, id, &project.structure)
        .expect("the structure record")
        .consumed
        .iter()
        .find(|material| material.resource == "minecraft:oak_log")
        .map_or(0, |material| material.quantity as i64);
    assert_eq!(
        consumed,
        plan_bill + 1,
        "the plan's log bill plus one log for the emptied inherited cell (nothing is created or free)"
    );
    crate::plugin_structures::validate(&state).unwrap();
}

#[test]
fn an_upgrade_repairs_an_inherited_cell_in_the_species_the_house_was_built_with() {
    // The village chose birch for the standing house (the planner takes the richest stock, oak is
    // only the fallback). The certificate inspects the level-2 box, so an emptied level-1 birch wall
    // is the upgrade's to repair — and it must come back birch and be billed in birch, not as the
    // blueprint file's oak: a repair nothing can fund holds the settlement's construction slot
    // (construction.md:232). A repair scan that reads only this record's own cells loses it.
    let (mut state, id, slot) = fixture();
    open_plan(&mut state);
    let bill: Vec<(u32, u32)> = blueprints::get(&state.registry, "house")
        .expect("house blueprint")
        .level(1)
        .expect("level 1")
        .materials
        .iter()
        .map(|(item, count)| {
            (
                super::species_item(&state, *item, "birch").expect("birch item"),
                *count,
            )
        })
        .collect();
    {
        let slots = &mut state.block_entities.get_mut(&(1, 201, 1)).unwrap().slots;
        let mut index = 0;
        for (item, count) in bill {
            let mut left = count;
            while left > 0 {
                let stack = left.min(64);
                slots[index] = mc_data::ItemStack::new(item, stack as i32);
                left -= stack;
                index += 1;
            }
        }
    }
    plan_until_project(&mut state, id);
    complete(&mut state, id, slot);
    let building = *state
        .settlements
        .get(id)
        .unwrap()
        .buildings
        .keys()
        .next()
        .unwrap();
    assert_eq!(
        state.settlements.get(id).unwrap().buildings[&building].level,
        1
    );
    fund(&mut state, "house", 2);
    upgrade_started(&mut state, id, building);
    let project = state.settlements.get(id).unwrap().projects[0].clone();
    assert_eq!(project.level, 2, "the upgrade is admitted");
    // The cell is a birch log the executed level-1 record placed and the level-2 plan never owns:
    // exactly what the certificate requires of the upgrade and the plan cannot repair by itself.
    let (_, planned) = planned_cells(&state, &project, "birch", &mut Default::default())
        .expect("the level-2 increment plans");
    let previous = executor::previous_committed(&state, id, "house", project.origin)
        .expect("the executed chain reads");
    let (at, birch) = previous
        .iter()
        .filter(|(at, _)| !planned.iter().any(|cell| cell.at == **at))
        .find_map(|(at, state_id)| {
            (state
                .registry
                .blocks
                .by_id(mc_world::BlockStateId(*state_id))
                .expect("known block")
                .block
                .id
                .path()
                == "birch_log")
                .then_some((*at, *state_id))
        })
        .expect("level 2 inherits a level-1 birch log its own plan does not place");
    assert_eq!(
        state.world.block_at(at[0], at[1], at[2]),
        Some(birch),
        "the standing level-1 house is birch at that cell"
    );
    let birch_item = item_id(&state, "minecraft:birch_log");
    add_spare(&mut state, birch_item, 2);
    state
        .world
        .set_block(at[0], at[1], at[2], state.registry.states.air);
    state.world.fold_overlay();
    complete_authored(&mut state, id, slot, &[(at, birch)]);
    assert_eq!(
        state.settlements.get(id).unwrap().buildings[&building].level,
        2,
        "the repaired level-2 house certifies"
    );
    assert_eq!(
        state.world.block_at(at[0], at[1], at[2]),
        Some(birch),
        "the inherited cell is repaired in the species the house was built with"
    );
    crate::plugin_structures::validate(&state).unwrap();
}
