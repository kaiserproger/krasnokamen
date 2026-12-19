use super::*;

const A: ConnectionId = ConnectionId(1);
const B: ConnectionId = ConnectionId(2);

fn damage(connection: ConnectionId, amount: &str) -> PlayerInput {
    PlayerInput::Command {
        connection,
        permission_level: 2,
        command: format!("damage @s {amount} minecraft:generic"),
    }
}

fn visible(
    drains: &[(ConnectionId, Vec<PlayerChange>)],
    owner: ConnectionId,
) -> Vec<(&'static str, f32)> {
    drains
        .iter()
        .filter(|(conn, _)| *conn == owner)
        .flat_map(|(_, list)| list)
        .filter_map(|change| match change {
            PlayerChange::Health { health, .. } => Some(("hp", *health)),
            PlayerChange::Damage { .. } => Some(("damage", 0.0)),
            PlayerChange::Died { .. } => Some(("died", 0.0)),
            PlayerChange::Respawned { .. } => Some(("respawn", 0.0)),
            PlayerChange::Motion { .. } => Some(("motion", 0.0)),
            _ => None,
        })
        .collect()
}

fn stream(drains: &[(ConnectionId, Vec<PlayerChange>)], owner: ConnectionId) -> Vec<&'static str> {
    drains
        .iter()
        .filter(|(conn, _)| *conn == owner)
        .flat_map(|(_, list)| list)
        .filter_map(|change| match change {
            PlayerChange::Health { .. } => Some("hp"),
            PlayerChange::Damage { .. } => Some("damage"),
            PlayerChange::Died { .. } => Some("died"),
            PlayerChange::Respawned { .. } => Some("respawn"),
            PlayerChange::Motion { .. } => Some("motion"),
            PlayerChange::Chat { .. } | PlayerChange::StyledChat { .. } => Some("chat"),
            _ => None,
        })
        .collect()
}

fn pair() -> (TickState, EntityId, EntityId) {
    let (mut state, a, pos) = flat_player_fixture();
    let b = join(&mut state, 2, "neighbor");
    state.difficulty = Difficulty::Normal;
    for (actor, offset) in [(a, 0.0), (b, 2.0)] {
        let slot = state.entities.slot_of(actor).unwrap();
        state
            .entities
            .set_pos(slot, [pos[0] + offset, pos[1], pos[2]]);
        state.entities.set_ground(slot, true);
        state.entities.row_mut(slot).protected_until = 0;
    }
    (state, a, b)
}

fn live_pair() -> (TickState, EntityId, EntityId) {
    let (mut state, a, b) = pair();
    let mut nether = TickState::new(
        state.registry.clone(),
        crate::horde_bench::flat_world(&state.registry),
        0,
        512,
    );
    nether.dimension = crate::dimensions::Dimension::Nether;
    state
        .other_dimensions
        .insert(crate::dimensions::Dimension::Nether, Box::new(nether));
    (state, a, b)
}

fn place_block(state: &mut TickState, pos: [f64; 3], name: &str) {
    let id = state
        .registry
        .blocks
        .block(&mc_data::Identifier::parse(format!("minecraft:{name}")).unwrap())
        .unwrap()
        .default
        .0;
    state.world.set_block(
        pos[0].floor() as i32,
        pos[1].floor() as i32,
        pos[2].floor() as i32,
        id,
    );
    state.world.fold_overlay();
}

#[test]
fn command_excess_and_recovery_have_one_post_food_health_per_owner() {
    let (mut state, a, b) = pair();
    let (_, first, _) = run_tick(&mut state, &[damage(A, "0.5")]);
    assert_eq!(
        visible(&first, A),
        [("damage", 0.0), ("motion", 0.0), ("hp", 19.5)]
    );
    assert!(visible(&first, B).is_empty());
    for _ in 1..9 {
        run_tick(&mut state, &[]);
    }
    let (_, due, _) = run_tick(
        &mut state,
        &[damage(A, "1"), damage(B, "0.5"), damage(B, "2")],
    );
    assert_eq!(visible(&due, A), [("hp", 19.833334)]);
    assert_eq!(
        visible(&due, B),
        [("damage", 0.0), ("motion", 0.0), ("hp", 18.0)]
    );
    assert_eq!(state.players[&a].vitals.health, 19.833334);
    assert_eq!(state.players[&b].vitals.health, 18.0);
    let (_, next, _) = run_tick(&mut state, &[]);
    assert!(visible(&next, A).is_empty() && visible(&next, B).is_empty());
}

#[test]
fn damage_then_leave_does_not_publish_to_the_swapped_player_or_next_session() {
    let (mut state, a, b) = pair();
    let uuid = state.connections.uuid_of(A).unwrap();
    let (_, left, _) = run_tick(
        &mut state,
        &[damage(A, "1"), PlayerInput::Leave { connection: A }],
    );
    assert!(visible(&left, A).is_empty() && visible(&left, B).is_empty());
    assert_eq!(state.offline_players[&uuid].health, 19.0);
    assert_eq!(state.players[&b].vitals.health, 20.0);
    let (_, joined, _) = run_tick(
        &mut state,
        &[PlayerInput::Join {
            connection: A,
            uuid,
            name: "sweep".into(),
            permission_level: 0,
        }],
    );
    assert_ne!(state.connections.entity_of(A).unwrap(), a);
    assert_eq!(visible(&joined, A), [("hp", 19.0)]);
    assert!(visible(&joined, B).is_empty());
}

fn assert_later_external_hit(mut state: TickState, actor: EntityId, attacker: EntityId) {
    let victim = state.entities.slot_of(actor).unwrap();
    let position = state
        .entities
        .pos(state.entities.slot_of(attacker).unwrap());
    state.plugin_damage.push((
        victim,
        DamagePiece {
            kind: DamageKind::Melee,
            amount: 4.0,
            physical: None,
            custom_armor: false,
            source: Some(DamageSource::Melee {
                attacker,
                position,
                yaw: 0.0,
                bonus_knockback: 0.0,
                sweep: false,
                fire_ticks: 0,
                bane_ticks: 0,
            }),
        },
    ));
    let (_, batch, _) = run_tick(&mut state, &[damage(A, "0.5")]);
    let events = visible(&batch, A);
    let health = events
        .iter()
        .filter_map(|(kind, hp)| (*kind == "hp").then_some(*hp));
    assert!(health.eq([19.5, 16.0]), "{events:?}");
    assert_eq!(
        events.iter().filter(|(kind, _)| *kind == "damage").count(),
        1
    );
    assert_eq!(state.players[&actor].vitals.health, 16.0);
    assert_eq!(state.players[&attacker].vitals.health, 20.0);
}

#[test]
fn a_later_external_hit_keeps_its_own_health_after_the_food_step() {
    let (state, actor, attacker) = pair();
    assert_later_external_hit(state, actor, attacker);
    let (state, actor, attacker) = live_pair();
    assert_later_external_hit(state, actor, attacker);
}

#[test]
fn lethal_command_cancels_nonlethal_health_before_same_id_respawn() {
    for immediate in [false, true] {
        let (mut state, actor, _) = flat_player_fixture();
        let slot = state.entities.slot_of(actor).unwrap();
        state.entities.row_mut(slot).protected_until = 0;
        state
            .gamerules
            .insert("immediate_respawn".into(), immediate.to_string());
        let mut input = vec![damage(A, "0.5"), damage(A, "40")];
        if !immediate {
            input.push(PlayerInput::Respawn { connection: A });
        }
        let (_, life, _) = run_tick(&mut state, &input);
        let events = visible(&life, A)
            .into_iter()
            .filter(|(k, _)| *k != "motion")
            .collect::<Vec<_>>();
        assert_eq!(
            events,
            [
                ("damage", 0.0),
                ("hp", 0.0),
                ("died", 0.0),
                ("respawn", 0.0),
                ("hp", 20.0)
            ]
        );
        assert_eq!(state.connections.entity_of(A), Some(actor));
        assert_eq!(state.players[&actor].vitals.health, 20.0);
        let (_, next, _) = run_tick(&mut state, &[]);
        assert!(!visible(&next, A).iter().any(|(kind, _)| *kind == "hp"));
    }
}

#[test]
fn shared_command_hit_publishes_owner_motion_before_health() {
    let (mut state, a, b) = live_pair();
    let (_, first, _) = run_tick(&mut state, &[damage(A, "1")]);
    assert_eq!(
        stream(&first, A),
        ["damage", "chat", "motion", "hp"],
        "{:?}",
        stream(&first, A)
    );
    assert_eq!(
        visible(&first, A),
        [("damage", 0.0), ("motion", 0.0), ("hp", 19.0)]
    );
    assert!(visible(&first, B).is_empty());
    assert_eq!(state.players[&b].vitals.health, 20.0);
    let (_, next, _) = run_tick(&mut state, &[]);
    assert!(visible(&next, A).is_empty(), "{:?}", stream(&next, A));
    let (_, rejected, _) = run_tick(&mut state, &[damage(A, "1")]);
    assert_eq!(stream(&rejected, A), ["chat"]);
    assert!(visible(&rejected, A).is_empty());
    assert_eq!(state.players[&a].vitals.health, 19.0);
}

#[test]
fn shared_command_hit_keeps_recovery_after_motion() {
    let (mut state, a, _) = live_pair();
    let (_, first, _) = run_tick(&mut state, &[damage(A, "1")]);
    assert_eq!(
        visible(&first, A),
        [("damage", 0.0), ("motion", 0.0), ("hp", 19.0)]
    );
    let mut recovery = Vec::new();
    for tick in 1..=20u32 {
        let (_, batch, _) = run_tick(&mut state, &[]);
        let events = visible(&batch, A);
        if !events.is_empty() {
            recovery.push((tick, events));
        }
    }
    assert_eq!(
        recovery,
        [(9, vec![("hp", 19.833334)]), (19, vec![("hp", 20.0)])],
        "{recovery:?}"
    );
    assert_eq!(state.players[&a].vitals.health, 20.0);
}

#[test]
fn shared_command_lethal_hit_and_respawn_keep_health_order() {
    for immediate in [false, true] {
        let (mut state, actor, _) = live_pair();
        let slot = state.entities.slot_of(actor).unwrap();
        state.entities.row_mut(slot).protected_until = 0;
        state
            .gamerules
            .insert("immediate_respawn".into(), immediate.to_string());
        let (_, fatal, _) = run_tick(&mut state, &[damage(A, "40")]);
        let fatal_stream = if immediate {
            vec!["damage", "chat", "hp", "died", "chat", "respawn", "hp"]
        } else {
            vec!["damage", "chat", "hp", "died", "chat"]
        };
        assert_eq!(stream(&fatal, A), fatal_stream, "immediate={immediate}");
        assert_eq!(
            state.players[&actor].vitals.is_dead(),
            !immediate,
            "immediate={immediate}"
        );
        let (_, respawn, _) = if immediate {
            run_tick(&mut state, &[])
        } else {
            run_tick(&mut state, &[PlayerInput::Respawn { connection: A }])
        };
        if immediate {
            assert!(
                stream(&respawn, A).is_empty(),
                "immediate respawn must not repeat: {:?}",
                stream(&respawn, A)
            );
        } else {
            assert_eq!(
                stream(&respawn, A),
                ["respawn", "hp"],
                "immediate={immediate}"
            );
        }
        assert_eq!(state.players[&actor].vitals.health, 20.0);
    }
}

#[test]
fn live_command_excess_and_recovery_have_one_post_food_health_per_owner() {
    let (mut state, a, b) = live_pair();
    let (_, first, _) = run_tick(&mut state, &[damage(A, "0.5")]);
    assert_eq!(
        visible(&first, A),
        [("damage", 0.0), ("motion", 0.0), ("hp", 19.5)],
        "{:?}",
        visible(&first, A)
    );
    assert!(visible(&first, B).is_empty());
    for _ in 1..9 {
        run_tick(&mut state, &[]);
    }
    let (_, due, _) = run_tick(
        &mut state,
        &[damage(A, "1"), damage(B, "0.5"), damage(B, "2")],
    );
    assert_eq!(
        visible(&due, A),
        [("hp", 19.833334)],
        "{:?}",
        visible(&due, A)
    );
    assert_eq!(
        visible(&due, B),
        [("damage", 0.0), ("motion", 0.0), ("hp", 18.0)],
        "{:?}",
        visible(&due, B)
    );
    assert_eq!(state.players[&a].vitals.health, 19.833334);
    assert_eq!(state.players[&b].vitals.health, 18.0);
    let (_, next, _) = run_tick(&mut state, &[]);
    assert!(visible(&next, A).is_empty(), "{:?}", visible(&next, A));
    assert!(visible(&next, B).is_empty(), "{:?}", visible(&next, B));
}

#[test]
fn live_command_hurt_window_at_ten_lands_full_damage() {
    let (mut state, a, _) = live_pair();
    let (_, first, _) = run_tick(&mut state, &[damage(A, "0.5")]);
    assert_eq!(
        visible(&first, A),
        [("damage", 0.0), ("motion", 0.0), ("hp", 19.5)]
    );
    for _ in 1..9 {
        run_tick(&mut state, &[]);
    }
    let (_, healed, _) = run_tick(&mut state, &[]);
    assert_eq!(visible(&healed, A), [("hp", 20.0)]);
    let (_, full, _) = run_tick(&mut state, &[damage(A, "1")]);
    assert_eq!(
        visible(&full, A),
        [("damage", 0.0), ("motion", 0.0), ("hp", 19.0)],
        "{:?}",
        visible(&full, A)
    );
    assert_eq!(state.players[&a].vitals.health, 19.0);
}

#[test]
fn live_command_contact_after_player_step_publishes_one_post_food_health() {
    let (mut state, a, _) = live_pair();
    let pos = state.entities.pos(state.entities.slot_of(a).unwrap());
    let (_, first, _) = run_tick(&mut state, &[damage(A, "0.5")]);
    assert_eq!(
        visible(&first, A),
        [("damage", 0.0), ("motion", 0.0), ("hp", 19.5)]
    );
    for _ in 1..9 {
        run_tick(&mut state, &[]);
    }
    place_block(&mut state, [pos[0], pos[1] - 1.0, pos[2] + 1.0], "sand");
    place_block(&mut state, [pos[0], pos[1], pos[2] + 1.0], "cactus");
    let (out, batch, _) = run_tick(
        &mut state,
        &[PlayerInput::Move {
            connection: A,
            position: [pos[0], pos[1], pos[2] + 0.25],
            yaw: 0.0,
            pitch: 0.0,
            on_ground: true,
        }],
    );
    let owned = batch
        .iter()
        .filter(|(connection, _)| *connection == A)
        .flat_map(|(_, changes)| changes);
    let health = owned
        .clone()
        .filter_map(|change| match change {
            PlayerChange::Health { health, .. } => Some(*health),
            _ => None,
        })
        .collect::<Vec<_>>();
    assert_eq!(health, [19.333334]);
    let damage = owned
        .filter_map(|change| match change {
            PlayerChange::Damage { source_type_id, .. } => Some(*source_type_id),
            _ => None,
        })
        .collect::<Vec<_>>();
    let cactus = mc_survival::damage_type_id("minecraft:cactus");
    assert_eq!(damage, [cactus]);
    assert_eq!(
        out.changes
            .entity_events
            .iter()
            .filter(|event| matches!(
                event,
                crate::boundary::EntityEvent::Damage {
                    entity,
                    source_type_id,
                    ..
                } if *entity == a && *source_type_id == cactus
            ))
            .count(),
        1
    );
    assert_eq!(state.players[&a].vitals.health, 19.333334);
    assert!(visible(&batch, B).is_empty());
}
