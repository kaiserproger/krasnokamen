use super::{flat_player_fixture, join};
use crate::boundary::{EntityEvent, PlayerChange};
use crate::projectiles::{ProjectileKind, ProjectileState};
use crate::scoreboard::{self, ScoreboardCommand};
use crate::tick::{DamagePiece, run_tick};
use mc_command_feedback::{text, translated};
use mc_data::ItemStack;
use mc_domain::ConnectionId;
use mc_nbt::Tag;
use mc_survival::DamageKind;

#[test]
fn damage_scoreboard_auto_criteria_accept_authoritative_values() {
    let (mut state, player, _) = flat_player_fixture();
    let name = state.connections.name_of(player).unwrap().to_owned();
    state.players.get_mut(&player).unwrap().vitals.food = 7;
    state.players.get_mut(&player).unwrap().vitals.air = 123;
    state
        .players
        .get_mut(&player)
        .unwrap()
        .vitals
        .experience
        .add_points(42);
    for (criterion, expected) in [
        ("food", 7),
        ("air", 123),
        ("xp", 42),
        ("level", 4),
        ("armor", 0),
    ] {
        let command =
            ScoreboardCommand::parse("scoreboard", &["objectives", "add", criterion, criterion])
                .unwrap();
        scoreboard::execute(&mut state, player, &command);
        scoreboard::automatic(&mut state, &[], &[]);
        assert_eq!(state.scoreboard.scores[&name][criterion].value, expected);
    }
}

#[test]
fn damage_scoreboard_death_visibility_options_roundtrip() {
    let (mut state, player, _) = flat_player_fixture();
    for args in [
        vec!["add", "allies"],
        vec!["join", "allies"],
        vec!["modify", "allies", "deathMessageVisibility", "never"],
    ] {
        let command = ScoreboardCommand::parse("team", &args).unwrap();
        scoreboard::execute(&mut state, player, &command);
    }
    let saved = state.scoreboard.to_nbt();
    assert!(format!("{saved:?}").contains("DeathMessageVisibility"));
    assert_eq!(
        scoreboard::Scoreboard::from_nbt(&saved).unwrap(),
        state.scoreboard
    );
}

#[test]
fn damage_scoreboard_death_notification_ignores_broadcast_rule() {
    let (mut state, player, _) = flat_player_fixture();
    join(&mut state, 2, "observer");
    state
        .gamerules
        .insert("show_death_messages".into(), "false".into());
    state.outbox.clear();
    let slot = state.entities.slot_of(player).unwrap();
    state.merge_damage.push((
        slot,
        DamagePiece {
            amount: f32::MAX,
            kind: DamageKind::Void,
            source: None,
            physical: None,
            custom_armor: false,
        },
    ));
    state.commit_merge_effects();
    assert!(
        state.outbox[&ConnectionId(1)]
            .iter()
            .any(|change| matches!(change, PlayerChange::Died { .. }))
    );
    assert!(
        !state
            .outbox
            .get(&ConnectionId(2))
            .into_iter()
            .flatten()
            .any(|change| matches!(
                change,
                PlayerChange::Chat { .. } | PlayerChange::StyledChat { .. }
            ))
    );
}

#[test]
fn damage_scoreboard_generic_kill_notifies_victim_and_filters_all_team_modes() {
    for (visibility, teammate_sees, outsider_sees) in [
        ("always", true, true),
        ("never", false, false),
        ("hideForOtherTeams", true, false),
        ("hideForOwnTeam", false, true),
    ] {
        let (mut state, player, _) = flat_player_fixture();
        join(&mut state, 2, "ally");
        join(&mut state, 3, "outsider");
        for args in [
            vec!["add", "allies"],
            vec!["join", "allies"],
            vec!["join", "allies", "ally"],
            vec!["modify", "allies", "deathMessageVisibility", visibility],
        ] {
            scoreboard::execute(
                &mut state,
                player,
                &ScoreboardCommand::parse("team", &args).unwrap(),
            );
        }
        state.outbox.clear();
        let command = crate::commands::parse("kill @s", true).unwrap();
        crate::command_execution::execute(
            &mut state,
            ConnectionId(1),
            player,
            &command,
            &mut Default::default(),
        );
        state.commit_merge_effects();
        assert!(state.outbox[&ConnectionId(1)].iter().any(|change|
            matches!(change, PlayerChange::Died { message } if format!("{message:?}").contains("death.attack.genericKill"))));
        for (connection, sees) in [(2, teammate_sees), (3, outsider_sees)] {
            assert_eq!(
                state
                    .outbox
                    .get(&ConnectionId(connection))
                    .into_iter()
                    .flatten()
                    .any(|change| matches!(change, PlayerChange::StyledChat { .. })),
                sees,
                "{visibility}"
            );
        }
        assert_eq!(
            scoreboard::Scoreboard::from_nbt(&state.scoreboard.to_nbt()).unwrap(),
            state.scoreboard
        );
    }
}

#[derive(Clone, Copy)]
enum FireballOwner {
    Absent,
    RemovedBefore,
    RemovedAfter,
    NamedRemovedAfter,
    Mob,
    NamedMob,
    NamedUnarmed,
    NamedMainHand,
    Minecart,
    Player,
}

fn fireball_death(kind: ProjectileKind, owner: FireballOwner, direct_name: Option<&str>) -> Tag {
    let (mut state, victim, [x, y, z]) = flat_player_fixture();
    let ally = join(&mut state, 2, "ally");
    let outsider = join(&mut state, 3, "outsider");
    for (player, dz) in [(ally, 2.0), (outsider, -2.0)] {
        let slot = state.entities.slot_of(player).unwrap();
        state.entities.set_pos(slot, [x - 4.0, y, z + dz]);
    }
    for args in [
        &["add", "allies"][..],
        &["join", "allies"],
        &["join", "allies", "ally"],
        &[
            "modify",
            "allies",
            "deathMessageVisibility",
            "hideForOtherTeams",
        ],
    ] {
        scoreboard::execute(
            &mut state,
            victim,
            &ScoreboardCommand::parse("team", args).unwrap(),
        );
    }
    let slot = state.entities.slot_of(victim).unwrap();
    state.entities.set_pos(slot, [x, y, z]);
    state.entities.row_mut(slot).protected_until = 0;
    state.players.get_mut(&victim).unwrap().vitals.health = 1.0;

    let stick = state
        .registry
        .items
        .id_of(&mc_data::Identifier::parse("minecraft:stick").unwrap())
        .unwrap();
    let shooter = match owner {
        FireballOwner::Absent => None,
        FireballOwner::Player => {
            let inventory = &mut state.players.get_mut(&ally).unwrap().inventory;
            inventory.selected = 3;
            inventory.slots[3] = ItemStack::new(stick, 1).with_custom_name("Spark");
            inventory.slots[mc_inventory::OFF_HAND] =
                ItemStack::new(stick, 1).with_custom_name("Other");
            Some(ally)
        }
        _ => {
            let name = if matches!(owner, FireballOwner::Minecart) {
                "minecraft:minecart"
            } else {
                "minecraft:blaze"
            };
            let type_id = state.registry.entity_type_id(name).unwrap();
            let id = state.spawn_mob(type_id, [x + 4.0, y, z], 20.0);
            let row = state.entities.row_mut(state.entities.slot_of(id).unwrap());
            row.controls.no_ai = true;
            let appearance = std::sync::Arc::make_mut(&mut row.appearance);
            if !matches!(owner, FireballOwner::Mob | FireballOwner::RemovedAfter) {
                appearance.custom_name = Some("Ember".into());
            }
            // A nonliving main hand and a living offhand must both be ignored.
            if !matches!(owner, FireballOwner::NamedUnarmed) {
                let main = matches!(
                    owner,
                    FireballOwner::Minecart | FireballOwner::NamedMainHand
                );
                let label = if matches!(owner, FireballOwner::NamedMainHand) {
                    "Spark"
                } else {
                    "Other"
                };
                appearance.equipment[usize::from(!main)] =
                    Some(ItemStack::new(stick, 1).with_custom_name(label));
            }
            Some(id)
        }
    };
    let uuid = shooter.map(|id| state.entities.row(state.entities.slot_of(id).unwrap()).uuid);
    let projectile = crate::projectiles::launch(
        &mut state,
        ProjectileState::new(kind, uuid, ItemStack::EMPTY),
        [x + 2.0, y + 0.9, z],
        [-3.0, 0.0, 0.0],
    )
    .unwrap();
    if let Some(name) = direct_name {
        let slot = state.entities.slot_of(projectile).unwrap();
        std::sync::Arc::make_mut(&mut state.entities.row_mut(slot).appearance).custom_name =
            Some(name.into());
    }
    let assert_impact = |events: &[EntityEvent]| {
        assert!(
            events.iter().any(|event| matches!(
                event,
                EntityEvent::Damage { entity, direct: Some(id), .. }
                    if *entity == victim && *id == projectile
            )),
            "expected direct {kind:?} impact: {events:?}"
        );
    };
    state.outbox.clear();
    let drains = match owner {
        FireballOwner::RemovedAfter | FireballOwner::NamedRemovedAfter => {
            // Split at the real impact/merge boundary: both rows are gone
            // when damage commits, but the UUID resolved when the hit landed.
            let mut intents = Vec::new();
            crate::projectiles::run(
                &mut state,
                &mut intents,
                &[(projectile, crate::hostile::Special::Projectile)],
            );
            assert!(state.entities.slot_of_any(projectile).is_none());
            state.remove_entity(state.entities.slot_of(shooter.unwrap()).unwrap());
            state.merge(&mut intents);
            let (_, events, _, _) = state.commit_merge_effects();
            assert_impact(&events);
            state.outbox.drain().collect()
        }
        _ => {
            if matches!(owner, FireballOwner::RemovedBefore) {
                state.remove_entity(state.entities.slot_of(shooter.unwrap()).unwrap());
            }
            let (output, drains, _) = run_tick(&mut state, &[]);
            assert_impact(&output.changes.entity_events);
            drains
        }
    };
    assert!(state.entities.slot_of_any(projectile).is_none());

    let mut death = None;
    let mut broadcast = None;
    for (connection, changes) in drains {
        for change in changes {
            match (connection, change) {
                (ConnectionId(1), PlayerChange::Died { message }) => {
                    assert!(death.replace(message).is_none());
                }
                (ConnectionId(2), PlayerChange::StyledChat { content }) => {
                    assert!(broadcast.replace(content).is_none());
                }
                (ConnectionId(3), PlayerChange::StyledChat { content }) => {
                    panic!("team-only announcement leaked: {content:?}");
                }
                _ => {}
            }
        }
    }
    let message = death.expect("a direct hit killed the player");
    assert_eq!(broadcast.as_ref(), Some(&message));
    message
}

#[test]
fn fireball_death_without_owner_keeps_removed_small_fireball_as_direct_argument() {
    for (kind, name) in [
        (
            ProjectileKind::SmallFireball,
            "entity.minecraft.small_fireball",
        ),
        (ProjectileKind::Fireball, "entity.minecraft.fireball"),
    ] {
        assert_eq!(
            fireball_death(kind, FireballOwner::Absent, None),
            translated(
                "death.attack.onFire",
                vec![text("sweep"), translated(name, vec![])]
            )
        );
    }
}

#[test]
fn fireball_death_after_owner_removal_does_not_credit_the_former_shooter() {
    for (kind, name) in [
        (
            ProjectileKind::SmallFireball,
            "entity.minecraft.small_fireball",
        ),
        (ProjectileKind::Fireball, "entity.minecraft.fireball"),
    ] {
        for direct in [None, Some("Flare")] {
            let display = direct.map_or_else(|| translated(name, vec![]), text);
            assert_eq!(
                fireball_death(kind, FireballOwner::RemovedBefore, direct),
                translated("death.attack.onFire", vec![text("sweep"), display])
            );
        }
    }
}

#[test]
fn fireball_death_keeps_the_shooter_who_disappears_after_impact() {
    for kind in [ProjectileKind::SmallFireball, ProjectileKind::Fireball] {
        for (owner, name) in [
            (
                FireballOwner::RemovedAfter,
                translated("entity.minecraft.blaze", vec![]),
            ),
            (FireballOwner::NamedRemovedAfter, text("Ember")),
        ] {
            for direct in [None, Some("Flare")] {
                assert_eq!(
                    fireball_death(kind, owner, direct),
                    translated("death.attack.fireball", vec![text("sweep"), name.clone()])
                );
            }
        }
    }
}

#[test]
fn ordinary_burn_death_has_no_projectile_argument() {
    let (mut state, victim, _) = flat_player_fixture();
    let slot = state.entities.slot_of(victim).unwrap();
    state.entities.row_mut(slot).protected_until = 0;
    state.players.get_mut(&victim).unwrap().vitals.health = 1.0;
    state.entities.body_mut(slot).burn_ticks = 40;
    state.tick = 20;
    let mut intents = Vec::new();
    crate::contact_hazards::run(&mut state, &mut intents);
    state.merge(&mut intents);
    state.commit_merge_effects();
    let expected = translated("death.attack.onFire", vec![text("sweep")]);
    assert!(
        state.outbox[&ConnectionId(1)]
            .iter()
            .any(|change| matches!(change, PlayerChange::Died { message } if *message == expected))
    );
}

#[test]
fn fireball_death_keeps_named_direct_only_when_unattributed() {
    for kind in [ProjectileKind::SmallFireball, ProjectileKind::Fireball] {
        assert_eq!(
            fireball_death(kind, FireballOwner::Absent, Some("Flare")),
            translated("death.attack.onFire", vec![text("sweep"), text("Flare")])
        );
        assert_eq!(
            fireball_death(kind, FireballOwner::Mob, Some("Flare")),
            translated(
                "death.attack.fireball",
                vec![text("sweep"), translated("entity.minecraft.blaze", vec![])]
            )
        );
    }
}

#[test]
fn fireball_death_names_shooter_but_not_offhand_or_nonliving_equipment() {
    for kind in [ProjectileKind::SmallFireball, ProjectileKind::Fireball] {
        assert_eq!(
            fireball_death(kind, FireballOwner::Mob, None),
            translated(
                "death.attack.fireball",
                vec![text("sweep"), translated("entity.minecraft.blaze", vec![])]
            )
        );
        for owner in [
            FireballOwner::NamedMob,
            FireballOwner::NamedUnarmed,
            FireballOwner::Minecart,
        ] {
            for direct in [None, Some("Flare")] {
                assert_eq!(
                    fireball_death(kind, owner, direct),
                    translated("death.attack.fireball", vec![text("sweep"), text("Ember")])
                );
            }
        }
    }
}

#[test]
fn fireball_death_names_living_shooters_selected_item_as_a_chat_component() {
    use mc_data::item_nbt::field;

    for kind in [ProjectileKind::SmallFireball, ProjectileKind::Fireball] {
        for (owner, shooter_name) in [
            (FireballOwner::Player, "ally"),
            (FireballOwner::NamedMainHand, "Ember"),
        ] {
            for direct in [None, Some("Flare")] {
                let message = fireball_death(kind, owner, direct);
                let Tag::Compound(fields) = &message else {
                    panic!("missing death component: {message:?}");
                };
                assert_eq!(
                    field(fields, "translate"),
                    Some(&Tag::String("death.attack.fireball.item".into()))
                );
                let Some(Tag::List(args)) = field(fields, "with") else {
                    panic!("missing death arguments: {message:?}");
                };
                let [victim, shooter, item] = args.elements.as_slice() else {
                    panic!("wrong item message arity: {message:?}");
                };
                assert_eq!(victim, &text("sweep"));
                assert_eq!(shooter, &text(shooter_name));
                let language = [("chat.square_brackets".into(), "[%s]".into())].into();
                assert_eq!(
                    mc_data::text_component::component_text(item, Some(&language)).as_deref(),
                    Some("[Spark]")
                );
                mc_nbt::write_network_value(&mut Vec::new(), &message).unwrap();
            }
        }
    }
}

#[test]
fn damage_scoreboard_damage_identities_are_distinct_and_registry_backed() {
    for (kind, name) in [
        (DamageKind::GenericKill, "generic_kill"),
        (DamageKind::Void, "out_of_world"),
        (DamageKind::Freeze, "freeze"),
        (DamageKind::FlyIntoWall, "fly_into_wall"),
        (DamageKind::Cramming, "cramming"),
        (DamageKind::SonicBoom, "sonic_boom"),
        (DamageKind::IndirectMagic, "indirect_magic"),
        (DamageKind::Stalagmite, "stalagmite"),
    ] {
        let expected = format!("minecraft:{name}");
        assert_eq!(kind.type_name(false), expected);
        assert_eq!(
            mc_data::required_registry_entry("damage_type", kind.type_id(false) as u32)
                .unwrap()
                .as_str(),
            expected
        );
    }
    assert!(DamageKind::GenericKill.bypasses_invulnerability());
    assert!(!DamageKind::SonicBoom.bypasses_invulnerability());
}

#[test]
fn damage_scoreboard_counter_criteria_allow_writes_and_swap_sources() {
    let (mut state, player, _) = flat_player_fixture();
    for criterion in ["deathCount", "playerKillCount", "totalKillCount"] {
        for args in [
            vec!["objectives", "add", criterion, criterion],
            vec!["players", "set", "Alice", criterion, "2"],
            vec!["players", "add", "Alice", criterion, "3"],
            vec!["players", "remove", "Alice", criterion, "1"],
        ] {
            let command = ScoreboardCommand::parse("scoreboard", &args).unwrap();
            scoreboard::execute(&mut state, player, &command);
        }
        assert_eq!(state.scoreboard.scores["Alice"][criterion].value, 4);
    }
    for args in [
        vec!["objectives", "add", "scratch", "dummy"],
        vec!["players", "set", "Bob", "scratch", "9"],
        vec![
            "players",
            "operation",
            "Bob",
            "scratch",
            "><",
            "Alice",
            "deathCount",
        ],
    ] {
        let command = ScoreboardCommand::parse("scoreboard", &args).unwrap();
        scoreboard::execute(&mut state, player, &command);
    }
    assert_eq!(state.scoreboard.scores["Bob"]["scratch"].value, 4);
    assert_eq!(state.scoreboard.scores["Alice"]["deathCount"].value, 9);
}

#[test]
fn damage_scoreboard_actual_mob_and_player_deaths_credit_distinct_kill_counters_once() {
    let (mut state, player, position) = flat_player_fixture();
    let name = state.connections.name_of(player).unwrap().to_owned();
    for criterion in ["totalKillCount", "playerKillCount"] {
        for args in [
            vec!["objectives", "add", criterion, criterion],
            vec!["players", "set", "@s", criterion, "0"],
        ] {
            let command = ScoreboardCommand::parse("scoreboard", &args).unwrap();
            scoreboard::execute(&mut state, player, &command);
        }
    }
    let zombie_type = state
        .registry
        .entity_types
        .id_of(&mc_data::Identifier::parse("minecraft:zombie").unwrap())
        .unwrap();
    let mob = state.spawn_mob(
        zombie_type,
        [position[0] + 4.0, position[1], position[2]],
        20.0,
    );
    join(&mut state, 2, "victim");
    let victim = state.connections.entity_of(ConnectionId(2)).unwrap();
    for (target, total, player_kills) in [(mob, 1, 0), (victim, 2, 1)] {
        let slot = state.entities.slot_of(target).unwrap();
        state.entities.row_mut(slot).protected_until = 0;
        state.merge_damage.push((
            slot,
            DamagePiece {
                amount: 100.0,
                kind: DamageKind::Melee,
                source: Some(crate::intent::DamageSource::Melee {
                    attacker: player,
                    position,
                    yaw: 0.0,
                    bonus_knockback: 0.0,
                    sweep: false,
                    fire_ticks: 0,
                    bane_ticks: 0,
                }),
                physical: None,
                custom_armor: false,
            },
        ));
        state.commit_merge_effects();
        assert_eq!(
            state.scoreboard.scores[&name]["totalKillCount"].value,
            total
        );
        assert_eq!(
            state.scoreboard.scores[&name]["playerKillCount"].value,
            player_kills
        );
        state.commit_merge_effects();
        assert_eq!(
            state.scoreboard.scores[&name]["totalKillCount"].value,
            total
        );
        assert_eq!(
            state.scoreboard.scores[&name]["playerKillCount"].value,
            player_kills
        );
    }
}
