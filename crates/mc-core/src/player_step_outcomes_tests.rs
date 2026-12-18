use super::*;
use crate::effects::{ActiveEffect, EffectId};
use crate::projectiles::{self, ProjectileKind, ProjectileState};
use mc_data::{Identifier, ItemStack};

fn item(state: &TickState, name: &str, count: u8) -> ItemStack {
    let id = state
        .registry
        .items
        .id_of(&Identifier::parse(name).unwrap())
        .unwrap();
    ItemStack::new(id, count.into())
}

#[test]
fn lethal_lava_precedes_due_healing_and_keeps_one_death_batch() {
    for immediate in [false, true] {
        let (mut state, actor, [x, y, z]) = flat_player_fixture();
        state
            .gamerules
            .insert("immediate_respawn".into(), immediate.to_string());
        state
            .gamerules
            .insert("ender_pearls_vanish_on_death".into(), "true".into());
        for _ in 0..75 {
            run_tick(&mut state, &[]);
        }
        let hit = PlayerInput::Command {
            connection: OWNER,
            command: "damage @s 17 minecraft:generic".into(),
            permission_level: 2,
        };
        run_tick(&mut state, &[hit]);
        for _ in 1..19 {
            run_tick(&mut state, &[]);
        }
        let v = &state.players[&actor].vitals;
        assert_eq!(
            (v.health, v.saturation, v.exhaustion),
            (3.8333333, 4.0, 1.0)
        );
        let slot = state.entities.slot_of(actor).unwrap();
        let uuid = state.entities.row(slot).uuid;
        let pearl = ProjectileState::new(
            ProjectileKind::EnderPearl,
            Some(uuid),
            item(&state, "minecraft:ender_pearl", 1),
        );
        let pearl =
            projectiles::launch(&mut state, pearl, [x, y + 8.0, z], [0.25, 0.0, 0.0]).unwrap();
        let dirt = item(&state, "minecraft:dirt", 7);
        let p = state.players.get_mut(&actor).unwrap();
        p.inventory.slots[0] = dirt.clone();
        p.active_effects
            .add(ActiveEffect::new(EffectId::Oozing, 200, 0));
        place(&mut state, [x, y, z + 1.0], "lava", &[("level", "0")]);
        let (out, drain, _) = run_tick(&mut state, &[movement([x, y, z + 0.25], true)]);
        let messages: Vec<_> = drain
            .iter()
            .filter(|(id, _)| *id == OWNER)
            .flat_map(|(_, list)| list)
            .filter_map(|change| match change {
                PlayerChange::Damage { source_type_id, .. } => {
                    assert_eq!(
                        *source_type_id,
                        mc_survival::damage_type_id("minecraft:lava")
                    );
                    Some("damage")
                }
                PlayerChange::Health { health: 0.0, .. } => Some("hp0"),
                PlayerChange::Health { health: 20.0, .. } => Some("hp20"),
                PlayerChange::Health { .. } => Some("unexpected recovery"),
                PlayerChange::Died { .. } => Some("death"),
                PlayerChange::Respawned { .. } => Some("respawn"),
                _ => None,
            })
            .collect();
        let mut expected = vec!["damage", "hp0", "death"];
        if immediate {
            expected.extend(["respawn", "hp20"]);
        }
        assert_eq!(messages, expected);
        assert_eq!(
            out.changes
                .entity_events
                .iter()
                .filter(|e| matches!(e,EntityEvent::Death {entity} if *entity==actor))
                .count(),
            1
        );
        assert_eq!(
            out.changes
                .entities_removed
                .iter()
                .filter(|&&id| id == pearl)
                .count(),
            1
        );
        assert!(state.entities.slot_of_any(pearl).is_none());
        assert_eq!(state.entities.slot_of(actor).is_some(), immediate);
        assert!(state.players[&actor].inventory.slots[0].is_empty());
        let entries = crate::core::journal_entries_for_tick(&mut state, &out).unwrap();
        let world = crate::journal::replay_batches(
            crate::journal::Replay::default(),
            &[(0, out.tick, entries.clone()), (0, out.tick, entries)],
        );
        assert_eq!(
            world
                .entities
                .values()
                .filter(|row| row.item.as_ref() == Some(&dirt))
                .count(),
            1
        );
        let slime = state.registry.entity_type_id("minecraft:slime").unwrap();

        assert_eq!(
            world
                .entities
                .values()
                .filter(|row| row.type_id == slime)
                .count(),
            2
        );
        assert_eq!(state.connections.entity_of(OWNER), Some(actor));
        if !immediate {
            let (_, wait, _) = run_tick(&mut state, &[]);
            assert!(state.players[&actor].vitals.is_dead());
            assert!(state.entities.slot_of(actor).is_none());
            assert!(
                !wait
                    .iter()
                    .filter(|(c, _)| *c == OWNER)
                    .flat_map(|(_, changes)| changes)
                    .any(|v| matches!(
                        v,
                        PlayerChange::Died { .. }
                            | PlayerChange::Health { .. }
                            | PlayerChange::Respawned { .. }
                            | PlayerChange::Motion { .. }
                    ))
            );
            let (_, response, _) =
                run_tick(&mut state, &[PlayerInput::Respawn { connection: OWNER }]);
            let changes = response
                .iter()
                .filter(|(c, _)| *c == OWNER)
                .flat_map(|(_, changes)| changes)
                .filter_map(|v| match v {
                    PlayerChange::Respawned { .. } => Some("respawn"),
                    PlayerChange::Health { health: 20.0, .. } => Some("hp20"),
                    PlayerChange::Motion { .. }
                    | PlayerChange::Died { .. }
                    | PlayerChange::Health { .. } => Some("unexpected"),
                    _ => None,
                });
            assert!(changes.eq(["respawn", "hp20"]));
        }
        let teleport_id = state.players[&actor].awaiting_teleport.unwrap();
        let (_, ack, _) = run_tick(
            &mut state,
            &[PlayerInput::ConfirmTeleport {
                connection: OWNER,
                teleport_id,
            }],
        );
        assert!(
            !ack.iter()
                .filter(|(c, _)| *c == OWNER)
                .flat_map(|(_, changes)| changes)
                .any(|v| matches!(
                    v,
                    PlayerChange::Died { .. }
                        | PlayerChange::Motion { .. }
                        | PlayerChange::Respawned { .. }
                ))
        );
        assert!(state.players[&actor].awaiting_teleport.is_none());
        assert_eq!(state.connections.entity_of(OWNER), Some(actor));
        assert_eq!(state.players[&actor].vitals.health, 20.0);
        let slot = state.entities.slot_of(actor).unwrap();
        assert_eq!(state.entities.row(slot).appearance.health, 20.0);
    }
}

#[test]
fn staged_melee_does_not_share_the_earlier_contact_food_debit() {
    use crate::intent::DamageSource;
    use crate::tick::DamagePiece;
    for cactus in [false, true] {
        let (mut state, actor, [x, y, z]) = flat_player_fixture();
        state.difficulty = mc_survival::Difficulty::Normal;
        for _ in 0..75 {
            run_tick(&mut state, &[]);
        }
        let slot = state.entities.slot_of(actor).unwrap();
        let pos = [x - 2.0, y, z];
        let golem = state
            .registry
            .entity_type_id("minecraft:iron_golem")
            .unwrap();
        let attacker = state.spawn_mob(golem, pos, 100.0);
        // Cactus alone takes 3.85 to 3.95. Only the staged excess crosses 4.
        state
            .players
            .get_mut(&actor)
            .unwrap()
            .vitals
            .add_exhaustion(3.85);
        let face = [x, y, z + 1.0];
        if cactus {
            place(&mut state, [x, y - 1.0, z + 1.0], "sand", &[]);
            place(&mut state, face, "cactus", &[]);
        }
        state.merge_damage.push((
            slot,
            DamagePiece {
                amount: 4.0,
                kind: mc_survival::DamageKind::Melee,
                physical: None,
                custom_armor: false,
                source: Some(DamageSource::Melee {
                    attacker,
                    position: pos,
                    yaw: 0.0,
                    bonus_knockback: 0.0,
                    sweep: false,
                    fire_ticks: 0,
                    bane_ticks: 0,
                }),
            },
        ));
        let (out, drain, _) = run_tick(&mut state, &[movement([x, y, z + 0.25], true)]);
        let source = if cactus { None } else { Some(attacker) };
        let hits = out
            .changes
            .entity_events
            .iter()
            .filter_map(|event| match event {
                EntityEvent::Damage {
                    entity,
                    cause,
                    direct,
                    ..
                } if *entity == actor => Some((*cause, *direct)),
                _ => None,
            })
            .collect::<Vec<_>>();
        assert_eq!(hits, [(source, source)]);
        let hp = drain
            .iter()
            .filter(|(c, _)| *c == OWNER)
            .flat_map(|(_, list)| list)
            .filter_map(|change| match change {
                PlayerChange::Health { health, .. } => Some(*health),
                _ => None,
            })
            .collect::<Vec<_>>();
        assert_eq!(hp, if cactus { vec![19.0, 16.0] } else { vec![16.0] });
        let v = &state.players[&actor].vitals;
        assert_eq!((v.health, v.saturation), (16.0, 5.0));
        assert_eq!(v.exhaustion > 4.0, cactus);
        if cactus {
            place(&mut state, face, "air", &[]);
        }
        run_tick(&mut state, &[]);
        let v = &state.players[&actor].vitals;
        assert_eq!(
            (v.health, v.saturation),
            (16.0, if cactus { 4.0 } else { 5.0 })
        );
    }
}

#[test]
fn hungry_contact_uses_cactus_or_lava_before_starvation() {
    for (name, hp) in [("cactus", 19.0), ("lava", 16.0)] {
        let (mut state, actor, [x, y, z]) = flat_player_fixture();
        let v = &mut state.players.get_mut(&actor).unwrap().vitals;
        v.food = 0;
        v.saturation = 0.0;
        for _ in 0..79 {
            run_tick(&mut state, &[]);
        }
        assert_eq!(state.players[&actor].vitals.health, 20.0);
        place(&mut state, [x, y - 1.0, z + 1.0], "sand", &[]);
        place(&mut state, [x, y, z + 1.0], name, &[]);
        let (_, drain, _) = run_tick(&mut state, &[movement([x, y, z + 0.25], true)]);
        let mut hp_changes = Vec::new();
        let mut hits = Vec::new();
        for (_, list) in drain {
            for c in list {
                match c {
                    PlayerChange::Damage { source_type_id, .. } => hits.push(source_type_id),
                    PlayerChange::Health { health, .. } => hp_changes.push(health),
                    _ => {}
                }
            }
        }
        assert_eq!(
            hits,
            [mc_survival::damage_type_id(&format!("minecraft:{name}"))]
        );
        assert_eq!(hp_changes, [hp]);
        assert_eq!(state.players[&actor].vitals.exhaustion, 0.1);
    }
}

#[test]
fn contact_spends_the_exhaustion_threshold_before_the_first_heal() {
    let (mut state, actor, [x, y, z]) = flat_player_fixture();
    for _ in 0..75 {
        run_tick(&mut state, &[]);
    }
    state
        .players
        .get_mut(&actor)
        .unwrap()
        .vitals
        .add_exhaustion(4.0);
    run_tick(&mut state, &[]);
    assert_eq!(state.players[&actor].vitals.saturation, 5.0);
    place(&mut state, [x, y - 1.0, z + 1.0], "sand", &[]);
    place(&mut state, [x, y, z + 1.0], "cactus", &[]);
    let mut updates = Vec::new();
    for t in 0..=10 {
        let input = (t == 0).then(|| movement([x, y, z + 0.25], true));
        let (_, drain, _) = run_tick(&mut state, input.as_slice());
        for (c, changes) in drain {
            if c == OWNER {
                for change in changes {
                    if let PlayerChange::Health {
                        health, saturation, ..
                    } = change
                    {
                        updates.push((t, health, saturation));
                    }
                }
            }
        }
    }
    assert_eq!(
        updates,
        [(0, 19.0, 4.0), (9, 19.666666, 4.0), (10, 18.666666, 3.0)]
    );
}
