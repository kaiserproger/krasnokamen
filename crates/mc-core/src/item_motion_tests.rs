use super::flat_player_fixture;
use crate::boundary::{BlockPos, EntityView, PlayerInput};
use crate::tick::{TickState, run_tick};
use mc_data::{Identifier, ItemStack};
use mc_domain::{ConnectionId, DigAction, EntityId};
use mc_physics::{Aabb, BlockMaterial, EntityBody, Vec3};

struct Material(BlockMaterial);
impl mc_physics::BlockSampler for Material {
    fn material_at(&self, _: i32, _: i32, _: i32) -> BlockMaterial {
        self.0
    }
}
fn body(velocity: Vec3) -> EntityBody {
    EntityBody {
        position: Vec3::new(0.5, 4.0, 0.5),
        velocity,
        aabb: Aabb {
            half_width: 0.125,
            height: 0.25,
        },
        on_ground: false,
    }
}
fn stack(state: &TickState, name: &str, count: i32) -> ItemStack {
    ItemStack::new(
        state
            .registry
            .items
            .id_of(&Identifier::parse(format!("minecraft:{name}")).unwrap())
            .unwrap(),
        count,
    )
}

#[test]
fn item_motion_air_preserves_launch_velocity_and_integrates_gravity() {
    let next = crate::item_motion::step(
        body(Vec3::new(6.0, 2.0, -4.0)),
        &Material(BlockMaterial::Air),
        false,
        (EntityId(1), 0),
    );
    assert!((next.position.x - 0.8).abs() < 1e-8);
    assert!((next.position.y - 4.06).abs() < 1e-8);
    assert!((next.position.z - 0.3).abs() < 1e-8);
    assert!((next.velocity.x - 5.88).abs() < 1e-8);
    assert!((next.velocity.y - 1.176).abs() < 1e-8);
}

#[test]
fn item_no_gravity_preserves_vertical_launch_and_fluid_buoyancy() {
    let air = Material(BlockMaterial::Air);
    let entity_tick = (EntityId(1), 0);
    let still = crate::item_motion::step(body(Vec3::ZERO), &air, true, entity_tick);
    assert_eq!(still.position.y, 4.0);
    let launched =
        crate::item_motion::step(body(Vec3::new(0.0, 2.0, 0.0)), &air, true, entity_tick);
    assert!((launched.position.y - 4.1).abs() < 1e-8);
    assert!((launched.velocity.y - 1.96).abs() < 1e-8);
    let water = Material(BlockMaterial::Water);
    let floating = crate::item_motion::step(body(Vec3::ZERO), &water, true, entity_tick);
    assert!(floating.position.y > 4.0 && floating.velocity.y > 0.0);
}

#[test]
fn item_motion_water_retains_pull_momentum_and_only_lifts_slow_items() {
    let water = Material(BlockMaterial::Water);
    let entity_tick = (EntityId(1), 0);
    let launched =
        crate::item_motion::step(body(Vec3::new(8.0, 4.0, -2.0)), &water, false, entity_tick);
    assert!((launched.position.x - 0.896).abs() < 1e-8);
    assert!((launched.position.y - 4.2).abs() < 1e-8);
    assert!((launched.velocity.x - 8.0 * 0.99 * 0.98).abs() < 1e-8);
    assert!((launched.velocity.y - 3.92).abs() < 1e-8);
    let floating = crate::item_motion::step(body(Vec3::ZERO), &water, false, entity_tick);
    assert!(floating.position.y > 4.0 && floating.velocity.y > 0.0);
}

fn q_drop_before_physics(state: &mut TickState) -> EntityView {
    // Q is admitted while paused, so the published spawn is sampled before its
    // first physics step, just as block and death loot are at tick commit.
    state.tick_control.set_frozen(true);
    let (out, _, _) = run_tick(
        state,
        &[PlayerInput::DropSelected {
            connection: ConnectionId(1),
            whole_stack: false,
        }],
    );
    let [id] = out.changes.entities_spawned.as_slice() else {
        panic!(
            "expected one Q-drop, got {:?}",
            out.changes.entities_spawned
        );
    };
    out.snapshot
        .entities
        .get(*id)
        .expect("published Q-drop")
        .clone()
}

fn trace_drop(
    state: &mut TickState,
    source: &str,
    spawn: EntityView,
) -> ([f64; 3], f64, EntityView) {
    let id = spawn.id;
    let mut peak = spawn.position[1];
    let mut previous = spawn.position;
    let mut first_delta = [0.0; 3];
    let mut last = spawn;
    for tick in 0..=30 {
        let delta = std::array::from_fn(|axis| last.position[axis] - previous[axis]);
        peak = peak.max(last.position[1]);
        if tick == 1 {
            first_delta = delta;
        }
        if tick <= 4 || matches!(tick, 8 | 12 | 20 | 30) {
            let velocity = last.velocity.map(|v| v / 20.0);
            eprintln!(
                "{source} tick={tick:02} pos={:.5?} v/block_per_tick={velocity:.5?} \
                 delta={delta:.5?} grounded={}",
                last.position, last.on_ground
            );
        }
        if tick == 30 {
            break;
        }
        previous = last.position;
        let (out, _, _) = run_tick(state, &[]);
        last = out
            .snapshot
            .entities
            .get(id)
            .unwrap_or_else(|| panic!("{source}: item {id:?} disappeared on tick {}", tick + 1))
            .clone();
    }
    eprintln!("{source} peak_y={peak:.5}");
    (first_delta, peak, last)
}

fn recover_drop(state: &mut TickState, actor: EntityId, item_id: u32, last: EntityView) {
    let actor_slot = state.entities.slot_of(actor).unwrap();
    state.entities.set_pos(actor_slot, last.position);
    for _ in 0..12 {
        run_tick(state, &[]);
    }
    assert!(
        state.entities.slot_of(last.id).is_none(),
        "item must be collected"
    );
    assert_eq!(
        state.players[&actor]
            .inventory
            .slots
            .iter()
            .filter(|s| s.item_id == item_id)
            .map(|s| s.count)
            .sum::<i32>(),
        2,
        "the Q-drop must return exactly the one debited item"
    );
}

#[test]
fn item_motion_q_throw_travels_forward_lands_then_can_be_picked_up() {
    let (mut state, actor, pos) = flat_player_fixture();
    state.gamerules.insert("spawn_mobs".into(), "false".into());
    let item = stack(&state, "dirt", 2);
    let actor_slot = state.entities.slot_of(actor).unwrap();
    state.entities.set_rot(actor_slot, -90.0, -30.0);
    state.players.get_mut(&actor).unwrap().inventory.slots[0] = item.clone();
    let spawn = q_drop_before_physics(&mut state);
    let slot = state.entities.slot_of(spawn.id).unwrap();
    assert_eq!(state.entities.body(slot).pickup_delay, 40);
    assert_eq!(spawn.appearance.item, Some(ItemStack::new(item.item_id, 1)));
    assert_eq!(state.players[&actor].inventory.slots[0].count, 1);
    let launch_y = spawn.position[1];
    assert!((launch_y - pos[1] - 1.32).abs() < 1e-5);
    state.tick_control.set_frozen(false);
    let (first, peak, last) = trace_drop(&mut state, "Q/-30deg", spawn);
    // Stock look throw: 0.3 along the look vector, +0.1 vertical with
    // triangular jitter ±0.1, then the first dry tick subtracts 0.04.
    assert!((0.11..0.31).contains(&first[1]), "{first:?}");
    assert!(
        (0.23..0.29).contains(&first[0]) && first[2].abs() < 0.021,
        "{first:?}"
    );
    // Even without air drag the largest stock vertical launch adds at most
    // 0.31 + 0.27 + ... + 0.03 = 1.36 blocks before it starts falling.
    assert!((0.0..=1.360_001).contains(&(peak - launch_y)) && peak > launch_y);
    assert!(last.position[0] > pos[0] + 2.0);
    assert!((last.position[1] - pos[1]).abs() < 1e-6 && last.on_ground);
    recover_drop(&mut state, actor, item.item_id, last);
}

#[test]
fn item_first_motion_respects_authored_lifetime_before_pickup() {
    let (mut state, actor, _) = flat_player_fixture();
    state.gamerules.insert("spawn_mobs".into(), "false".into());
    let summon = |age: i32, delay: u32| PlayerInput::Command {
        connection: ConnectionId(1),
        command: format!(
            "summon minecraft:item ~ ~ ~ {{Item:{{id:'minecraft:diamond',count:1}},Age:{age}s,PickupDelay:{delay}s}}"
        ),
        permission_level: 4,
    };
    let (output, _, _) = run_tick(
        &mut state,
        &[summon(5999, 1), summon(-32768, 32767), summon(12, 3)],
    );
    let [expired, infinite, ordinary] = output.changes.entities_spawned[..] else {
        panic!("expected three summoned items");
    };
    assert!(output.changes.entities_removed.contains(&expired));
    assert!(state.entities.slot_of_any(expired).is_none());
    assert!(
        state.players[&actor]
            .inventory
            .slots
            .iter()
            .all(ItemStack::is_empty)
    );
    let clocks = |id| {
        let slot = state.entities.slot_of(id).unwrap();
        (
            state.entities.row(slot).age,
            state.entities.body(slot).pickup_delay,
        )
    };
    assert_eq!(clocks(infinite), (crate::entities::ITEM_AGE_NEVER, 32767));
    assert_eq!(clocks(ordinary), (13, 2));
}

#[test]
fn item_motion_block_drop_lands_near_its_block_and_keeps_custody() {
    let (mut state, actor, pos) = flat_player_fixture();
    state.gamerules.insert("spawn_mobs".into(), "false".into());
    state.registry = std::sync::Arc::new(
        crate::registry::CoreRegistry::load(Some(
            &std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../data/vanilla"),
        ))
        .unwrap(),
    );
    let block = state
        .registry
        .blocks
        .block(&Identifier::parse("minecraft:dirt").unwrap())
        .unwrap()
        .default
        .0;
    let at = BlockPos {
        x: pos[0] as i32 + 3,
        y: pos[1] as i32 + 1,
        z: pos[2] as i32,
    };
    state.world.set_block(at.x, at.y, at.z, block);
    state.world.fold_overlay();
    crate::tick::mining_tests::ready_to_finish(&mut state, ConnectionId(1), at);
    let (out, _, _) = run_tick(
        &mut state,
        &[PlayerInput::Dig {
            connection: ConnectionId(1),
            position: at,
            action: DigAction::Finish,
            face: 0,
            sequence: 1,
        }],
    );
    let id = out
        .changes
        .entities_spawned
        .iter()
        .copied()
        .find(|id| {
            state
                .entities
                .slot_of(*id)
                .is_some_and(|slot| state.entities.row(slot).item.is_some())
        })
        .expect("block loot");
    let spawn = out
        .snapshot
        .entities
        .get(id)
        .expect("published block loot")
        .clone();
    let dirt = stack(&state, "dirt", 1);
    assert_eq!(spawn.appearance.item.as_ref(), Some(&dirt));
    assert_eq!(
        state.world.block_at(at.x, at.y, at.z),
        Some(state.registry.states.air)
    );
    let (first, peak, last) = trace_drop(&mut state, "dig/dirt", spawn);
    let landed = last.position;
    // A stock dry Block.popResource launch has vy=0.2 blocks/tick,
    // i.e. its first rise is 0.16 after gravity. Check for excess rise.
    assert!(first[1] <= 0.16 + 1e-6 && peak <= f64::from(at.y) + 0.625 + 0.4);
    assert!((landed[0] - (f64::from(at.x) + 0.5)).abs() < 0.5);
    assert!((landed[2] - (f64::from(at.z) + 0.5)).abs() < 0.5);
    assert!((landed[1] - pos[1]).abs() < 1e-6 && last.on_ground);
    assert_eq!(last.appearance.item.as_ref(), Some(&dirt));
    assert_eq!(
        state.players[&actor]
            .inventory
            .slots
            .iter()
            .map(|s| s.count)
            .sum::<i32>(),
        0
    );
}

#[test]
fn item_motion_mob_drop_from_lethal_hit_lands_beside_the_mob() {
    let (mut state, actor, pos) = flat_player_fixture();
    state.gamerules.insert("spawn_mobs".into(), "false".into());
    state.tick = 20;
    let sword = stack(&state, "wooden_sword", 1);
    state.players.get_mut(&actor).unwrap().inventory.slots[0] = sword;
    let at = [pos[0] + 2.5, pos[1], pos[2]];
    let target = state.spawn_mob(state.registry.cow_type_id, at, 1.0);
    let slot = state.entities.slot_of(target).unwrap();
    state.entities.row_mut(slot).controls.no_ai = true;
    let (out, _, _) = run_tick(
        &mut state,
        &[PlayerInput::Attack {
            connection: ConnectionId(1),
            target,
        }],
    );
    let beef = stack(&state, "beef", 1);
    let spawn = out
        .changes
        .entities_spawned
        .iter()
        .find_map(|id| {
            let view = out.snapshot.entities.get(*id)?;
            (view.appearance.item.as_ref()?.item_id == beef.item_id).then(|| view.clone())
        })
        .expect("a lethal survival hit must produce beef");
    let loot = spawn.appearance.item.clone();
    let launch_y = spawn.position[1];
    let (first, peak, last) = trace_drop(&mut state, "attack/cow/beef", spawn);
    // Stock LivingEntity loot uses spawnAtLocation, the same +0.2
    // blocks/tick default constructor launch, from the floor here.
    assert!(first[1] <= 0.16 + 1e-6 && peak - launch_y <= 0.4 + 1e-6);
    assert!((last.position[1] - at[1]).abs() < 1e-6 && last.on_ground);
    assert!((last.position[0] - at[0]).abs() < 1.0 && last.appearance.item == loot);
}

#[test]
fn item_motion_embedded_drop_escapes_sideways_before_rising() {
    let (mut state, actor, pos) = flat_player_fixture();
    state.gamerules.insert("spawn_mobs".into(), "false".into());
    let item = stack(&state, "dirt", 2);
    let slot = state.entities.slot_of(actor).unwrap();
    // The drop's AABB reaches the east face; its centre is closer to
    // that open cell than to the open space above the new stone.
    let launch_x = pos[0] + 0.375;
    state.entities.set_pos(slot, [launch_x, pos[1], pos[2]]);
    state.entities.set_rot(slot, 0.0, -90.0);
    state.players.get_mut(&actor).unwrap().inventory.slots[0] = item.clone();
    let spawn = q_drop_before_physics(&mut state);
    assert_eq!(state.players[&actor].inventory.slots[0].count, 1);
    // Move the fixture's actor clear, then enclose the already spawned Q
    // item via the normal in-game block-change path, without editing its pose.
    state.entities.set_pos(slot, [pos[0] - 2.0, pos[1], pos[2]]);
    let [x, y, z] = spawn.position.map(|p| p.floor() as i32);
    run_tick(
        &mut state,
        &[PlayerInput::Command {
            connection: ConnectionId(1),
            command: format!("setblock {x} {y} {z} minecraft:stone"),
            permission_level: 4,
        }],
    );
    let stone = state
        .registry
        .blocks
        .block(&Identifier::parse("minecraft:stone").unwrap())
        .unwrap()
        .default
        .0;
    assert_eq!(state.world.block_at(x, y, z), Some(stone));
    state.tick_control.set_frozen(false);
    let stock_rise = (spawn.velocity[1] / 20.0 - 0.04) * 0.75;
    let (first, _, last) = trace_drop(&mut state, "Q/-90deg enclosed/stone", spawn);
    // Stock ejection replaces the chosen X velocity with [0.1, 0.3]
    // and retains only 75% of post-gravity Y. Even the maximum stock
    // vertical launch (0.5) cannot rise by more than 0.345 on this step.
    assert!(
        (0.1..=0.300_001).contains(&first[0]) && (first[1] - stock_rise).abs() < 1e-6,
        "an east escape must shed upward momentum on the first embedded step: delta={first:?}"
    );
    assert!(last.position[0] > f64::from(x) + 1.125 && last.on_ground);
    assert!(
        (last.position[1] - pos[1]).abs() < 1e-6,
        "land beside the stone, not on top"
    );
    recover_drop(&mut state, actor, item.item_id, last);
}

#[test]
fn built_base_downward_drop_stocks_nonfull_hopper_pair() {
    let (mut state, actor, _) = flat_player_fixture();
    state.gamerules.insert("spawn_mobs".into(), "false".into());
    let chunk = crate::boundary::ChunkPos { x: -4, z: -4 };
    state
        .world
        .ensure_blocking(&[(chunk, 0)].into_iter().collect());
    state.tickets.insert("built-base".into(), (chunk, 0));
    let stone = state
        .registry
        .blocks
        .block(&Identifier::parse("minecraft:stone").unwrap())
        .unwrap()
        .default
        .0;
    for x in -64..=-60 {
        for z in -64..=-62 {
            state.world.set_block(x, 63, z, stone);
            for y in 64..=70 {
                state.world.set_block(x, y, z, state.registry.states.air);
            }
        }
    }
    let dirt = stack(&state, "dirt", 64);
    for (x, facing, count) in [(-62, "east", 63), (-61, "west", 1)] {
        let id = state
            .registry
            .blocks
            .by_name_and_props(
                &Identifier::parse("minecraft:hopper").unwrap(),
                &[
                    ("facing".into(), facing.into()),
                    ("enabled".into(), "true".into()),
                ],
            )
            .unwrap()
            .0;
        state.world.set_block(x, 64, -64, id);
        let mut slots = vec![ItemStack::EMPTY; 5];
        slots[0] = ItemStack::new(dirt.item_id, count);
        state.block_entities.insert(
            (x, 64, -64),
            crate::tick::BlockEntityState {
                slots,
                furnace: None,
            },
        );
    }
    state.world.fold_overlay();
    let actor_slot = state.entities.slot_of(actor).unwrap();
    state.entities.set_pos(actor_slot, [-61.5, 66.0, -63.5]);
    state.entities.set_rot(actor_slot, 0.0, 90.0);
    state.players.get_mut(&actor).unwrap().inventory.slots[0] = dirt;
    let (output, _, _) = run_tick(
        &mut state,
        &[PlayerInput::DropSelected {
            connection: ConnectionId(1),
            whole_stack: true,
        }],
    );
    assert_eq!(output.changes.entities_spawned.len(), 1);
    let drop = output.changes.entities_spawned[0];
    let drop_slot = state.entities.slot_of(drop).unwrap();
    assert_eq!(state.entities.body(drop_slot).pickup_delay, 39);
    assert!(state.entities.vel(drop_slot)[1] < 0.0);
    assert!(state.entities.pos(drop_slot)[1] > 66.0);
    for tick in 1..=60 {
        if tick == 15 {
            let actor_slot = state.entities.slot_of(actor).unwrap();
            state.entities.set_pos(actor_slot, [-62.5, 64.0, -63.5]);
        }
        run_tick(&mut state, &[]);
    }
    let hopper_dirt: i32 = [-62, -61]
        .into_iter()
        .flat_map(|x| &state.block_entities[&(x, 64, -64)].slots)
        .filter(|item| item.item_id == stack(&state, "dirt", 1).item_id)
        .map(|item| item.count)
        .sum();
    assert_eq!(
        hopper_dirt, 128,
        "seeded plus thrown stock must reach hoppers"
    );
    assert!(state.entities.slot_of(drop).is_none());
    assert!(
        state.players[&actor]
            .inventory
            .slots
            .iter()
            .all(ItemStack::is_empty)
    );
}

#[test]
fn items_with_infinite_pickup_delay_or_lifetime_do_not_merge() {
    let (mut state, _, _) = flat_player_fixture();
    let item = stack(&state, "dirt", 1);
    let spawn = |state: &mut TickState, x: f64| {
        let id = crate::tick::spawn_item_entity(state, [x, 70.0, 4.5], item.clone());
        state.entities.slot_of(id).unwrap()
    };
    // The frozen items hold the lowest slots: they would be the receivers.
    let never_pickup = spawn(&mut state, 4.5);
    let never_age = spawn(&mut state, 4.55);
    let first = spawn(&mut state, 4.6);
    let second = spawn(&mut state, 4.65);
    state.entities.body_mut(never_pickup).pickup_delay = crate::entities::PICKUP_DELAY_NEVER;
    state.entities.row_mut(never_age).age = crate::entities::ITEM_AGE_NEVER;
    state.tick = 20;
    crate::item_motion::merge_neighbours(&mut state);
    let count = |slot| state.entities.row(slot).item.as_ref().unwrap().count;
    assert_eq!((count(never_pickup), count(never_age)), (1, 1));
    assert!(state.entities.body(never_pickup).alive && state.entities.body(never_age).alive);
    assert_eq!(count(first), 2, "ordinary items still merge");
    assert!(!state.entities.body(second).alive);
}

#[test]
fn frozen_item_merge_keeps_both_stacks() {
    let (mut state, _, _) = flat_player_fixture();
    state.gamerules.insert("spawn_mobs".into(), "false".into());
    let item = stack(&state, "dirt", 1);
    let first = crate::tick::spawn_item_entity(&mut state, [4.5, 70.0, 4.5], item.clone());
    let second = crate::tick::spawn_item_entity(&mut state, [4.75, 70.0, 4.5], item.clone());
    let first_uuid = state
        .entities
        .row(state.entities.slot_of(first).unwrap())
        .uuid;
    let second_uuid = state
        .entities
        .row(state.entities.slot_of(second).unwrap())
        .uuid;
    assert_ne!(first_uuid, second_uuid);

    // Align once to the actual source-tick cadence, then advance only via run_tick.
    state.tick = 20;
    state.tick_control.set_frozen(true);
    for expected_tick in 20..40 {
        assert_eq!(state.tick, expected_tick);
        assert!(state.tick_control.frozen());
        assert_eq!(state.tick_control.steps(), 0);
        assert!(!state.tick_control.sprinting());
        let (output, _, _) = run_tick(&mut state, &[]);
        assert!(!state.tick_control.runs_normally());
        assert!(
            state.world.is_active(0, 0),
            "items must be in an active chunk"
        );
        for (id, uuid) in [(first, first_uuid), (second, second_uuid)] {
            let slot = state
                .entities
                .slot_of(id)
                .expect("frozen item remains live");
            assert_eq!(state.entities.row(slot).uuid, uuid);
            assert_eq!(
                state.entities.row(slot).item.as_ref().unwrap().full_stack(),
                item
            );
            assert!(!output.changes.entities_removed.contains(&id));
        }
    }
}

#[test]
fn frozen_item_merge_step_control() {
    let (mut state, _, _) = flat_player_fixture();
    state.gamerules.insert("spawn_mobs".into(), "false".into());
    let item = stack(&state, "dirt", 1);
    let first = crate::tick::spawn_item_entity(&mut state, [4.5, 70.0, 4.5], item.clone());
    let second = crate::tick::spawn_item_entity(&mut state, [4.75, 70.0, 4.5], item);
    let first_uuid = state
        .entities
        .row(state.entities.slot_of(first).unwrap())
        .uuid;
    let second_uuid = state
        .entities
        .row(state.entities.slot_of(second).unwrap())
        .uuid;
    assert_ne!(first_uuid, second_uuid);
    state.tick = 20;
    state.tick_control.set_frozen(true);
    assert!(state.tick_control.step(1));
    let (output, _, _) = run_tick(&mut state, &[]);
    assert!(state.world.is_active(0, 0));
    assert!(state.tick_control.frozen());
    assert!(state.tick_control.runs_normally());
    assert_eq!(state.tick_control.steps(), 0);
    let survivors: Vec<_> = [(first, first_uuid), (second, second_uuid)]
        .into_iter()
        .filter_map(|(id, uuid)| state.entities.slot_of(id).map(|slot| (id, uuid, slot)))
        .collect();
    assert_eq!(
        survivors.len(),
        1,
        "one original item must survive the merge"
    );
    let (survivor, uuid, slot) = survivors[0];
    assert_eq!(state.entities.row(slot).uuid, uuid);
    assert_eq!(
        state.entities.row(slot).item.as_ref().unwrap().full_stack(),
        stack(&state, "dirt", 2)
    );
    let donor = if survivor == first { second } else { first };
    assert!(output.changes.entities_removed.contains(&donor));
    assert!(!output.changes.entities_removed.contains(&survivor));

    run_tick(&mut state, &[]);
    assert!(!state.tick_control.runs_normally());
    assert!(state.tick_control.frozen());
    assert_eq!(state.tick_control.steps(), 0);
}

#[test]
fn frozen_item_merge_stops_again_after_a_step_and_player_drop_still_applies() {
    let (mut state, actor, _) = flat_player_fixture();
    state.gamerules.insert("spawn_mobs".into(), "false".into());
    let item = stack(&state, "dirt", 1);
    let first = crate::tick::spawn_item_entity(&mut state, [4.5, 70.0, 4.5], item.clone());
    let second = crate::tick::spawn_item_entity(&mut state, [4.75, 70.0, 4.5], item.clone());
    state.tick = 20;
    state.tick_control.set_frozen(true);
    assert!(state.tick_control.step(1));
    let (step, _, _) = run_tick(&mut state, &[]);
    assert!(
        step.changes.entities_removed.contains(&first)
            || step.changes.entities_removed.contains(&second)
    );
    assert_eq!(state.tick_control.steps(), 0);

    // The step is exhausted: a fresh pair must survive the next merge cadence.
    let left = crate::tick::spawn_item_entity(&mut state, [12.5, 70.0, 4.5], item.clone());
    let right = crate::tick::spawn_item_entity(&mut state, [12.75, 70.0, 4.5], item.clone());
    let actor_slot = state.entities.slot_of(actor).unwrap();
    state.entities.set_pos(actor_slot, [0.5, 70.0, 0.5]);
    state.players.get_mut(&actor).unwrap().inventory.slots[0] = item.clone();
    let (drop, _, _) = run_tick(
        &mut state,
        &[PlayerInput::DropSelected {
            connection: ConnectionId(1),
            whole_stack: true,
        }],
    );
    assert_eq!(
        drop.changes.entities_spawned.len(),
        1,
        "player drop remains admitted while frozen"
    );
    assert!(state.players[&actor].inventory.slots[0].is_empty());
    for _ in 0..20 {
        let (output, _, _) = run_tick(&mut state, &[]);
        assert!(!state.tick_control.runs_normally());
        for id in [left, right] {
            let slot = state
                .entities
                .slot_of(id)
                .expect("held item remains live after step");
            assert_eq!(
                state.entities.row(slot).item.as_ref().unwrap().full_stack(),
                item
            );
            assert!(!output.changes.entities_removed.contains(&id));
        }
    }
    assert!(
        state.tick > 40,
        "the held period crossed the next merge cadence"
    );
}

#[test]
fn item_entities_merge_on_vanilla_cadence_with_components_delays_and_stack_limits() {
    let (mut state, _, _) = flat_player_fixture();
    let stone_48 = stack(&state, "stone", 48);
    let stone_20_named = stack(&state, "stone", 20).with_custom_name("different-components");
    let stone_20 = stack(&state, "stone", 20);
    let dirt_20 = stack(&state, "dirt", 20);
    let first = crate::tick::spawn_item_entity(&mut state, [4.5, 70.0, 4.5], stone_48.clone());
    let second = crate::tick::spawn_item_entity(&mut state, [4.75, 70.0, 4.5], stone_48);
    let named = crate::tick::spawn_item_entity(&mut state, [4.6, 70.0, 4.5], stone_20_named);
    let vertical = crate::tick::spawn_item_entity(&mut state, [4.6, 70.3, 4.5], stone_20);
    let dirt_first = crate::tick::spawn_item_entity(&mut state, [6.5, 70.0, 4.5], dirt_20.clone());
    let dirt_second = crate::tick::spawn_item_entity(&mut state, [6.75, 70.0, 4.5], dirt_20);
    let first_slot = state.entities.slot_of(first).unwrap();
    let second_slot = state.entities.slot_of(second).unwrap();
    state.entities.body_mut(first_slot).pickup_delay = 3;
    state.entities.body_mut(second_slot).pickup_delay = 7;
    state.tick = 19;

    run_tick(&mut state, &[]);
    assert_eq!(
        state.entities.row(first_slot).item.as_ref().unwrap().count,
        48,
        "items do not merge before the twentieth tick"
    );

    let (output, _, _) = run_tick(&mut state, &[]);

    assert_eq!(
        state.entities.row(first_slot).item.as_ref().unwrap().count,
        64
    );
    assert_eq!(
        state.entities.row(second_slot).item.as_ref().unwrap().count,
        32
    );
    assert_eq!(
        state
            .entities
            .row(second_slot)
            .appearance
            .item
            .as_ref()
            .unwrap()
            .count,
        32,
        "the partially merged entity publishes its remaining stack"
    );
    assert_eq!(state.entities.body(first_slot).pickup_delay, 5);
    assert_eq!(
        state
            .entities
            .row(state.entities.slot_of(named).unwrap())
            .item
            .as_ref()
            .unwrap()
            .count,
        20,
        "items with different components stay separate"
    );
    assert_eq!(
        state
            .entities
            .row(state.entities.slot_of(vertical).unwrap())
            .item
            .as_ref()
            .unwrap()
            .count,
        20,
        "the vertical merge radius is zero"
    );
    assert!(output.changes.entities_removed.contains(&dirt_second));
    assert!(state.entities.slot_of(dirt_second).is_none());
    assert_eq!(
        state
            .entities
            .row(state.entities.slot_of(dirt_first).unwrap())
            .item
            .as_ref()
            .unwrap()
            .count,
        40,
        "the 64-item stack limit leaves a partial compatible item entity"
    );
}

#[test]
#[ignore = "manual farm measurement receipt"]
fn item_farm_merge_reports_entity_and_tick_reduction() {
    const ITEMS: i32 = 4096;
    let (mut state, _, _) = flat_player_fixture();
    let dirt = stack(&state, "dirt", 1);
    for _ in 0..ITEMS {
        crate::tick::spawn_item_entity(&mut state, [4.5, 70.0, 4.5], dirt.clone());
    }
    state.tick = 19;

    let before_start = std::time::Instant::now();
    run_tick(&mut state, &[]);
    let before_ms = before_start.elapsed().as_secs_f64() * 1_000.0;
    let before_entities = state.entities.item_slots().count();

    let merge_start = std::time::Instant::now();
    run_tick(&mut state, &[]);
    let merge_ms = merge_start.elapsed().as_secs_f64() * 1_000.0;
    let after_entities = state.entities.item_slots().count();

    let after_start = std::time::Instant::now();
    run_tick(&mut state, &[]);
    let after_ms = after_start.elapsed().as_secs_f64() * 1_000.0;
    let remaining: i32 = state
        .entities
        .item_slots()
        .filter_map(|slot| state.entities.row(slot).item.as_ref())
        .map(|item| item.count)
        .sum();
    eprintln!(
        "item farm receipt: items={ITEMS} entities_before={before_entities} entities_after={after_entities} pre_merge_tick_ms={before_ms:.3} merge_tick_ms={merge_ms:.3} post_merge_tick_ms={after_ms:.3}"
    );
    assert_eq!(before_entities, ITEMS as usize);
    assert_eq!(after_entities, (ITEMS / 64) as usize);
    assert_eq!(remaining, ITEMS);
}
