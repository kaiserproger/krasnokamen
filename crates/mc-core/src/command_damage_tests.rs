use super::*;
use crate::boundary::{EntityEvent, PlayerChange};
use mc_nbt::Tag;

fn run(state: &mut TickState, actor: EntityId, text: &str) -> ChangeSet {
    let command = crate::commands::parse(text, true).unwrap();
    let mut changes = ChangeSet::default();
    crate::command_execution::execute(state, ConnectionId(1), actor, &command, &mut changes);
    changes
}

fn feedback(state: &TickState, key: &str) -> bool {
    state.outbox.get(&ConnectionId(1)).into_iter().flatten().any(|change| {
        matches!(change, PlayerChange::StyledChat { content: Tag::Compound(fields) }
            if fields.iter().any(|(name, value)| name == "translate" && matches!(value, Tag::String(value) if value == key)))
    })
}

#[test]
fn damage_command_parses_vanilla_forms_and_rejects_before_mutation() {
    for text in [
        "damage @s 0",
        "damage @p 3.5 generic",
        "damage @e[type=pig,limit=1] 2 minecraft:fall at ~1 ~ ~",
        "damage @s 2 arrow by @e[type=pig,limit=1]",
        "damage @s 2 mob_attack by @p from @s",
    ] {
        assert!(crate::commands::parse(text, true).is_ok(), "{text}");
    }
    for text in [
        "damage @a 2",
        "damage @e 2",
        "damage @s -1",
        "damage @s NaN",
        "damage @s inf",
        "damage @s 2 absent",
        "damage @s 2 mob_attack_no_aggro",
        "damage @s 2 generic by @a",
        "damage @s 2 generic by @s from @e",
        "damage @s 2 generic at ~ ^ ~",
        "damage @s 2 by @s",
    ] {
        assert!(crate::commands::parse(text, true).is_err(), "{text}");
    }
    assert!(crate::commands::parse("damage @s 1", false).is_err());
    for id in 0.. {
        let Some(name) = mc_data::required_registry_entry("damage_type", id) else {
            break;
        };
        if let Some((kind, identity)) = DamageKind::command_type(name.as_str()) {
            let source = Some(DamageSource::Command {
                connection: ConnectionId(1),
                damage_type: identity,
                direct: None,
                cause: None,
                position: None,
            });
            assert_eq!(
                crate::intent::hit_type_name(kind, source, true),
                name.as_str()
            );
            assert_eq!(crate::intent::hit_type_id(kind, source, true), id as i32);
        }
    }
}

#[test]
fn damage_command_commits_default_damage_and_reports_actual_rejection() {
    let (mut state, actor, _) = crate::hostile_tests::setup(8.0);
    state.outbox.clear();
    let before = state.players[&actor].vitals.health;
    run(&mut state, actor, "damage @s 3");
    assert_eq!(state.players[&actor].vitals.health, before - 3.0);
    assert!(state.merge_damage.is_empty());
    assert!(feedback(&state, "commands.damage.success"));
    state.outbox.clear();
    run(&mut state, actor, "damage @s 2");
    assert_eq!(state.players[&actor].vitals.health, before - 3.0);
    assert!(feedback(&state, "commands.damage.invulnerable"));
    assert!(!feedback(&state, "commands.damage.success"));
    state.outbox.clear();
    let changes = run(&mut state, actor, "damage @s 5");
    assert_eq!(state.players[&actor].vitals.health, before - 5.0);
    assert!(feedback(&state, "commands.damage.success"));
    assert!(
        !changes
            .entity_events
            .iter()
            .any(|event| matches!(event, EntityEvent::Damage { .. }))
    );
}

#[test]
fn standalone_damage_has_no_future_player_step_to_publish_health() {
    let (mut state, actor, _) = crate::hostile_tests::setup(8.0);
    state.outbox.clear();
    run(&mut state, actor, "damage @s 0.5 minecraft:generic");
    run(&mut state, actor, "damage @s 1 minecraft:generic");
    let changes = &state.outbox[&ConnectionId(1)];
    let health = changes.iter().filter_map(|change| match change {
        PlayerChange::Health { health, .. } => Some(*health),
        _ => None,
    });
    assert!(health.eq([19.5, 19.0]));
    assert_eq!(
        changes
            .iter()
            .filter(|c| matches!(c, PlayerChange::Damage { .. }))
            .count(),
        1
    );
    assert!(feedback(&state, "commands.damage.success"));
}

#[test]
fn damage_command_retains_explicit_position_and_direct_cause_identity() {
    let (mut state, actor, centre) = crate::hostile_tests::setup(8.0);
    let actor_slot = state.entities.slot_of(actor).unwrap();
    let origin = state.entities.pos(actor_slot);
    let changes = run(&mut state, actor, "damage @s 2 fall at ~1 ~ ~");
    assert!(changes.entity_events.iter().any(|event| matches!(event,
        EntityEvent::Damage { entity, cause: None, direct: None, source_position: Some(position), .. }
        if *entity == actor && *position == [origin[0] + 1.0, origin[1], origin[2]])));
    state.tick += crate::entities::HURT_INVULNERABLE_TICKS;
    let pig_type = state.registry.entity_type_id("minecraft:pig").unwrap();
    let pig = state.spawn_mob(pig_type, centre, 10.0);
    let changes = run(
        &mut state,
        actor,
        "damage @s 1 mob_attack by @e[type=pig,limit=1] from @s",
    );
    let type_id = mc_data::required_registry_entry_id(
        "damage_type",
        &mc_data::Identifier::parse("minecraft:mob_attack").unwrap(),
    )
    .unwrap() as i32;
    assert!(changes.entity_events.iter().any(|event| matches!(event,
        EntityEvent::Damage { entity, source_type_id, cause: Some(cause), direct: Some(direct), source_position: None }
        if *entity == actor && *cause == actor && *direct == pig && *source_type_id == type_id)));
}

#[test]
fn damage_without_origin_tracks_passive_travel_but_actual_origins_apply_knockback() {
    use crate::boundary::PlayerInput;
    use crate::tick::run_tick;
    let connection = ConnectionId(1);
    for origin in [
        "",
        " at ~ ~ ~",
        " at ~2 ~ ~",
        " by @e[type=pig,limit=1]",
        " by @e[type=pig,limit=1] from @s",
    ] {
        let (mut state, player, centre) = crate::hostile_tests::setup(8.0);
        let slot = state.entities.slot_of(player).unwrap();
        let actor = state.players.get_mut(&player).unwrap();
        actor.awaiting_teleport = None;
        actor.game_mode = crate::commands::GameMode::Survival;
        state.entities.set_ground(slot, true);
        run_tick(&mut state, &[]);
        assert!(state.entities.ground(slot));
        if origin.starts_with(" by") {
            state.spawn_mob(
                state.registry.entity_type_id("minecraft:pig").unwrap(),
                centre,
                10.0,
            );
        }
        let hit = PlayerInput::Command {
            connection,
            permission_level: 4,
            command: format!("damage @s 1 minecraft:generic{origin}"),
        };
        let mut impulses = Vec::new();
        // No second impulse for a rejected repeat in the same hurt window.
        for tick in 0..3 {
            let inputs = if tick < 2 {
                std::slice::from_ref(&hit)
            } else {
                &[]
            };
            let (_, messages, _) = run_tick(&mut state, inputs);
            for (id, changes) in messages {
                for change in changes {
                    if let PlayerChange::Motion { entity, velocity } = change {
                        assert_eq!((id, entity), (connection, player));
                        impulses.push((tick, velocity));
                    }
                }
            }
            assert_eq!(state.players[&player].vitals.health, 19.0, "{origin}");
        }
        let [(0, [x, y, z])] = impulses.as_slice() else {
            panic!("{origin}: {impulses:?}")
        };
        match origin {
            "" => {
                assert_eq!([*x, *z], [0.0; 2]);
                assert!((*y / 20.0 + 0.0784000015258789).abs() < 1e-12);
                assert_eq!(state.entities.vel(slot), [0.0; 3]);
                assert_eq!(state.entities.horizontal_impulse(slot), [0.0; 2]);
            }
            " at ~ ~ ~" => {
                assert!((mc_physics::mth::length2(*x, *z) - 8.0).abs() < 0.001);
                assert_eq!(*y, 8.0);
            }
            _ => assert_eq!([*x, *y, *z], [-8.0, 8.0, 0.0], "{origin}"),
        }
    }
}

#[test]
fn damage_command_missing_source_does_not_stage_or_apply_damage() {
    let (mut state, actor, _) = crate::hostile_tests::setup(8.0);
    state.outbox.clear();
    let before = state.players[&actor].vitals.health;
    run(
        &mut state,
        actor,
        "damage @s 100 generic by @e[type=pig,limit=1]",
    );
    assert_eq!(state.players[&actor].vitals.health, before);
    assert!(state.merge_damage.is_empty());
    assert!(!feedback(&state, "commands.damage.success"));
    assert!(state.outbox[&ConnectionId(1)].iter().any(
        |change| matches!(change, PlayerChange::Chat { message } if message.contains("exactly one"))
    ));
}

#[test]
fn damage_command_lethal_hit_credits_player_and_preserves_damage_type() {
    let (mut state, actor, centre) = crate::hostile_tests::setup(8.0);
    let name = state.connections.name_of(actor).unwrap().to_owned();
    for args in [
        vec!["objectives", "add", "kills", "totalKillCount"],
        vec!["players", "set", "@s", "kills", "0"],
    ] {
        let command = crate::scoreboard::ScoreboardCommand::parse("scoreboard", &args).unwrap();
        crate::scoreboard::execute(&mut state, actor, &command);
    }
    let pig_type = state.registry.entity_type_id("minecraft:pig").unwrap();
    let pig = state.spawn_mob(pig_type, centre, 10.0);
    let changes = run(
        &mut state,
        actor,
        "damage @e[type=pig,limit=1] 100 generic by @s",
    );
    assert!(
        changes
            .entity_events
            .iter()
            .any(|event| matches!(event, EntityEvent::Death { entity } if *entity == pig))
    );
    assert_eq!(state.scoreboard.scores[&name]["kills"].value, 1);
    state.commit_merge_effects();
    assert_eq!(state.scoreboard.scores[&name]["kills"].value, 1);
}

#[test]
fn named_damage_identities_reach_committed_events() {
    for name in [
        "freeze",
        "fly_into_wall",
        "cramming",
        "sonic_boom",
        "stalagmite",
        "dragon_breath",
        "indirect_magic",
    ] {
        let (mut state, actor, _) = crate::hostile_tests::setup(8.0);
        let before = state.players[&actor].vitals.health;
        let identity = mc_data::Identifier::parse(format!("minecraft:{name}")).unwrap();
        let type_id = mc_data::required_registry_entry_id("damage_type", &identity).unwrap() as i32;
        let changes = run(&mut state, actor, &format!("damage @s 2 {identity}"));
        assert_eq!(state.players[&actor].vitals.health, before - 2.0, "{name}");
        assert!(
            changes.entity_events.iter().any(|event| matches!(
                event,
                EntityEvent::Damage { entity, source_type_id, .. }
                    if *entity == actor && *source_type_id == type_id
            )),
            "{name}: committed damage must retain the requested identity"
        );
    }
}
