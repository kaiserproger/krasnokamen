//! Contact through canonical input frames, core publication and viewer framing.
use super::mount_saddle_tests::packets;
use super::*;
use crate::plan::{ChunkPacketCache, PlannedPacket, ViewerState, plan_player_changes, plan_viewer};
use mc_protocol::packets::play::{
    AddEntity, ConfirmTeleportation, EntityPositionSync, MoveEntityPos, MoveEntityPosRot,
    MovePlayerFlags, ServerboundMovePlayerPosRot, SetEntityMotion, SynchronizePlayerPosition,
};

const PEER: ConnectionId = ConnectionId(78);
const HERE: [f64; 3] = [8.5, 201.0, 8.5];
const THERE: [f64; 3] = [10.5, 201.0, 8.5];

fn frame<P: Packet>(conn: ConnectionId, decoder: &mut DecodeState, packet: P) -> Vec<PlayerInput> {
    let mut bytes = Vec::new();
    packet.encode(&mut bytes).unwrap();
    decode_play_frame_for(conn, P::ID, &bytes, decoder).unwrap()
}

fn join_ack(position: [f64; 3]) -> ConfirmTeleportation {
    ConfirmTeleportation {
        teleport_id: 1,
        position,
        yaw: 0.0,
        pitch: 0.0,
    }
}

fn walk(x: f64, z: f64) -> ServerboundMovePlayerPosRot {
    ServerboundMovePlayerPosRot {
        x,
        y: HERE[1],
        z,
        yaw: -90.0,
        pitch: 8.0,
        flags: MovePlayerFlags::new(true, false),
    }
}

fn publish(
    state: &mut TickState,
    viewers: &mut [ViewerState],
    inputs: &[PlayerInput],
) -> (TickOutput, Vec<PlannedPacket>) {
    let (output, drains, _) = run_tick(state, inputs);
    let mut wire = Vec::new();
    for (connection, changes) in drains {
        let viewer = viewers
            .iter_mut()
            .find(|v| v.connection == connection)
            .unwrap();
        wire.extend(plan_player_changes(&changes, viewer));
    }
    assert!(packets::<SetEntityMotion>(&wire).next().is_none());
    wire.retain(|p| p.id == SynchronizePlayerPosition::ID);
    (output, wire)
}

fn only_sync(wire: &[PlannedPacket], expected: [f64; 3]) -> SynchronizePlayerPosition {
    assert_eq!(wire.len(), 1);
    assert!(wire[0].reliable);
    assert_eq!(wire[0].connection, CONNECTION);
    let sync = packets::<SynchronizePlayerPosition>(wire).next().unwrap();
    assert_eq!([sync.x, sync.y, sync.z], expected);
    assert_eq!([sync.dx, sync.dy, sync.dz], [0.0; 3]);
    assert_eq!((sync.relative_flags, sync.yaw, sync.pitch), (0, -90.0, 8.0));
    sync
}

fn pair() -> (
    TickState,
    DecodeState,
    DecodeState,
    [ViewerState; 2],
    TickOutput,
) {
    let (mut state, mut a, actor) = fixture();
    let mut b = DecodeState::default();
    let (_, joins, _) = run_tick(
        &mut state,
        &[PlayerInput::Join {
            connection: PEER,
            uuid: uuid::Uuid::from_u128(78),
            name: "other".into(),
            permission_level: 0,
        }],
    );
    let other = state.connections.entity_of(PEER).unwrap();
    let slot = entity_slot(&state, other);
    state.entities.set_pos(slot, THERE);
    let mut viewers = [
        ViewerState::new(CONNECTION, actor, HERE),
        ViewerState::new(PEER, other, THERE),
    ];
    for (conn, changes) in joins {
        plan_player_changes(&changes, &mut viewers[usize::from(conn == PEER)]);
    }
    let mut inputs = frame(CONNECTION, &mut a, join_ack(HERE));
    inputs.extend(frame(PEER, &mut b, join_ack(THERE)));
    let (initial, wire) = publish(&mut state, &mut viewers, &inputs);
    assert!(wire.is_empty());
    (state, a, b, viewers, initial)
}

#[test]
fn peer_sees_the_clip_and_only_the_mover_gets_a_single_acknowledged_sync() {
    let (mut state, mut a, mut b, mut viewers, initial) = pair();
    let actor = state.connections.entity_of(CONNECTION).unwrap();
    let other = state.connections.entity_of(PEER).unwrap();
    let cache = ChunkPacketCache::new();
    let first = plan_viewer(&initial, &mut viewers[1], 1, &cache);
    let spawned = packets::<AddEntity>(&first)
        .find(|p| p.entity_id == actor.0)
        .unwrap();
    assert_eq!(spawned.x, HERE[0]);

    let mut inputs = frame(CONNECTION, &mut a, walk(11.5, 8.5));
    inputs.extend(frame(CONNECTION, &mut a, walk(12.0, 8.5)));
    let (blocked, wire) = publish(&mut state, &mut viewers, &inputs);
    let stop = THERE[0] - f64::from(0.6_f32);
    let sync = only_sync(&wire, [stop, 201.0, 8.5]);
    assert_eq!(
        blocked.snapshot.entities.get(other).unwrap().position,
        THERE
    );
    // The peer's ordinary player tracking cadence is two ticks. Retain
    // every frame in that interval, including the stale confirm/pose echo.
    let mut updates = plan_viewer(&blocked, &mut viewers[1], 1, &cache);
    let delayed = frame(CONNECTION, &mut a, join_ack(HERE));
    let (held, wire) = publish(&mut state, &mut viewers, &delayed);
    assert!(wire.is_empty());
    assert_eq!(held.snapshot.entities.get(actor).unwrap().position[0], stop);
    updates.extend(plan_viewer(&held, &mut viewers[1], 1, &cache));
    let delta = packets::<MoveEntityPosRot>(&updates)
        .map(|p| (p.entity_id, p.delta_x))
        .chain(packets::<MoveEntityPos>(&updates).map(|p| (p.entity_id, p.delta_x)))
        .filter(|(id, _)| *id == actor.0)
        .map(|(_, dx)| spawned.x + f64::from(dx) / 4096.0);
    let absolute = packets::<EntityPositionSync>(&updates)
        .filter(|p| p.entity_id == actor.0)
        .map(|p| p.position.x);
    let seen = delta.chain(absolute).collect::<Vec<_>>();
    assert!(
        seen.len() == 1 && (seen[0] - stop).abs() <= 1.0 / 4096.0,
        "{seen:?}"
    );

    let mut retry = frame(CONNECTION, &mut a, ConfirmTeleportation::accepting(&sync));
    retry.extend(frame(CONNECTION, &mut a, walk(11.5, 8.5)));
    let (held, wire) = publish(&mut state, &mut viewers, &retry);
    assert!(
        wire.is_empty(),
        "acknowledgement echo or identical prediction looped"
    );
    assert_eq!(held.snapshot.entities.get(actor).unwrap().position[0], stop);
    let mut release = frame(PEER, &mut b, walk(10.5, 10.5));
    release.extend(frame(CONNECTION, &mut a, walk(11.5, 8.5)));
    let (free, wire) = publish(&mut state, &mut viewers, &release);
    assert!(wire.is_empty());
    assert_eq!(
        free.snapshot.entities.get(actor).unwrap().position,
        [11.5, 201.0, 8.5]
    );
}

#[test]
fn fire_damage_reaches_victim_before_health_and_observer_once_per_fresh_hit() {
    use mc_protocol::packets::play::{
        ClientboundDamageEvent, ClientboundPlayerCombatKill, ClientboundSetHealth,
    };
    let (mut state, mut decoder, _, mut viewers, initial) = pair();
    let actor = state.connections.entity_of(CONNECTION).unwrap();
    let cache = ChunkPacketCache::new();
    for viewer in &mut viewers {
        plan_viewer(&initial, viewer, 1, &cache);
    }
    let vitals = &mut state.players.get_mut(&actor).unwrap().vitals;
    vitals.health = 2.0;
    vitals.food = 10;
    for (y, name) in [(200, "minecraft:netherrack"), (201, "minecraft:fire")] {
        let id = state
            .registry
            .blocks
            .block(&Identifier::parse(name).unwrap())
            .unwrap()
            .states[0];
        state.world.set_block(8, y, 8, id.0);
    }
    state.world.fold_overlay();
    for contact in 1..=11 {
        let input = frame(
            CONNECTION,
            &mut decoder,
            walk(HERE[0], HERE[2] + 0.01 * f64::from(contact)),
        );
        let (output, drains, _) = run_tick(&mut state, &input);
        let mut owner = Vec::new();
        for (conn, changes) in drains {
            let viewer = &mut viewers[usize::from(conn == PEER)];
            let reliable = plan_player_changes(&changes, viewer);
            if conn == CONNECTION {
                owner.extend(reliable);
            } else {
                assert!(
                    packets::<ClientboundDamageEvent>(&reliable)
                        .next()
                        .is_none()
                );
            }
        }
        owner.extend(plan_viewer(&output, &mut viewers[0], 1, &cache));
        let peer = plan_viewer(&output, &mut viewers[1], 1, &cache);
        let fresh = matches!(contact, 1 | 11);
        for (wire, local) in [(&owner, true), (&peer, false)] {
            let hits = packets::<ClientboundDamageEvent>(wire).collect::<Vec<_>>();
            assert_eq!(
                hits.len(),
                usize::from(fresh),
                "contact {contact} owner={local}"
            );
            if let Some(hit) = hits.first() {
                assert_eq!(
                    (
                        hit.entity_id,
                        hit.source_type_id,
                        hit.source_direct_id,
                        hit.source_cause_id
                    ),
                    (
                        actor.0,
                        mc_survival::damage_type_id("minecraft:in_fire"),
                        -1,
                        -1
                    )
                );
                assert!(hit.source_position.is_none());
                assert_eq!(
                    wire.iter()
                        .find(|p| p.id == ClientboundDamageEvent::ID)
                        .unwrap()
                        .reliable,
                    local
                );
            }
        }
        if fresh {
            let locate = |id| owner.iter().position(|p| p.id == id).unwrap();
            assert!(locate(ClientboundDamageEvent::ID) < locate(ClientboundSetHealth::ID));
            let hp = packets::<ClientboundSetHealth>(&owner)
                .next()
                .unwrap()
                .health;
            assert_eq!(hp, if contact == 1 { 1.0 } else { 0.0 });
            if contact == 11 {
                assert!(locate(ClientboundSetHealth::ID) < locate(ClientboundPlayerCombatKill::ID));
            }
        }
        let motions = packets::<SetEntityMotion>(&owner)
            .filter(|p| p.entity_id == actor.0)
            .count();
        assert_eq!(motions, usize::from(contact == 2), "contact {contact}");
    }
}

#[test]
fn cow_crossing_uses_live_width_and_ack_echo_does_not_recorrect() {
    let (mut state, mut decoder, actor) = fixture();
    let mut viewers = [ViewerState::new(CONNECTION, actor, HERE)];
    let cow = state.spawn_mob(state.registry.cow_type_id, THERE, 10.0);
    let slot = entity_slot(&state, cow);
    state.entities.row_mut(slot).controls.no_ai = true;
    state.entities.set_ground(slot, true);
    let mut inputs = frame(CONNECTION, &mut decoder, join_ack(HERE));
    inputs.extend(frame(CONNECTION, &mut decoder, walk(12.5, 8.5)));
    let (hit, wire) = publish(&mut state, &mut viewers, &inputs);
    let gap = state.entities.body(slot).half_width + mc_blueprint::PLAYER_BODY.half_width();
    let stop = [THERE[0] - gap, 201.0, 8.5];
    let sync = only_sync(&wire, stop);
    assert_eq!(hit.snapshot.entities.get(cow).unwrap().position, THERE);
    let ack = frame(
        CONNECTION,
        &mut decoder,
        ConfirmTeleportation::accepting(&sync),
    );
    let (held, wire) = publish(&mut state, &mut viewers, &ack);
    assert!(wire.is_empty());
    assert_eq!(held.snapshot.entities.get(actor).unwrap().position, stop);
    let back = frame(CONNECTION, &mut decoder, walk(8.5, 8.5));
    let (free, wire) = publish(&mut state, &mut viewers, &back);
    assert!(wire.is_empty());
    assert_eq!(free.snapshot.entities.get(actor).unwrap().position, HERE);
}
