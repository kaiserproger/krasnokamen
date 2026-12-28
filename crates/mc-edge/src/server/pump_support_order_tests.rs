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

#[path = "pump_pipeline_tests.rs"]
mod pipeline;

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
async fn terrain_slow_ack_does_not_block_a_peer_or_lose_a_late_near_column() {
    let mut pump = PumpFixture::new();
    Arc::get_mut(&mut pump.server)
        .unwrap()
        .cfg
        .server
        .view_distance = 10;
    let dimension = Dimension::Overworld;
    let mut fast = pump.client(OBSERVER, dimension);
    let mut slow = pump.client(BUILDER, dimension);
    let mut line: Vec<_> = (-10..=10)
        .filter(|&x| x != 0)
        .map(|x| chunk(dimension, x, 1, false))
        .collect();
    pump.publish(&output(1, dimension, &line, vec![])).await;
    let first = chunks_received(&fast.drain());
    assert_eq!(first, [-1, 1, -2, 2, -3, 3, -4, 4, -5]);
    assert_eq!(chunks_received(&slow.drain()), first);

    // The writer returned both queues' slots. Only one client sent an ACK.
    // The missing centre becomes resident behind both spiral cursors.
    line.insert(10, chunk(dimension, 0, 2, true));
    pump.acknowledge_batch(OBSERVER);
    pump.publish(&output(2, dimension, &line, vec![])).await;
    let second = chunks_received(&fast.drain());
    assert_eq!(second, [0, 5, -6, 6, -7, 7, -8, 8, -9]);
    assert!(chunks_received(&slow.drain()).is_empty());
    pump.acknowledge_batch(OBSERVER);
    pump.publish(&output(3, dimension, &line, vec![])).await;
    let last = chunks_received(&fast.drain());
    assert_eq!(last, [9, -10, 10]);
    assert!(chunks_received(&slow.drain()).is_empty());

    pump.acknowledge_batch(BUILDER);
    pump.publish(&output(4, dimension, &line, vec![])).await;
    assert_eq!(chunks_received(&slow.drain()), second);
    assert!(chunks_received(&fast.drain()).is_empty());
    pump.acknowledge_batch(BUILDER);
    pump.publish(&output(5, dimension, &line, vec![])).await;
    assert_eq!(chunks_received(&slow.drain()), last);
    assert!(chunks_received(&fast.drain()).is_empty());
    assert_eq!(
        pump.viewers[&OBSERVER].loaded_chunks,
        pump.viewers[&BUILDER].loaded_chunks
    );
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

#[derive(Debug, Default)]
struct ClientWindow {
    center: Option<(i32, i32)>,
    radius: Option<i32>,
    visible_forgets: Vec<(i32, i32)>,
    out_of_range_chunks: Vec<(i32, i32)>,
}

impl ClientWindow {
    fn contains(&self, pos: (i32, i32)) -> bool {
        match (self.center, self.radius) {
            (Some((cx, cz)), Some(radius)) => (pos.0 - cx).abs().max((pos.1 - cz).abs()) <= radius,
            _ => true,
        }
    }

    fn apply(&mut self, frames: &[(i32, Bytes)]) {
        use mc_protocol::packets::play::{SetCenterChunk, SetChunkCacheRadius};
        for (id, body) in frames {
            match *id {
                SetCenterChunk::ID => {
                    let packet = SetCenterChunk::decode(&mut &body[..]).unwrap();
                    self.center = Some((packet.chunk_x, packet.chunk_z));
                }
                SetChunkCacheRadius::ID => {
                    let packet = SetChunkCacheRadius::decode(&mut &body[..]).unwrap();
                    self.radius = Some(packet.radius);
                }
                ForgetLevelChunk::ID => {
                    let packet = ForgetLevelChunk::decode(&mut &body[..]).unwrap();
                    let pos = (packet.chunk_x, packet.chunk_z);
                    if self.contains(pos) {
                        self.visible_forgets.push(pos);
                    }
                }
                LevelChunkWithLight::ID => {
                    let packet = LevelChunkWithLight::decode(&mut &body[..]).unwrap();
                    let pos = (packet.chunk_x, packet.chunk_z);
                    if !self.contains(pos) {
                        self.out_of_range_chunks.push(pos);
                    }
                }
                _ => {}
            }
        }
    }
}

#[tokio::test]
async fn terrain_window_change_never_forgets_columns_visible_to_the_client() {
    use mc_protocol::packets::play::SetChunkCacheRadius;

    let mut pump = PumpFixture::new();
    Arc::get_mut(&mut pump.server)
        .unwrap()
        .cfg
        .server
        .view_distance = 16;
    let overworld = Dimension::Overworld;
    let view = |pump: &PumpFixture, distance| {
        pump.server
            .connections
            .inner
            .lock()
            .view_distances
            .insert(OBSERVER, distance);
    };
    for (center_shift, radius) in [(0, 6), (10, 6)] {
        let mut client = pump.client(OBSERVER, overworld);
        let at = |x: i32| chunk(overworld, x, x as u64 + 1, false);
        view(&pump, 16);
        let scene = [at(0), at(2), at(8), at(15)];
        pump.publish(&output(1, overworld, &[at(0), at(8), at(15)], vec![]))
            .await;
        let initial = client.drain();
        let mut window = ClientWindow::default();
        window.apply(&initial);
        assert_eq!(window.center, Some((0, 0)));
        assert_eq!(window.radius, Some(16));
        assert!(window.visible_forgets.is_empty());
        assert!(window.out_of_range_chunks.is_empty());
        let mut initial_chunks = chunks_received(&initial);
        initial_chunks.sort_unstable();
        assert_eq!(initial_chunks, [0, 8, 15]);
        pump.acknowledge_batch(OBSERVER);

        // Hold a queued chunk group while the next view change is planned.
        pump.publish(&output(2, overworld, &scene, vec![])).await;
        assert!(pump.connections[&OBSERVER].world_tx.queued_bytes() > 0);
        view(&pump, radius);
        if center_shift != 0 {
            pump.viewers.get_mut(&OBSERVER).unwrap().position[0] = f64::from(center_shift * 16 + 8);
        }
        pump.publish(&output(3, overworld, &scene, vec![])).await;
        let queued = client.drain();
        window.apply(&queued);
        assert!(
            window.visible_forgets.is_empty(),
            "the client has not received the new window yet"
        );
        assert!(window.out_of_range_chunks.is_empty());
        assert_eq!(chunks_received(&queued), [2]);
        for x in [0, 2, 8, 15] {
            assert!(
                pump.viewers[&OBSERVER].loaded_chunks.contains_key(&(x, 0)),
                "the queued column {x} must stay held until the client moves"
            );
        }

        // Once the writer claims the queued group, the new window and its
        // unloads travel in the order the client can apply them.
        pump.publish(&output(4, overworld, &scene, vec![])).await;
        let changed = client.drain();
        window.apply(&changed);
        assert!(window.visible_forgets.is_empty());
        assert!(window.out_of_range_chunks.is_empty());
        let radius_at = changed
            .iter()
            .position(|(id, _)| *id == SetChunkCacheRadius::ID)
            .unwrap();
        let forget_at = changed
            .iter()
            .position(|(id, _)| *id == ForgetLevelChunk::ID)
            .unwrap();
        assert!(radius_at < forget_at);
        let mut forgotten: Vec<_> = changed
            .iter()
            .filter(|(id, _)| *id == ForgetLevelChunk::ID)
            .map(|(_, body)| {
                let packet = ForgetLevelChunk::decode(&mut &body[..]).unwrap();
                (packet.chunk_x, packet.chunk_z)
            })
            .collect();
        forgotten.sort_unstable();
        let mut expected = if center_shift == 0 {
            vec![(8, 0), (15, 0)]
        } else {
            vec![(0, 0), (2, 0)]
        };
        expected.sort_unstable();
        assert_eq!(forgotten, expected);
        assert_eq!(
            window.center,
            Some((center_shift, 0)),
            "reliable center reaches the client before unloads"
        );
        assert_eq!(window.radius, Some(radius));

        // Returning to the old window re-admits the forgotten columns once.
        view(&pump, 16);
        pump.viewers.get_mut(&OBSERVER).unwrap().position = FEET;
        pump.publish(&output(5, overworld, &scene, vec![])).await;
        let returned = client.drain();
        window.apply(&returned);
        assert!(window.visible_forgets.is_empty());
        assert!(window.out_of_range_chunks.is_empty());
        assert_eq!(window.center, Some((0, 0)));
        assert_eq!(window.radius, Some(16));
        let mut back = chunks_received(&returned);
        back.sort_unstable();
        let mut expected_back = if center_shift == 0 {
            vec![8, 15]
        } else {
            vec![0, 2]
        };
        expected_back.sort_unstable();
        assert_eq!(back, expected_back);
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum MobEvent {
    Add([f64; 3]),
    Move([i16; 3]),
    Sync([f64; 3]),
}

fn mob_events(frames: &[(i32, Bytes)]) -> Vec<MobEvent> {
    use mc_protocol::packets::play::{
        AddEntity, EntityPositionSync, MoveEntityPos, MoveEntityPosRot,
    };
    const MOB: i32 = 5;
    let mut events = Vec::new();
    for (id, body) in frames {
        match *id {
            AddEntity::ID => {
                let packet = AddEntity::decode(&mut &body[..]).unwrap();
                if packet.entity_id == MOB {
                    events.push(MobEvent::Add([packet.x, packet.y, packet.z]));
                }
            }
            MoveEntityPos::ID => {
                let packet = MoveEntityPos::decode(&mut &body[..]).unwrap();
                if packet.entity_id == MOB {
                    events.push(MobEvent::Move([
                        packet.delta_x,
                        packet.delta_y,
                        packet.delta_z,
                    ]));
                }
            }
            MoveEntityPosRot::ID => {
                let packet = MoveEntityPosRot::decode(&mut &body[..]).unwrap();
                if packet.entity_id == MOB {
                    events.push(MobEvent::Move([
                        packet.delta_x,
                        packet.delta_y,
                        packet.delta_z,
                    ]));
                }
            }
            EntityPositionSync::ID => {
                let packet = EntityPositionSync::decode(&mut &body[..]).unwrap();
                if packet.entity_id == MOB {
                    events.push(MobEvent::Sync([
                        packet.position.x,
                        packet.position.y,
                        packet.position.z,
                    ]));
                }
            }
            _ => {}
        }
    }
    events
}

fn mob_position(events: &[MobEvent]) -> Option<[f64; 3]> {
    let mut position = None;
    for &event in events {
        match event {
            MobEvent::Add(p) | MobEvent::Sync(p) => position = Some(p),
            MobEvent::Move(delta) => {
                let mut p = position?;
                for (axis, delta) in p.iter_mut().zip(delta) {
                    *axis += f64::from(delta) / 4096.0;
                }
                position = Some(p);
            }
        }
    }
    position
}

fn cow(
    id: i32,
    x: f64,
    appearance: &Arc<mc_core::boundary::EntityAppearance>,
) -> mc_core::boundary::EntityView {
    mc_core::boundary::EntityView {
        id: EntityId(id),
        uuid: uuid::Uuid::from_u128(id as u128),
        type_id: mc_data::entity_types::entity_type_contract_26_1_2_by_name("minecraft:cow")
            .expect("cow contract")
            .protocol_id,
        position: [x, 64.0, 8.5],
        velocity: [0.0, 0.0, 0.0],
        yaw: 0.0,
        pitch: 0.0,
        head_yaw: 0.0,
        on_ground: true,
        faction: 0,
        appearance: Arc::clone(appearance),
    }
}

fn entity_output(
    tick: u64,
    dimension: Dimension,
    chunks: &[SnapshotChunk],
    entities: Vec<mc_core::boundary::EntityView>,
) -> TickOutput {
    let mut out = output(tick, dimension, chunks, vec![]);
    Arc::get_mut(&mut out.snapshot).unwrap().entities = entities.into();
    out
}

#[tokio::test]
async fn peer_mob_walk_and_reset_match_across_a_queued_terrain_batch() {
    use mc_protocol::packets::play::{MoveEntityPos, MoveEntityPosRot};

    let mut pump = PumpFixture::new();
    Arc::get_mut(&mut pump.server)
        .unwrap()
        .cfg
        .server
        .view_distance = 16;
    let overworld = Dimension::Overworld;
    let actor = ConnectionId(1);
    let peer = ConnectionId(2);
    pump.server
        .connections
        .inner
        .lock()
        .view_distances
        .insert(actor, 6);
    pump.server
        .connections
        .inner
        .lock()
        .view_distances
        .insert(peer, 16);
    let mut actor_client = pump.client(actor, overworld);
    let mut peer_client = pump.client(peer, overworld);
    let period = u64::from(
        mc_data::entity_types::entity_type_contract_26_1_2_by_name("minecraft:cow")
            .unwrap()
            .update_interval,
    );
    assert!(period > 0);
    let phase = 5 % period;
    let first_due = (1..=period)
        .find(|tick| (tick % period + phase) % period == 0)
        .expect("cow phase");
    let at = |x: i32| chunk(overworld, x, x as u64 + 1, false);
    let initial_scene = [at(0), at(1), at(15)];
    let appearance = Arc::new(mc_core::boundary::EntityAppearance::default());
    let mut mob = cow(5, 8.0, &appearance);
    pump.publish(&entity_output(
        first_due,
        overworld,
        &initial_scene,
        vec![mob.clone()],
    ))
    .await;
    let actor_initial = actor_client.drain();
    let peer_initial = peer_client.drain();
    let mut actor_trace = mob_events(&actor_initial);
    let mut peer_trace = mob_events(&peer_initial);
    assert_eq!(actor_trace, [MobEvent::Add([8.0, 64.0, 8.5])]);
    assert_eq!(peer_trace, actor_trace);
    let mut actor_chunks = chunks_received(&actor_initial);
    actor_chunks.sort_unstable();
    assert_eq!(actor_chunks, [0, 1]);
    let mut peer_chunks = chunks_received(&peer_initial);
    peer_chunks.sort_unstable();
    assert_eq!(peer_chunks, [0, 1, 15]);
    pump.acknowledge_batch(actor);
    pump.acknowledge_batch(peer);

    let scene = [at(0), at(1), at(15), at(16)];
    // A new edge column is queued for the peer while both watch the mob walk.
    mob.position[0] = 8.5;
    pump.publish(&entity_output(
        first_due + period,
        overworld,
        &scene,
        vec![mob.clone()],
    ))
    .await;
    assert!(pump.connections[&peer].world_tx.queued_bytes() > 0);
    let actor_walk1 = actor_client.drain();
    assert!(chunks_received(&actor_walk1).is_empty());
    actor_trace.extend(mob_events(&actor_walk1));

    mob.position[0] = 9.0;
    pump.publish(&entity_output(
        first_due + 2 * period,
        overworld,
        &scene,
        vec![mob.clone()],
    ))
    .await;
    let actor_walk2 = actor_client.drain();
    assert!(chunks_received(&actor_walk2).is_empty());
    actor_trace.extend(mob_events(&actor_walk2));

    // A measured reset out of relative range while the peer still has terrain queued.
    mob.position[0] = 20.5;
    pump.publish(&entity_output(
        first_due + 3 * period,
        overworld,
        &scene,
        vec![mob.clone()],
    ))
    .await;
    let actor_reset = actor_client.drain();
    assert!(chunks_received(&actor_reset).is_empty());
    actor_trace.extend(mob_events(&actor_reset));

    let peer_delayed = peer_client.drain();
    assert_eq!(chunks_received(&peer_delayed), [16]);
    let first_chunk = peer_delayed
        .iter()
        .position(|(id, _)| *id == LevelChunkWithLight::ID)
        .unwrap();
    let first_move = peer_delayed
        .iter()
        .position(|(id, _)| matches!(*id, MoveEntityPos::ID | MoveEntityPosRot::ID))
        .unwrap();
    assert!(first_chunk < first_move);
    peer_trace.extend(mob_events(&peer_delayed));
    pump.acknowledge_batch(peer);

    mob.position[0] = 21.0;
    pump.publish(&entity_output(
        first_due + 4 * period,
        overworld,
        &scene,
        vec![mob.clone()],
    ))
    .await;
    let actor_last = actor_client.drain();
    let peer_last = peer_client.drain();
    assert!(chunks_received(&actor_last).is_empty());
    assert!(chunks_received(&peer_last).is_empty());
    actor_trace.extend(mob_events(&actor_last));
    peer_trace.extend(mob_events(&peer_last));

    let expected = [
        MobEvent::Add([8.0, 64.0, 8.5]),
        MobEvent::Move([2048, 0, 0]),
        MobEvent::Move([2048, 0, 0]),
        MobEvent::Sync([20.5, 64.0, 8.5]),
        MobEvent::Move([2048, 0, 0]),
    ];
    assert_eq!(actor_trace, expected);
    assert_eq!(peer_trace, expected);
    assert_eq!(mob_position(&actor_trace), Some([21.0, 64.0, 8.5]));
    assert_eq!(mob_position(&peer_trace), Some([21.0, 64.0, 8.5]));
}
