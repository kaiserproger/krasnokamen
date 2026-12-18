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

#[test]
fn a_later_external_hit_keeps_its_own_health_after_the_food_step() {
    let (mut state, actor, attacker) = pair();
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
