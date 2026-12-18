use super::{flat_player_fixture, run_tick};
use crate::boundary::{PlayerChange, PlayerInput, TickOutput};
use mc_data::{Identifier, ItemStack, entity_data_value::EntityDataValue};
use mc_domain::{ConnectionId, EntityId, Hand};

fn input(hand: Hand) -> PlayerInput {
    PlayerInput::UseItem {
        connection: ConnectionId(1),
        hand,
        yaw: 0.0,
        pitch: 0.0,
        sequence: 1,
    }
}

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

#[test]
fn food_completion_publishes_stop_then_can_begin_the_next_use() {
    let (mut state, player, _) = flat_player_fixture();
    let apple = state
        .registry
        .items
        .id_of(&Identifier::parse("minecraft:apple").unwrap())
        .unwrap();
    let actor = state.players.get_mut(&player).unwrap();
    actor.vitals.food = 4;
    actor.inventory.slots[0] = ItemStack::new(apple, 3);
    let (started, _, _) = run_tick(&mut state, &[input(Hand::Main)]);
    assert_eq!(flags(&started, player) & 3, 1);
    assert!(
        started
            .changes
            .entities_appearance_changed
            .contains(&player)
    );
    for remaining in [2, 1] {
        for elapsed in 2..=32 {
            let (out, messages, _) = run_tick(&mut state, &[]);
            let done = elapsed == 32;
            let actor = &state.players[&player];
            assert_eq!(actor.inventory.slots[0].count, remaining + i32::from(!done));
            assert_eq!(flags(&out, player) & 1, i8::from(!done));
            let mut finishes = 0;
            let mut slot_changed = false;
            for (recipient, changes) in messages {
                for change in changes {
                    match change {
                        PlayerChange::EntityStatus { entity, event: 9 } => {
                            assert_eq!((recipient, entity), (ConnectionId(1), player));
                            assert!(!slot_changed, "finish must precede the new held stack");
                            finishes += 1;
                        }
                        PlayerChange::MenuSlot {
                            window: 0,
                            slot: 36,
                            ..
                        } => slot_changed = true,
                        _ => {}
                    }
                }
            }
            assert_eq!(finishes, usize::from(done));
            assert_eq!(slot_changed, done);
            if done {
                assert!(out.changes.entities_appearance_changed.contains(&player));
            }
        }
        if remaining == 2 {
            let (restarted, _, _) = run_tick(&mut state, &[input(Hand::Main)]);
            assert_eq!(flags(&restarted, player) & 3, 1);
        }
    }
}

#[test]
fn shield_flags_clear_on_release_or_hotbar_change_and_select_the_correct_hand() {
    for hand in [Hand::Main, Hand::Off] {
        let (mut state, player, _) = flat_player_fixture();
        let shield = state
            .registry
            .items
            .id_of(&Identifier::parse("minecraft:shield").unwrap())
            .unwrap();
        let index = if hand == Hand::Main {
            0
        } else {
            mc_inventory::OFF_HAND
        };
        state.players.get_mut(&player).unwrap().inventory.slots[index] = ItemStack::new(shield, 1);
        let (started, _, _) = run_tick(&mut state, &[input(hand)]);
        assert_eq!(
            flags(&started, player) & 3,
            if hand == Hand::Main { 1 } else { 3 }
        );
        let (released, _, _) = run_tick(
            &mut state,
            &[PlayerInput::ReleaseUseItem {
                connection: ConnectionId(1),
            }],
        );
        assert_eq!(flags(&released, player) & 1, 0);
        assert!(
            released
                .changes
                .entities_appearance_changed
                .contains(&player)
        );
        if hand == Hand::Main {
            run_tick(&mut state, &[input(hand)]);
            let (switched, _, _) = run_tick(
                &mut state,
                &[PlayerInput::SelectSlot {
                    connection: ConnectionId(1),
                    slot: 1,
                }],
            );
            assert_eq!(flags(&switched, player) & 1, 0);
            assert!(
                switched
                    .changes
                    .entities_appearance_changed
                    .contains(&player)
            );
        }
    }
}

#[test]
fn full_hunger_never_advertises_an_active_apple() {
    let (mut state, player, _) = flat_player_fixture();
    let apple = state
        .registry
        .items
        .id_of(&Identifier::parse("minecraft:apple").unwrap())
        .unwrap();
    let actor = state.players.get_mut(&player).unwrap();
    actor.vitals.food = 20;
    actor.inventory.slots[0] = ItemStack::new(apple, 3);
    let (out, _, _) = run_tick(&mut state, &[input(Hand::Main)]);
    assert_eq!(flags(&out, player) & 1, 0);
    assert_eq!(state.players[&player].inventory.slots[0].count, 3);
}

#[test]
fn dying_with_a_drawn_bow_clears_charge_and_published_hand() {
    let (mut state, player, _) = flat_player_fixture();
    let bow = state
        .registry
        .items
        .id_of(&Identifier::parse("minecraft:bow").unwrap())
        .unwrap();
    let arrow = state
        .registry
        .items
        .id_of(&Identifier::parse("minecraft:arrow").unwrap())
        .unwrap();
    let actor = state.players.get_mut(&player).unwrap();
    actor.inventory.slots[0] = ItemStack::new(bow, 1);
    actor.inventory.slots[1] = ItemStack::new(arrow, 4);
    let (started, _, _) = run_tick(&mut state, &[input(Hand::Main)]);
    assert_eq!(flags(&started, player) & 1, 1);
    assert!(state.projectiles.using.contains_key(&player));
    let slot = state.entities.slot_of(player).unwrap();
    state.entities.row_mut(slot).protected_until = 0;
    state.merge_damage.push((
        slot,
        crate::tick::DamagePiece {
            amount: 100.0,
            kind: mc_survival::DamageKind::Generic,
            source: None,
            physical: None,
            custom_armor: false,
        },
    ));
    state.commit_merge_effects();
    assert!(!state.projectiles.using.contains_key(&player));
    let flags = state
        .entities
        .row(slot)
        .appearance
        .extra
        .iter()
        .find_map(|(index, value)| match (*index, value) {
            (8, EntityDataValue::Byte(flags)) => Some(*flags),
            _ => None,
        })
        .unwrap_or(0);
    assert_eq!(flags & 1, 0);
}

#[test]
fn riptide_and_bow_death_does_not_publish_spin_after_respawn() {
    for dead_ticks in [1, 0] {
        let (mut state, player, pos) = flat_player_fixture();
        let item = |name| {
            state
                .registry
                .items
                .id_of(&Identifier::parse(name).unwrap())
                .unwrap()
        };
        let trident = ItemStack::new(item("minecraft:trident"), 1)
            .with_enchantment(Identifier::parse("minecraft:riptide").unwrap(), 3);
        let bow = ItemStack::new(item("minecraft:bow"), 1);
        let arrows = ItemStack::new(item("minecraft:arrow"), 4);
        let actor = state.players.get_mut(&player).unwrap();
        actor.inventory.slots[0] = trident;
        actor.inventory.slots[1] = bow;
        actor.inventory.slots[2] = arrows;
        state.world.set_block(
            pos[0] as i32,
            pos[1] as i32,
            pos[2] as i32,
            state.registry.states.water,
        );
        run_tick(&mut state, &[input(Hand::Main)]);
        for _ in 0..10 {
            run_tick(&mut state, &[]);
        }
        run_tick(
            &mut state,
            &[PlayerInput::ReleaseUseItem {
                connection: ConnectionId(1),
            }],
        );
        assert!(state.projectiles.riptides.contains_key(&player));
        state.players.get_mut(&player).unwrap().inventory.selected = 1;
        let (started, _, _) = run_tick(&mut state, &[input(Hand::Main)]);
        assert_eq!(flags(&started, player) & 5, 5);
        run_tick(
            &mut state,
            &[PlayerInput::Command {
                connection: ConnectionId(1),
                command: "kill @s".into(),
                permission_level: 2,
            }],
        );
        assert!(state.players[&player].vitals.is_dead());
        for _ in 0..dead_ticks {
            run_tick(&mut state, &[]);
        }
        let (respawned, drains, _) = run_tick(
            &mut state,
            &[PlayerInput::Respawn {
                connection: ConnectionId(1),
            }],
        );
        assert!(
            drains
                .iter()
                .flat_map(|(_, changes)| changes)
                .any(|change| {
                    matches!(change, crate::boundary::PlayerChange::Respawned { .. })
                })
        );
        assert_eq!(state.players[&player].vitals.health, 20.0);
        assert_eq!(
            flags(&respawned, player) & 5,
            0,
            "respawn after {dead_ticks} dead ticks must publish neither use nor spin"
        );
        assert!(!state.projectiles.using.contains_key(&player));
        assert!(!state.projectiles.riptides.contains_key(&player));
    }
}
