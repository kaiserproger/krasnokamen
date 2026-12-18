//! Decode packets from the ordinary fanout, including actual chunk encoding.
use super::*;
use crate::fanout::{AddressedPacket, Priority, publish_with_registries};
use mc_core::boundary::{ChangeSet, ChunkPos, PlayerChange, SnapshotChunk};
use mc_core::dimensions::Dimension;
use mc_data::Identifier;
use mc_nbt::Tag;
use mc_protocol::frame::try_decode_frame;
use mc_protocol::packets::play::{
    ClientboundChunkBatchFinished, ClientboundSound, LevelChunkWithLight,
};
use mc_world::{Chunk, LightSection, SectionLight};
use std::{collections::BTreeMap, sync::LazyLock};

const LEFT: BlockPos = BlockPos { x: 15, y: 64, z: 3 };
const RIGHT: BlockPos = BlockPos { x: 16, ..LEFT };
const BOX: BlockPos = BlockPos { x: 2, ..LEFT };
const STEP: [f64; 3] = [15.5, 64.0, 3.5];

static BLOCKS: LazyLock<BlockRegistry> = LazyLock::new(|| {
    BlockRegistry::from_report(&mc_data::blocks::krasnokamen_required_blocks_report()).unwrap()
});
static BIOMES: LazyLock<mc_data::Registry> =
    LazyLock::new(|| crate::chunks::test_biome_registry(&["minecraft:plains"]));
static ITEMS: LazyLock<mc_data::items::ItemRegistry> =
    LazyLock::new(mc_data::items::krasnokamen_required_items);
static TYPES: LazyLock<mc_data::block_entity_types::BlockEntityTypeRegistry> =
    LazyLock::new(mc_data::block_entity_types::krasnokamen_required_block_entity_types);

fn geometry(
    dimension: Dimension,
    revision: u64,
    tiles: &[(BlockPos, &str, Option<&str>)],
) -> (Arc<Vec<SnapshotChunk>>, Vec<OpenContainerLid>) {
    let id = |path: &str| Identifier::parse(format!("minecraft:{path}")).unwrap();
    let mut chunks = BTreeMap::new();
    let mut lids = Vec::new();
    for &(pos, name, half) in tiles {
        let name = id(name);
        let block = BLOCKS.block(&name).unwrap();
        let state = half.map_or(block.default, |half| {
            let mut props = BLOCKS.by_id(block.default).unwrap().properties.clone();
            for (key, value) in &mut props {
                match key.as_str() {
                    "type" => *value = half.into(),
                    "facing" => *value = "north".into(),
                    _ => {}
                }
            }
            BLOCKS.by_name_and_props(&name, &props).unwrap()
        });
        let chunk = chunks
            .entry((pos.x.div_euclid(16), pos.z.div_euclid(16)))
            .or_insert_with_key(|&(x, z)| {
                let mut chunk = Chunk::empty_with_geometry(
                    ChunkPos { x, z },
                    BLOCKS.block(&id("air")).unwrap().default,
                    id("plains"),
                    dimension.geometry(),
                );
                chunk.section_lights.fill(SectionLight {
                    block: Some(LightSection::uniform(0)),
                    sky: Some(LightSection::uniform(0xff)),
                });
                chunk
            });
        chunk.set_block(
            pos.x.rem_euclid(16) as u8,
            pos.y,
            pos.z.rem_euclid(16) as u8,
            state,
        );
        let kind = if half.is_some() {
            "minecraft:chest"
        } else {
            "minecraft:shulker_box"
        };
        let mut nbt = Vec::new();
        mc_nbt::write_network(
            &mut nbt,
            &Tag::Compound(vec![("id".into(), Tag::String(kind.into()))]),
        )
        .unwrap();
        chunk.block_entities.insert(pos, nbt);
        lids.push(OpenContainerLid {
            position: pos,
            block_type: block.raw_id,
            state: state.0,
            openers: 1,
        });
    }
    let chunks = chunks
        .into_values()
        .enumerate()
        .map(|(i, chunk)| SnapshotChunk {
            pos: chunk.pos,
            revision: revision + i as u64,
            chunk: Arc::new(chunk),
        })
        .collect();
    (Arc::new(chunks), lids)
}

fn output(
    tick: u64,
    dimension: Dimension,
    chunks: &Arc<Vec<SnapshotChunk>>,
    lids: &[OpenContainerLid],
) -> TickOutput {
    TickOutput {
        tick,
        snapshot: Arc::new(WorldSnapshot {
            tick,
            dimension,
            chunks: Arc::clone(chunks),
            container_lids: Arc::new(ContainerLids::new(lids.to_vec())),
            ..Default::default()
        }),
        changes: Arc::new(ChangeSet::default()),
        times: Default::default(),
    }
}

fn publish(
    out: &TickOutput,
    viewers: &mut [ViewerState],
    cache: &mut ChunkPacketCache,
) -> Vec<AddressedPacket> {
    publish_with_registries(
        out,
        viewers.iter_mut(),
        1,
        &PlanRegistries {
            biomes: &BIOMES,
            blocks: &BLOCKS,
            items: &ITEMS,
            block_entity_types: &TYPES,
        },
        cache,
    )
}

#[derive(Debug, PartialEq, Eq)]
enum ViewFrame {
    Chunk(i32, i32),
    BatchFinished,
    Lid(i64, i32, u8),
}

fn body(packet: &AddressedPacket) -> (i32, bytes::Bytes) {
    let mut data = BytesMut::from(packet.data.as_ref());
    let frame = try_decode_frame(&mut data, Compression::Threshold(256))
        .unwrap()
        .unwrap();
    assert!(data.is_empty());
    (frame.id, frame.body)
}

fn trace(packets: &[AddressedPacket], conn: u64) -> Vec<ViewFrame> {
    packets
        .iter()
        .filter(|packet| packet.connection == ConnectionId(conn))
        .filter_map(|packet| {
            let (id, mut body) = body(packet);
            match id {
                LevelChunkWithLight::ID => {
                    let chunk = LevelChunkWithLight::decode(&mut body).unwrap();
                    assert_eq!(
                        chunk.block_entities.len(),
                        1,
                        "the fixture needs a real lid block entity"
                    );
                    Some(ViewFrame::Chunk(chunk.chunk_x, chunk.chunk_z))
                }
                ClientboundChunkBatchFinished::ID => Some(ViewFrame::BatchFinished),
                ClientboundBlockEvent::ID => {
                    assert_eq!(packet.priority, Priority::BestEffort);
                    let event = ClientboundBlockEvent::decode(&mut body).unwrap();
                    assert_eq!(event.action, 1);
                    Some(ViewFrame::Lid(
                        event.position,
                        event.block_type,
                        event.parameter,
                    ))
                }
                ClientboundSound::ID => panic!("lid reconciliation produced a sound"),
                _ => None,
            }
        })
        .collect()
}

fn event(lid: OpenContainerLid, open: bool) -> ViewFrame {
    let pos = lid.position;
    ViewFrame::Lid(
        pack_block_pos(pos.x, pos.y, pos.z),
        lid.block_type,
        if open { lid.openers } else { 0 },
    )
}

#[test]
fn chest_rejoining_observer_receives_lids_without_replaying_sound() {
    for double in [false, true] {
        let tiles = if double {
            vec![
                (LEFT, "chest", Some("left")),
                (RIGHT, "chest", Some("right")),
            ]
        } else {
            vec![(LEFT, "chest", Some("single"))]
        };
        let (chunks, lids) = geometry(Dimension::Overworld, 1, &tiles);
        let mut cache = ChunkPacketCache::new();
        let mut viewer = ViewerState::new(ConnectionId(3), EntityId(3), STEP);
        let opened = output(1, Dimension::Overworld, &chunks, &lids);
        let initial = publish(&opened, std::slice::from_mut(&mut viewer), &mut cache);
        for lid in &lids {
            assert!(trace(&initial, 3).contains(&event(*lid, true)));
        }

        // A reconnect has a new planner and no prior client chunk state.
        let mut rejoined = ViewerState::new(ConnectionId(3), EntityId(3), STEP);
        let replay = publish(&opened, std::slice::from_mut(&mut rejoined), &mut cache);
        let frames = trace(&replay, 3); // also rejects any sound packet
        for lid in &lids {
            assert!(frames.contains(&event(*lid, true)));
        }
        let closed = publish(
            &output(2, Dimension::Overworld, &chunks, &[]),
            std::slice::from_mut(&mut rejoined),
            &mut cache,
        );
        let frames = trace(&closed, 3);
        for lid in &lids {
            assert!(frames.contains(&event(*lid, false)));
        }
    }
}

#[test]
fn double_copper_lids_follow_both_chunk_images_and_each_viewers_range() {
    let dimension = Dimension::Overworld;
    let (chunks, lids) = geometry(
        dimension,
        1,
        &[
            (LEFT, "copper_chest", Some("left")),
            (RIGHT, "waxed_copper_chest", Some("right")),
        ],
    );
    let opened = output(1, dimension, &chunks, &lids);
    let mut cache = ChunkPacketCache::new();
    let mut viewers = [
        ViewerState::new(ConnectionId(1), EntityId(1), STEP),
        ViewerState::new(ConnectionId(2), EntityId(2), [STEP[0], 150.0, STEP[2]]),
    ];
    // A second viewer joins after the open and loads both chunks, but is
    // beyond the animation radius (same horizontal chunk as the first).
    let first = publish(&opened, &mut viewers[..1], &mut cache);
    assert_eq!(
        trace(&first, 1),
        [
            ViewFrame::Chunk(0, 0),
            ViewFrame::Chunk(1, 0),
            ViewFrame::BatchFinished,
            event(lids[0], true),
            event(lids[1], true)
        ]
    );
    let late = publish(&opened, &mut viewers, &mut cache);
    assert!(trace(&late, 1).is_empty());
    assert_eq!(
        trace(&late, 2),
        [
            ViewFrame::Chunk(0, 0),
            ViewFrame::Chunk(1, 0),
            ViewFrame::BatchFinished
        ]
    );
    viewers[1].position = STEP;
    let entered = publish(&opened, &mut viewers, &mut cache);
    assert_eq!(
        trace(&entered, 2),
        [event(lids[0], true), event(lids[1], true)]
    );
    assert!(trace(&entered, 1).is_empty());
    viewers[1].position[0] = 160.0;
    let away = publish(&opened, &mut viewers, &mut cache);
    assert_eq!(
        away.iter()
            .filter(|p| p.connection == ConnectionId(2) && body(p).0 == ForgetLevelChunk::ID)
            .count(),
        2
    );
    viewers[1].position = STEP;
    let returned = publish(&opened, &mut viewers, &mut cache);
    assert_eq!(
        trace(&returned, 2),
        [
            ViewFrame::Chunk(0, 0),
            ViewFrame::Chunk(1, 0),
            ViewFrame::BatchFinished,
            event(lids[0], true),
            event(lids[1], true)
        ]
    );

    let mut both = lids.clone();
    for lid in &mut both {
        lid.openers = 2;
    }
    let second = publish(
        &output(2, dimension, &chunks, &both),
        &mut viewers,
        &mut cache,
    );
    for id in [1, 2] {
        assert_eq!(
            trace(&second, id),
            [event(both[0], true), event(both[1], true)]
        );
    }

    // The transition publication was skipped. The later image has the same
    // chunk revisions and must still close both halves, including for a client
    // that holds the chunks but already left the old 64-block event radius.
    viewers[1].position[1] = 150.0;
    for viewer in &mut viewers {
        viewer.skip_publication(&cache);
    }
    let later = output(10, dimension, &chunks, &[]);
    let closed = publish(&later, &mut viewers, &mut cache);
    for id in [1, 2] {
        assert_eq!(
            trace(&closed, id),
            [event(lids[0], false), event(lids[1], false)]
        );
    }
    viewers[1].position = STEP;
    assert!(trace(&publish(&later, &mut viewers, &mut cache), 2).is_empty());
}

#[test]
fn chest_real_openers_emit_decoded_wire_sounds_to_nearby_players() {
    use mc_core::boundary::PlayerInput;
    use mc_core::registry::CoreRegistry;
    use mc_core::tick::{TickState, run_tick};
    use mc_domain::Hand;

    let content = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../data/vanilla");
    let registry = Arc::new(CoreRegistry::load(Some(&content)).unwrap());
    for (double, first_right) in [(false, false), (true, false), (true, true)] {
        let generator: Arc<dyn mc_world::ChunkGenerator> = Arc::new(
            mc_worldgen::TerrainGenerator::new(42, Arc::clone(&registry.blocks)),
        );
        let world = mc_core::world::ChunkWorld::new(
            42,
            generator,
            &registry,
            mc_world::BlockStateId(registry.states.air),
            [8, 150, 8],
            Dimension::Overworld.geometry(),
        );
        let mut state = TickState::new(Arc::clone(&registry), world, 2, 512);
        run_tick(
            &mut state,
            &[1, 2, 3].map(|id| PlayerInput::Join {
                connection: ConnectionId(id),
                uuid: uuid::Uuid::from_u128(u128::from(id)),
                name: format!("listener{id}"),
                permission_level: 0,
            }),
        );
        let want = state.desired_chunks();
        state.world.ensure_blocking(&want);
        let first = state.connections.entity_of(ConnectionId(1)).unwrap();
        let left = BlockPos { x: 8, y: 200, z: 8 };
        let right = BlockPos {
            x: left.x + 1,
            ..left
        };
        let id = Identifier::parse("minecraft:chest").unwrap();
        for (pos, kind) in if double {
            vec![(left, "left"), (right, "right")]
        } else {
            vec![(left, "single")]
        } {
            let default = registry.blocks.block(&id).unwrap().default;
            let mut props = registry.blocks.by_id(default).unwrap().properties.clone();
            for (key, value) in &mut props {
                match key.as_str() {
                    "type" => *value = kind.into(),
                    "facing" => *value = "north".into(),
                    _ => {}
                }
            }
            let block = registry.blocks.by_name_and_props(&id, &props).unwrap().0;
            state.world.set_block(pos.x, pos.y, pos.z, block);
        }
        for x in 4..=52 {
            for z in 5..=12 {
                state.world.set_block(x, 199, z, registry.states.stone);
            }
        }
        state.world.fold_overlay();
        for id in 1..=3 {
            let x = if id == 3 { 48 } else { 8 };
            run_tick(
                &mut state,
                &[PlayerInput::Command {
                    connection: ConnectionId(id),
                    command: format!("tp listener{id} {x} 200 10"),
                    permission_level: 2,
                }],
            );
        }
        let use_on = |id, position| PlayerInput::UseItemOn {
            connection: ConnectionId(id),
            hand: Hand::Main,
            position,
            face: 1,
            cursor: [0.5; 3],
            sequence: 1,
        };
        let expected = [
            left.x * 8 + if double { 8 } else { 4 },
            left.y * 8 + 4,
            left.z * 8 + 4,
        ];
        let verify = |drains: Vec<(ConnectionId, Vec<PlayerChange>)>,
                      sound: Option<&str>,
                      recipients: &[u64]| {
            let mut heard = Vec::new();
            for (conn, changes) in drains {
                let mut viewer = ViewerState::new(conn, EntityId(conn.0 as i32), STEP);
                for packet in crate::plan::plan_player_changes(&changes, &mut viewer) {
                    if packet.id != ClientboundSound::ID {
                        continue;
                    }
                    let mut data = BytesMut::from(packet.data.as_ref());
                    let frame = try_decode_frame(&mut data, Compression::Threshold(256))
                        .unwrap()
                        .unwrap();
                    let decoded = ClientboundSound::decode(&mut frame.body.clone()).unwrap();
                    if !decoded.sound.as_str().starts_with("minecraft:block.chest.") {
                        continue;
                    }
                    assert_eq!(Some(decoded.sound.as_str()), sound);
                    assert_eq!(decoded.position, expected);
                    assert_eq!(decoded.source, 4);
                    assert_eq!(decoded.fixed_range, None);
                    assert_eq!(decoded.volume, 0.5);
                    assert!((0.9..1.0).contains(&decoded.pitch));
                    heard.push(conn.0);
                }
            }
            heard.sort_unstable();
            assert_eq!(heard, recipients);
        };
        let first_half = if first_right { right } else { left };
        let second_half = if double && !first_right { right } else { left };
        verify(
            run_tick(&mut state, &[use_on(1, first_half)]).1,
            Some("minecraft:block.chest.open"),
            &[1, 2],
        );
        verify(run_tick(&mut state, &[use_on(2, second_half)]).1, None, &[]);
        verify(
            run_tick(
                &mut state,
                &[PlayerInput::Leave {
                    connection: ConnectionId(3),
                }],
            )
            .1,
            None,
            &[],
        );
        verify(
            run_tick(
                &mut state,
                &[PlayerInput::Join {
                    connection: ConnectionId(3),
                    uuid: uuid::Uuid::from_u128(3),
                    name: "listener3".into(),
                    permission_level: 0,
                }],
            )
            .1,
            None,
            &[],
        );
        let window = state.players[&first].open.as_ref().unwrap().window;
        verify(
            run_tick(
                &mut state,
                &[PlayerInput::ContainerClose {
                    connection: ConnectionId(1),
                    window,
                }],
            )
            .1,
            None,
            &[],
        );
        // The observer is outside sound range after reconnect.
        verify(
            run_tick(
                &mut state,
                &[PlayerInput::Command {
                    connection: ConnectionId(3),
                    command: "tp listener3 48 200 10".into(),
                    permission_level: 2,
                }],
            )
            .1,
            None,
            &[],
        );
        verify(
            run_tick(
                &mut state,
                &[PlayerInput::Leave {
                    connection: ConnectionId(2),
                }],
            )
            .1,
            Some("minecraft:block.chest.close"),
            &[1],
        );
    }
}

#[test]
fn cold_chunk_credit_and_refused_world_suffix_reconcile_the_latest_shulker_lid() {
    let dimension = Dimension::Overworld;
    let (chunks, lids) = geometry(dimension, 1, &[(BOX, "purple_shulker_box", None)]);
    let opened = output(1, dimension, &chunks, &lids);
    let mut cache = ChunkPacketCache::new();
    let mut viewers = [ViewerState::new(ConnectionId(1), EntityId(1), STEP)];
    viewers[0].border_baseline = Some(opened.snapshot.border);
    viewers[0].world_credit = 3; // chunk and markers fit, not the lid
    let first = publish(&opened, &mut viewers, &mut cache);
    assert_eq!(
        trace(&first, 1),
        [ViewFrame::Chunk(0, 0), ViewFrame::BatchFinished]
    );
    let at = first
        .iter()
        .position(|p| p.priority == Priority::ChunkBatch(1))
        .unwrap();
    let frames: Vec<_> = first[at..at + 3].iter().map(|p| p.data.clone()).collect();
    let (world, _rx) = crate::server::world_queue(2, usize::MAX);
    assert!(
        world
            .try_send_chunk_batch(&frames, 1, &viewers[0].chunk_batches)
            .is_err()
    );
    viewers[0].world_frame_unsent(at);

    viewers[0].world_credit = usize::MAX;
    let retried = publish(&opened, &mut viewers, &mut cache);
    assert_eq!(
        trace(&retried, 1),
        [
            ViewFrame::Chunk(0, 0),
            ViewFrame::BatchFinished,
            event(lids[0], true)
        ]
    );
    viewers[0].chunk_batch_queued();
    // A full repair of an already-open image still has to reconstruct the lid.
    let repair = output(
        2,
        dimension,
        &Arc::new(vec![SnapshotChunk {
            revision: 2,
            ..chunks[0].clone()
        }]),
        &lids,
    );
    viewers[0].world_credit = 3;
    let repaired = publish(&repair, &mut viewers, &mut cache);
    assert_eq!(
        trace(&repaired, 1),
        [ViewFrame::Chunk(0, 0), ViewFrame::BatchFinished]
    );
    viewers[0].chunk_batch_queued();
    viewers[0].world_credit = 1;
    let replay = publish(&repair, &mut viewers, &mut cache);
    assert_eq!(trace(&replay, 1), [event(lids[0], true)]);
    viewers[0].world_credit = usize::MAX;

    let closed = output(3, dimension, &repair.snapshot.chunks, &[]);
    let refused = publish(&closed, &mut viewers, &mut cache);
    assert_eq!(trace(&refused, 1), [event(lids[0], false)]);
    let at = refused
        .iter()
        .position(|p| body(p).0 == ClientboundBlockEvent::ID)
        .unwrap();
    let (world, _rx) = crate::server::world_queue(1, usize::MAX);
    let old_open = replay
        .iter()
        .find(|p| body(p).0 == ClientboundBlockEvent::ID)
        .unwrap();
    world.try_send(old_open.data.clone()).unwrap();
    assert!(world.try_send(refused[at].data.clone()).is_err());
    viewers[0].world_frame_unsent(at);
    assert_eq!(
        trace(&publish(&closed, &mut viewers, &mut cache), 1),
        [
            ViewFrame::Chunk(0, 0),
            ViewFrame::BatchFinished,
            event(lids[0], false)
        ]
    );
}

#[test]
fn a_level_change_does_not_close_the_old_lid_in_the_new_level() {
    let (old_chunks, old_lids) = geometry(
        Dimension::Overworld,
        1,
        &[(BOX, "purple_shulker_box", None)],
    );
    let (new_chunks, new_lids) =
        geometry(Dimension::Nether, 1, &[(BOX, "purple_shulker_box", None)]);
    let mut cache = ChunkPacketCache::new();
    let mut viewers = [ViewerState::new(ConnectionId(1), EntityId(1), STEP)];
    let overworld = output(1, Dimension::Overworld, &old_chunks, &old_lids);
    let nether = output(2, Dimension::Nether, &new_chunks, &[]);
    assert_eq!(
        trace(&publish(&overworld, &mut viewers, &mut cache), 1),
        [
            ViewFrame::Chunk(0, 0),
            ViewFrame::BatchFinished,
            event(old_lids[0], true)
        ]
    );
    let (_, fenced) = plan_routed_player_changes(
        &[PlayerChange::DimensionChanged {
            teleport_id: 2,
            dimension: Dimension::Nether,
            position: STEP,
            rotation: mc_core::boundary::TravelRotation::Absolute([0.0; 2]),
            game_mode: 0,
            portal_cooldown: 10,
        }],
        &mut viewers[0],
    );
    assert!(fenced);
    assert_eq!(
        trace(&publish(&nether, &mut viewers, &mut cache), 1),
        [ViewFrame::Chunk(0, 0), ViewFrame::BatchFinished]
    );
    let opened = output(3, Dimension::Nether, &new_chunks, &new_lids);
    assert_eq!(
        trace(&publish(&opened, &mut viewers, &mut cache), 1),
        [event(new_lids[0], true)]
    );
}
