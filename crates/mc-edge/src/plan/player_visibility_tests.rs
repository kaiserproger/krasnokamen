use super::*;
use mc_core::dimensions::RosterPlayer;
use mc_protocol::frame::{RawFrame, try_decode_frame};
use mc_protocol::packets::play::{
    ClientboundChunkBatchFinished, ClientboundSetCamera, LevelChunkWithLight, PlayerInfoActions,
    PlayerInfoRemove, PlayerInfoUpdate,
};

fn roster(recipient_mode: u8, subject_mode: u8) -> Arc<[RosterPlayer]> {
    [
        (1, recipient_mode),
        (2, subject_mode),
        (4, 0),
        (6, 0),
        (7, 0),
    ]
    .into_iter()
    .map(|(id, game_mode)| RosterPlayer {
        connection: ConnectionId(id as u64),
        entity: EntityId(id),
        uuid: uuid::Uuid::from_u128(id as u128),
        name: format!("Player{id}"),
        game_mode,
    })
    .collect()
}

fn scene() -> TickOutput {
    let mut rows: Vec<_> = (1..=7)
        .map(|id| {
            let mut row = entity(id, [8.0, 64.0, 8.0]);
            row.type_id = player_entity_type_id();
            row.uuid = uuid::Uuid::from_u128(id as u128);
            row
        })
        .collect();
    rows[2].type_id = mc_data::entity_types::entity_type_contract_26_1_2_by_name("minecraft:cow")
        .unwrap()
        .protocol_id;
    rows[4].type_id = rows[2].type_id;
    // Invisibility alone must not suppress ordinary players or mobs.
    for row in &mut rows[1..5] {
        Arc::make_mut(&mut row.appearance).shared_flags = 0x20;
    }
    rows[5].position[0] = 73.0; // Held chunk, but beyond this viewer's 64-block range.
    rows[6].position[0] = 24.0; // Nearby, but chunk (1, 0) is not held.
    let mut out = output(vec![], rows, ChangeSet::default());
    Arc::get_mut(&mut out.snapshot).unwrap().player_roster = roster(0, 0);
    out
}

fn viewer() -> ViewerState {
    let mut viewer = viewer_at(1, [8.0, 64.0, 8.0]);
    viewer.loaded_chunks.insert((0, 0), 0);
    viewer.loaded_chunks.insert((4, 0), 0);
    viewer
}

fn plan(out: &TickOutput, viewer: &mut ViewerState, frames: usize) -> Vec<PlannedPacket> {
    let index = TickPlanIndex::with_previous(out, viewer.previous_entities());
    let mut packets = Vec::new();
    plan_entities(
        &out.snapshot,
        viewer,
        4,
        &mut PlanScratch::default(),
        &index,
        &mut packets,
        &mut WorldCredit::frames(frames),
    );
    packets
}

fn adds(packets: &[PlannedPacket]) -> Vec<i32> {
    packets
        .iter()
        .filter(|p| p.id == AddEntity::ID)
        .map(|p| AddEntity::decode(&mut body_of(p)).unwrap().entity_id)
        .collect()
}

fn removes(packets: &[PlannedPacket]) -> Vec<i32> {
    packets
        .iter()
        .filter(|p| p.id == RemoveEntities::ID)
        .flat_map(|p| {
            assert!(!p.reliable, "tracking removals retain the world FIFO");
            RemoveEntities::decode(&mut body_of(p)).unwrap().entity_ids
        })
        .collect()
}

fn peer(id: i32, identity: u128) -> EntityView {
    let mut row = entity(id, [9.0, 64.0, 8.0]);
    row.type_id = player_entity_type_id();
    row.uuid = uuid::Uuid::from_u128(identity);
    Arc::make_mut(&mut row.appearance).health = 20.0;
    row
}

fn announce(viewer: &mut ViewerState, peer: &EntityView) {
    let players = [viewer.entity_id, peer.id].map(|id| RosterPlayer {
        connection: ConnectionId(id.0 as u64),
        entity: id,
        uuid: if id == peer.id {
            peer.uuid
        } else {
            uuid::Uuid::from_u128(viewer.entity_id.0 as u128)
        },
        name: format!("P{}", id.0),
        game_mode: 0,
    });
    let packets = plan_player_changes(
        &[PlayerChange::Roster {
            players: Arc::from(players),
            removed: Arc::from([]),
        }],
        viewer,
    );
    assert_eq!(packets.len(), 1);
    assert!(packets[0].reliable);
    let info = PlayerInfoUpdate::decode(&mut body_of(&packets[0])).unwrap();
    assert!(info.actions.contains(PlayerInfoActions::ADD_PLAYER));
    assert!(info.actions.contains(PlayerInfoActions::UPDATE_LISTED));
    assert_eq!(info.entries.len(), 2);
    assert_eq!(
        info.entries
            .iter()
            .filter(|p| p.listed && p.profile_id == peer.uuid)
            .count(),
        1
    );
}

fn assert_pair(packets: &[PlannedPacket], peer: &EntityView) {
    assert_eq!(adds(packets), [peer.id.0]);
    let add = packets.iter().position(|p| p.id == AddEntity::ID).unwrap();
    let body = AddEntity::decode(&mut body_of(&packets[add])).unwrap();
    assert_eq!(
        (body.uuid, body.entity_type_id),
        (peer.uuid, peer.type_id as i32)
    );
    assert_eq!([body.x, body.y, body.z], peer.position);
    let meta = packets
        .iter()
        .position(|p| {
            p.id == ClientboundSetEntityData::ID
                && ClientboundSetEntityData::decode(&mut body_of(p))
                    .unwrap()
                    .entity_id
                    == peer.id.0
        })
        .unwrap();
    assert!(add < meta && !packets[add].reliable && !packets[meta].reliable);
    let image = ClientboundSetEntityData::decode(&mut body_of(&packets[meta])).unwrap();
    assert!(image.values.contains(&WireEntityDataValue::Float {
        index: LIVING_ENTITY_DATA_HEALTH_INDEX_26_1_2,
        value: 20.0,
    }));
    assert!(image.values.contains(&WireEntityDataValue::Byte {
        index: ENTITY_DATA_SHARED_FLAGS_INDEX,
        value: 0,
    }));
}

#[test]
fn late_profile_pairs_stationary_peer_once_then_moves_and_retires_on_return() {
    // Both clients can be the later arrival. A returning identity keeps its
    // UUID, not its Play id. Keep the observer in place throughout each leg.
    for (observer, identity) in [(11, 22), (22, 11)] {
        let mut viewer = viewer_at(observer, [8.0, 64.0, 8.0]);
        viewer.loaded_chunks.insert((0, 0), 0);
        let mut subject = peer(identity, identity as u128);
        let mut out = output(vec![], vec![subject.clone()], ChangeSet::default());
        for _ in 0..2 {
            assert!(
                plan(&out, &mut viewer, 32).is_empty(),
                "no body before PlayerInfo"
            );
        }
        announce(&mut viewer, &subject);
        assert!(
            plan(&out, &mut viewer, 1).is_empty(),
            "the whole body must fit"
        );
        assert_pair(&plan(&out, &mut viewer, 32), &subject);
        announce(&mut viewer, &subject);
        assert!(
            plan(&out, &mut viewer, 32).is_empty(),
            "roster refresh is not a new body"
        );

        subject.position[0] += 0.25;
        let snapshot = Arc::get_mut(&mut out.snapshot).unwrap();
        snapshot.entities = vec![subject.clone()].into();
        snapshot.tick += 2;
        let moved = plan(&out, &mut viewer, 32);
        assert_eq!(moved.len(), 1);
        assert_eq!(moved[0].id, MoveEntityPos::ID);
        let movement = MoveEntityPos::decode(&mut body_of(&moved[0])).unwrap();
        assert_eq!((movement.entity_id, movement.delta_x), (identity, 1024));

        let gone = plan_player_changes(
            &[PlayerChange::Roster {
                players: Arc::from([]),
                removed: Arc::from([subject.uuid]),
            }],
            &mut viewer,
        );
        assert!(gone[0].reliable);
        assert_eq!(gone[0].id, PlayerInfoRemove::ID);
        assert_eq!(
            PlayerInfoRemove::decode(&mut body_of(&gone[0]))
                .unwrap()
                .profile_ids,
            [subject.uuid]
        );
        assert!(plan(&out, &mut viewer, 0).is_empty());
        let returned = peer(identity + 100, subject.uuid.as_u128());
        announce(&mut viewer, &returned);
        // A stale projection must not keep the old Play id eligible.
        assert_eq!(removes(&plan(&out, &mut viewer, 32)), [identity]);
        Arc::get_mut(&mut out.snapshot).unwrap().entities = vec![returned.clone()].into();
        assert_pair(&plan(&out, &mut viewer, 32), &returned);
        assert!(plan(&out, &mut viewer, 32).is_empty());
    }
}

#[test]
fn wrong_uuid_and_skipped_leave_cannot_pair_two_bodies_for_one_profile() {
    let mut viewer = viewer();
    let old = peer(10, 50);
    let mut out = output(vec![], vec![old.clone()], ChangeSet::default());
    announce(&mut viewer, &peer(10, 51));
    assert!(plan(&out, &mut viewer, 32).is_empty());
    announce(&mut viewer, &old);
    assert_pair(&plan(&out, &mut viewer, 32), &old);
    let new = peer(20, 50);
    announce(&mut viewer, &new);
    Arc::get_mut(&mut out.snapshot).unwrap().entities = vec![old, new.clone()].into();
    let packets = plan(&out, &mut viewer, 32);
    assert_eq!(removes(&packets), [10]);
    assert_eq!(packets[0].id, RemoveEntities::ID);
    assert_pair(&packets, &new);
}

fn publish_wire(out: &TickOutput, viewer: &mut ViewerState) -> Vec<RawFrame> {
    use crate::fanout::{Priority, publish};
    publish(out, [viewer].into_iter(), 2)
        .into_iter()
        .map(|packet| {
            let mut wire = BytesMut::from(packet.data.as_ref());
            let frame = try_decode_frame(&mut wire, Compression::Threshold(256))
                .unwrap()
                .unwrap();
            assert!(wire.is_empty());
            match frame.id {
                SetCenterChunk::ID | SetChunkCacheRadius::ID => {
                    assert_eq!(packet.priority, Priority::Reliable);
                }
                LevelChunkWithLight::ID | AddEntity::ID | ClientboundSetEntityData::ID => {
                    assert_eq!(packet.priority, Priority::BestEffort);
                }
                _ => {}
            }
            frame
        })
        .collect()
}

fn decoded<P: Packet>(wire: &[RawFrame]) -> Vec<(usize, P)> {
    wire.iter()
        .enumerate()
        .filter(|(_, frame)| frame.id == P::ID)
        .map(|(at, frame)| (at, P::decode(&mut frame.body.as_ref()).unwrap()))
        .collect()
}

#[test]
fn chunk_batch_network_debt_defers_unseen_terrain_not_held_mob_motion() {
    let mut viewer = viewer_at(1, [8.0, 64.0, 8.0]);
    let bodies = |x| vec![entity(2, [x, 64.0, 8.0]), entity(3, [17.5, 64.0, 8.0])];
    let mut out = output(
        vec![chunk_at(0, 0), chunk_at(1, 0), chunk_at(2, 0)],
        bodies(8.0),
        ChangeSet::default(),
    );
    {
        let mut batches = viewer.chunk_batches.lock();
        let debt = batches.terrain_credit() - 1;
        let id = batches.sent(1, debt);
        batches.taken(id);
    }
    // One indivisible centre chunk fits even though only one byte remains.
    let first = publish_wire(&out, &mut viewer);
    assert_eq!(decoded::<LevelChunkWithLight>(&first).len(), 1);
    let added = decoded::<AddEntity>(&first);
    assert_eq!(added.len(), 1);
    assert_eq!(added[0].1.entity_id, 2);
    {
        let mut batches = viewer.chunk_batches.lock();
        let id = batches.sent(1, 500);
        batches.taken(id);
    }
    out.tick += 1;
    let snapshot = Arc::get_mut(&mut out.snapshot).unwrap();
    snapshot.tick = out.tick;
    snapshot.entities = bodies(10.0).into();
    let held = publish_wire(&out, &mut viewer);
    assert!(decoded::<LevelChunkWithLight>(&held).is_empty());
    assert!(decoded::<AddEntity>(&held).is_empty());
    let moved = decoded::<MoveEntityPos>(&held);
    assert_eq!(moved.len(), 1);
    assert_eq!((moved[0].1.entity_id, moved[0].1.delta_x), (2, 8192));

    viewer.chunk_batches.lock().acknowledge(16.0);
    let resumed = publish_wire(&out, &mut viewer);
    let chunks = decoded::<LevelChunkWithLight>(&resumed);
    assert_eq!(chunks.len(), 2);
    let paired = decoded::<AddEntity>(&resumed);
    assert_eq!(paired.len(), 1);
    assert_eq!(paired[0].1.entity_id, 3);
    assert!(chunks[1].0 < paired[0].0);
    assert!(decoded::<MoveEntityPos>(&resumed).is_empty());
}

#[test]
fn same_dimension_respawn_reloads_terrain_before_stationary_players_and_mobs() {
    let own = peer(1, 1);
    let mut viewer = ViewerState::new(ConnectionId(1), own.id, own.position);
    let mut other = peer(2, 2);
    other.position[0] = 17.0;
    let mut cow = peer(3, 3);
    cow.position[0] = 18.0;
    cow.type_id = mc_data::entity_types::entity_type_contract_26_1_2_by_name("minecraft:cow")
        .unwrap()
        .protocol_id;
    announce(&mut viewer, &other);
    let out = output(
        vec![chunk_at(0, 0), chunk_at(1, 0)],
        vec![own.clone(), other, cow],
        ChangeSet::default(),
    );
    let first = publish_wire(&out, &mut viewer);
    assert_eq!(decoded::<LevelChunkWithLight>(&first).len(), 2);
    assert_eq!(decoded::<AddEntity>(&first).len(), 2);

    let _ = plan_player_changes(
        &[PlayerChange::Respawned {
            teleport_id: 2,
            dimension: Default::default(),
            position: own.position,
            yaw: 0.0,
            pitch: 0.0,
            game_mode: 0,
        }],
        &mut viewer,
    );
    // The existing level survives death. Spend exactly the removal and
    // two forget slots before admitting any of the overlapping terrain.
    viewer.world_credit = 3;
    let reset = publish_wire(&out, &mut viewer);
    let removed = decoded::<RemoveEntities>(&reset);
    assert_eq!(removed[0].1.entity_ids, [2, 3]);
    let forgotten = decoded::<ForgetLevelChunk>(&reset);
    assert_eq!(forgotten.len(), 2);
    assert!(forgotten.iter().all(|(at, _)| *at > removed[0].0));
    let centers = decoded::<SetCenterChunk>(&reset);
    assert_eq!((centers[0].1.chunk_x, centers[0].1.chunk_z), (0, 0));
    assert_eq!(decoded::<SetChunkCacheRadius>(&reset)[0].1.radius, 2);
    assert!(decoded::<LevelChunkWithLight>(&reset).is_empty());

    // Both cache misses fit as placeholders, but only the centre fits on
    // the wire. Until ACK, self can refresh; neither remote body can appear.
    viewer.world_credit = usize::MAX;
    viewer.world_bytes = 8;
    let partial = publish_wire(&out, &mut viewer);
    let chunks = decoded::<LevelChunkWithLight>(&partial);
    assert_eq!(chunks.len(), 1);
    assert_eq!((chunks[0].1.chunk_x, chunks[0].1.chunk_z), (0, 0));
    assert!(!chunks[0].1.data.is_empty());
    assert_eq!(
        decoded::<ClientboundChunkBatchFinished>(&partial)[0]
            .1
            .batch_size,
        1
    );
    assert!(decoded::<AddEntity>(&partial).is_empty());
    viewer.chunk_batches.lock().sent(1, 100);
    viewer.world_bytes = usize::MAX;
    let blocked = publish_wire(&out, &mut viewer);
    assert!(decoded::<LevelChunkWithLight>(&blocked).is_empty());
    assert!(decoded::<AddEntity>(&blocked).is_empty());
    let own_data = decoded::<ClientboundSetEntityData>(&blocked);
    assert_eq!(own_data.len(), 1);
    assert_eq!(own_data[0].1.entity_id, 1);

    viewer.chunk_batches.lock().acknowledge(2.0);
    let resumed = publish_wire(&out, &mut viewer);
    let chunks = decoded::<LevelChunkWithLight>(&resumed);
    assert_eq!(chunks.len(), 1);
    assert_eq!((chunks[0].1.chunk_x, chunks[0].1.chunk_z), (1, 0));
    assert!(!chunks[0].1.data.is_empty());
    let finished = decoded::<ClientboundChunkBatchFinished>(&resumed);
    assert!(chunks[0].0 < finished[0].0);
    let spawns = decoded::<AddEntity>(&resumed);
    let images = decoded::<ClientboundSetEntityData>(&resumed);
    assert_eq!(spawns.len(), 2);
    assert_eq!(images.len(), 2);
    for (i, expected) in [2, 3].into_iter().enumerate() {
        let (add, body) = &spawns[i];
        let (meta, image) = &images[i];
        assert!(finished[0].0 < *add && add < meta);
        assert_eq!((body.entity_id, image.entity_id), (expected, expected));
        assert_eq!(body.uuid, uuid::Uuid::from_u128(expected as u128));
        assert!(image.values.contains(&WireEntityDataValue::Float {
            index: LIVING_ENTITY_DATA_HEALTH_INDEX_26_1_2,
            value: 20.0,
        }));
    }
    let quiet = publish_wire(&out, &mut viewer);
    assert!(decoded::<AddEntity>(&quiet).is_empty());
    assert!(decoded::<ClientboundSetEntityData>(&quiet).is_empty());
    assert!(decoded::<LevelChunkWithLight>(&quiet).is_empty());
}

#[test]
fn failed_chunk_encode_does_not_publish_a_body_or_consume_its_first_image() {
    let mut viewer = viewer_at(1, [8.0, 64.0, 8.0]);
    let subject = peer(2, 2);
    announce(&mut viewer, &subject);
    let pos = ChunkPos { x: 0, z: 0 };
    // The single-biome publish registry cannot encode this chunk.
    let missing = mc_world::chunk::Chunk::empty(
        pos,
        mc_world::BlockStateId(0),
        mc_data::Identifier::parse("minecraft:desert").unwrap(),
    );
    let bad = output(
        vec![(pos, Arc::new(missing))],
        vec![subject.clone()],
        ChangeSet::default(),
    );
    let failed = publish_wire(&bad, &mut viewer);
    assert!(decoded::<LevelChunkWithLight>(&failed).is_empty());
    assert!(decoded::<AddEntity>(&failed).is_empty());
    assert!(decoded::<ClientboundSetEntityData>(&failed).is_empty());

    let good = output(vec![chunk_at(0, 0)], vec![subject], ChangeSet::default());
    let retry = publish_wire(&good, &mut viewer);
    let chunk = decoded::<LevelChunkWithLight>(&retry);
    let body = decoded::<AddEntity>(&retry);
    let data = decoded::<ClientboundSetEntityData>(&retry);
    assert!(chunk[0].0 < body[0].0 && body[0].0 < data[0].0);
    assert_eq!((body[0].1.entity_id, data[0].1.entity_id), (2, 2));
}

#[test]
fn last_byte_of_world_credit_admits_the_whole_player_image() {
    let mut viewer = viewer_at(1, [8.0, 64.0, 8.0]);
    let subject = peer(2, 2);
    let out = output(
        vec![chunk_at(0, 0)],
        vec![subject.clone()],
        ChangeSet::default(),
    );
    let terrain = publish_wire(&out, &mut viewer);
    assert_eq!(decoded::<LevelChunkWithLight>(&terrain).len(), 1);
    assert!(decoded::<AddEntity>(&terrain).is_empty());
    announce(&mut viewer, &subject);
    viewer.world_bytes = 1;
    let wire = publish_wire(&out, &mut viewer);
    let body = decoded::<AddEntity>(&wire);
    let data = decoded::<ClientboundSetEntityData>(&wire);
    assert_eq!(body.len(), 1);
    assert_eq!(data.len(), 1);
    assert!(body[0].0 < data[0].0);
    assert_eq!((body[0].1.entity_id, data[0].1.entity_id), (2, 2));
    let quiet = publish_wire(&out, &mut viewer);
    assert!(decoded::<RemoveEntities>(&quiet).is_empty());
    assert!(decoded::<AddEntity>(&quiet).is_empty());
}

#[test]
fn spectator_index_matches_the_roster_scan_and_is_built_once_per_publish() {
    // The row's fix: the recipient/subject spectator answers come from the
    // publish-wide set built once, not from two roster scans per visible
    // player per viewer. This compares the indexed answer with the roster
    // scan for every (entity, recipient) pair of the mixed-mode fixture.
    let scan =
        |snapshot: &mc_core::boundary::WorldSnapshot, entity: &EntityView, recipient: EntityId| {
            if entity.id == recipient || entity.type_id != player_entity_type_id() {
                return true;
            }
            let spectator_viewer = snapshot
                .player_roster
                .iter()
                .any(|player| player.entity == recipient && player.game_mode == 3);
            if spectator_viewer {
                snapshot
                    .cameras
                    .get(&entity.id)
                    .is_none_or(|target| *target == entity.id)
            } else {
                !snapshot
                    .player_roster
                    .iter()
                    .any(|player| player.entity == entity.id && player.game_mode == 3)
            }
        };
    // Both counters are process-global; the exact deltas below hold because
    // nextest gives this test its own process (like the admission counter).
    let before = tick_index::SPECTATOR_INDEX_BUILDS.load(std::sync::atomic::Ordering::Relaxed);
    for (recipient_mode, subject_mode) in [(0, 0), (3, 0), (0, 3), (3, 3)] {
        let mut out = scene();
        {
            let snapshot = Arc::get_mut(&mut out.snapshot).unwrap();
            snapshot.player_roster = roster(recipient_mode, subject_mode);
            Arc::make_mut(&mut snapshot.cameras).insert(EntityId(2), EntityId(3));
        }
        let index = TickPlanIndex::with_previous(&out, None);
        let snapshot = &*out.snapshot;
        for entity in snapshot.entities.iter() {
            for &recipient in &[EntityId(1), EntityId(2), EntityId(4)] {
                assert_eq!(
                    entity_interest::broadcast_to(snapshot, entity, recipient, &index.spectators),
                    scan(snapshot, entity, recipient),
                    "recipient mode {recipient_mode}, subject mode {subject_mode}: {} -> {}",
                    entity.id.0,
                    recipient.0
                );
            }
        }
    }
    let builds =
        tick_index::SPECTATOR_INDEX_BUILDS.load(std::sync::atomic::Ordering::Relaxed) - before;
    assert_eq!(
        builds, 4,
        "one spectator index per publish, not one scan per viewer and entity"
    );
}

#[test]
fn broadcast_to_answers_from_the_publish_set_not_the_roster() {
    // The roster says player 1 and the subject are spectators; the publish set
    // says nobody is. The answer follows the set (player 1 sees the player);
    // a roster scan answers the opposite.
    let mut out = scene();
    let snapshot = Arc::get_mut(&mut out.snapshot).unwrap();
    snapshot.player_roster = roster(3, 3);
    Arc::make_mut(&mut snapshot.cameras).insert(EntityId(2), EntityId(3));
    let snapshot = &*out.snapshot;
    let subject = snapshot
        .entities
        .iter()
        .find(|entity| entity.id == EntityId(2))
        .expect("subject row");
    let none: std::collections::HashSet<EntityId> = std::collections::HashSet::new();
    assert!(
        entity_interest::broadcast_to(snapshot, subject, EntityId(1), &none),
        "the publish set, not the roster, decides that player 1 sees the player"
    );
    let spectators: std::collections::HashSet<EntityId> =
        [EntityId(1), EntityId(2)].into_iter().collect();
    assert!(
        !entity_interest::broadcast_to(snapshot, subject, EntityId(1), &spectators),
        "as spectators only the camera-bound viewer sees the subject"
    );
}

#[test]
fn spectator_tracking_wire_matches_vanilla_recipient_and_subject_matrix() {
    for (recipient_mode, recipient_bound) in [(0, false), (3, false), (3, true)] {
        for (subject_mode, subject_bound) in [(0, false), (3, false), (3, true)] {
            let mut out = scene();
            let snapshot = Arc::get_mut(&mut out.snapshot).unwrap();
            snapshot.player_roster = roster(recipient_mode, subject_mode);
            if recipient_bound {
                Arc::make_mut(&mut snapshot.cameras).insert(EntityId(1), EntityId(3));
            }
            if subject_bound {
                Arc::make_mut(&mut snapshot.cameras).insert(EntityId(2), EntityId(3));
            }
            let mut viewer = viewer();
            let tab = plan_player_changes(
                &[PlayerChange::Roster {
                    players: Arc::clone(&snapshot.player_roster),
                    removed: Arc::from([]),
                }],
                &mut viewer,
            );
            assert!(
                tab.iter().any(|p| p.id == PlayerInfoUpdate::ID),
                "tab roster is not body visibility"
            );
            let packets = plan(&out, &mut viewer, 128);
            let added = adds(&packets);
            let expected = if recipient_mode == 3 {
                !subject_bound
            } else {
                subject_mode != 3
            };
            assert_eq!(
                added.contains(&2),
                expected,
                "recipient=({recipient_mode},{recipient_bound}) subject=({subject_mode},{subject_bound})"
            );
            assert!(!added.contains(&1), "self is never paired");
            assert!(
                packets
                    .iter()
                    .filter(|p| p.id == ClientboundSetEntityData::ID)
                    .any(|p| ClientboundSetEntityData::decode(&mut body_of(p))
                        .unwrap()
                        .entity_id
                        == 1),
                "self metadata survives any spectator camera state"
            );
            for id in [3, 4, 5] {
                assert!(
                    added.contains(&id),
                    "ordinary/invisible subject {id} remains trackable"
                );
            }
            assert!(!added.contains(&6), "range gate remains authoritative");
            assert!(!added.contains(&7), "unheld chunk remains authoritative");
        }
    }
}

#[test]
fn spectator_tracking_reconciles_mode_and_camera_changes_without_entity_revision() {
    let mut out = scene();
    let revision = out.snapshot.entities.revision();
    let mut viewer = viewer();
    plan_player_changes(
        &[PlayerChange::Roster {
            players: Arc::clone(&out.snapshot.player_roster),
            removed: Arc::from([]),
        }],
        &mut viewer,
    );
    assert!(adds(&plan(&out, &mut viewer, 128)).contains(&2));
    assert!(plan(&out, &mut viewer, 128).is_empty()); // Seed retained interest.

    Arc::get_mut(&mut out.snapshot).unwrap().player_roster = roster(0, 3);
    assert!(plan(&out, &mut viewer, 0).is_empty());
    assert!(
        viewer.tracked_entities.contains_key(&EntityId(2)),
        "zero-credit removal stays owed"
    );
    assert_eq!(removes(&plan(&out, &mut viewer, 128)), [2]);
    Arc::get_mut(&mut out.snapshot).unwrap().player_roster = roster(3, 3);
    assert!(plan(&out, &mut viewer, 0).is_empty());
    assert!(adds(&plan(&out, &mut viewer, 128)).contains(&2));

    // Recipient camera binding does not hide a free-camera subject.
    Arc::make_mut(&mut Arc::get_mut(&mut out.snapshot).unwrap().cameras)
        .insert(EntityId(1), EntityId(3));
    assert!(removes(&plan(&out, &mut viewer, 128)).is_empty());
    viewer.camera = Some(EntityId(2));
    Arc::make_mut(&mut Arc::get_mut(&mut out.snapshot).unwrap().cameras)
        .insert(EntityId(2), EntityId(3));
    let packets = plan(&out, &mut viewer, 128);
    assert_eq!(removes(&packets), [2]);
    let release = packets
        .iter()
        .position(|p| p.id == ClientboundSetCamera::ID)
        .unwrap();
    let remove = packets
        .iter()
        .position(|p| p.id == RemoveEntities::ID)
        .unwrap();
    assert!(
        release < remove,
        "lost target eligibility releases camera before removal"
    );
    assert_eq!(
        ClientboundSetCamera::decode(&mut body_of(&packets[release]))
            .unwrap()
            .entity_id,
        1
    );

    Arc::make_mut(&mut Arc::get_mut(&mut out.snapshot).unwrap().cameras)
        .insert(EntityId(2), EntityId(4));
    assert!(
        !adds(&plan(&out, &mut viewer, 128)).contains(&2),
        "rebind stays hidden"
    );
    Arc::make_mut(&mut Arc::get_mut(&mut out.snapshot).unwrap().cameras).remove(&EntityId(2));
    assert!(
        adds(&plan(&out, &mut viewer, 128)).contains(&2),
        "unbind re-pairs stationary subject"
    );
    Arc::get_mut(&mut out.snapshot).unwrap().player_roster = roster(0, 3);
    assert_eq!(
        removes(&plan(&out, &mut viewer, 128)),
        [2],
        "viewer mode exit removes free spectator"
    );
    Arc::get_mut(&mut out.snapshot).unwrap().player_roster = roster(0, 0);
    assert!(
        adds(&plan(&out, &mut viewer, 128)).contains(&2),
        "subject mode exit re-pairs"
    );
    assert_eq!(out.snapshot.entities.revision(), revision);
}
