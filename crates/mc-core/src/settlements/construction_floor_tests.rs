//! A placed upgrade and a certified building are separate outcomes. The Farm
//! has an open strip between the shed and the crops, inside its certificate.
use super::tests::{attempt, complete, fixture, fund, start, upgrade_started};
use super::*;
use crate::boundary::BlockPos;
use crate::entities::EntitySlot;

pub(super) const GAP: [i32; 3] = [7, 200, 8];
pub(super) const POST: [i32; 3] = [8, 200, 10];

pub(super) fn build_farm(
    state: &mut TickState,
    id: SettlementId,
    builder: EntitySlot,
) -> BuildingId {
    start(state, id, "farm", 1, None);
    fund(state, "farm", 1);
    complete(state, id, builder);
    let town = state.settlements.get(id).unwrap();
    let building = *town.buildings.keys().next().unwrap();
    assert_eq!(town.buildings[&building].level, 1);
    fund(state, "farm", 2);
    building
}

fn built_farm() -> (TickState, SettlementId, EntitySlot, BuildingId) {
    let (mut state, id, builder) = fixture();
    let building = build_farm(&mut state, id, builder);
    (state, id, builder, building)
}

pub(super) fn replace_ground(state: &mut TickState, [x, y, z]: [i32; 3], block: u32) {
    state.world.set_block(x, y, z, block);
    state.world.fold_overlay();
}

pub(super) fn ground(state: &TickState, [x, y, z]: [i32; 3]) -> u32 {
    state.world.block_at(x, y, z).unwrap()
}

pub(in crate::settlements) fn queued_farm_over_water()
-> (TickState, SettlementId, EntitySlot, BuildingId) {
    let (mut state, id, builder, building) = built_farm();
    let water = state.registry.states.water_levels[0];
    replace_ground(&mut state, GAP, water);
    let stock = state.block_entities[&(1, 201, 1)].slots.clone();
    let writes = state.plugin_block_writes.len();
    assert_eq!(
        request_upgrade(&mut state, id, building).unwrap(),
        OrderOutcome::Queued {
            reason: "missing_floor at 7,200,8".into()
        }
    );
    assert_eq!(state.block_entities[&(1, 201, 1)].slots, stock);
    assert_eq!(state.plugin_block_writes.len(), writes);
    (state, id, builder, building)
}

#[test]
fn a_funded_farm_waits_for_an_unplanned_floor_cell_without_spending_or_losing_its_order() {
    let (mut state, id, builder, building) = queued_farm_over_water();
    let water = state.registry.states.water_levels[0];
    let stock = state.block_entities[&(1, 201, 1)].slots.clone();
    let writes = state.plugin_block_writes.len();
    let order = access::head_order(state.settlements.get(id).unwrap())
        .unwrap()
        .clone();
    plan(&mut state, id);
    let town = state.settlements.get(id).unwrap();
    assert!(
        town.projects.is_empty(),
        "a hole outside the upgrade bill admitted {:?}",
        town.projects
    );
    assert_eq!(access::head_order(town), Some(&order));
    assert_eq!(town.buildings[&building].level, 1);
    assert_eq!(ground(&state, GAP), water);
    assert_eq!(state.block_entities[&(1, 201, 1)].slots, stock);
    assert_eq!(state.plugin_block_writes.len(), writes);
    let reason = pending_reason_at(&state, id, 0).unwrap();
    assert!(reason.contains("7,200,8"), "{reason}");
    let air = state.registry.states.air;
    replace_ground(&mut state, GAP, air);
    plan(&mut state, id);
    assert!(state.settlements.get(id).unwrap().projects.is_empty());
    assert_eq!(ground(&state, GAP), air, "no free fill");
    // Only the external edit supplies this block. The order must keep its identity.
    let dirt = state.registry.states.dirt;
    replace_ground(&mut state, GAP, dirt);
    assert_eq!(pending_reason_at(&state, id, 0).as_deref(), Some(READY));
    plan(&mut state, id);
    let town = state.settlements.get(id).unwrap();
    assert!(town.orders.is_empty());
    assert_eq!(town.projects[0].order_seq, Some(order.seq));
    complete(&mut state, id, builder);
    assert_eq!(
        state.settlements.get(id).unwrap().buildings[&building].level,
        2
    );
    assert_eq!(ground(&state, GAP), dirt);
    crate::plugin_structures::validate(&state).unwrap();
}

#[test]
fn a_missing_site_floor_cannot_win_the_autonomous_upgrade_in_any_rotation() {
    // The outer corner [8,0,9] belongs only to the expanded certificate.
    for (rotation, at) in
        Rotation::ALL
            .into_iter()
            .zip([[11, 200, 12], [3, 200, 11], [3, 200, 3], [12, 200, 3]])
    {
        let (mut state, id, builder) = fixture();
        let project = Project {
            settlement: id,
            blueprint: "farm".into(),
            level: 1,
            origin: [3, 200, 3],
            rotation: rotation.0,
            building: None,
            structure: String::new(),
            ordered: true,
            builder: None,
            order_seq: None,
        };
        fund(&mut state, "farm", 1);
        assert!(begin(&mut state, project, "oak", 0));
        complete(&mut state, id, builder);
        growth_tests::stock_bill_and_reserve(&mut state, id, "farm", 2, None, true);
        let choose = |state: &TickState| {
            let record = state.settlements.get(id).unwrap();
            preparation::upgrade_project(state, record, &executor::source_images(state, id))
                .map(|(project, ..)| project.rotation)
        };
        assert_eq!(choose(&state), Some(rotation.0), "dry candidate");
        let water = state.registry.states.water_levels[0];
        replace_ground(&mut state, at, water);
        assert_eq!(choose(&state), None, "rotation {rotation:?}: {at:?}");
        assert_eq!(ground(&state, at), water);
        let stone = state.registry.states.stone;
        replace_ground(&mut state, at, stone);
        assert_eq!(choose(&state), Some(rotation.0));
    }
}

/// Introduce the obstruction after the first real debit. Stop the assisted
/// worker driver at its last placement; it must not bind anyone after that.
pub(super) fn flood_paid(state: &mut TickState, id: SettlementId, builder: EntitySlot) -> String {
    let handle = state.settlements.get(id).unwrap().projects[0]
        .structure
        .clone();
    let mut flooded = false;
    for _ in 0..1024 {
        let snapshot = executor::status(state, id, &handle).unwrap();
        if snapshot.state == ScriptStructureState::Committed {
            assert!(flooded && snapshot.remaining.is_empty());
            return handle;
        }
        if !flooded && !snapshot.consumed.is_empty() {
            let water = state.registry.states.water_levels[0];
            replace_ground(state, GAP, water);
            flooded = true;
        }
        attempt(state, id, builder);
    }
    panic!(
        "Farm II never reached its last placement: {:?}",
        project_status(state, id)
    );
}

pub(in crate::settlements) fn paid_farm_over_water()
-> (TickState, SettlementId, EntitySlot, BuildingId) {
    let (mut state, id, builder, building) = built_farm();
    upgrade_started(&mut state, id, building);
    flood_paid(&mut state, id, builder);
    (state, id, builder, building)
}

pub(super) fn admission(state: &mut TickState, id: SettlementId) {
    for _ in 0..4 {
        state.tick += 1;
        state.tick_control.begin_tick(state.tick);
    }
    crate::villager::building::tick(state, id);
}

#[test]
fn a_paid_farm_releases_its_worker_until_the_missing_ground_returns() {
    let (mut state, id, builder, building) = paid_farm_over_water();
    let town = state.settlements.get(id).unwrap();
    let project = &town.projects[0];
    let handle = project.structure.clone();
    let paid = executor::status(&state, id, &handle).unwrap();
    assert_eq!(town.buildings[&building].level, 1);
    assert_eq!(
        certificate_missing(&state, project).as_deref(),
        Some("footprint: 0/9")
    );
    assert_eq!(
        project.builder, None,
        "paid cells are not a certificate: {paid:?}"
    );
    assert!(!paid.consumed.is_empty());
    let actor = state.entities.row(builder).uuid;
    let writes = state.plugin_block_writes.len();
    for _ in 0..2 {
        assign_builder(&mut state, id);
        assert!(!bound_builder(&state.settlements, actor));
        admission(&mut state, id);
        assert!(!bound_builder(&state.settlements, actor));
        assert_eq!(ground(&state, GAP), state.registry.states.water_levels[0]);
        assert_eq!(executor::status(&state, id, &handle).unwrap(), paid);
    }
    let dirt = state.registry.states.dirt;
    replace_ground(&mut state, GAP, dirt);
    admission(&mut state, id);
    let town = state.settlements.get(id).unwrap();
    assert!(town.projects.is_empty());
    assert_eq!(town.buildings[&building].level, 2);
    assert_eq!(town.buildings[&building].work_points.len(), 2);
    assert_eq!(ground(&state, GAP), dirt);
    assert_eq!(state.plugin_block_writes.len(), writes);
    assert_eq!(executor::status(&state, id, &handle).unwrap(), paid);
    crate::plugin_structures::validate(&state).unwrap();
}

#[test]
fn the_freed_worker_returns_the_farm_surplus_before_paving_another_site() {
    let (mut state, id, builder) = fixture();
    tests::open_plan(&mut state);
    let building = build_farm(&mut state, id, builder);
    upgrade_started(&mut state, id, building);
    let uuid = state.entities.row(builder).uuid;
    let cobble = carry_release_tests::item(&state, "minecraft:cobblestone");
    // A loaded builder with more than the upgrade needs must return the rest.
    let carry = &mut state
        .entities
        .row_mut(builder)
        .villager
        .as_mut()
        .unwrap()
        .inventory;
    *carry.iter_mut().find(|slot| slot.is_none()).unwrap() =
        Some(mc_data::ItemStack::new(cobble, 32));
    let handle = flood_paid(&mut state, id, builder);
    let town = state.settlements.get(id).unwrap();
    assert!(
        town.carry_pending[&uuid]
            .iter()
            .any(|&(item, qty)| item == cobble && qty > 0)
    );
    let paid = executor::status(&state, id, &handle).unwrap();
    let before = carry_release_tests::accounted(&state, id, &handle);
    let road = parallel_tests::paving_project(&mut state, id);
    for _ in 0..2 {
        admission(&mut state, id);
        assert!(
            !bound_builder(&state.settlements, uuid),
            "lazy bind spent an owed load"
        );
    }
    assign_builder(&mut state, id);
    let town = state.settlements.get(id).unwrap();
    assert!(!town.carry_pending.contains_key(&uuid));
    assert_eq!(project_of_builder(town, uuid).unwrap().structure, road);
    assert_eq!(carry_release_tests::accounted(&state, id, &handle), before);
    assert!(
        state
            .entities
            .row(builder)
            .villager
            .as_ref()
            .unwrap()
            .inventory
            .iter()
            .flatten()
            .all(|stack| stack.item_id != cobble)
    );
    state.entities.set_pos(builder, [28.5, 202.0, 28.5]);
    for _ in 0..2 {
        admission(&mut state, id);
    }
    assert_eq!(
        ground(&state, [28, 201, 28]),
        layout::paved_state(&state).unwrap()
    );
    assert_eq!(
        executor::status(&state, id, &road).unwrap().state,
        ScriptStructureState::Committed
    );
    assert_eq!(executor::status(&state, id, &handle).unwrap(), paid);
    assert_eq!(ground(&state, GAP), state.registry.states.water_levels[0]);
    crate::plugin_structures::validate(&state).unwrap();
}

pub(super) fn name(state: &TickState, at: [i32; 3]) -> &str {
    state
        .registry
        .blocks
        .by_id(mc_world::BlockStateId(ground(state, at)))
        .unwrap()
        .block
        .id
        .path()
}

pub(super) fn grass_update(state: &mut TickState) {
    let [x, y, z] = POST;
    let below = BlockPos { x, y: y - 1, z };
    let grass = state.registry.states.grass_block;
    let dirt = state.registry.states.dirt;
    replace_ground(state, [x, y - 1, z], dirt);
    state.world.set_block(x, y - 1, z, grass);
    let mut writes = vec![(below, grass)];
    crate::tick::blocks::neighbor_updates(state, below, &mut writes, &mut Vec::new());
}

/// Reconstruct the former level's two different inputs, not a ledger image.
/// The executor must survey, charge, write and checkpoint this work itself.
pub(super) fn legacy_upgrade(
    state: &mut TickState,
    id: SettlementId,
    building: BuildingId,
    repair_post: bool,
) -> String {
    let project = Project {
        settlement: id,
        blueprint: "farm".into(),
        level: 2,
        origin: [3, 200, 3],
        rotation: 0,
        building: Some(building),
        structure: String::new(),
        ordered: true,
        builder: None,
        order_seq: None,
    };
    let (bounds, mut cells) =
        planned_cells(state, &project, "oak", &mut Default::default()).unwrap();
    let support = ground(state, POST);
    assert!(state.registry.farming.is_farmland(support));
    let old_crop = [6, 201, 9];
    let wheat = ground(state, [4, 201, 9]);
    assert_eq!(name(state, [4, 201, 9]), "wheat");
    // In row six the old plan planted right up to the first new bed.
    cells.retain(|cell| cell.at != POST && cell.at != old_crop);
    let first_new_bed = cells
        .iter()
        .position(|cell| cell.at == [9, 201, 9])
        .unwrap();
    cells.insert(
        first_new_bed,
        executor::PlannedCell {
            portion: executor::PortionKind::Build,
            at: old_crop,
            state: wheat,
            resource: Some("minecraft:wheat_seeds".into()),
            quantity: 1,
        },
    );
    if repair_post {
        cells.push(executor::PlannedCell {
            portion: executor::PortionKind::Repair,
            at: POST,
            state: support,
            resource: None,
            quantity: 0,
        });
    }
    // Supply the exact old bill at the same bootstrap chest, before any work.
    let mut bill = std::collections::BTreeMap::<u32, i32>::new();
    for cell in &cells {
        if let Some(resource) = &cell.resource {
            *bill
                .entry(carry_release_tests::item(state, resource))
                .or_default() += cell.quantity as i32;
        }
    }
    let slots = &mut state.block_entities.get_mut(&(1, 201, 1)).unwrap().slots;
    slots.fill(mc_data::ItemStack::EMPTY);
    for (slot, (item, count)) in bill.into_iter().enumerate() {
        slots[slot] = mc_data::ItemStack::new(item, count);
    }
    assert!(begin_cells(state, project, bounds, cells));
    state.settlements.get(id).unwrap().projects[0]
        .structure
        .clone()
}

#[test]
fn an_old_farm_post_stays_on_dirt_through_the_next_upgrade_and_a_foreign_bed_replacement() {
    let (mut state, id, builder, building) = built_farm();
    let handle = legacy_upgrade(&mut state, id, building, false);
    complete(&mut state, id, builder);
    let paid = executor::status(&state, id, &handle).unwrap();
    assert_eq!(
        state.settlements.get(id).unwrap().buildings[&building].level,
        2
    );
    grass_update(&mut state);
    let dirt = state.registry.states.dirt;
    assert_eq!(ground(&state, POST), dirt);
    assert_eq!(executor::reopen_emptied(&mut state, id, &handle), Ok(false));
    assert_eq!(executor::status(&state, id, &handle).unwrap(), paid);
    fund(&mut state, "farm", 3);
    upgrade_started(&mut state, id, building);
    let next = state.settlements.get(id).unwrap().projects[0]
        .structure
        .clone();
    let water = state.registry.states.water_levels[0];
    replace_ground(&mut state, GAP, water);
    for _ in 0..32 {
        if executor::status(&state, id, &next).unwrap().state == ScriptStructureState::Committed {
            break;
        }
        attempt(&mut state, id, builder);
    }
    let built = executor::status(&state, id, &next).unwrap();
    assert_eq!(built.state, ScriptStructureState::Committed);
    assert!(built.stages.iter().all(|stage| stage.stage != "repair"));
    assert_eq!(ground(&state, POST), dirt);
    let bed = [4, 200, 9];
    replace_ground(&mut state, bed, dirt);
    admission(&mut state, id);
    assert_eq!(executor::next_cell(&state, id, &next), Ok(Some(bed)));
    // A player supplies a solid block after the bed repair has been opened.
    let stone = state.registry.states.stone;
    replace_ground(&mut state, bed, stone);
    replace_ground(&mut state, GAP, dirt);
    assign_builder(&mut state, id);
    let writes = state.plugin_block_writes.len();
    complete(&mut state, id, builder);
    assert_eq!(ground(&state, bed), stone);
    assert_eq!(ground(&state, POST), dirt);
    assert_eq!(state.plugin_block_writes.len(), writes);
    assert_eq!(
        executor::status(&state, id, &next).unwrap().consumed,
        built.consumed
    );
    assert_eq!(
        state.settlements.get(id).unwrap().buildings[&building].level,
        3
    );
    crate::plugin_structures::validate(&state).unwrap();
}

#[test]
fn a_farm_post_keeps_its_paid_support_across_a_grass_update() {
    let (mut state, id, builder, building) = built_farm();
    assert!(state.registry.farming.is_farmland(ground(&state, POST)));
    upgrade_started(&mut state, id, building);
    let handle = state.settlements.get(id).unwrap().projects[0]
        .structure
        .clone();
    let writes = state.plugin_block_writes.len();
    complete(&mut state, id, builder);
    let [x, y, z] = POST;
    let support = ground(&state, POST);
    assert_eq!(name(&state, POST), "cobblestone");
    let charged = executor::status(&state, id, &handle)
        .unwrap()
        .consumed
        .into_iter()
        .find(|item| item.resource == "minecraft:cobblestone")
        .unwrap()
        .quantity;
    let placed = state.plugin_block_writes[writes..]
        .iter()
        .filter(|(_, block)| *block == support)
        .count();
    assert_eq!(charged, placed as u64);
    grass_update(&mut state);
    assert_eq!(
        ground(&state, POST),
        support,
        "a certified post lost its floor to dirt"
    );
    assert_eq!(name(&state, [x, y + 1, z]), "oak_fence");
    assert_eq!(name(&state, [x, y + 2, z]), "barrel");
    assert_eq!(name(&state, [x, y + 3, z]), "torch");
    let snapshot = executor::status(&state, id, &handle).unwrap();
    assert!(snapshot.stages.iter().all(|stage| stage.stage != "repair"));
    assert_eq!(executor::reopen_emptied(&mut state, id, &handle), Ok(false));
    assert_eq!(
        state.settlements.get(id).unwrap().buildings[&building].level,
        2
    );
    crate::plugin_structures::validate(&state).unwrap();
}

#[test]
fn upgraded_farms_spend_seeds_only_on_real_crop_beds() {
    let (mut state, id, builder, building) = built_farm();
    let mut planted: std::collections::BTreeSet<_> = (3..=11)
        .flat_map(|x| (3..=12).map(move |z| [x, 201, z]))
        .filter(|&at| name(&state, at) == "wheat")
        .collect();
    assert_eq!(planted.len(), 12);
    for level in [2, 3] {
        if level == 3 {
            fund(&mut state, "farm", level);
        }
        upgrade_started(&mut state, id, building);
        let handle = state.settlements.get(id).unwrap().projects[0]
            .structure
            .clone();
        complete(&mut state, id, builder);
        let farm = &state.settlements.get(id).unwrap().buildings[&building];
        assert_eq!(farm.level, level);
        let mut wheat = std::collections::BTreeSet::new();
        for x in farm.bounds.min[0]..=farm.bounds.max[0] {
            for z in farm.bounds.min[2]..=farm.bounds.max[2] {
                if name(&state, [x, 201, z]) == "wheat" {
                    wheat.insert([x, 201, z]);
                    assert!(
                        state
                            .registry
                            .farming
                            .is_farmland(ground(&state, [x, 200, z])),
                        "Farm L{level} spent a seed over {} at {x},200,{z}",
                        name(&state, [x, 200, z])
                    );
                }
            }
        }
        assert!(
            wheat.len() > 12,
            "the upgrade must expand rather than discard the field"
        );
        let charged: u64 = executor::status(&state, id, &handle)
            .unwrap()
            .consumed
            .iter()
            .filter(|item| item.resource == "minecraft:wheat_seeds")
            .map(|item| item.quantity)
            .sum();
        assert_eq!(
            charged,
            wheat.difference(&planted).count() as u64,
            "L{level}: only new beds"
        );
        assert_eq!(name(&state, [6, 201, 9]), "air", "stay off the path");
        assert_eq!(name(&state, POST), "cobblestone");
        println!("L{level}: wheat={} new_seeds={charged}", wheat.len());
        planted = wheat;
    }
}
