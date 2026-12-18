//! Compare dense and indexed discovery inside the real redstone phase.
//! Ground-item winner expectations come from Java's section traversal.
use super::*;
use crate::bees::tests::{item, mob, place};
use crate::boundary::PlayerInput;
use crate::entities::EntityStore;
use mc_domain::ConnectionId;
use std::cell::Cell;
use std::sync::LazyLock;
use std::time::{Duration, Instant};

thread_local! {
    pub(crate) static DENSE: Cell<bool> = const { Cell::new(false) };
}

/// Former pull_into_hopper search, including the cold read before geometry.
pub(crate) fn dense_vehicle(state: &TickState, above: BlockPos) -> Option<EntitySlot> {
    state.entities.slots().find(|slot| {
        let body = state.entities.body(*slot);
        let row = state.entities.row(*slot);
        let p = state.entities.pos(*slot);
        body.alive
            && row.entity_life.vehicle.as_ref().is_some_and(|v| {
                v.kind != crate::vehicles::VehicleKind::Wagon && !v.slots.is_empty()
            })
            && (p[0] - f64::from(above.x) - 0.5).abs() <= 0.75
            && (p[2] - f64::from(above.z) - 0.5).abs() <= 0.75
            && p[1] >= f64::from(above.y) - 0.5
            && p[1] <= f64::from(above.y) + 1.0
    })
}

const EDGE: BlockPos = BlockPos { x: 0, y: 64, z: 0 };
const ORIGIN: ChunkPos = ChunkPos { x: 0, z: 0 };
const NEIGHBOUR: ChunkPos = ChunkPos { x: -1, z: -1 };
const PLAYER: ChunkPos = ChunkPos { x: 16, z: 16 };
const INACTIVE: ChunkPos = ChunkPos { x: 40, z: 40 };
const EVICTED: ChunkPos = ChunkPos { x: 48, z: 48 };

fn fixture(far: usize) -> TickState {
    static REGISTRY: LazyLock<Arc<CoreRegistry>> =
        LazyLock::new(|| Arc::new(CoreRegistry::load(None).unwrap()));
    let mut state = TickState::new(
        Arc::clone(&REGISTRY),
        crate::horde_bench::flat_world(&REGISTRY),
        0,
        512,
    );
    state.gamerules.insert("spawn_mobs".into(), "false".into());
    state
        .world
        .ensure_blocking(&[(ORIGIN, 0)].into_iter().collect());
    let connection = ConnectionId(1);
    crate::tick::run_tick(
        &mut state,
        &[PlayerInput::Join {
            connection,
            uuid: uuid::Uuid::from_u128(1),
            name: "hopper".into(),
            permission_level: 0,
        }],
    );
    // Load only the fixture columns. All observations use 16/16, with the
    // hopper at the player's southwest simulation corner and no forced ticket.
    let mut wanted = [ORIGIN, NEIGHBOUR, PLAYER, INACTIVE, EVICTED]
        .into_iter()
        .map(|p| (p, 0))
        .collect::<rustc_hash::FxHashMap<_, _>>();
    state.world.ensure_blocking(&wanted);
    let player = state.connections.entity_of(connection).unwrap();
    state.entities.set_pos(
        state.entities.slot_of(player).unwrap(),
        [264.5, 64.0, 264.5],
    );
    state.config_sim_distance = 16;
    state.config_view_distance = 16;
    let kinds = [
        "minecraft:hoglin",
        "minecraft:zombified_piglin",
        "minecraft:cow",
        "minecraft:piglin",
    ]
    .map(|name| {
        state
            .registry
            .entity_types
            .id_of(&Identifier::parse(name).unwrap())
            .unwrap()
    });
    for i in 0..far {
        let chunk = if i % 2 == 0 { INACTIVE } else { EVICTED };
        let x = f64::from(chunk.x * 16) + (i / 2 % 14) as f64 + 1.0;
        let z = f64::from(chunk.z * 16) + (i / 28 % 14) as f64 + 1.0;
        state.spawn_mob(kinds[i % kinds.len()], [x, 64.0, z], 20.0);
    }
    wanted.remove(&EVICTED);
    assert!(state.world.evict_outside(&wanted).contains(&EVICTED));
    state.refresh_active_chunks(state.tick + 1);
    assert!(state.world.is_active(0, 0));
    assert!(state.world.has_chunk(-1, -1) && !state.world.is_active(-1, -1));
    assert!(state.world.has_chunk(40, 40) && !state.world.is_active(40, 40));
    assert!(!state.world.has_chunk(48, 48));
    state
}

fn hopper(s: &mut TickState, pos: BlockPos) {
    place(s, pos, "minecraft:hopper");
    register(s, pos);
}

fn cart(s: &mut TickState, pos: [f64; 3], stack: ItemStack) -> EntityId {
    let id = mob(s, "minecraft:chest_minecart", pos);
    let slot = s.entities.slot_of(id).unwrap();
    s.entities
        .row_mut(slot)
        .entity_life
        .vehicle
        .as_mut()
        .unwrap()
        .slots[0] = stack;
    id
}

fn phase(s: &mut TickState, dense: bool) -> Duration {
    s.tick += 1;
    s.world.refresh_active_clock(s.tick);
    s.opaque_changes.clear();
    s.appearance_changed.clear();
    s.entities.take_touched();
    let mut writes = Vec::new();
    let mut spawned = Vec::new();
    DENSE.set(dense);
    let start = Instant::now();
    crate::redstone::run(s, &mut writes, &mut spawned);
    let elapsed = start.elapsed();
    DENSE.set(false);
    assert!(writes.is_empty() && spawned.is_empty());
    s.world.fold_overlay();
    elapsed
}

fn compare([a, b]: &mut [TickState; 2]) {
    assert_eq!(
        a.redstone_containers.cooldowns,
        b.redstone_containers.cooldowns
    );
    assert_eq!(
        a.redstone_containers.sleeping,
        b.redstone_containers.sleeping
    );
    assert_eq!(a.merge_consumed_items, b.merge_consumed_items);
    assert_eq!(a.appearance_changed, b.appearance_changed);
    assert_eq!(a.opaque_changes, b.opaque_changes);
    assert_eq!(a.entities.take_touched(), b.entities.take_touched());
    let touched = a.block_entities.take_journal_touched();
    assert_eq!(touched, b.block_entities.take_journal_touched());
    assert_eq!(a.redstone_containers.hoppers, b.redstone_containers.hoppers);
    for cell in &a.redstone_containers.hoppers {
        assert_eq!(a.block_entities[cell].slots, b.block_entities[cell].slots);
    }
    // Advance each arm's own post-image baseline for the next hopper pass.
    for s in [a, b] {
        for &cell in &touched {
            let record = &s.block_entities[&cell];
            s.journaled_block_entities
                .insert(cell, (record.slots.clone(), record.furnace_image()));
        }
    }
}

fn same_entities([a, b]: &[TickState; 2]) {
    assert_eq!(a.entities.len(), b.entities.len());
    for slot in a.entities.slots() {
        assert_eq!(a.entities.body(slot), b.entities.body(slot));
        assert_eq!(a.entities.pos(slot), b.entities.pos(slot));
        assert_eq!(a.entities.vel(slot), b.entities.vel(slot));
        assert_eq!(a.entities.row(slot), b.entities.row(slot));
    }
}

#[test]
fn first_cart_after_compaction_precedes_ground_and_only_the_winner_rolls_loot() {
    let mut pair = [fixture(8), fixture(8)];
    for (arm, s) in pair.iter_mut().enumerate() {
        hopper(s, EDGE);
        let hole = mob(s, "minecraft:cow", [7.0, 64.0, 7.0]);
        let later = cart(s, [-0.25, 64.5, -0.25], ItemStack::EMPTY);
        let later_slot = s.entities.slot_of(later).unwrap();
        let v = s
            .entities
            .row_mut(later_slot)
            .entity_life
            .vehicle
            .as_mut()
            .unwrap();
        v.loot_table = Some(Identifier::parse("minecraft:chests/abandoned_mineshaft").unwrap());
        v.loot_seed = -17;
        let apple = item(s, "minecraft:apple", 3);
        spawn_item_entity(s, [0.5, 65.0, 0.5], apple);
        let stone = item(s, "minecraft:stone", 2).with_custom_name("first");
        let first = cart(s, [1.25, 66.0, 1.25], stone.clone());
        s.remove_entity(s.entities.slot_of(hole).unwrap());
        phase(s, arm == 0);
        let mut one = stone;
        one.count = 1;
        assert_eq!(s.block_entities[&key(EDGE)].slots[0], one);
        assert!(s.merge_consumed_items.is_empty());
        assert_eq!(
            s.entities
                .row(later_slot)
                .entity_life
                .vehicle
                .as_ref()
                .unwrap()
                .loot_seed,
            -17
        );
        s.entities
            .set_pos(s.entities.slot_of(first).unwrap(), [33.0, 65.0, 33.0]);
    }
    compare(&mut pair);
    same_entities(&pair);
    for _ in 0..8 {
        for (arm, s) in pair.iter_mut().enumerate() {
            phase(s, arm == 0);
        }
        compare(&mut pair);
    }
    same_entities(&pair);
    let s = &pair[1];
    let second = dense_vehicle(s, BlockPos { y: 65, ..EDGE }).unwrap();
    let v = s.entities.row(second).entity_life.vehicle.as_ref().unwrap();
    assert!(v.loot_table.is_none());
    assert!(v.slots.iter().any(|stack| !stack.is_empty()));
    assert!(s.merge_consumed_items.is_empty());
}

#[test]
fn sleeping_hopper_collects_first_item_across_negative_chunk_edge() {
    let mut s = fixture(0);
    let player = s.connections.entity_of(ConnectionId(1)).unwrap();
    s.entities
        .set_pos(s.entities.slot_of(player).unwrap(), [0.5, 64.0, 0.5]);
    s.refresh_active_chunks(s.tick + 1);
    hopper(&mut s, EDGE);
    for _ in 0..4 {
        crate::tick::run_tick(&mut s, &[]);
    }
    assert!(s.redstone_containers.sleeping.contains(&key(EDGE)));
    let stone = item(&s, "minecraft:stone", 2);
    let id = spawn_item_entity(&mut s, [-0.0625, 65.5, -0.0625], stone.clone());
    crate::tick::test_item_motion_phase(&mut s);
    phase(&mut s, false);
    assert_eq!(
        s.block_entities[&key(EDGE)].slots[0],
        stone,
        "first item must wake and enter hopper"
    );
    assert_eq!(s.commit_merge_effects().3, [id]);
}

#[test]
fn sleeping_hopper_wakes_for_overlapping_first_items_on_every_horizontal_edge() {
    let cases = [
        (0, 0, -0.0625, 0.5),
        (0, 0, 1.0625, 0.5),
        (0, 0, 0.5, -0.0625),
        (0, 0, 0.5, 1.0625),
        (0, 0, -0.0625, -0.0625),
        (0, 0, -0.0625, 1.0625),
        (0, 0, 1.0625, -0.0625),
        (0, 0, 1.0625, 1.0625),
        (-16, -16, -16.0625, -16.0625),
        (-16, -16, -14.9375, -14.9375),
    ];
    for (x, z, item_x, item_z) in cases {
        let mut s = fixture(0);
        let player = s.connections.entity_of(ConnectionId(1)).unwrap();
        s.entities.set_pos(
            s.entities.slot_of(player).unwrap(),
            [f64::from(x) + 0.5, 64.0, f64::from(z) + 0.5],
        );
        let chunks = (-2..=0)
            .flat_map(|cx| (-2..=0).map(move |cz| (ChunkPos { x: cx, z: cz }, 0)))
            .collect();
        s.world.ensure_blocking(&chunks);
        s.refresh_active_chunks(s.tick + 1);
        let pos = BlockPos { x, y: 64, z };
        hopper(&mut s, pos);
        phase(&mut s, false);
        assert!(
            s.redstone_containers.sleeping.contains(&key(pos)),
            "case {x} {z} {item_x} {item_z}"
        );
        let stack = item(&s, "minecraft:stone", 2);
        let id = spawn_item_entity(&mut s, [item_x, 65.5, item_z], stack.clone());
        crate::tick::test_item_motion_phase(&mut s);
        phase(&mut s, false);
        assert_eq!(
            s.block_entities[&key(pos)].slots[0],
            stack,
            "case {x} {z} {item_x} {item_z}"
        );
        assert_eq!(s.commit_merge_effects().3, [id]);
    }
}

#[test]
fn item_wake_is_local_and_excludes_exact_horizontal_tangency() {
    let mut containers = ContainerState::default();
    for x in -1000..1000 {
        containers.sleeping.insert((x * 4, 64, 40));
    }
    containers.sleeping.insert((0, 64, 0));
    let count = containers.sleeping.len();
    for pos in [
        [-0.125, 65.5, 0.5],
        [1.125, 65.5, 0.5],
        [0.5, 65.5, -0.125],
        [0.5, 65.5, 1.125],
        [20.0, 65.5, 20.0],
    ] {
        item_moved(&mut containers, pos);
        assert_eq!(containers.sleeping.len(), count, "position {pos:?}");
    }
    item_moved(&mut containers, [-0.0625, 65.5, -0.0625]);
    assert!(!containers.sleeping.contains(&(0, 64, 0)));
    assert_eq!(containers.sleeping.len(), count - 1);
    // The two by two horizontal candidates and two heights bound this to
    // eight BTreeSet removals regardless of the 2,000 remote hoppers.
}

#[test]
fn sleeping_hopper_collects_first_item_overlapping_lower_suction_corner() {
    let mut s = fixture(0);
    let player = s.connections.entity_of(ConnectionId(1)).unwrap();
    s.entities
        .set_pos(s.entities.slot_of(player).unwrap(), [0.5, 64.0, 0.5]);
    s.refresh_active_chunks(s.tick + 1);
    hopper(&mut s, EDGE);
    phase(&mut s, false);
    assert!(s.redstone_containers.sleeping.contains(&key(EDGE)));
    let stack = item(&s, "minecraft:stone", 2);
    let id = spawn_item_entity(&mut s, [-0.0625, 64.74, -0.0625], stack.clone());
    crate::tick::test_item_motion_phase(&mut s);
    assert!(!s.redstone_containers.sleeping.contains(&key(EDGE)));
    phase(&mut s, false);
    assert_eq!(s.block_entities[&key(EDGE)].slots[0], stack);
    assert_eq!(s.commit_merge_effects().3, [id]);
}

#[test]
fn hopper_lower_suction_intersects_full_width_with_strict_boundaries() {
    let cases = [
        ([-0.0625, 64.70, -0.0625], true),
        ([-0.0625, 64.70, 1.0625], true),
        ([1.0625, 64.70, -0.0625], true),
        ([1.0625, 64.70, 1.0625], true),
        ([0.5, 64.4375, 0.5], false),
        ([0.5, 64.437501, 0.5], true),
        ([-0.125, 64.70, 0.5], false),
        ([1.125, 64.70, 0.5], false),
        ([0.5, 64.70, -0.125], false),
        ([0.5, 64.70, 1.125], false),
        ([-0.125, 64.70, -0.0625], false),
    ];
    for (at, expected) in cases {
        let mut s = fixture(0);
        let player = s.connections.entity_of(ConnectionId(1)).unwrap();
        s.entities
            .set_pos(s.entities.slot_of(player).unwrap(), [0.5, 64.0, 0.5]);
        s.refresh_active_chunks(s.tick + 1);
        hopper(&mut s, EDGE);
        phase(&mut s, false);
        assert!(s.redstone_containers.sleeping.contains(&key(EDGE)));
        let stack = item(&s, "minecraft:stone", 2);
        let id = spawn_item_entity(&mut s, at, stack.clone());
        // Keep the item at the exact boundary while invoking the real suction
        // phase; movement is separately exercised by the sleeping-corner test.
        inventory_changed(&mut s.redstone_containers, EDGE);
        phase(&mut s, false);
        if expected {
            assert_eq!(s.block_entities[&key(EDGE)].slots[0], stack, "at {at:?}");
            assert_eq!(s.commit_merge_effects().3, [id], "at {at:?}");
        } else {
            assert!(
                s.block_entities[&key(EDGE)].slots[0].is_empty(),
                "at {at:?}"
            );
            assert!(s.entities.slot_of(id).is_some(), "at {at:?}");
        }
    }
}

#[test]
fn sleeping_hopper_leaves_tangent_item_until_it_enters() {
    for (x, z) in [
        (-0.125, 0.5),
        (1.125, 0.5),
        (0.5, -0.125),
        (0.5, 1.125),
        (-0.125, -0.125),
        (-2.0, -2.0),
    ] {
        let mut s = fixture(0);
        let player = s.connections.entity_of(ConnectionId(1)).unwrap();
        s.entities
            .set_pos(s.entities.slot_of(player).unwrap(), [0.5, 64.0, 0.5]);
        s.refresh_active_chunks(s.tick + 1);
        hopper(&mut s, EDGE);
        phase(&mut s, false);
        assert!(s.redstone_containers.sleeping.contains(&key(EDGE)));
        let stack = item(&s, "minecraft:stone", 2);
        let id = spawn_item_entity(&mut s, [x, 65.5, z], stack.clone());
        crate::tick::test_item_motion_phase(&mut s);
        assert!(
            s.redstone_containers.sleeping.contains(&key(EDGE)),
            "position {x} {z}"
        );
        phase(&mut s, false);
        assert!(s.block_entities[&key(EDGE)].slots[0].is_empty());
        assert!(s.entities.slot_of(id).is_some());
        s.entities
            .set_pos(s.entities.slot_of(id).unwrap(), [-0.0625, 65.5, -0.0625]);
        crate::tick::test_item_motion_phase(&mut s);
        phase(&mut s, false);
        assert_eq!(s.block_entities[&key(EDGE)].slots[0], stack);
        assert_eq!(s.commit_merge_effects().3, [id]);
    }
}

#[test]
fn sleeping_hopper_preserves_both_distinct_items_across_sides_and_spawn_order() {
    for (cross_chunk, reverse) in [(false, false), (false, true), (true, false), (true, true)] {
        let mut s = fixture(0);
        let player = s.connections.entity_of(ConnectionId(1)).unwrap();
        s.entities
            .set_pos(s.entities.slot_of(player).unwrap(), [0.5, 64.0, 0.5]);
        s.refresh_active_chunks(s.tick + 1);
        hopper(&mut s, EDGE);
        phase(&mut s, false);
        assert!(s.redstone_containers.sleeping.contains(&key(EDGE)));
        let stone = item(&s, "minecraft:stone", 2);
        let apple = item(&s, "minecraft:apple", 3);
        let filler = item(&s, "minecraft:dirt", 64);
        s.block_entities.get_mut(&key(EDGE)).unwrap().slots[..4].fill(filler.clone());
        let outside = if cross_chunk { -0.0625 } else { 0.25 };
        let drops = [
            ([outside, 65.5, outside], stone.clone()),
            ([0.75, 65.5, 0.75], apple.clone()),
        ];
        let order = if reverse { [1, 0] } else { [0, 1] };
        let mut ids = Vec::new();
        for index in order {
            ids.push(spawn_item_entity(
                &mut s,
                drops[index].0,
                drops[index].1.clone(),
            ));
        }
        crate::tick::test_item_motion_phase(&mut s);
        phase(&mut s, false);
        let first = s.commit_merge_effects().3;
        assert_eq!(first.len(), 1);
        let remaining = ids.iter().copied().find(|id| *id != first[0]).unwrap();
        assert!(s.entities.slot_of(remaining).is_some());
        let first_stack = s.block_entities[&key(EDGE)].slots[4].clone();
        assert!(first_stack == stone || first_stack == apple);
        assert!(
            s.block_entities[&key(EDGE)].slots[..4]
                .iter()
                .all(|slot| *slot == filler)
        );
        s.block_entities.get_mut(&key(EDGE)).unwrap().slots[4] = ItemStack::EMPTY;
        inventory_changed(&mut s.redstone_containers, EDGE);
        for _ in 0..8 {
            phase(&mut s, false);
        }
        assert_eq!(s.commit_merge_effects().3, [remaining]);
        let second_stack = &s.block_entities[&key(EDGE)].slots[4];
        assert!(
            (first_stack == stone && second_stack == &apple)
                || (first_stack == apple && second_stack == &stone)
        );
    }
}

#[test]
fn woken_hopper_observes_transfer_and_takes_cross_chunk_drop_before_bowl_drop() {
    let mut pair = [fixture(8), fixture(8)];
    for (arm, s) in pair.iter_mut().enumerate() {
        hopper(s, EDGE);
        let stone = item(s, "minecraft:stone", 2);
        // Tangency alone must not wake a sleeping hopper into a transfer.
        spawn_item_entity(s, [-0.125, 65.0, 0.5], stone.clone());
        let hole = mob(s, "minecraft:cow", [7.0, 64.0, 7.0]);
        let crossing = spawn_item_entity(s, [-0.0625, 65.0, -0.0625], stone.clone());
        let mut other = EntityStore::default();
        let transferred = s.entities.transfer_to(
            s.entities.slot_of(crossing).unwrap(),
            &mut other,
            [0.5, 65.0, 0.5],
            [0.0; 2],
        );
        phase(s, arm == 0);
        assert!(s.redstone_containers.sleeping.contains(&key(EDGE)));
        assert!(s.merge_consumed_items.is_empty());
        other.transfer_to(
            transferred,
            &mut s.entities,
            [-0.0625, 65.0, -0.0625],
            [0.0; 2],
        );
        for i in 0..8 {
            spawn_item_entity(s, [40.5 + f64::from(i), 65.0, 40.5], stone.clone());
        }
        let apple = item(s, "minecraft:apple", 4).with_custom_name("bowl");
        let bowl = spawn_item_entity(s, [0.5, 64.6875, 0.5], apple.clone());
        s.remove_entity(s.entities.slot_of(hole).unwrap());
        item_moved(&mut s.redstone_containers, [0.5, 64.6875, 0.5]);
        phase(s, arm == 0);
        // Section X=-1 takes precedence over the bowl's X=0.
        assert_eq!(s.block_entities[&key(EDGE)].slots[0], stone);
        assert!(
            s.merge_consumed_items
                .contains(&s.entities.slot_of_any(crossing).unwrap())
        );
        assert!(
            !s.merge_consumed_items
                .contains(&s.entities.slot_of_any(bowl).unwrap())
        );
        assert_eq!(s.commit_merge_effects().3, [crossing]);
        for _ in 0..8 {
            phase(s, arm == 0);
        }
        assert_eq!(s.block_entities[&key(EDGE)].slots[1], apple);
        assert_eq!(s.commit_merge_effects().3, [bowl]);
    }
    compare(&mut pair);
    same_entities(&pair);
}

#[test]
fn partial_suction_across_the_seam_leaves_the_same_named_drop_in_both_searches() {
    let mut pair = [fixture(0), fixture(0)];
    for (arm, s) in pair.iter_mut().enumerate() {
        hopper(s, EDGE);
        let stone = item(s, "minecraft:stone", 64).with_custom_name("seam");
        let slots = &mut s.block_entities.get_mut(&key(EDGE)).unwrap().slots;
        slots.fill(stone.clone());
        slots[4].count = 62;
        // Enough unrelated drops to exercise the chunk index, not the item list.
        for i in 0..8 {
            spawn_item_entity(s, [40.5 + f64::from(i), 65.0, 40.5], stone.clone());
        }
        let mut drop = stone.clone();
        drop.count = 5;
        let id = spawn_item_entity(s, [-0.0625, 65.0, -0.0625], drop.clone());
        phase(s, arm == 0);
        assert_eq!(s.block_entities[&key(EDGE)].slots[4], stone);
        assert!(s.commit_merge_effects().3.is_empty());
        let row = s.entities.row(s.entities.slot_of(id).unwrap());
        drop.count = 3;
        assert_eq!(row.item.as_ref().unwrap().full_stack(), drop);
        assert_eq!(row.appearance.item.as_ref(), Some(&drop));
        assert!(s.appearance_changed.contains(&id));
    }
    compare(&mut pair);
    same_entities(&pair);
}

#[test]
fn ground_item_suction_follows_java_section_order_and_preserves_the_other_drop() {
    #[derive(Clone, Copy, Debug)]
    enum Move {
        None,
        Compact,
        Within,
        Reenter,
    }

    let mut mismatches = Vec::new();
    for indexed in [false, true] {
        let mut s = fixture(0);
        s.world.ensure_blocking(
            &[
                ChunkPos { x: -1, z: 0 },
                ChunkPos { x: 1, z: 0 },
                ChunkPos { x: 0, z: -1 },
            ]
            .into_iter()
            .map(|chunk| (chunk, 0))
            .collect(),
        );
        let player = s.connections.entity_of(ConnectionId(1)).unwrap();
        s.entities
            .set_pos(s.entities.slot_of(player).unwrap(), [248.5, 64.0, 248.5]);
        s.refresh_active_chunks(s.tick + 1);
        let stone = item(&s, "minecraft:stone", 1);
        if indexed {
            for i in 0..8 {
                spawn_item_entity(&mut s, [40.5 + f64::from(i), 65.0, 40.5], stone.clone());
            }
        }
        let filler = item(&s, "minecraft:cobblestone", 64);
        let drops = [
            item(&s, "minecraft:iron_ingot", 1),
            item(&s, "minecraft:gold_ingot", 1),
        ];
        let mut check = |pos: BlockPos,
                         feet: [[f64; 3]; 2],
                         order: [usize; 2],
                         movement,
                         winner: usize| {
            hopper(&mut s, pos);
            s.block_entities.get_mut(&key(pos)).unwrap().slots[..4].fill(filler.clone());
            let hole = matches!(movement, Move::Compact)
                .then(|| mob(&mut s, "minecraft:cow", [7.0, 64.0, 7.0]));
            let mut ids = order.map(|i| spawn_item_entity(&mut s, feet[i], drops[i].clone()));
            if order[0] == 1 {
                ids.swap(0, 1);
            }
            match movement {
                Move::Compact => s.remove_entity(s.entities.slot_of(hole.unwrap()).unwrap()),
                Move::Within | Move::Reenter => {
                    let iron = s.entities.slot_of(ids[0]).unwrap();
                    let [x, y, z] = s.entities.pos(iron);
                    let offset = if matches!(movement, Move::Reenter) {
                        -2.0
                    } else {
                        0.25
                    };
                    s.entities.set_pos(iron, [x, y + offset, z]);
                    s.entities.set_pos(iron, [x, y, z]);
                }
                Move::None => {}
            }
            phase(&mut s, false);
            let removed = s.commit_merge_effects().3;
            let chosen = &s.block_entities[&key(pos)].slots[4];
            let remaining = ids.map(|id| {
                s.entities
                    .slot_of(id)
                    .map(|slot| s.entities.row(slot).item.as_ref().unwrap().full_stack())
            });
            let mut expected = [None, None];
            expected[1 - winner] = Some(drops[1 - winner].clone());
            if *chosen != drops[winner] || removed != [ids[winner]] || remaining != expected {
                mismatches.push(format!(
                    "{pos:?} indexed={indexed} {movement:?}: wanted {} removed {:?}, got {} removed {removed:?}; remaining {:?}",
                    drops[winner].item_id,
                    ids[winner],
                    chosen.item_id,
                    remaining.map(|drop| drop.map(|stack| (stack.item_id, stack.count))),
                ));
            }
            for id in ids {
                if let Some(slot) = s.entities.slot_of(id) {
                    s.remove_entity(slot);
                }
            }
        };

        for x in [-1i32, 0, 15, 16] {
            for (z, cross, order, movement, winner) in [
                (2, true, [0, 1], Move::None, 0),
                (4, true, [1, 0], Move::None, 0),
                (6, false, [0, 1], Move::None, 0),
                (8, false, [1, 0], Move::None, 1),
                (10, false, [0, 1], Move::Compact, 0),
                (12, false, [0, 1], Move::Within, 0),
                (14, false, [0, 1], Move::Reenter, 1),
            ] {
                let local = f64::from(x);
                let feet = match (x.rem_euclid(16), cross) {
                    (15, true) => [local + 0.5, local + 1.05],
                    (0, true) => [local - 0.05, local + 0.5],
                    _ => [local + 0.25, local + 0.75],
                };
                check(
                    BlockPos { x, z, ..EDGE },
                    feet.map(|x| [x, 65.0, f64::from(z) + 0.5]),
                    order,
                    movement,
                    winner,
                );
            }
        }

        // Java's packed section key puts Z=0 before Z=-1 within the same X.
        check(
            BlockPos { x: 7, ..EDGE },
            [[7.5, 65.0, -0.05], [7.5, 65.0, 0.5]],
            [0, 1],
            Move::None,
            1,
        );
        // Y=3 (bowl) precedes Y=4 (above) within the same X/Z.
        check(
            BlockPos { y: 63, ..EDGE },
            [[0.5, 63.8, 0.5], [0.5, 64.5, 0.5]],
            [1, 0],
            Move::None,
            0,
        );
    }
    assert!(mismatches.is_empty(), "{}", mismatches.join("\n"));
}

#[test]
#[ignore = "paired instrumented redstone phase; run alone on the pinned core test binary"]
fn friends_hopper_radius_micro() {
    const WARM: usize = 8;
    const SAMPLES: usize = 128;
    const HOPPERS: usize = 8;
    for far in [0, 2048, 4096, 8192] {
        let mut pair = [fixture(far), fixture(far)];
        let mut movers = [Vec::new(), Vec::new()];
        for (s, moving) in pair.iter_mut().zip(&mut movers) {
            let stack = item(s, "minecraft:apple", 64);
            for i in 0..HOPPERS as i32 {
                let x = (i % 4) * 4;
                let z = (i / 4) * 4;
                hopper(s, BlockPos { x, z, ..EDGE });
                let mut pos = [f64::from(x) + 0.5, 65.0, f64::from(z) + 0.5];
                if i < 2 {
                    cart(s, pos, stack.clone());
                } else {
                    // A moving drop just outside the bowl wakes a poll but
                    // cannot be taken. Two carts deliver on their normal clock.
                    pos[0] += 1.0;
                    let id = spawn_item_entity(s, pos, stack.clone());
                    moving.push((s.entities.slot_of(id).unwrap(), pos));
                }
            }
        }
        let mut ns = [[0u128; SAMPLES]; 2];
        let mut cold_reads = [0; 2];
        for tick in 0..WARM + SAMPLES {
            for arm in [tick % 2, 1 - tick % 2] {
                let s = &mut pair[arm];
                for &(slot, mut pos) in &movers[arm] {
                    pos[0] += (tick % 2) as f64 * 0.125;
                    s.entities.set_pos(slot, pos);
                    item_moved(&mut s.redstone_containers, pos);
                }
                // Process-wide instrumentation in EntityStore::row. Sample
                // only in this isolated micro, never in the parallel tests.
                crate::entities::take_cold_row_reads();
                let elapsed = phase(s, arm == 0);
                let reads = crate::entities::take_cold_row_reads();
                if tick >= WARM {
                    ns[arm][tick - WARM] = elapsed.as_nanos();
                    cold_reads[arm] += reads;
                }
            }
            compare(&mut pair);
            let s = &pair[1];
            assert_eq!(s.redstone_containers.sleeping.len(), HOPPERS - 2);
            assert_eq!(
                s.block_entities[&key(EDGE)].slots[0].count,
                (tick / 8 + 1) as i32
            );
            assert!(s.merge_consumed_items.is_empty());
        }
        same_entities(&pair);
        let quantiles = ns.map(|mut times| {
            times.sort_unstable();
            [50usize, 95, 99, 100].map(|q| times[(SAMPLES * q).div_ceil(100) - 1])
        });
        eprintln!(
            "friends_hopper_radius_micro phase=redstone cfg_test=true view=16 sim=16 players=1 hoppers={HOPPERS} misses_per_tick=6 far_resident_inactive={} far_evicted={} samples={SAMPLES} dense_indexed_cold_reads={cold_reads:?} dense_indexed_p50_p95_p99_max_ns={quantiles:?}",
            far / 2,
            far / 2
        );
    }
}
