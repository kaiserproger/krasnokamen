use super::*;
use crate::fanout::{AddressedPacket, Priority, publish};
use mc_data::entity_data_value::EntityDataValue;

fn body(packet: &AddressedPacket) -> (i32, bytes::Bytes) {
    let mut bytes = BytesMut::from(&packet.data[..]);
    let f = mc_protocol::frame::try_decode_frame(&mut bytes, Compression::Threshold(256))
        .unwrap()
        .unwrap();
    (f.id, f.body)
}

#[test]
fn a_later_refusal_cannot_restart_an_already_delivered_dragon_death() {
    for crossing in [true, false] {
        for accepted in [3, 2, 1, 0, 4] {
            refuse_after(accepted, crossing);
        }
    }
}

fn refuse_after(accepted: usize, crossing: bool) {
    let mut dragon = entity(435, [0.5, 100.0, 0.5]);
    dragon.uuid = uuid::Uuid::from_u128(435);
    dragon.type_id = type_id_of("minecraft:ender_dragon");
    dragon.on_ground = false;
    dragon.appearance = Arc::new(EntityAppearance {
        health: 0.0,
        extra: vec![(16, EntityDataValue::VarInt(9))],
        ..Default::default()
    });
    let mut other = entity(500, [12.5, 100.0, 0.5]);
    other.type_id = type_id_of("minecraft:cow");
    let out = output(
        vec![chunk_at(0, 0)],
        vec![dragon, other],
        ChangeSet::default(),
    );
    let pos = [-40.7, 82.0, 0.086];
    let mut viewers = [viewer_at(1, pos), viewer_at(2, pos)];
    let initial = publish(&out, viewers.iter_mut(), 4);
    let watcher = ConnectionId(2);
    let frames: Vec<_> = initial
        .iter()
        .enumerate()
        .filter(|(_, p)| p.connection == watcher && p.priority == Priority::BestEffort)
        .filter_map(|(at, p)| {
            let (packet, mut data) = body(p);
            let id = match packet {
                AddEntity::ID => AddEntity::decode(&mut data).unwrap().entity_id,
                ClientboundSetEntityData::ID => {
                    let update = ClientboundSetEntityData::decode(&mut data).unwrap();
                    if update.entity_id == 435 {
                        assert!(update.values.contains(&WireEntityDataValue::Float {
                            index: LIVING_ENTITY_DATA_HEALTH_INDEX_26_1_2,
                            value: 0.0
                        }));
                        assert!(update.values.contains(&WireEntityDataValue::Int {
                            index: 16,
                            value: 9
                        }));
                    }
                    update.entity_id
                }
                _ => return None,
            };
            Some((at, packet, id))
        })
        .collect();
    assert_eq!(
        frames.iter().map(|&(_, p, id)| (p, id)).collect::<Vec<_>>(),
        [
            (AddEntity::ID, 435),
            (ClientboundSetEntityData::ID, 435),
            (AddEntity::ID, 500),
            (ClientboundSetEntityData::ID, 500)
        ]
    );
    // Fanout inserts the batch markers after planning. They occupy real queue
    // slots but do not advance the position within the planned entity groups.
    let start = initial[..frames[0].0]
        .iter()
        .position(|p| p.connection == watcher && p.priority == Priority::ChunkBatch(1))
        .unwrap();
    let chunks: Vec<_> = initial[start..start + 3]
        .iter()
        .map(|p| p.data.clone())
        .collect();
    let (world, _reader) = crate::server::world_queue(chunks.len() + accepted, usize::MAX);
    world
        .try_send_chunk_batch(&chunks, 1, &viewers[1].chunk_batches)
        .unwrap();
    viewers[1].chunk_batch_queued();
    for &(at, _, _) in &frames[..accepted] {
        world.try_send(initial[at].data.clone()).unwrap();
    }
    if let Some(&(refused, _, _)) = frames.get(accepted) {
        assert!(world.try_send(initial[refused].data.clone()).is_err());
        viewers[1].world_frame_unsent(refused);
    }
    if crossing {
        viewers[1].position[2] = -0.086;
    }
    let next = publish(&out, viewers.iter_mut(), 4);
    let mut pairs = Vec::new();
    for frame in &next {
        let (packet, mut data) = body(frame);
        match packet {
            AddEntity::ID => pairs.push((
                frame.connection,
                AddEntity::decode(&mut data).unwrap().entity_id,
            )),
            RemoveEntities::ID => {
                for id in RemoveEntities::decode(&mut data).unwrap().entity_ids {
                    pairs.push((frame.connection, -id))
                }
            }
            _ => {}
        }
    }
    let mut expected = Vec::new();
    if accepted < 2 {
        expected.extend([(watcher, -435), (watcher, 435)]);
    }
    if accepted < 4 {
        expected.extend([(watcher, -500), (watcher, 500)]);
    }
    assert_eq!(
        pairs, expected,
        "only the unfinished pairing needs repair: {accepted} accepted, crossing={crossing}"
    );
}

#[test]
fn accepted_removal_and_move_survive_a_refused_trailing_effect() {
    use mc_core::boundary::MiningEffect;
    use mc_protocol::packets::play::LevelEvent;
    let cache = ChunkPacketCache::new();
    let mut v = viewer_at(1, [8.0, 64.0, 8.0]);
    let mut kept = entity(10, [8.0, 64.0, 8.0]);
    let gone = entity(11, [7.0, 64.0, 8.0]);
    let mut scene = output(
        vec![chunk_at(0, 0)],
        vec![kept.clone(), gone],
        ChangeSet::default(),
    );
    let initial = plan_viewer(&scene, &mut v, 1, &cache);
    assert_eq!(initial.iter().filter(|p| p.id == AddEntity::ID).count(), 2);
    let advance = |scene: &mut TickOutput, row: &mut EntityView| {
        scene.tick += 1;
        let snap = Arc::make_mut(&mut scene.snapshot);
        snap.tick = scene.tick;
        row.position[0] += 0.25;
        snap.entities = vec![row.clone()].into();
    };
    advance(&mut scene, &mut kept);
    scene.changes = Arc::new(ChangeSet {
        mining_effects: vec![MiningEffect {
            position: mc_world::BlockPos { x: 8, y: 64, z: 8 },
            event: 2001,
            data: 1,
            except: None,
        }],
        ..Default::default()
    });
    let plan = plan_viewer(&scene, &mut v, 1, &cache);
    let at = |id| plan.iter().position(|p| p.id == id).unwrap();
    let (removed, moved, effect) = (
        at(RemoveEntities::ID),
        at(MoveEntityPos::ID),
        at(LevelEvent::ID),
    );
    assert!(removed < moved && moved < effect);
    assert_eq!(
        RemoveEntities::decode(&mut body_of(&plan[removed]))
            .unwrap()
            .entity_ids,
        [11]
    );
    let movement = |p: &PlannedPacket| MoveEntityPos::decode(&mut body_of(p)).unwrap();
    assert_eq!(movement(&plan[moved]).delta_x, 1024);
    let (world, _reader) = crate::server::world_queue(2, usize::MAX);
    world.try_send(plan[removed].data.clone()).unwrap();
    world.try_send(plan[moved].data.clone()).unwrap();
    assert!(world.try_send(plan[effect].data.clone()).is_err());
    v.world_frame_unsent(effect);
    advance(&mut scene, &mut kept);
    scene.changes = Arc::default();
    let next = plan_viewer(&scene, &mut v, 1, &cache);
    assert!(
        !next
            .iter()
            .any(|p| p.id == RemoveEntities::ID || p.id == AddEntity::ID)
    );
    let delta = movement(next.iter().find(|p| p.id == MoveEntityPos::ID).unwrap());
    assert_eq!((delta.entity_id, delta.delta_x), (10, 1024));
}

#[test]
fn a_refused_dying_dragon_move_is_resent_without_respawning_the_entity() {
    let cache = ChunkPacketCache::new();
    let mut v = viewer_at(1, [8.0, 64.0, 8.0]);
    let mut dragon = entity(435, [8.5, 100.5, 8.5]);
    dragon.uuid = uuid::Uuid::from_u128(435);
    dragon.type_id = type_id_of("minecraft:ender_dragon");
    dragon.on_ground = false;
    dragon.appearance = Arc::new(EntityAppearance {
        health: 0.0,
        extra: vec![(16, EntityDataValue::VarInt(9))],
        ..Default::default()
    });
    let mut scene = output(
        vec![chunk_at(0, 0)],
        vec![dragon.clone()],
        ChangeSet::default(),
    );
    let initial = plan_viewer(&scene, &mut v, 1, &cache);
    assert!(initial.iter().any(|p| p.id == AddEntity::ID));
    let advance = |scene: &mut TickOutput, row: &mut EntityView| {
        scene.tick += 1;
        row.position[1] += 0.1;
        let snap = Arc::make_mut(&mut scene.snapshot);
        snap.tick = scene.tick;
        snap.entities = vec![row.clone()].into();
    };
    // Dragon movement updates are due every three ticks.
    advance(&mut scene, &mut dragon);
    advance(&mut scene, &mut dragon);
    let plan = plan_viewer(&scene, &mut v, 1, &cache);
    let moved = plan
        .iter()
        .position(|p| {
            p.id == MoveEntityPos::ID
                && MoveEntityPos::decode(&mut body_of(p)).unwrap().entity_id == 435
        })
        .expect("dying dragon movement");
    assert!(
        !plan
            .iter()
            .any(|p| p.id == AddEntity::ID || p.id == RemoveEntities::ID)
    );
    v.world_frame_unsent(moved);
    advance(&mut scene, &mut dragon);
    let next = plan_viewer(&scene, &mut v, 1, &cache);
    assert!(
        !next
            .iter()
            .any(|p| p.id == RemoveEntities::ID || p.id == AddEntity::ID),
        "a refused death-tick move must keep the dragon object alive on the client"
    );
    let sync = next
        .iter()
        .find_map(|p| {
            (p.id == EntityPositionSync::ID)
                .then(|| EntityPositionSync::decode(&mut body_of(p)).unwrap())
        })
        .expect("absolute movement resend");
    assert_eq!((sync.entity_id, sync.position.y), (435, dragon.position[1]));
    let data = next
        .iter()
        .find_map(|p| {
            (p.id == ClientboundSetEntityData::ID)
                .then(|| ClientboundSetEntityData::decode(&mut body_of(p)).unwrap())
        })
        .expect("full state resend");
    assert_eq!(data.entity_id, 435);
    // Once the resend is delivered, movement returns to relative updates.
    advance(&mut scene, &mut dragon);
    advance(&mut scene, &mut dragon);
    let follow = plan_viewer(&scene, &mut v, 1, &cache);
    assert!(follow.iter().any(|p| {
        p.id == MoveEntityPos::ID
            && MoveEntityPos::decode(&mut body_of(p)).unwrap().entity_id == 435
    }));
    assert!(
        !follow
            .iter()
            .any(|p| p.id == RemoveEntities::ID || p.id == AddEntity::ID)
    );
}
