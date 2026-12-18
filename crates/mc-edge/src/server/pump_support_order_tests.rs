use super::*;
use bytes::{Bytes, BytesMut};
use mc_core::boundary::{
    BlockChange, BlockPos, ExplosionEvent, PlayerChange, SnapshotChunk, WorldSnapshot,
};
use mc_core::dimensions::Dimension;
use mc_protocol::frame::{Compression, encode_frame, try_decode_frame};
use mc_protocol::packets::Packet;
use mc_protocol::packets::play::{
    BlockChangedAck, BlockUpdate, ClientboundChunkBatchFinished, ClientboundChunkBatchStart,
    ClientboundExplode, ClientboundOpenScreen, ClientboundRespawn, ForgetLevelChunk,
    LevelChunkWithLight, SetEntityMotion, SynchronizePlayerPosition, pack_block_pos,
};
use mc_world::BlockStateId;
use mc_world::chunk::{Chunk, ChunkPos};

const COMP: Compression = Compression::Threshold(256);
const FEET: [f64; 3] = [15.875, 64.0, 8.5];
const SUPPORT: BlockPos = BlockPos { x: 16, y: 63, z: 8 };
const OBSERVER: ConnectionId = ConnectionId(1);
const BUILDER: ConnectionId = ConnectionId(2);
const ACK: i32 = 42;
const CORRECTION: i32 = 7;

struct Client {
    control: mpsc::Receiver<Bytes>,
    world: crate::server::world_queue::PlayWorld,
}

impl Client {
    fn drain(&mut self) -> Vec<(i32, Bytes)> {
        let mut records = Vec::new();
        let mut wire = Vec::new();
        while self
            .world
            .append_next(&mut self.control, &mut wire)
            .is_some()
        {}
        let mut wire = BytesMut::from(wire.as_slice());
        while !wire.is_empty() {
            let frame = try_decode_frame(&mut wire, COMP)
                .unwrap()
                .expect("whole Play frame");
            records.push((frame.id, frame.body));
        }
        records
    }
}

struct PumpFixture {
    server: Arc<EdgeServer>,
    viewers: HashMap<ConnectionId, crate::plan::ViewerState>,
    connections: HashMap<ConnectionId, ConnectionHandles>,
    pool: rayon::ThreadPool,
    cache: crate::plan::ChunkPacketCache,
    _root: tempfile::TempDir,
}

impl PumpFixture {
    fn new() -> Self {
        let root = tempfile::tempdir().unwrap();
        Self {
            server: roster_seed_tests::test_server(root.path()),
            viewers: HashMap::new(),
            connections: HashMap::new(),
            pool: rayon::ThreadPoolBuilder::new()
                .num_threads(1)
                .build()
                .unwrap(),
            cache: crate::plan::ChunkPacketCache::new(),
            _root: root,
        }
    }

    fn client(&mut self, id: ConnectionId, dimension: Dimension) -> Client {
        let (reliable, control) = mpsc::channel(32);
        let (tx, rx) = world_queue(32, WORLD_QUEUE_BYTES);
        self.connections.insert(
            id,
            ConnectionHandles::new(reliable, tx, crate::plan::CHUNKS_PER_TICK),
        );
        let mut viewer = crate::plan::ViewerState::new(id, EntityId(id.0 as i32), FEET);
        viewer.dimension = dimension;
        self.viewers.insert(id, viewer);
        Client {
            control,
            world: rx.for_play(),
        }
    }

    fn route(&mut self, batches: Vec<(ConnectionId, Vec<PlayerChange>)>) {
        route_outbox_batches(
            &self.server,
            &mut self.viewers,
            &mut self.connections,
            batches,
        );
    }

    async fn publish(&mut self, snapshot: &TickOutput) {
        publish_and_route(
            &self.server,
            &self.pool,
            &mut self.viewers,
            snapshot,
            &mut self.cache,
            &mut self.connections,
        )
        .await;
    }

    fn fill_world(&self) {
        let mut body = Vec::new();
        ForgetLevelChunk {
            chunk_x: 77,
            chunk_z: 88,
        }
        .encode(&mut body)
        .unwrap();
        let marker = encode_frame(ForgetLevelChunk::ID, &body, COMP).unwrap();
        let world = &self.connections[&OBSERVER].world_tx;
        for _ in 0..world.capacity() {
            world.try_send(marker.clone()).unwrap();
        }
    }

    fn acknowledge_batch(&self, id: ConnectionId) {
        self.connections[&id].chunk_batches.lock().acknowledge(9.0);
    }
}

impl Drop for PumpFixture {
    fn drop(&mut self) {
        self.server.hub.shutdown();
    }
}

fn chunk(dimension: Dimension, x: i32, revision: u64, support: bool) -> SnapshotChunk {
    let pos = ChunkPos { x, z: 0 };
    let mut chunk = Chunk::empty_with_geometry(
        pos,
        BlockStateId(0),
        mc_data::Identifier::parse("minecraft:plains").unwrap(),
        dimension.geometry(),
    );
    if support {
        chunk
            .set_block(0, SUPPORT.y, SUPPORT.z as u8, BlockStateId(1))
            .unwrap();
    }
    SnapshotChunk {
        pos,
        revision,
        chunk: Arc::new(chunk),
    }
}

fn output(
    tick: u64,
    dimension: Dimension,
    chunks: &[SnapshotChunk],
    blocks: Vec<BlockChange>,
) -> TickOutput {
    TickOutput {
        tick,
        snapshot: Arc::new(WorldSnapshot {
            tick,
            dimension,
            chunks: Arc::new(chunks.to_vec()),
            day_time_rate: 1.0,
            ..Default::default()
        }),
        changes: Arc::new(ChangeSet {
            blocks,
            ..Default::default()
        }),
        times: Default::default(),
    }
}

fn target_placed() -> BlockChange {
    BlockChange {
        position: SUPPORT,
        state: 1,
    }
}

fn live_controls() -> Vec<PlayerChange> {
    vec![
        PlayerChange::BlockActionsAcked { sequence: ACK },
        PlayerChange::PositionCorrected {
            teleport_id: CORRECTION,
            position: FEET,
            yaw: 0.0,
            pitch: 0.0,
        },
    ]
}

fn menu() -> PlayerChange {
    PlayerChange::MenuOpened {
        window: 1,
        menu_type: 2,
        title: "Chest".to_owned(),
    }
}

fn motion() -> PlayerChange {
    PlayerChange::Motion {
        entity: EntityId(1),
        velocity: [3.0, 6.0, 0.0],
    }
}

fn is_control(id: i32) -> bool {
    matches!(id, BlockChangedAck::ID | SynchronizePlayerPosition::ID)
}

fn block(body: &Bytes) -> BlockUpdate {
    BlockUpdate::decode(&mut &body[..]).unwrap()
}

fn ack(body: &Bytes) -> i32 {
    BlockChangedAck::decode(&mut &body[..]).unwrap().sequence
}

fn position(body: &Bytes) -> i32 {
    SynchronizePlayerPosition::decode(&mut &body[..])
        .unwrap()
        .teleport_id
}

fn chunk_x(body: &Bytes) -> i32 {
    LevelChunkWithLight::decode(&mut &body[..]).unwrap().chunk_x
}

fn controls_after(frames: &[(i32, Bytes)], geometry: usize) {
    let relevant: Vec<_> = frames
        .iter()
        .enumerate()
        .filter_map(|(i, (id, body))| match *id {
            BlockChangedAck::ID => Some((i, ack(body))),
            SynchronizePlayerPosition::ID => Some((i, position(body))),
            _ => None,
        })
        .collect();
    assert_eq!(
        relevant.iter().map(|&(_, key)| key).collect::<Vec<_>>(),
        [ACK, CORRECTION]
    );
    assert!(
        relevant[0].0 > geometry,
        "prediction ACK escaped before support"
    );
    assert!(
        relevant[1].0 > geometry,
        "position correction escaped before support"
    );
}

fn chunks_received(frames: &[(i32, Bytes)]) -> Vec<i32> {
    frames
        .iter()
        .filter(|(id, _)| *id == LevelChunkWithLight::ID)
        .map(|(_, body)| chunk_x(body))
        .collect()
}

#[tokio::test]
async fn terrain_window_waits_for_last_writer_group_not_for_its_ack() {
    use mc_protocol::packets::play::{SetCenterChunk, SetChunkCacheRadius};

    let mut pump = PumpFixture::new();
    Arc::get_mut(&mut pump.server)
        .unwrap()
        .cfg
        .server
        .view_distance = 16;
    let overworld = Dimension::Overworld;
    for (center, radius) in [(0, 6), (10, 16), (10, 6)] {
        let mut client = pump.client(OBSERVER, overworld);
        let view = |pump: &PumpFixture, distance| {
            pump.server
                .connections
                .inner
                .lock()
                .view_distances
                .insert(OBSERVER, distance);
        };
        let at = |x| chunk(overworld, x, 1, false);
        view(&pump, 8);
        pump.publish(&output(1, overworld, &[at(0)], vec![])).await;
        assert_eq!(chunks_received(&client.drain()), [0]);
        pump.acknowledge_batch(OBSERVER);
        view(&pump, 16);
        pump.publish(&output(2, overworld, &[at(0), at(8)], vec![]))
            .await;
        // Queue a second group while the writer still holds the first.
        let edges = [at(-16), at(-15), at(0), at(8)];
        pump.publish(&output(3, overworld, &edges, vec![])).await;
        let mut first = Vec::new();
        while client.world.append_next(&mut client.control, &mut first) == Some(true) {}
        let mut first = BytesMut::from(first.as_slice());
        let mut ids = Vec::new();
        while let Some(frame) = try_decode_frame(&mut first, COMP).unwrap() {
            ids.push(frame.id);
        }
        assert!(ids.ends_with(&[
            ClientboundChunkBatchStart::ID,
            LevelChunkWithLight::ID,
            ClientboundChunkBatchFinished::ID,
        ]));
        assert!(pump.connections[&OBSERVER].world_tx.queued_bytes() > 0);
        assert!(client.world.ready().await);
        view(&pump, radius);
        pump.viewers.get_mut(&OBSERVER).unwrap().position[0] = f64::from(center * 16 + 8);
        let mut window = edges.to_vec();
        window.push(at(center + 1));
        window.sort_by_key(|c| c.pos.x);
        pump.route(vec![(OBSERVER, vec![menu(), motion()])]);
        pump.publish(&output(4, overworld, &window, vec![])).await;
        let old = client.drain();
        let controls: Vec<_> = old
            .iter()
            .filter_map(|(id, _)| {
                matches!(*id, ClientboundOpenScreen::ID | SetEntityMotion::ID).then_some(*id)
            })
            .collect();
        assert_eq!(controls, [ClientboundOpenScreen::ID, SetEntityMotion::ID]);
        assert_eq!(chunks_received(&old), [-15, -16]);
        assert!(
            old.iter()
                .all(|(id, _)| !matches!(*id, SetCenterChunk::ID | SetChunkCacheRadius::ID)),
            "a new reliable window overtook outstanding edge columns"
        );

        // No client ACK for either old group. The last complete handoff
        // alone is enough to open the new anchor on the next publication.
        pump.publish(&output(5, overworld, &window, vec![])).await;
        let new = client.drain();
        let before = new
            .iter()
            .take_while(|(id, _)| *id != ClientboundChunkBatchStart::ID);
        let mut seen_center = 0;
        let mut seen_radius = 16;
        for (id, body) in before {
            if *id == SetCenterChunk::ID {
                seen_center = SetCenterChunk::decode(&mut &body[..]).unwrap().chunk_x;
            } else if *id == SetChunkCacheRadius::ID {
                seen_radius = SetChunkCacheRadius::decode(&mut &body[..]).unwrap().radius;
            }
        }
        assert_eq!((seen_center, seen_radius), (center, radius));
        assert_eq!(chunks_received(&new), [center + 1]);

        view(&pump, 16);
        pump.viewers.get_mut(&OBSERVER).unwrap().position = FEET;
        pump.publish(&output(6, overworld, &window, vec![])).await;
        let mut returned = chunks_received(&client.drain());
        returned.sort_unstable();
        let expected: Vec<_> = edges
            .iter()
            .map(|c| c.pos.x)
            .filter(|x| (*x - center).abs() > radius)
            .collect();
        assert_eq!(
            returned, expected,
            "every forgotten column is readmitted exactly once"
        );
    }
}

#[tokio::test]
async fn terrain_radius_round_trip_during_zero_credit_does_not_lose_a_held_edge() {
    use mc_protocol::packets::play::SetChunkCacheRadius;

    let mut pump = PumpFixture::new();
    Arc::get_mut(&mut pump.server)
        .unwrap()
        .cfg
        .server
        .view_distance = 16;
    let dimension = Dimension::Overworld;
    let mut client = pump.client(OBSERVER, dimension);
    let terrain = [
        chunk(dimension, 0, 1, false),
        chunk(dimension, 16, 2, false),
    ];
    pump.publish(&output(1, dimension, &terrain, vec![])).await;
    assert_eq!(chunks_received(&client.drain()), [0, 16]);
    pump.acknowledge_batch(OBSERVER);
    pump.fill_world();
    let mut edge_held = true;
    for (tick, radius) in [(2, 6), (3, 16)] {
        pump.server
            .connections
            .inner
            .lock()
            .view_distances
            .insert(OBSERVER, radius);
        pump.publish(&output(tick, dimension, &terrain, vec![]))
            .await;
        for (id, body) in client.drain() {
            if id == SetChunkCacheRadius::ID {
                let sent = SetChunkCacheRadius::decode(&mut &body[..]).unwrap().radius;
                if sent == 6 {
                    edge_held = false;
                }
            } else if id == ForgetLevelChunk::ID {
                edge_held &= ForgetLevelChunk::decode(&mut &body[..]).unwrap().chunk_x != 16;
            } else if id == LevelChunkWithLight::ID && chunk_x(&body) == 16 {
                edge_held = true;
            }
        }
    }
    assert!(
        edge_held,
        "the edge was evicted without a replacement image"
    );
    assert!(pump.viewers[&OBSERVER].loaded_chunks.contains_key(&(16, 0)));
}

#[tokio::test]
async fn terrain_late_ack_retries_only_the_refused_admission_and_repair() {
    let mut pump = PumpFixture::new();
    let dimension = Dimension::Overworld;
    let mut client = pump.client(OBSERVER, dimension);
    let center = chunk(dimension, 0, 1, false);
    pump.publish(&output(1, dimension, std::slice::from_ref(&center), vec![]))
        .await;
    assert_eq!(chunks_received(&client.drain()), [0]);
    pump.acknowledge_batch(OBSERVER);
    let before = [center.clone(), chunk(dimension, 1, 2, false)];
    pump.publish(&output(2, dimension, &before, vec![])).await;
    assert_eq!(chunks_received(&client.drain()), [1]);
    let changed = [
        center,
        chunk(dimension, 1, 3, true),
        chunk(dimension, 2, 4, false),
    ];
    let next = output(3, dimension, &changed, vec![]);
    let viewer = pump.viewers.get_mut(&OBSERVER).unwrap();
    let packets = crate::fanout::publish(&next, [viewer].into_iter(), 2);
    assert!(
        packets
            .iter()
            .any(|p| p.priority == crate::fanout::Priority::ChunkBatch(2))
    );
    pump.acknowledge_batch(OBSERVER); // zero outstanding resets quota to one
    route_planned_packets(
        &pump.server,
        &mut pump.viewers,
        &mut pump.connections,
        packets,
    );
    assert!(chunks_received(&client.drain()).is_empty());
    assert!(!pump.viewers[&OBSERVER].loaded_chunks.contains_key(&(2, 0)));
    pump.publish(&output(4, dimension, &changed, vec![])).await;
    assert_eq!(
        chunks_received(&client.drain()),
        [2, 1],
        "do not replay the unchanged centre"
    );
    pump.publish(&output(5, dimension, &changed, vec![])).await;
    assert!(chunks_received(&client.drain()).is_empty());
}

#[tokio::test]
async fn terrain_trickle_accumulates_three_slots_without_losing_live_edits() {
    let mut pump = PumpFixture::new();
    let dimension = Dimension::Overworld;
    let mut client = pump.client(OBSERVER, dimension);
    // The first projection after a cold start has no generated column.
    // In particular it must not consume the client's one pre-ACK batch.
    pump.publish(&output(0, dimension, &[], vec![])).await;
    assert!(chunks_received(&client.drain()).is_empty());
    let center = chunk(dimension, 0, 1, true);
    pump.publish(&output(1, dimension, &[center], vec![])).await;
    assert_eq!(chunks_received(&client.drain()), [0]);
    pump.acknowledge_batch(OBSERVER);
    pump.fill_world();
    let edge = chunk(dimension, 1, 2, false);
    let pos = BlockPos { x: 0, ..SUPPORT };
    let mut consumed = Vec::new();
    for tick in 2..=7 {
        // One free slot per publication, each contested by a fresh edit.
        while client.world.append_next(&mut client.control, &mut consumed) == Some(true) {}
        let placed = tick % 2 == 1;
        let chunks = [chunk(dimension, 0, tick, placed), edge.clone()];
        let resident = if tick < 4 { &chunks[..1] } else { &chunks[..] };
        let edit = BlockChange {
            position: pos,
            state: u32::from(placed),
        };
        pump.publish(&output(tick, dimension, resident, vec![edit]))
            .await;
    }
    let wire = client.drain();
    let early: Vec<_> = wire
        .iter()
        .filter(|(id, _)| *id == BlockUpdate::ID)
        .map(|(_, data)| block(data).state_id)
        .collect();
    assert_eq!(
        early,
        [0, 1, 0],
        "a missing edge must not reserve the writer"
    );
    assert_eq!(
        chunks_received(&wire),
        [1],
        "prefix traffic starved the waiting column"
    );
    let last = [chunk(dimension, 0, 7, true), edge];
    pump.publish(&output(8, dimension, &last, vec![])).await;
    let deltas: Vec<_> = client
        .drain()
        .into_iter()
        .filter(|(id, _)| *id == BlockUpdate::ID)
        .map(|(_, data)| block(&data))
        .collect();
    assert_eq!(
        deltas,
        [BlockUpdate {
            position: pack_block_pos(pos.x, pos.y, pos.z),
            state_id: 1,
        }],
        "deferred edits must use the latest snapshot"
    );
}

#[tokio::test]
async fn peer_support_delta_precedes_live_controls_at_zero_credit() {
    let mut pump = PumpFixture::new();
    let mut observer = pump.client(OBSERVER, Dimension::Nether);
    let mut builder = pump.client(BUILDER, Dimension::Nether);
    let initial = [
        chunk(Dimension::Nether, -1, 1, false),
        chunk(Dimension::Nether, 0, 2, false),
        chunk(Dimension::Nether, 1, 3, false),
    ];
    pump.publish(&output(10, Dimension::Nether, &initial, vec![]))
        .await;
    let frames = observer.drain();
    assert!(
        frames
            .iter()
            .any(|(id, b)| *id == LevelChunkWithLight::ID && chunk_x(b) == 1)
    );
    builder.drain();
    pump.acknowledge_batch(BUILDER);
    // Observer has consumed initial terrain but its chunk ACK is deliberately
    // still outstanding; the unrelated repair cannot be admitted yet.
    pump.fill_world();
    let mut controls = live_controls();
    controls.push(motion());
    controls.push(menu());
    pump.route(vec![
        (
            BUILDER,
            vec![
                PlayerChange::BlockResynced {
                    position: SUPPORT,
                    block: 1,
                },
                PlayerChange::BlockActionsAcked { sequence: 17 },
            ],
        ),
        (OBSERVER, controls),
    ]);
    let changed = [
        chunk(Dimension::Nether, -1, 4, false),
        initial[1].clone(),
        chunk(Dimension::Nether, 1, 5, true),
    ];
    let mut crowded = output(11, Dimension::Nether, &changed, vec![target_placed()]);
    Arc::get_mut(&mut crowded.changes)
        .unwrap()
        .explosions
        .push(ExplosionEvent {
            center: FEET,
            radius: 4.0,
            blocks: 0,
            knockback: vec![(EntityId(1), [0.25, 0.5, 0.0])],
        });
    pump.publish(&crowded).await;
    let blocked = observer.drain();
    assert!(
        blocked
            .iter()
            .any(|(id, _)| *id == ClientboundOpenScreen::ID)
    );
    assert!(
        blocked.iter().all(|(id, _)| !is_control(*id)
            && !matches!(
                *id,
                BlockUpdate::ID | SetEntityMotion::ID | ClientboundExplode::ID
            )),
        "observer received support-dependent control before another player's delta had a queue slot"
    );
    assert!(
        builder
            .drain()
            .iter()
            .any(|(id, b)| *id == BlockUpdate::ID && block(b).state_id == 1)
    );

    pump.publish(&output(12, Dimension::Nether, &changed, vec![]))
        .await;
    let recovered = observer.drain();
    let support = recovered
        .iter()
        .position(|(id, b)| {
            *id == BlockUpdate::ID
                && block(b)
                    == BlockUpdate {
                        position: pack_block_pos(16, 63, 8),
                        state_id: 1,
                    }
        })
        .expect("observer received the actual border support state");
    controls_after(&recovered, support);
    let move_ids: Vec<_> = recovered
        .iter()
        .filter_map(|(id, b)| match *id {
            SynchronizePlayerPosition::ID | SetEntityMotion::ID => Some(*id),
            ClientboundExplode::ID => {
                assert!(
                    ClientboundExplode::decode(&mut &b[..])
                        .unwrap()
                        .knockback
                        .is_some()
                );
                Some(*id)
            }
            _ => None,
        })
        .collect();
    assert_eq!(
        move_ids,
        [
            SynchronizePlayerPosition::ID,
            SetEntityMotion::ID,
            ClientboundExplode::ID
        ]
    );
    assert!(
        recovered
            .iter()
            .all(|(id, _)| *id != LevelChunkWithLight::ID),
        "the unrelated chunk is still waiting for batch credit"
    );
    pump.acknowledge_batch(OBSERVER);
    pump.publish(&output(13, Dimension::Nether, &changed, vec![]))
        .await;
    assert!(
        observer
            .drain()
            .iter()
            .any(|(id, b)| *id == LevelChunkWithLight::ID && chunk_x(b) == -1),
        "releasing local controls did not drop the unrelated repair"
    );
}

#[tokio::test]
async fn held_support_repair_batch_precedes_controls_after_a_skipped_delta() {
    let mut pump = PumpFixture::new();
    let mut observer = pump.client(OBSERVER, Dimension::Nether);
    let initial = [
        chunk(Dimension::Nether, 0, 1, false),
        chunk(Dimension::Nether, 1, 2, false),
    ];
    pump.publish(&output(20, Dimension::Nether, &initial, vec![]))
        .await;
    assert!(
        observer
            .drain()
            .iter()
            .any(|(id, b)| *id == LevelChunkWithLight::ID && chunk_x(b) == 1)
    );
    pump.viewers
        .get_mut(&OBSERVER)
        .unwrap()
        .skip_publication(&pump.cache);
    pump.route(vec![(OBSERVER, live_controls())]);
    let changed = [initial[0].clone(), chunk(Dimension::Nether, 1, 3, true)];
    // No delta is carried by the retained publish. The only support image
    // possible is the repair group, initially blocked by chunk-batch credit.
    pump.publish(&output(22, Dimension::Nether, &changed, vec![]))
        .await;
    assert!(observer.drain().iter().all(|(id, _)| !is_control(*id)));
    pump.acknowledge_batch(OBSERVER);
    pump.publish(&output(23, Dimension::Nether, &changed, vec![]))
        .await;
    let repaired = observer.drain();
    let start = repaired
        .iter()
        .position(|(id, _)| *id == ClientboundChunkBatchStart::ID)
        .unwrap();
    let support = repaired
        .iter()
        .position(|(id, b)| *id == LevelChunkWithLight::ID && chunk_x(b) == 1)
        .unwrap();
    let finish = repaired
        .iter()
        .position(|(id, _)| *id == ClientboundChunkBatchFinished::ID)
        .unwrap();
    assert!(start < support && support < finish);
    controls_after(&repaired, finish);
}

#[tokio::test]
async fn unseen_join_and_menu_do_not_wait_for_admission_but_queued_support_does() {
    let mut pump = PumpFixture::new();
    let mut observer = pump.client(OBSERVER, Dimension::Nether);
    pump.fill_world();
    pump.route(vec![(
        OBSERVER,
        vec![
            PlayerChange::Joined {
                entity: EntityId(1),
                dimension: Dimension::Nether,
                position: FEET,
                yaw: 0.0,
                pitch: 0.0,
                game_mode: 0,
                selected_slot: 0,
            },
            PlayerChange::PositionCorrected {
                teleport_id: 2,
                position: FEET,
                yaw: 0.0,
                pitch: 0.0,
            },
            menu(),
        ],
    )]);
    let initial = [
        chunk(Dimension::Nether, 0, 1, false),
        chunk(Dimension::Nether, 1, 2, false),
    ];
    pump.publish(&output(30, Dimension::Nether, &initial, vec![]))
        .await;
    let joined = observer.drain();
    assert_eq!(
        joined
            .iter()
            .filter(|(id, _)| *id == SynchronizePlayerPosition::ID)
            .map(|(_, b)| position(b))
            .collect::<Vec<_>>(),
        [1, 2]
    );
    assert!(
        joined
            .iter()
            .any(|(id, _)| *id == ClientboundOpenScreen::ID)
    );
    assert!(joined.iter().all(|(id, _)| *id != LevelChunkWithLight::ID));

    pump.publish(&output(31, Dimension::Nether, &initial, vec![]))
        .await;
    // The writer has observed the admission queue but has not claimed any
    // frame. A live correction now depends on this already admitted chunk.
    assert!(pump.connections[&OBSERVER].world_tx.queued_bytes() > 0);
    assert!(observer.world.ready().await);
    pump.route(vec![(OBSERVER, live_controls())]);
    let changed = [initial[0].clone(), chunk(Dimension::Nether, 1, 3, true)];
    pump.publish(&output(
        32,
        Dimension::Nether,
        &changed,
        vec![target_placed()],
    ))
    .await;
    let live = observer.drain();
    let image = live
        .iter()
        .position(|(id, b)| *id == LevelChunkWithLight::ID && chunk_x(b) == 1)
        .unwrap();
    let support = live
        .iter()
        .position(|(id, b)| {
            *id == BlockUpdate::ID && block(b).position == pack_block_pos(16, 63, 8)
        })
        .unwrap();
    assert!(image < support);
    controls_after(&live, support);
}

#[tokio::test]
async fn authenticated_initial_sync_does_not_wait_for_held_lobby_terrain() {
    let mut pump = PumpFixture::new();
    let mut observer = pump.client(OBSERVER, Dimension::Overworld);
    let initial = [
        chunk(Dimension::Overworld, 0, 1, false),
        chunk(Dimension::Overworld, 1, 2, false),
    ];
    pump.publish(&output(35, Dimension::Overworld, &initial, vec![]))
        .await;
    assert!(
        observer
            .drain()
            .iter()
            .any(|(id, b)| *id == LevelChunkWithLight::ID && chunk_x(b) == 1)
    );
    pump.fill_world();
    // Route exactly the authentication tail: the restore sync before the
    // newly authenticated roster. The command tree isn't part of this gate.
    assert!(route_changes(
        &[
            PlayerChange::PositionCorrected {
                teleport_id: 2,
                position: FEET,
                yaw: 0.0,
                pitch: 0.0
            },
            PlayerChange::Roster {
                players: vec![mc_core::dimensions::RosterPlayer {
                    connection: OBSERVER,
                    entity: EntityId(1),
                    uuid: uuid::Uuid::from_u128(1),
                    name: "Observer".into(),
                    game_mode: 0,
                }]
                .into(),
                removed: Arc::from([]),
            },
            menu(),
        ],
        pump.viewers.get_mut(&OBSERVER).unwrap(),
        &pump.connections[&OBSERVER],
        &pump.server,
    ));
    let changed = [initial[0].clone(), chunk(Dimension::Overworld, 1, 3, true)];
    pump.publish(&output(
        36,
        Dimension::Overworld,
        &changed,
        vec![target_placed()],
    ))
    .await;
    let frames = observer.drain();
    assert!(
        frames
            .iter()
            .any(|(id, b)| *id == SynchronizePlayerPosition::ID && position(b) == 2)
    );
    assert!(
        frames
            .iter()
            .any(|(id, _)| *id == ClientboundOpenScreen::ID)
    );
    assert!(frames.iter().all(|(id, _)| *id != BlockUpdate::ID));
}

#[tokio::test]
async fn respawn_supersedes_queued_position_without_fencing_retained_level_terrain() {
    let mut pump = PumpFixture::new();
    for destination in [Dimension::Overworld, Dimension::End] {
        let mut observer = pump.client(OBSERVER, Dimension::Overworld);
        let initial = [
            chunk(Dimension::Overworld, 0, 1, false),
            chunk(Dimension::Overworld, 1, 2, false),
        ];
        pump.publish(&output(40, Dimension::Overworld, &initial, vec![]))
            .await;
        observer.drain();
        pump.acknowledge_batch(OBSERVER);
        pump.route(vec![(OBSERVER, live_controls())]);
        let changed = [initial[0].clone(), chunk(Dimension::Overworld, 1, 3, true)];
        pump.publish(&output(
            41,
            Dimension::Overworld,
            &changed,
            vec![target_placed()],
        ))
        .await;
        assert!(pump.connections[&OBSERVER].world_tx.queued_bytes() > 0);
        assert!(observer.world.ready().await);
        pump.route(vec![(
            OBSERVER,
            vec![
                motion(),
                PlayerChange::Respawned {
                    teleport_id: 8,
                    dimension: destination,
                    position: FEET,
                    yaw: 0.0,
                    pitch: 0.0,
                    game_mode: 0,
                },
            ],
        )]);
        let respawned = observer.drain();
        let transitions: Vec<_> = respawned
            .iter()
            .filter_map(|(id, _)| {
                matches!(
                    *id,
                    SetEntityMotion::ID | ClientboundRespawn::ID | SynchronizePlayerPosition::ID
                )
                .then_some(*id)
            })
            .collect();
        assert_eq!(
            transitions,
            [
                SetEntityMotion::ID,
                ClientboundRespawn::ID,
                SynchronizePlayerPosition::ID
            ]
        );
        assert_eq!(pump.connections[&OBSERVER].world_tx.queued_bytes(), 0);
        assert_eq!(
            respawned
                .iter()
                .filter(|(id, _)| *id == SynchronizePlayerPosition::ID)
                .map(|(_, b)| position(b))
                .collect::<Vec<_>>(),
            [8]
        );
        let support = respawned.iter().position(|(id, b)| {
            *id == BlockUpdate::ID && block(b).position == pack_block_pos(16, 63, 8)
        });
        let kept_ack = respawned
            .iter()
            .position(|(id, b)| *id == BlockChangedAck::ID && ack(b) == ACK);
        if destination == Dimension::Overworld {
            assert!(support.unwrap() < kept_ack.unwrap());
        } else {
            assert!(support.is_none() && kept_ack.is_none());
        }
    }
}

#[tokio::test]
async fn producer_refusal_keeps_controls_pending_after_the_writer_frees_slots() {
    let mut pump = PumpFixture::new();
    let mut observer = pump.client(OBSERVER, Dimension::Overworld);
    let initial = [
        chunk(Dimension::Overworld, 0, 1, false),
        chunk(Dimension::Overworld, 1, 2, false),
    ];
    pump.publish(&output(50, Dimension::Overworld, &initial, vec![]))
        .await;
    observer.drain();
    pump.acknowledge_batch(OBSERVER);
    pump.route(vec![(OBSERVER, live_controls())]);
    let changed = [initial[0].clone(), chunk(Dimension::Overworld, 1, 3, true)];
    let delta = output(51, Dimension::Overworld, &changed, vec![target_placed()]);
    let world = pump.connections[&OBSERVER].world_tx.clone();
    let viewer = pump.viewers.get_mut(&OBSERVER).unwrap();
    flush_support(viewer, &world, &delta, true);
    let packets = crate::fanout::publish(&delta, [viewer].into_iter(), 1);
    // A competing producer takes every slot after the planner recorded its
    // delta optimistically, just as real world queue contention can do.
    pump.fill_world();
    route_planned_packets(
        &pump.server,
        &mut pump.viewers,
        &mut pump.connections,
        packets,
    );
    assert!(
        observer
            .drain()
            .iter()
            .all(|(id, _)| !is_control(*id) && *id != BlockUpdate::ID)
    );
    flush_support(
        pump.viewers.get_mut(&OBSERVER).unwrap(),
        &world,
        &delta,
        false,
    );
    assert!(
        observer.drain().iter().all(|(id, _)| !is_control(*id)),
        "freeing the refused slot does not make the omitted support visible"
    );

    pump.publish(&output(52, Dimension::Overworld, &changed, vec![]))
        .await;
    let recovered = observer.drain();
    let repair = recovered
        .iter()
        .position(|(id, b)| *id == LevelChunkWithLight::ID && chunk_x(b) == 1)
        .unwrap();
    controls_after(&recovered, repair);
}
