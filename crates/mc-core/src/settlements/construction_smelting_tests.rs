use super::*;
use crate::entities::EntitySlot;
use crate::villager::smelting_tests::{CHEST, FURNACE, arrive, counts, setup, tend};
use mc_data::ItemStack;
use mc_villager::{Activity, VillagerProfession};
use std::collections::BTreeMap;
use std::sync::Arc;

fn item(state: &TickState, name: &str) -> u32 {
    state
        .registry
        .items
        .id_of(&mc_data::Identifier::parse(name).unwrap())
        .unwrap()
}

pub(crate) fn start_bill(state: &mut TickState, id: SettlementId, lines: &[(&str, u32)]) -> String {
    let origin = [6, 201, 8];
    let cells = lines
        .iter()
        .enumerate()
        .map(|(offset, &(name, quantity))| executor::PlannedCell {
            at: [origin[0] + offset as i32, origin[1], origin[2]],
            state: crate::settlements::allocator::tests::block(state, name, &[]),
            resource: Some(name.into()),
            quantity,
            portion: executor::PortionKind::Build,
        })
        .collect();
    assert!(begin_cells(
        state,
        Project {
            settlement: id,
            blueprint: "stone-supply-fixture".into(),
            level: 1,
            origin,
            rotation: 0,
            building: None,
            structure: String::new(),
            ordered: false,
            builder: None,
            order_seq: None,
        },
        ScriptWorldBounds::new(
            origin,
            [origin[0] + lines.len() as i32 - 1, origin[1], origin[2]]
        )
        .unwrap(),
        cells,
    ));
    access::projects_of(&state.settlements, id)
        .last()
        .unwrap()
        .structure
        .clone()
}

fn bank(state: &TickState, id: SettlementId, item: u32) -> i32 {
    executor::source_images(state, id)
        .iter()
        .flat_map(|image| &image.slots)
        .filter(|stack| stack.item_id == item && !stack.is_empty())
        .map(|stack| stack.count)
        .sum()
}

fn resident(state: &mut TickState, id: SettlementId, profession: VillagerProfession) -> EntitySlot {
    let slot = crate::settlements::allocator::tests::villager(state, [3.5, 201.0, 4.5]);
    crate::settlements::bind(state, id, state.entities.body(slot).id).unwrap();
    let worker = state.entities.row_mut(slot).villager.as_mut().unwrap();
    worker.data.profession = profession;
    worker.activity = Activity::Work;
    slot
}

fn produce_stone(state: &mut TickState, id: SettlementId, tenders: &[EntitySlot], needed: i32) {
    let stone = item(state, "stone");
    produce_until(state, id, tenders, |state| bank(state, id, stone) >= needed);
}

fn produce_until(
    state: &mut TickState,
    id: SettlementId,
    tenders: &[EntitySlot],
    ready: impl Fn(&TickState) -> bool,
) {
    let chunks: rustc_hash::FxHashSet<_> = crate::villager::smelting::owned_furnaces(state, id)
        .map(|[x, _, z]| mc_world::ChunkPos {
            x: x.div_euclid(16),
            z: z.div_euclid(16),
        })
        .collect();
    state.world.set_block_only_chunks(chunks.clone());
    let mut writes = Vec::new();
    for _ in 0..400 {
        for &worker in tenders {
            if let Some(at) = tend(state, worker) {
                arrive(state, worker, [at.x, at.y, at.z]);
            }
        }
        for &chunk in &chunks {
            // Isolate the production block owner from unrelated world simulation.
            // This is the same physical furnace transition as a live tick.
            crate::tick::tick_furnaces(state, &mut writes, Some((chunk, 20)));
        }
        for (at, raw) in writes.drain(..) {
            state.world.set_block_catch_up(at.x, at.y, at.z, raw);
        }
        state.world.fold_overlay();
        state.tick += 20;
        if ready(state) {
            break;
        }
    }
}

#[test]
fn charcoal_admission_skips_short_heat_and_services_masonry() {
    let (mut state, worker, _) = setup();
    let worker = state.entities.slot_of(worker).unwrap();
    let id = state
        .entities
        .row(worker)
        .villager
        .as_ref()
        .unwrap()
        .settlement
        .unwrap();
    cancel_pending(&mut state, id).unwrap();
    let (log, stick, cobble, stone, charcoal) = (
        item(&state, "oak_log"),
        item(&state, "stick"),
        item(&state, "cobblestone"),
        item(&state, "stone"),
        item(&state, "charcoal"),
    );
    state.block_entities.get_mut(&CHEST).unwrap().slots[..3].clone_from_slice(&[
        ItemStack::new(stick, 2),
        ItemStack::new(log, 2),
        ItemStack::new(cobble, 1),
    ]);
    start_bill(&mut state, id, &[("minecraft:stone", 1)]);
    produce_stone(&mut state, id, &[worker], 1);
    assert_eq!(
        bank(&state, id, stone),
        1,
        "the 100-tick surplus stick cannot repeatedly win the work turn over masonry"
    );
    assert_eq!(bank(&state, id, charcoal), 0);
    assert!(bank(&state, id, stick) >= 1, "keep the stick for torches");
}

#[test]
fn charcoal_admission_preserves_the_plain_floor_of_each_source() {
    use mc_data::item_components::{CustomItemDefinition, ItemFacts};
    use mc_script::*;
    let (mut state, worker, _) = setup();
    let worker = state.entities.slot_of(worker).unwrap();
    let id = state
        .entities
        .row(worker)
        .villager
        .as_ref()
        .unwrap()
        .settlement
        .unwrap();
    cancel_pending(&mut state, id).unwrap();
    let log = item(&state, "oak_log");
    let charcoal = item(&state, "charcoal");
    let mut registry = (*state.registry).clone();
    let custom = mc_data::Identifier::parse("test:oak_log_carrier").unwrap();
    registry.item_facts = registry
        .item_facts
        .clone()
        .with_custom_items(
            [CustomItemDefinition {
                id: custom.clone(),
                carrier: mc_data::Identifier::parse("oak_log").unwrap(),
                name: "Oak log carrier".into(),
                crafting_ingredient: None,
                facts: ItemFacts {
                    max_stack_size: Some(64),
                    ..Default::default()
                },
            }],
            &registry.items,
        )
        .unwrap();
    state.registry = Arc::new(registry);
    let mut carrier = ItemStack::new(log, 1);
    carrier.item_model = Some(custom.into());
    let first = state.block_entities.get_mut(&CHEST).unwrap();
    first.slots.fill(ItemStack::EMPTY);
    first.slots[..2].clone_from_slice(&[ItemStack::new(log, 1), carrier]);
    let first_stock = first.slots.clone();
    let second = [8, 201, 5];
    let chest = crate::settlements::allocator::tests::block(&state, "minecraft:chest", &[]);
    state
        .world
        .set_block(second[0], second[1], second[2], chest);
    let mut slots = vec![ItemStack::EMPTY; 27];
    slots[0] = ItemStack::new(log, 8);
    state.block_entities.insert(
        (second[0], second[1], second[2]),
        crate::tick::BlockEntityState {
            slots,
            furnace: None,
        },
    );
    state
        .settlements
        .get_mut(id)
        .unwrap()
        .buildings
        .values_mut()
        .next()
        .unwrap()
        .work_points
        .push(second);
    state.world.fold_overlay();
    let endpoint = ScriptInventoryEndpoint::Container {
        dimension: state.dimension.name().into(),
        position: ScriptBlockPosition::new(CHEST.0, CHEST.1, CHEST.2),
    };
    let fence = crate::plugin_inventories::load(&state, "owner", &endpoint)
        .unwrap()
        .fence;
    let request = ScriptOperationRequest::try_new(
        "charcoal-plain-log",
        ScriptOperation::Inventory {
            operation: ScriptOwnedInventoryOperation::Reserve {
                operation_id: "charcoal-plain-log".into(),
                endpoint,
                resource_plan: ScriptInventoryResourcePlan::new(vec![
                    ScriptInventoryWorkPortion::new(
                        1,
                        vec![ScriptInventoryMaterial::new("minecraft:oak_log".into(), 1)],
                    ),
                ]),
                expected_revision: fence,
            },
        },
    )
    .unwrap();
    assert_eq!(
        crate::plugin_inventories::execute(&mut state, "owner", &request).failure(),
        None
    );
    produce_until(&mut state, id, &[worker], |state| {
        bank(state, id, charcoal) == 1
    });
    assert_eq!(
        bank(&state, id, charcoal),
        1,
        "the second bank can fund charcoal"
    );
    for (before, after) in first_stock.iter().zip(&state.block_entities[&CHEST].slots) {
        if before.item_id == log && !before.is_empty() {
            assert_eq!(
                after, before,
                "the first bank must retain its plain log, not just its custom carrier"
            );
        }
    }
    assert_eq!(
        state.block_entities[&(second[0], second[1], second[2])].slots[0].count,
        6,
        "both the raw and fuel logs must come from the unreserved source"
    );
}

#[test]
fn charcoal_review_two_logs_leave_a_complete_active_stone_cook() {
    let (mut state, worker, _) = setup();
    let worker = state.entities.slot_of(worker).unwrap();
    let id = state
        .entities
        .row(worker)
        .villager
        .as_ref()
        .unwrap()
        .settlement
        .unwrap();
    cancel_pending(&mut state, id).unwrap();
    let (log, stick, cobble, stone, charcoal) = (
        item(&state, "oak_log"),
        item(&state, "stick"),
        item(&state, "cobblestone"),
        item(&state, "stone"),
        item(&state, "charcoal"),
    );
    let slots = &mut state.block_entities.get_mut(&CHEST).unwrap().slots;
    slots[..3].clone_from_slice(&[
        ItemStack::new(log, 2),
        ItemStack::new(stick, 1),
        ItemStack::new(cobble, 1),
    ]);
    start_bill(&mut state, id, &[("minecraft:stone", 1)]);
    produce_stone(&mut state, id, &[worker], 1);
    assert_eq!(
        bank(&state, id, stone),
        1,
        "active masonry must get a full cook"
    );
    assert_eq!(
        bank(&state, id, stick),
        1,
        "the lamp stick is not furnace fuel"
    );
    assert_eq!(
        bank(&state, id, log),
        1,
        "one log remains after supplying masonry"
    );
    assert_eq!(
        bank(&state, id, charcoal),
        0,
        "charcoal waits for more burn time"
    );
    state.block_entities.get_mut(&CHEST).unwrap().slots[4] = ItemStack::new(log, 2);
    produce_until(&mut state, id, &[worker], |state| {
        bank(state, id, charcoal) == 1
    });
    assert_eq!(
        bank(&state, id, charcoal),
        1,
        "lamps use new surplus without waiting for the stone to be placed"
    );
}

#[test]
fn autonomous_house_lamps_use_collected_charcoal_without_starving_stone() {
    for (wood, masonry) in [("birch_log", false), ("oak_log", true)] {
        let (mut state, worker, _) = setup();
        let worker = state.entities.slot_of(worker).unwrap();
        let id = state
            .entities
            .row(worker)
            .villager
            .as_ref()
            .unwrap()
            .settlement
            .unwrap();
        cancel_pending(&mut state, id).unwrap();
        let (log, cobble, wool, torch, charcoal, stone) = (
            item(&state, wood),
            item(&state, "cobblestone"),
            item(&state, "white_wool"),
            item(&state, "torch"),
            item(&state, "charcoal"),
            item(&state, "stone"),
        );
        let slots = &mut state.block_entities.get_mut(&CHEST).unwrap().slots;
        slots.fill(ItemStack::EMPTY);
        slots[..5].clone_from_slice(&[
            ItemStack::new(log, 64),
            ItemStack::new(log, 64),
            ItemStack::new(cobble, 64),
            ItemStack::new(cobble, 64),
            ItemStack::new(wool, 8),
        ]);
        if masonry {
            start_bill(&mut state, id, &[("minecraft:stone", 1)]);
        }
        let house = blueprints::get(&state.registry, "house")
            .unwrap()
            .level(1)
            .unwrap();
        let lamps = house
            .materials
            .iter()
            .find(|&&(item, _)| item == torch)
            .unwrap()
            .1;
        let funded = |state: &TickState| {
            funded_variant(
                state,
                id,
                &house.materials,
                &executor::source_images(state, id),
            )
            .is_some()
        };
        assert!(!funded(&state), "housing starts without lamp materials");
        produce_until(&mut state, id, &[worker], |state| {
            bank(state, id, charcoal) > 0 && (!masonry || bank(state, id, stone) > 0)
        });
        assert_eq!(
            bank(&state, id, charcoal),
            lamps.div_ceil(4) as i32,
            "{wood}: collect the native furnace's charcoal in the town bank"
        );
        assert!(
            funded(&state),
            "{wood}: the collected charcoal must fund the House's unchanged torch bill"
        );
        assert_eq!(
            bank(&state, id, stone),
            i32::from(masonry),
            "{wood}: the shared furnace must also supply active masonry"
        );
    }
}

fn fetch_bricks(
    state: &mut TickState,
    id: SettlementId,
    handle: &str,
    builder: EntitySlot,
    bricks: u32,
) {
    let source = executor::source_images(state, id)
        .into_iter()
        .find_map(|image| match image.endpoint {
            super::super::inventory::Endpoint::Container { position, .. } => Some(position),
            _ => None,
        })
        .unwrap();
    arrive(state, builder, source);
    let uuid = state.entities.row(builder).uuid;
    executor::fetch(state, uuid, handle, executor::Pickup::bank(source), bricks).unwrap();
}

#[test]
fn smelting_bricks_unblocks_strict_joint_house_funding() {
    let (mut state, worker, _) = setup();
    let worker = state.entities.slot_of(worker).unwrap();
    let id = state
        .entities
        .row(worker)
        .villager
        .as_ref()
        .unwrap()
        .settlement
        .unwrap();
    state
        .block_entities
        .get_mut(&CHEST)
        .unwrap()
        .slots
        .fill(ItemStack::EMPTY);
    tests::fund_at(&mut state, CHEST, "house", 1);
    let coal = item(&state, "coal");
    let cobble = item(&state, "cobblestone");
    let bricks = item(&state, "stone_bricks");
    let stone = item(&state, "stone");
    let slots = &mut state.block_entities.get_mut(&CHEST).unwrap().slots;
    slots[25] = ItemStack::new(cobble, 60);
    slots[26] = ItemStack::new(coal, 3);
    assert_eq!(buildable(&state, id, "house"), Ok(()));
    let handle = start_bill(&mut state, id, &[("minecraft:stone_bricks", 5)]);
    let builder = resident(&mut state, id, VillagerProfession::Builder);
    tests::bind_project(&mut state, id, &handle, builder);
    assert_eq!(
        buildable(&state, id, "house"),
        Err("not enough: promised to another project".into())
    );
    let original = counts(&state);
    assert!(
        super::super::construction_crafting::craft(
            &state,
            stone,
            &executor::source_images(&state, id)
        )
        .is_none()
    );
    produce_stone(&mut state, id, &[worker], 8);
    if bank(&state, id, stone) >= 8 {
        fetch_bricks(&mut state, id, &handle, builder, bricks);
    }
    assert_eq!(
        buildable(&state, id, "house"),
        Ok(()),
        "stone output must unblock joint house funding without abandoning the project"
    );
    assert!(access::projects_of(&state.settlements, id).any(|project| project.structure == handle));
    let mut expected = original;
    *expected.get_mut(&cobble).unwrap() -= 8;
    *expected.get_mut(&coal).unwrap() -= 1;
    expected.insert(bricks, 8);
    assert_eq!(
        counts(&state),
        expected,
        "whole batches consume eight cobblestone and one fuel"
    );
    assert_eq!(
        bank(&state, id, bricks),
        3,
        "builder keeps five and returns the grid surplus to stock"
    );
}

#[test]
fn smelting_needs_active_demand_and_shares_the_exact_gap_across_tenders() {
    let (mut state, worker, _) = setup();
    let worker = state.entities.slot_of(worker).unwrap();
    let id = state
        .entities
        .row(worker)
        .villager
        .as_ref()
        .unwrap()
        .settlement
        .unwrap();
    let other = resident(&mut state, id, VillagerProfession::None);
    let cobble = item(&state, "cobblestone");
    let stone = item(&state, "stone");
    let bricks = item(&state, "stone_bricks");
    state.block_entities.get_mut(&CHEST).unwrap().slots[0] = ItemStack::EMPTY;
    let original = counts(&state);
    for slot in [worker, other] {
        assert!(tend(&mut state, slot).is_none(), "no active stone project");
    }
    assert_eq!(counts(&state), original);
    assert!(
        state.block_entities[&FURNACE]
            .slots
            .iter()
            .all(ItemStack::is_empty)
    );
    start_bill(
        &mut state,
        id,
        &[("minecraft:stone", 2), ("minecraft:stone_bricks", 4)],
    );
    let stock = &mut state.block_entities.get_mut(&CHEST).unwrap().slots;
    stock[3] = ItemStack::new(stone, 1);
    stock[4] = ItemStack::new(bricks, 4);
    let before = bank(&state, id, cobble);
    state.tick += 1;
    for slot in [worker, other] {
        arrive(&mut state, slot, [CHEST.0, CHEST.1, CHEST.2]);
        assert!(tend(&mut state, slot).is_none());
    }
    assert_eq!(
        bank(&state, id, cobble),
        before - 1,
        "same-tick workers share a single uncovered stone unit"
    );
    produce_stone(&mut state, id, &[worker, other], 2);
    assert_eq!(bank(&state, id, stone), 2);
    assert_eq!(
        counts(&state)[&stone],
        2,
        "stock and every in-flight slot sum to exactly the bill"
    );
    assert_eq!(counts(&state)[&cobble], before - 1);
}

#[test]
fn smelting_uses_stocked_stairs_walls_and_bricks_before_expanding_batches() {
    let (mut state, worker, _) = setup();
    let worker = state.entities.slot_of(worker).unwrap();
    let id = state
        .entities
        .row(worker)
        .villager
        .as_ref()
        .unwrap()
        .settlement
        .unwrap();
    let (stone, cobble, bricks, stairs, wall, coal) = (
        item(&state, "stone"),
        item(&state, "cobblestone"),
        item(&state, "stone_bricks"),
        item(&state, "stone_brick_stairs"),
        item(&state, "stone_brick_wall"),
        item(&state, "coal"),
    );
    state.block_entities.get_mut(&CHEST).unwrap().slots[..7].clone_from_slice(&[
        ItemStack::EMPTY,
        ItemStack::new(coal, 3),
        ItemStack::new(cobble, 64),
        ItemStack::new(stone, 2),
        ItemStack::new(bricks, 5),
        ItemStack::new(stairs, 1),
        ItemStack::new(wall, 1),
    ]);
    start_bill(
        &mut state,
        id,
        &[
            ("minecraft:stone_brick_stairs", 5),
            ("minecraft:stone_brick_wall", 7),
        ],
    );
    // Four stairs and six walls each need six bricks. Five bricks already
    // exist: two 4→4 batches leave surplus, not a third per-line batch.
    let bill = joint_active_bill(&state, id).unwrap();
    let funded = |state: &TickState| {
        super::super::construction_crafting::can_fund(
            state,
            &bill,
            &executor::source_images(state, id),
        )
    };
    assert!(!funded(&state));
    let mut expected = counts(&state);
    produce_stone(&mut state, id, &[worker], 8);
    assert!(
        funded(&state),
        "stairs and walls alone must request stone for their common brick input"
    );
    *expected.get_mut(&cobble).unwrap() -= 6;
    *expected.get_mut(&coal).unwrap() -= 1;
    *expected.get_mut(&stone).unwrap() += 6;
    assert_eq!(counts(&state), expected, "pay for exactly six more stone");
}

#[test]
fn smelting_prefers_charcoal_in_another_bank_and_refuses_bill_fuel() {
    let (mut state, worker, _) = setup();
    let worker = state.entities.slot_of(worker).unwrap();
    let id = state
        .entities
        .row(worker)
        .villager
        .as_ref()
        .unwrap()
        .settlement
        .unwrap();
    let (door, planks, spare, charcoal, stone, cobble) = (
        item(&state, "oak_door"),
        item(&state, "oak_planks"),
        item(&state, "blaze_rod"),
        item(&state, "charcoal"),
        item(&state, "stone"),
        item(&state, "cobblestone"),
    );
    state.block_entities.get_mut(&CHEST).unwrap().slots[..4].clone_from_slice(&[
        ItemStack::new(door, 1),
        ItemStack::new(planks, 4),
        ItemStack::new(cobble, 8),
        ItemStack::EMPTY,
    ]);
    start_bill(
        &mut state,
        id,
        &[
            ("minecraft:stone", 1),
            ("minecraft:oak_door", 1),
            ("minecraft:oak_fence", 3),
        ],
    );
    let before = counts(&state);
    assert!(tend(&mut state, worker).is_none());
    assert_eq!(counts(&state), before);
    assert!(
        state
            .entities
            .row(worker)
            .villager
            .as_ref()
            .unwrap()
            .smelting
            .is_none(),
        "with only billed door and planks (a missing fence ingredient), do not even fetch cobblestone"
    );

    state.block_entities.get_mut(&CHEST).unwrap().slots[3] = ItemStack::new(spare, 1);
    let second = [8, 201, 5];
    let chest = crate::settlements::allocator::tests::block(&state, "minecraft:chest", &[]);
    state
        .world
        .set_block(second[0], second[1], second[2], chest);
    let mut slots = vec![ItemStack::EMPTY; 27];
    slots[0] = ItemStack::new(charcoal, 1);
    state.block_entities.insert(
        (second[0], second[1], second[2]),
        crate::tick::BlockEntityState {
            slots,
            furnace: None,
        },
    );
    state
        .settlements
        .get_mut(id)
        .unwrap()
        .buildings
        .values_mut()
        .next()
        .unwrap()
        .work_points
        .push(second);
    let mut expected = counts(&state);
    produce_stone(&mut state, id, &[worker], 1);
    expected.remove(&charcoal);
    *expected.get_mut(&cobble).unwrap() -= 1;
    expected.insert(stone, 1);
    assert_eq!(
        counts(&state),
        expected,
        "reachable charcoal wins over nearer spare fuel and every bill input is retained"
    );
}

#[test]
fn smelting_spends_surplus_coal_while_unplaced_torches_stay_funded() {
    let (mut state, worker, _) = setup();
    let worker = state.entities.slot_of(worker).unwrap();
    let id = state
        .entities
        .row(worker)
        .villager
        .as_ref()
        .unwrap()
        .settlement
        .unwrap();
    let stone = item(&state, "stone");
    let bricks = item(&state, "stone_bricks");
    let coal = item(&state, "coal");
    let cobble = item(&state, "cobblestone");
    let torch = item(&state, "torch");
    let planks = item(&state, "oak_planks");
    state.block_entities.get_mut(&CHEST).unwrap().slots[..4].clone_from_slice(&[
        ItemStack::new(planks, 4),
        ItemStack::new(coal, 3),
        ItemStack::new(cobble, 8),
        ItemStack::EMPTY,
    ]);
    start_bill(
        &mut state,
        id,
        &[("minecraft:torch", 5), ("minecraft:stone_bricks", 8)],
    );
    let bill = joint_active_bill(&state, id).unwrap();
    let mut expected = counts(&state);
    assert_eq!(bank(&state, id, torch), 0);
    produce_stone(&mut state, id, &[worker], 8);
    let stock = executor::source_images(&state, id);
    assert!(
        super::super::construction_crafting::can_fund(&state, &bill, &stock),
        "surplus coal must smelt eight stone without spending the two coal needed by five unplaced torches"
    );
    assert_eq!(bank(&state, id, coal), 2);
    expected.remove(&cobble);
    *expected.get_mut(&coal).unwrap() -= 1;
    expected.insert(stone, 8);
    assert_eq!(counts(&state), expected);
    assert!(super::super::construction_crafting::can_fund(
        &state,
        &[(bricks, 8), (torch, 5)],
        &stock
    ));
}

#[test]
fn smelting_larger_masonry_bill_stalls_at_the_unplaced_torch_reservation() {
    let (mut state, worker, _) = setup();
    let worker = state.entities.slot_of(worker).unwrap();
    let id = state
        .entities
        .row(worker)
        .villager
        .as_ref()
        .unwrap()
        .settlement
        .unwrap();
    let (stone, coal, cobble, torch, planks) = (
        item(&state, "stone"),
        item(&state, "coal"),
        item(&state, "cobblestone"),
        item(&state, "torch"),
        item(&state, "oak_planks"),
    );
    // Two planks pay for the sticks; neither they nor the two coal for
    // unplaced torches are surplus. The third coal can cook only eight stone.
    state.block_entities.get_mut(&CHEST).unwrap().slots[..3].clone_from_slice(&[
        ItemStack::new(planks, 2),
        ItemStack::new(coal, 3),
        ItemStack::new(cobble, 24),
    ]);
    start_bill(
        &mut state,
        id,
        &[("minecraft:stone_bricks", 24), ("minecraft:torch", 5)],
    );
    let bill = joint_active_bill(&state, id).unwrap();
    let mut expected = counts(&state);
    produce_stone(&mut state, id, &[worker], 24);
    assert_eq!(bank(&state, id, stone), 8);
    assert_eq!(bank(&state, id, coal), 2);
    let furnace = &state.block_entities[&FURNACE];
    assert!(
        furnace.slots.iter().all(ItemStack::is_empty),
        "the stalled batch remainder returns to storage instead of locking the furnace"
    );
    assert_eq!(
        bank(&state, id, cobble),
        16,
        "the uncooked remainder is back in the bank"
    );
    let stock = executor::source_images(&state, id);
    assert!(super::super::construction_crafting::can_fund(
        &state,
        &[(torch, 5)],
        &stock
    ));
    assert!(!super::super::construction_crafting::can_fund(
        &state, &bill, &stock
    ));
    assert_eq!(
        needed_gatherer(&state, id),
        None,
        "the material planner does not yet request fuel"
    );
    *expected.get_mut(&coal).unwrap() -= 1;
    *expected.get_mut(&cobble).unwrap() -= 8;
    expected.insert(stone, 8);
    assert_eq!(counts(&state), expected);

    // Supply only the missing fuel externally to isolate the cause of the stall.
    state.block_entities.get_mut(&CHEST).unwrap().slots[1] = ItemStack::new(coal, 4);
    produce_stone(&mut state, id, &[worker], 24);
    assert!(super::super::construction_crafting::can_fund(
        &state,
        &bill,
        &executor::source_images(&state, id)
    ));
    expected.remove(&cobble);
    expected.insert(stone, 24);
    assert_eq!(counts(&state), expected);
}

#[test]
fn cancelling_the_bill_returns_the_batch_remainder() {
    use mc_inventory::furnace::INPUT;

    let (mut state, worker, _) = setup();
    let worker = state.entities.slot_of(worker).unwrap();
    let id = state
        .entities
        .row(worker)
        .villager
        .as_ref()
        .unwrap()
        .settlement
        .unwrap();
    let (cobble, coal) = (item(&state, "cobblestone"), item(&state, "coal"));
    state.block_entities.get_mut(&CHEST).unwrap().slots[..3].clone_from_slice(&[
        ItemStack::new(cobble, 8),
        ItemStack::new(coal, 1),
        ItemStack::EMPTY,
    ]);
    let handle = start_bill(&mut state, id, &[("minecraft:stone", 8)]);
    let step = |state: &mut TickState| {
        if let Some(at) = tend(state, worker) {
            arrive(state, worker, [at.x, at.y, at.z]);
        }
    };
    let chunks: rustc_hash::FxHashSet<_> = crate::villager::smelting::owned_furnaces(&state, id)
        .map(|[x, _, z]| mc_world::ChunkPos {
            x: x.div_euclid(16),
            z: z.div_euclid(16),
        })
        .collect();
    state.world.set_block_only_chunks(chunks.clone());
    for _ in 0..8 {
        step(&mut state);
    }
    assert_eq!(
        state.block_entities[&FURNACE].slots[INPUT],
        ItemStack::new(cobble, 8),
        "the whole batch is placed before the bill is cancelled"
    );
    let mut writes = Vec::new();
    for &chunk in &chunks {
        crate::tick::tick_furnaces(&mut state, &mut writes, Some((chunk, 400)));
    }
    for (at, raw) in writes.drain(..) {
        state.world.set_block_catch_up(at.x, at.y, at.z, raw);
    }
    state.world.fold_overlay();
    let cooked = 8 - state.block_entities[&FURNACE].slots[INPUT].count;
    assert!(
        (1..8).contains(&cooked),
        "part of the batch cooked before the cancel: {cooked}"
    );
    super::cancel_project(&mut state, id, &handle).unwrap();
    for _ in 0..16 {
        step(&mut state);
    }
    assert!(
        state.block_entities[&FURNACE].slots[INPUT].is_empty(),
        "the cancelled bill's uncooked remainder leaves the furnace"
    );
    assert_eq!(
        bank(&state, id, cobble),
        8 - cooked,
        "the uncooked remainder is back in the bank"
    );
}

#[test]
fn smelting_reserves_bill_fuel_by_plain_identity_not_modelled_stacks() {
    let (mut state, worker, _) = setup();
    let worker = state.entities.slot_of(worker).unwrap();
    let id = state
        .entities
        .row(worker)
        .villager
        .as_ref()
        .unwrap()
        .settlement
        .unwrap();
    let (sticks, coal, cobble, stone, torch) = (
        item(&state, "stick"),
        item(&state, "coal"),
        item(&state, "cobblestone"),
        item(&state, "stone"),
        item(&state, "torch"),
    );
    let plain = |state: &TickState, item: u32| -> i32 {
        executor::source_images(state, id)
            .iter()
            .flat_map(|image| &image.slots)
            .filter(|stack| stack.item_id == item && stack.item_model.is_none())
            .map(|stack| stack.count)
            .sum()
    };
    let mut modelled = ItemStack::new(sticks, 2);
    modelled.item_model = Some(
        mc_data::Identifier::parse("test:custom_stick")
            .unwrap()
            .into(),
    );
    state.block_entities.get_mut(&CHEST).unwrap().slots[..4].clone_from_slice(&[
        ItemStack::new(sticks, 2),
        modelled,
        ItemStack::new(coal, 2),
        ItemStack::new(cobble, 8),
    ]);
    start_bill(
        &mut state,
        id,
        &[("minecraft:stone", 8), ("minecraft:torch", 5)],
    );
    assert_eq!(
        stone_demand(&state, id, stone),
        Some(8),
        "the active bill still needs eight smelted stone"
    );
    assert!(super::super::construction_crafting::can_fund(
        &state,
        &[(torch, 5)],
        &executor::source_images(&state, id),
    ));
    let before = counts(&state);
    for _ in 0..16 {
        assert!(tend(&mut state, worker).is_none());
        state.tick += 1;
    }
    assert_eq!(
        plain(&state, sticks),
        2,
        "the modelled twin is not surplus: both plain sticks belong to the torch bill"
    );
    assert_eq!(
        bank(&state, id, stone),
        0,
        "no surplus fuel exists, so no stone is smelted"
    );
    assert_eq!(counts(&state), before, "nothing moves without surplus fuel");

    // One extra coal is real surplus: it smelts the stone while the bill's
    // own coal and every plain stick stay reserved.
    state.block_entities.get_mut(&CHEST).unwrap().slots[4] = ItemStack::new(coal, 1);
    let mut expected = counts(&state);
    produce_stone(&mut state, id, &[worker], 8);
    expected.remove(&cobble);
    *expected.get_mut(&coal).unwrap() -= 1;
    expected.insert(stone, 8);
    assert_eq!(counts(&state), expected);
    assert_eq!(plain(&state, sticks), 2);
}

#[test]
fn smelting_returns_stone_supplies_and_waits_when_the_active_bill_is_unreadable() {
    use crate::villager::smelting::{Phase, Product};

    let (mut state, worker, _) = setup();
    let worker = state.entities.slot_of(worker).unwrap();
    let id = state
        .entities
        .row(worker)
        .villager
        .as_ref()
        .unwrap()
        .settlement
        .unwrap();
    state.block_entities.get_mut(&CHEST).unwrap().slots[0] = ItemStack::EMPTY;
    start_bill(&mut state, id, &[("minecraft:stone", 2)]);
    let cobble = item(&state, "cobblestone");
    let coal = item(&state, "coal");
    let original = counts(&state);
    let task = |state: &TickState| {
        state
            .entities
            .row(worker)
            .villager
            .as_ref()
            .unwrap()
            .smelting
    };
    assert!(tend(&mut state, worker).is_none());
    let load = task(&state).unwrap();
    assert_eq!((load.product, load.phase), (Product::Stone, Phase::Load));
    assert_eq!(bank(&state, id, cobble), original[&cobble] - 2);
    state.tick += 1;
    assert!(tend(&mut state, worker).is_none());
    assert_eq!(bank(&state, id, coal), original[&coal] - 1);

    let plugins = std::mem::take(&mut state.plugins);
    assert!(joint_active_bill(&state, id).is_none());
    // Demand is warm this tick: the live fuel guard must reject the load
    // before the next demand refresh notices the unreadable bill.
    assert!(tend(&mut state, worker).is_none());
    assert_eq!(bank(&state, id, coal), original[&coal]);
    assert_eq!(bank(&state, id, cobble), original[&cobble]);
    state.tick += 1;
    assert!(tend(&mut state, worker).is_none());
    assert!(task(&state).is_none());
    assert!(
        state.block_entities[&FURNACE]
            .slots
            .iter()
            .all(ItemStack::is_empty)
    );
    assert_eq!(counts(&state), original);

    state.plugins = plugins;
    state.tick += 1;
    produce_stone(&mut state, id, &[worker], 2);
    let mut expected = original;
    *expected.get_mut(&coal).unwrap() -= 1;
    *expected.get_mut(&cobble).unwrap() -= 2;
    expected.insert(item(&state, "stone"), 2);
    assert_eq!(counts(&state), expected);
}

#[test]
fn smelting_rounds_explicit_bricks_and_derived_bricks_together() {
    let (mut state, worker, _) = setup();
    let worker = state.entities.slot_of(worker).unwrap();
    let id = state
        .entities
        .row(worker)
        .villager
        .as_ref()
        .unwrap()
        .settlement
        .unwrap();
    let (stone, bricks, cobble, coal) = (
        item(&state, "stone"),
        item(&state, "stone_bricks"),
        item(&state, "cobblestone"),
        item(&state, "coal"),
    );
    let slots = &mut state.block_entities.get_mut(&CHEST).unwrap().slots;
    slots[0] = ItemStack::new(bricks, 1);
    slots[2] = ItemStack::new(cobble, 16);
    start_bill(
        &mut state,
        id,
        &[
            ("minecraft:stone_bricks", 2),
            ("minecraft:stone_brick_stairs", 1),
        ],
    );
    // Two direct bricks + six stairs inputs - one stocked brick = seven:
    // two grid batches, not separately rounded direct and derived batches.
    let mut expected = counts(&state);
    produce_stone(&mut state, id, &[worker], 8);
    assert_eq!(bank(&state, id, stone), 8);
    *expected.get_mut(&cobble).unwrap() -= 8;
    *expected.get_mut(&coal).unwrap() -= 1;
    expected.insert(stone, 8);
    assert_eq!(counts(&state), expected);
    assert!(super::super::construction_crafting::can_fund(
        &state,
        &joint_active_bill(&state, id).unwrap(),
        &executor::source_images(&state, id),
    ));
}

#[test]
fn smelting_keeps_iron_running_when_an_active_bill_is_unreadable() {
    use crate::villager::smelting::Product;
    let (mut state, worker, _) = setup();
    let worker = state.entities.slot_of(worker).unwrap();
    let id = state
        .entities
        .row(worker)
        .villager
        .as_ref()
        .unwrap()
        .settlement
        .unwrap();
    start_bill(&mut state, id, &[("minecraft:stone", 2)]);
    state.plugins = Default::default();
    assert!(joint_active_bill(&state, id).is_none());
    let coal = item(&state, "coal");
    let banked = bank(&state, id, coal);
    assert!(tend(&mut state, worker).is_none());
    assert_eq!(
        state
            .entities
            .row(worker)
            .villager
            .as_ref()
            .unwrap()
            .smelting
            .unwrap()
            .product,
        Product::Iron
    );
    state.tick += 1;
    assert!(tend(&mut state, worker).is_none());
    assert_eq!(
        bank(&state, id, coal),
        banked - 1,
        "the ordinary fenced iron supply still loads paid fuel"
    );
}

#[test]
fn smelting_iron_and_stone_race_for_one_furnace_without_losing_custody() {
    use crate::villager::smelting::{Phase, Product};
    use mc_inventory::furnace::{FUEL, INPUT, OUTPUT};
    for stone_wins in [false, true] {
        let (mut state, iron_worker, _) = setup();
        let iron_worker = state.entities.slot_of(iron_worker).unwrap();
        let id = state
            .entities
            .row(iron_worker)
            .villager
            .as_ref()
            .unwrap()
            .settlement
            .unwrap();
        let stone_worker = resident(&mut state, id, VillagerProfession::None);
        start_bill(&mut state, id, &[("minecraft:stone", 3)]);
        let raw = item(&state, "raw_iron");
        let cobble = item(&state, "cobblestone");
        let coal = item(&state, "coal");
        let task =
            |state: &TickState, slot| state.entities.row(slot).villager.as_ref().unwrap().smelting;
        let original = counts(&state);
        for (slot, product) in [(iron_worker, Product::Iron), (stone_worker, Product::Stone)] {
            assert!(tend(&mut state, slot).is_none());
            let load = task(&state, slot).unwrap();
            assert_eq!(
                (load.product, load.phase, load.furnace),
                (product, Phase::Load, [FURNACE.0, FURNACE.1, FURNACE.2])
            );
        }
        assert_eq!(bank(&state, id, raw), 7, "iron claims two units");
        assert_eq!(
            bank(&state, id, cobble),
            5,
            "stone independently claims three units that tick"
        );
        state.tick += 1;
        for slot in [iron_worker, stone_worker] {
            assert!(tend(&mut state, slot).is_none());
            arrive(&mut state, slot, [FURNACE.0, FURNACE.1, FURNACE.2]);
        }
        assert_eq!(bank(&state, id, coal), 1, "both tenders fetched real fuel");
        let (winner, loser, input, units, output) = if stone_wins {
            (stone_worker, iron_worker, cobble, 3, item(&state, "stone"))
        } else {
            (
                iron_worker,
                stone_worker,
                raw,
                2,
                item(&state, "iron_ingot"),
            )
        };
        state.tick += 1;
        assert!(tend(&mut state, winner).is_none());
        let inserted = state.block_entities[&FURNACE].slots.clone();
        assert_eq!(inserted[INPUT], ItemStack::new(input, units));
        assert_eq!(inserted[FUEL], ItemStack::new(coal, 1));
        let route = tend(&mut state, loser).expect("the losing tender must return its supplies");
        assert_eq!([route.x, route.y, route.z], [CHEST.0, CHEST.1, CHEST.2]);
        assert_eq!(task(&state, loser).unwrap().phase, Phase::Deliver);
        assert_eq!(
            state.block_entities[&FURNACE].slots, inserted,
            "the loser cannot mix batches or insert extra fuel"
        );
        arrive(&mut state, loser, [route.x, route.y, route.z]);
        assert!(tend(&mut state, loser).is_none());
        assert!(task(&state, loser).is_none());
        assert_eq!(bank(&state, id, coal), 2);
        assert_eq!(
            counts(&state),
            original,
            "all named stacks survive the same-tick race"
        );

        let chunk = mc_world::ChunkPos { x: 0, z: 0 };
        state
            .world
            .set_block_only_chunks([chunk].into_iter().collect());
        crate::tick::tick_furnaces(&mut state, &mut Vec::new(), Some((chunk, 600)));
        assert_eq!(
            state.block_entities[&FURNACE].slots[OUTPUT],
            ItemStack::new(output, units)
        );
        let mut expected = original;
        *expected.get_mut(&input).unwrap() -= units;
        *expected.get_mut(&coal).unwrap() -= 1;
        expected.insert(output, units);
        assert_eq!(counts(&state), expected);
    }
}

/// Run only on a disposable copy of run 2 (not a CI fixture). The driver
/// supplies arrivals and a work shift; transfers, cooking, the Builder's
/// actual haul, and the planner admission are the native production paths.
#[test]
#[ignore = "requires the retained run-2 world at checkpoint 309939"]
fn run2_actual_house_admission_after_stone_smelting() {
    let path = |name| std::path::PathBuf::from(std::env::var_os(name).expect(name));
    let mut config = crate::CoreConfig::new(path("SPAIN_COPY_WORLD"), 100);
    config.vanilla_data_dir =
        Some(std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../data/vanilla"));
    config.plugin_directory = Some(path("SPAIN_RUN_PLUGINS"));
    let store = Arc::new(
        mc_world::native::NativeStore::open_checked(
            &config.world_dir,
            crate::native_checkpoint::native_identity(&config),
        )
        .unwrap(),
    );
    let mut registry =
        crate::registry::CoreRegistry::load(config.vanilla_data_dir.as_deref()).unwrap();
    crate::plugin_startup::apply(
        &mut registry,
        &mc_plugin_host::DeploymentContribution::default(),
        None,
        &[],
    )
    .unwrap();
    let registry = Arc::new(registry);
    let mut recovered = crate::native_checkpoint::recover_with_reader(
        &config,
        Arc::clone(&registry),
        store.checkpoint_reader().unwrap(),
    )
    .unwrap();
    assert_eq!(recovered.manifest.tick, 309939);
    let dimension = crate::dimensions::Dimension::Overworld;
    let replay = recovered.dimensions.remove(&dimension).unwrap();
    let mut state = crate::core::load_dimension_state(
        &config,
        registry,
        dimension,
        &recovered.manifest,
        replay,
        store,
        &recovered.checkpoint.globals,
        None,
    )
    .unwrap();
    state.native_globals = recovered.checkpoint.globals;
    crate::settlements::persistence::finish_recovery(&mut state).unwrap();
    let id = SettlementId(1);
    let record = state.settlements.get(id).unwrap();
    let mut wants = rustc_hash::FxHashMap::default();
    let mut want = |x: i32, z: i32| {
        wants.insert(mc_world::ChunkPos { x, z }, 0);
    };
    for building in record.buildings.values() {
        for x in building.bounds.min[0].div_euclid(16)..=building.bounds.max[0].div_euclid(16) {
            for z in building.bounds.min[2].div_euclid(16)..=building.bounds.max[2].div_euclid(16) {
                want(x, z);
            }
        }
    }
    if let Some([x, _, z]) = record.bootstrap_storage {
        want(x.div_euclid(16), z.div_euclid(16));
    }
    for slot in residents(&state, id) {
        let p = state.entities.pos(slot);
        want(
            (p[0].floor() as i32).div_euclid(16),
            (p[2].floor() as i32).div_euclid(16),
        );
    }
    state.world.ensure_blocking(&wants);
    crate::tick::sync_chunk_block_entities(&mut state);
    assert_eq!(state.tick, 309939);
    assert_eq!(state.settlements.member_count(id), 16);
    let project = access::projects_of(&state.settlements, id)
        .next()
        .unwrap()
        .clone();
    assert_eq!(project.blueprint, "spanish_fortress");
    let builder = state
        .entities
        .slot_of_uuid(project.builder.unwrap().0)
        .unwrap();
    let bricks = item(&state, "stone_bricks");
    let stone = item(&state, "stone");
    let cobble = item(&state, "cobblestone");
    assert_eq!(bank(&state, id, stone), 0);
    assert_eq!(bank(&state, id, bricks), 0);
    assert_eq!(bank(&state, id, cobble), 2605);
    assert_eq!(
        crate::villager::smelting::owned_furnaces(&state, id).count(),
        9
    );
    let before = buildable(&state, id, "spanish_house");
    assert_eq!(
        before,
        Err("not enough: promised to another project".into())
    );
    let worker = residents(&state, id)
        .find(|&slot| {
            let row = state.entities.row(slot);
            state.entities.body(slot).alive
                && row.villager.as_ref().is_some_and(|worker| {
                    worker.age >= 0
                        && worker.conversion_time.is_none()
                        && worker.smelting.is_none()
                        && matches!(
                            worker.data.profession,
                            VillagerProfession::None
                                | VillagerProfession::Shepherd
                                | VillagerProfession::Miner
                        )
                        && !crate::settlements::economy::worker_reserved(&state, Some(id), row.uuid)
                })
        })
        .expect("an existing eligible tender");
    let resident = state.entities.row_mut(worker).villager.as_mut().unwrap();
    resident.activity = Activity::Work;
    resident.sleeping = false;
    state.day_time = 3000;
    let original = counts(&state);
    produce_stone(&mut state, id, &[worker], 24);
    let banked_stone = bank(&state, id, stone);
    if banked_stone >= 24 {
        fetch_bricks(&mut state, id, &project.structure, builder, bricks);
    }
    let after = buildable(&state, id, "spanish_house");
    let final_counts = counts(&state);
    let changes: BTreeMap<_, _> = original
        .keys()
        .chain(final_counts.keys())
        .filter_map(|id| {
            let delta =
                final_counts.get(id).copied().unwrap_or(0) - original.get(id).copied().unwrap_or(0);
            (delta != 0).then(|| (state.registry.items.name_of(*id).unwrap().as_str(), delta))
        })
        .collect();
    println!(
        "run2 checkpoint=309939 population=16 tender={} banked_stone={banked_stone} custody_delta={changes:?} admission_before={before:?} admission_after={after:?}",
        state.entities.row(worker).uuid
    );
    assert_eq!(
        after,
        Ok(()),
        "run-2 joint house funding must be admitted with the paid fortress still active"
    );
    assert_eq!(banked_stone, 24);
    assert_eq!(
        changes,
        BTreeMap::from([
            ("minecraft:cobblestone", -24),
            ("minecraft:coal", -3),
            ("minecraft:stone_bricks", 24),
        ]),
        "the same paid process must preserve all wooden construction stock"
    );
    assert!(
        access::projects_of(&state.settlements, id)
            .any(|active| active.structure == project.structure)
    );
}
