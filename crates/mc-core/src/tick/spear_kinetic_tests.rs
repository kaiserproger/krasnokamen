use super::{flat_player_fixture, run_tick};
use crate::boundary::{EntityEvent, PlayerInput, TickOutput};
use crate::tick::TickState;
use mc_data::{Identifier, ItemStack, entity_data_value::EntityDataValue};
use mc_domain::{ConnectionId, EntityId, Hand};

fn flags(output: &TickOutput, player: EntityId) -> i8 {
    output
        .snapshot
        .entities
        .get(player)
        .unwrap()
        .appearance
        .extra
        .iter()
        .find_map(|(index, value)| match (*index, value) {
            (8, EntityDataValue::Byte(flags)) => Some(*flags),
            _ => None,
        })
        .unwrap_or(0)
}

fn use_input(hand: Hand) -> PlayerInput {
    PlayerInput::UseItem {
        connection: ConnectionId(1),
        hand,
        yaw: 0.0,
        pitch: 0.0,
        sequence: 1,
    }
}

fn move_input(position: [f64; 3], yaw: f32, pitch: f32) -> PlayerInput {
    PlayerInput::Move {
        connection: ConnectionId(1),
        position,
        yaw,
        pitch,
        on_ground: true,
    }
}

fn spear(state: &mut TickState, name: &str) -> u32 {
    state
        .registry
        .items
        .id_of(&Identifier::parse(name).unwrap())
        .unwrap()
}

fn equip(state: &mut TickState, player: EntityId, hand: Hand, stack: ItemStack) {
    let slot = if hand == Hand::Main {
        0
    } else {
        mc_inventory::OFF_HAND
    };
    state.players.get_mut(&player).unwrap().inventory.slots[slot] = stack;
}

fn spawn_cow(state: &mut TickState, position: [f64; 3], health: f32) -> EntityId {
    let target = state.spawn_mob(state.registry.cow_type_id, position, health);
    let slot = state.entities.slot_of(target).unwrap();
    state.entities.row_mut(slot).controls.no_ai = true;
    target
}

fn cow_health(state: &TickState, target: EntityId) -> f32 {
    state
        .entities
        .row(state.entities.slot_of(target).unwrap())
        .health
}

fn hits_on(output: &TickOutput, attacker: EntityId, target: EntityId) -> usize {
    output
        .changes
        .entity_events
        .iter()
        .filter(|event| {
            matches!(
                event,
                EntityEvent::Damage { entity, cause, .. }
                    if *entity == target && *cause == Some(attacker)
            )
        })
        .count()
}

#[test]
fn spear_use_publishes_active_hand_and_release_hotbar_swap_cancel() {
    for hand in [Hand::Main, Hand::Off] {
        let (mut state, player, _) = flat_player_fixture();
        let item = spear(&mut state, "minecraft:iron_spear");
        equip(&mut state, player, hand, ItemStack::new(item, 1));
        let (started, _, _) = run_tick(&mut state, &[use_input(hand)]);
        assert_eq!(
            flags(&started, player) & 3,
            if hand == Hand::Main { 1 } else { 3 },
            "{hand:?}"
        );
        assert!(
            started
                .changes
                .entities_appearance_changed
                .contains(&player)
        );
        let (released, _, _) = run_tick(
            &mut state,
            &[PlayerInput::ReleaseUseItem {
                connection: ConnectionId(1),
            }],
        );
        assert_eq!(flags(&released, player) & 1, 0, "{hand:?}");
        assert!(
            released
                .changes
                .entities_appearance_changed
                .contains(&player)
        );
    }
    for swap in [false, true] {
        let (mut state, player, pos) = flat_player_fixture();
        let player_slot = state.entities.slot_of(player).unwrap();
        state.entities.set_rot(player_slot, 0.0, 15.0);
        state.players.get_mut(&player).unwrap().sprinting = true;
        let item = spear(&mut state, "minecraft:iron_spear");
        equip(&mut state, player, Hand::Main, ItemStack::new(item, 1));
        let dirt = spear(&mut state, "minecraft:dirt");
        state.players.get_mut(&player).unwrap().inventory.slots[1] = ItemStack::new(dirt, 1);
        let (started, _, _) = run_tick(&mut state, &[use_input(Hand::Main)]);
        assert_eq!(flags(&started, player) & 3, 1);
        let (cancelled, _, _) = run_tick(
            &mut state,
            &[if swap {
                PlayerInput::SwapHands {
                    connection: ConnectionId(1),
                }
            } else {
                PlayerInput::SelectSlot {
                    connection: ConnectionId(1),
                    slot: 1,
                }
            }],
        );
        assert_eq!(flags(&cancelled, player) & 1, 0);
        assert!(
            cancelled
                .changes
                .entities_appearance_changed
                .contains(&player)
        );
        let target = spawn_cow(&mut state, [pos[0], pos[1], pos[2] + 3.5], 20.0);
        for _ in 1..12 {
            run_tick(&mut state, &[]);
        }
        let (after, _, _) = run_tick(
            &mut state,
            &[move_input([pos[0], pos[1], pos[2] + 0.5], 0.0, 15.0)],
        );
        assert_eq!(hits_on(&after, player, target), 0, "swap={swap}");
        assert_eq!(cow_health(&state, target), 20.0, "swap={swap}");
        assert_eq!(
            state.players[&player].inventory.slots[0].damage, None,
            "swap={swap}"
        );
        assert_eq!(
            state.players[&player].inventory.slots[mc_inventory::OFF_HAND].damage,
            None,
            "swap={swap}"
        );
    }
}

#[test]
fn spear_kinetic_use_delays_contact_damage_and_wears_weapon() {
    for (name, delay, expected_damage) in [
        ("minecraft:iron_spear", 12, 10.0),
        ("minecraft:diamond_spear", 10, 11.0),
    ] {
        let (mut state, player, pos) = flat_player_fixture();
        let player_slot = state.entities.slot_of(player).unwrap();
        state.entities.set_rot(player_slot, 0.0, 15.0);
        state.players.get_mut(&player).unwrap().sprinting = true;
        let item = spear(&mut state, name);
        equip(&mut state, player, Hand::Main, ItemStack::new(item, 1));
        let target = spawn_cow(&mut state, [pos[0], pos[1], pos[2] + 3.5], 20.0);
        let (started, _, _) = run_tick(&mut state, &[use_input(Hand::Main)]);
        assert_eq!(flags(&started, player) & 3, 1, "{name}");
        for _ in 1..delay {
            let (out, _, _) = run_tick(&mut state, &[]);
            assert_eq!(hits_on(&out, player, target), 0, "{name}: premature hit");
        }
        assert_eq!(cow_health(&state, target), 20.0, "{name}");
        assert_eq!(
            state.players[&player].inventory.slots[0].damage, None,
            "{name}"
        );
        let (hit, _, _) = run_tick(
            &mut state,
            &[move_input([pos[0], pos[1], pos[2] + 0.5], 0.0, 15.0)],
        );
        assert_eq!(hits_on(&hit, player, target), 1, "{name}");
        assert!(
            (cow_health(&state, target) - (20.0 - expected_damage)).abs() < 1.0e-4,
            "{name}: health {}",
            cow_health(&state, target)
        );
        assert_eq!(state.players[&player].inventory.slots[0].count, 1, "{name}");
        assert_eq!(
            state.players[&player].inventory.slots[0].damage,
            Some(1),
            "{name}"
        );
    }
}

#[test]
fn spear_kinetic_use_at_rest_and_blocked_or_protected_targets_do_not_damage() {
    for case in ["rest", "wall", "protected", "invulnerable"] {
        let (mut state, player, pos) = flat_player_fixture();
        let player_slot = state.entities.slot_of(player).unwrap();
        state.entities.set_rot(player_slot, 0.0, 15.0);
        state.players.get_mut(&player).unwrap().sprinting = true;
        let item = spear(&mut state, "minecraft:iron_spear");
        equip(&mut state, player, Hand::Main, ItemStack::new(item, 1));
        let wall = case == "wall";
        if wall {
            let stone = state
                .registry
                .blocks
                .block(&Identifier::parse("minecraft:stone").unwrap())
                .unwrap()
                .default
                .0;
            state.world.set_block(
                pos[0].floor() as i32,
                pos[1] as i32 + 1,
                pos[2].floor() as i32 + 3,
                stone,
            );
        }
        let gap = if wall { 4.0 } else { 3.5 };
        let target = spawn_cow(&mut state, [pos[0], pos[1], pos[2] + gap], 20.0);
        let target_slot = state.entities.slot_of(target).unwrap();
        if case == "protected" {
            state.entities.row_mut(target_slot).protected_until = u64::MAX;
        }
        if case == "invulnerable" {
            state.entities.row_mut(target_slot).controls.invulnerable = true;
        }
        let (started, _, _) = run_tick(&mut state, &[use_input(Hand::Main)]);
        assert_eq!(flags(&started, player) & 3, 1, "{case}");
        for _ in 1..12 {
            run_tick(&mut state, &[]);
        }
        let mut outputs = Vec::new();
        if case == "rest" {
            for _ in 0..3 {
                let (out, _, _) = run_tick(&mut state, &[]);
                outputs.push(out);
            }
        } else {
            let (out, _, _) = run_tick(
                &mut state,
                &[move_input([pos[0], pos[1], pos[2] + 0.5], 0.0, 15.0)],
            );
            outputs.push(out);
        }
        for out in &outputs {
            assert_eq!(hits_on(out, player, target), 0, "{case}");
        }
        assert_eq!(cow_health(&state, target), 20.0, "{case}");
        assert_eq!(
            state.players[&player].inventory.slots[0].damage, None,
            "{case}"
        );
    }
}

#[test]
fn spear_kinetic_use_repeats_after_contact_cooldown_and_supports_offhand() {
    let (mut state, player, pos) = flat_player_fixture();
    let player_slot = state.entities.slot_of(player).unwrap();
    state.entities.set_rot(player_slot, 0.0, 15.0);
    state.players.get_mut(&player).unwrap().sprinting = true;
    let item = spear(&mut state, "minecraft:iron_spear");
    equip(&mut state, player, Hand::Main, ItemStack::new(item, 1));
    let target = spawn_cow(&mut state, [pos[0], pos[1], pos[2] + 3.5], 40.0);
    let (_, _, _) = run_tick(&mut state, &[use_input(Hand::Main)]);
    for _ in 1..12 {
        run_tick(&mut state, &[]);
    }
    let (first, _, _) = run_tick(
        &mut state,
        &[move_input([pos[0], pos[1], pos[2] + 0.5], 0.0, 15.0)],
    );
    assert_eq!(hits_on(&first, player, target), 1);
    assert_eq!(cow_health(&state, target), 30.0);
    let (cooling, _, _) = run_tick(
        &mut state,
        &[move_input([pos[0], pos[1], pos[2] + 1.0], 0.0, 15.0)],
    );
    assert_eq!(hits_on(&cooling, player, target), 0);
    assert_eq!(cow_health(&state, target), 30.0);
    assert_eq!(state.players[&player].inventory.slots[0].damage, Some(1));
    for _ in 0..8 {
        run_tick(&mut state, &[]);
    }
    let target_slot = state.entities.slot_of(target).unwrap();
    state
        .entities
        .set_pos(target_slot, [pos[0], pos[1], pos[2] + 3.5]);
    state.entities.set_vel(target_slot, [0.0; 3]);
    let (second, _, _) = run_tick(
        &mut state,
        &[move_input([pos[0], pos[1], pos[2] + 1.5], 0.0, 15.0)],
    );
    assert_eq!(hits_on(&second, player, target), 1);
    assert_eq!(cow_health(&state, target), 20.0);
    assert_eq!(state.players[&player].inventory.slots[0].damage, Some(2));

    let (mut state, player, pos) = flat_player_fixture();
    let player_slot = state.entities.slot_of(player).unwrap();
    state.entities.set_rot(player_slot, 0.0, 15.0);
    state.players.get_mut(&player).unwrap().sprinting = true;
    let item = spear(&mut state, "minecraft:iron_spear");
    equip(&mut state, player, Hand::Off, ItemStack::new(item, 1));
    let target = spawn_cow(&mut state, [pos[0], pos[1], pos[2] + 3.5], 20.0);
    let (started, _, _) = run_tick(&mut state, &[use_input(Hand::Off)]);
    assert_eq!(flags(&started, player) & 3, 3);
    for _ in 1..12 {
        run_tick(&mut state, &[]);
    }
    let (hit, _, _) = run_tick(
        &mut state,
        &[move_input([pos[0], pos[1], pos[2] + 0.5], 0.0, 15.0)],
    );
    assert_eq!(hits_on(&hit, player, target), 1);
    assert_eq!(cow_health(&state, target), 10.0);
    assert!(state.players[&player].inventory.slots[0].is_empty());
    assert_eq!(
        state.players[&player].inventory.slots[mc_inventory::OFF_HAND].count,
        1
    );
    assert_eq!(
        state.players[&player].inventory.slots[mc_inventory::OFF_HAND].damage,
        Some(1)
    );
}

// Artificial timing invariant: a normal iron spear has a 72_000-tick use timer
// but damage_conditions.max_duration_ticks == 225, so remaining == 1 cannot
// coincide with a damaging vanilla contact. Force the last-use boundary
// directly to pin post-kinetic debit ordering for custom kinetic items whose
// duration permits it.
#[test]
fn kinetic_weapon_break_at_last_use_remaining_preserves_post_contact_cleanup() {
    let (mut state, player, pos) = flat_player_fixture();
    let player_slot = state.entities.slot_of(player).unwrap();
    state.entities.set_rot(player_slot, 0.0, 15.0);
    state.players.get_mut(&player).unwrap().sprinting = true;
    let item = spear(&mut state, "minecraft:iron_spear");
    let mut stack = ItemStack::new(item, 1);
    let max = mc_data::item_semantics_26_1_2::max_damage_for_stack(
        &state.registry.item_facts,
        &state.registry.items,
        &stack,
    )
    .expect("spear has durability");
    stack.damage = Some(max - 1);
    equip(&mut state, player, Hand::Main, stack);
    let target = spawn_cow(&mut state, [pos[0], pos[1], pos[2] + 3.5], 20.0);
    let (started, _, _) = run_tick(&mut state, &[use_input(Hand::Main)]);
    assert_eq!(flags(&started, player) & 3, 1);
    for _ in 1..12 {
        run_tick(&mut state, &[]);
    }
    let apple = state
        .registry
        .items
        .id_of(&Identifier::parse("minecraft:apple").unwrap())
        .unwrap();
    let player_state = state.players.get_mut(&player).unwrap();
    player_state.item_cooldowns.insert(apple, 5);
    player_state.set_using_remaining_for_test(1);
    assert!(
        state.players[&player]
            .finishing_consumable_debit()
            .is_some(),
        "precondition: last-use tick has a pending debit before contact"
    );
    let (hit, _, _) = run_tick(
        &mut state,
        &[move_input([pos[0], pos[1], pos[2] + 0.5], 0.0, 15.0)],
    );
    assert_eq!(hits_on(&hit, player, target), 1);
    assert!(state.players[&player].inventory.slots[0].is_empty());
    assert!(!state.players[&player].has_active_use());
    assert_eq!(state.players[&player].item_cooldowns.get(&apple), Some(&4));
}
