//! Offline conversion owns the replay cut, not the queues startup happens to hydrate.
use super::*;
use crate::fluids::FluidTicksImage;
use crate::journal::fluid_ticks::Delta;
use crate::journal::{JournalEntry, JournalWriter, WalIdentity};
use crate::native_checkpoint::tests::{fixture_store, read_manifest, write_manifest_with_fluids};
use crate::weather::ClimateImage;
use mc_data::Identifier;
use mc_world::native::fluid_queue::FluidTickImage;
use mc_world::{BlockPos, BlockStateId, Chunk, ChunkPos, ScheduledBlockTick, ScheduledFluidTick};

const CHECKPOINT: u64 = 10;
const WAL: u64 = 13;
const CUT: u64 = 21;
const REOPEN: u64 = 27;
// The same x is owned in one dimension and native-only in the other.
const OWNERS: [(Dimension, i32); 2] = [(Dimension::Overworld, 0), (Dimension::Nether, 1)];
const EMPTY: i32 = 2;
const SKIPPED: [i32; 2] = [7, 0];

fn cell(x: i32, offset: i32) -> BlockPos {
    BlockPos {
        x: x * 16 + offset,
        y: 70,
        z: 4,
    }
}

fn local_fluid(x: i32) -> ScheduledFluidTick {
    ScheduledFluidTick::from_storage(
        cell(x, 1),
        Identifier::parse("minecraft:flowing_lava").unwrap(),
        9,
        -2,
        61,
    )
}

fn local_blocks(x: i32) -> [ScheduledBlockTick; 3] {
    [(9, -1, 3), (8, -1, 8), (7, 2, 1)].map(|(offset, priority, sequence)| {
        ScheduledBlockTick::from_storage(
            cell(x, offset),
            Identifier::parse("minecraft:stone").unwrap(),
            7,
            priority,
            sequence,
        )
    })
}

fn owned(x: i32, at: u64) -> FluidTicksImage {
    let due = [(6, -1, 1), (5, -1, 2), (4, 2, 0)]
        .map(|(offset, priority, sequence)| FluidTickImage {
            pos: [cell(x, offset).x, 70, 4],
            fluid: Identifier::parse("minecraft:lava").unwrap(),
            deadline: at + 5,
            priority,
            sequence,
        })
        .into();
    let mut covered = vec![[x, 0], [EMPTY, 0]];
    if x == 0 {
        covered.push(SKIPPED);
    }
    FluidTicksImage {
        due,
        covered,
        next_sequence: 3,
    }
}

fn seed(config: &CoreConfig, capture: bool) -> WalIdentity {
    let store = fixture_store(config).unwrap();
    let state = crate::core::recover_dimension_state(config, Dimension::Overworld).unwrap();
    let registry = &state.registry;
    let mut legacy = read_manifest(config).unwrap();
    legacy.tick = CHECKPOINT;
    let climate = ClimateImage {
        game_clock: GameClockImage::Held {
            game_ticks: 6,
            held_since: None,
        },
        sim_debt_anchored_since: None,
        ..ClimateImage::capture(&state)
    };
    legacy.climate = Some(climate);
    // An unread column with a pending block projection must not be ACKed by a fluid scrub.
    legacy.unprojected_tick_chunks.insert(SKIPPED);
    let mut blocks = crate::block_ticks::BlockTicks::default();
    assert!(blocks.schedule(ScheduledBlockTick::new(
        cell(SKIPPED[0], 1),
        Identifier::parse("minecraft:stone").unwrap(),
        91,
        0,
    )));
    legacy.block_ticks = blocks.image();
    write_manifest_with_fluids(
        config,
        &legacy,
        &[(Dimension::Overworld, &owned(0, CHECKPOINT))],
    )
    .unwrap();

    let mut entries = vec![JournalEntry::Climate { value: climate }];
    for (dimension, _) in OWNERS {
        let chunks = [0, 1, EMPTY].map(|x| {
            let mut chunk = Chunk::empty_with_geometry(
                ChunkPos { x, z: 0 },
                BlockStateId(registry.states.air),
                Identifier::parse("minecraft:plains").unwrap(),
                dimension.geometry(),
            );
            chunk.has_skylight = dimension == Dimension::Overworld;
            chunk.set_block(1, 70, 4, BlockStateId(registry.states.lava_levels[1]));
            for offset in 4..=6 {
                chunk.set_block(offset, 70, 4, BlockStateId(registry.states.lava_levels[0]));
            }
            chunk.load_scheduled_fluid_ticks(vec![local_fluid(x)]);
            chunk.load_scheduled_block_ticks(local_blocks(x).into());
            chunk
        });
        store
            .fill_generated(
                dimension_id(dimension),
                &chunks,
                &registry.blocks,
                &registry.items,
            )
            .unwrap();
        for chunk in &chunks {
            let original = store
                .read_chunk(
                    dimension_id(dimension),
                    chunk.pos,
                    &registry.blocks,
                    &registry.items,
                    &registry.chest_loot,
                )
                .unwrap()
                .unwrap();
            assert_eq!(original.scheduled_fluid_ticks(), [local_fluid(chunk.pos.x)]);
        }
        let mut tail = Vec::new();
        if dimension == Dimension::Nether {
            // No child scheduler page at the checkpoint: both the rows and the
            // empty tombstone are first published in the middle of the hold.
            let queue = owned(1, WAL);
            tail.push(JournalEntry::FluidTicks {
                delta: Delta {
                    tick: WAL,
                    next_sequence: queue.next_sequence,
                    added: queue.due,
                    covered: queue.covered,
                    ..Default::default()
                },
            });
        }
        if capture {
            // Force admission, overlay folding and dirty capture of *all* three
            // columns. Without these edits there is no debt or other dirty owner.
            tail.extend(chunks.iter().map(|chunk| JournalEntry::Block {
                pos: [cell(chunk.pos.x, 12).x, 70, 4],
                state: registry.states.stone,
            }));
        }
        if dimension == Dimension::Overworld {
            entries.extend(tail);
        } else {
            entries.push(JournalEntry::Dimension {
                dimension,
                entries: tail,
            });
        }
    }
    let identity = WalIdentity::new(
        store.store_uuid(),
        mc_world::store_marker::ROOT_BRANCH,
        &registry.blocks,
    );
    let mut writer = JournalWriter::open(&config.world_dir, 1, identity).unwrap();
    writer.append(CHECKPOINT + 1, WAL, &entries).unwrap();
    writer.append(WAL + 1, CUT, &[]).unwrap();
    writer.flush().unwrap();
    identity
}

fn check_reopened(config: &CoreConfig, dimension: Dimension, owner: i32) {
    let mut state = crate::core::recover_dimension_state(config, dimension).unwrap();
    assert_eq!(state.tick, REOPEN);
    assert_eq!(state.tick_control.game_ticks(state.tick), 6);
    assert_eq!(state.fluid_ticks.image(), owned(owner, REOPEN));
    let columns = [0, 1, EMPTY].map(|x| ChunkPos { x, z: 0 });
    let loaded = state
        .world
        .ensure_blocking(&columns.map(|pos| (pos, 0)).into_iter().collect());
    crate::fluids::hydrate(&mut state, &loaded, &[]);
    crate::tick::sync_chunk_block_entities(&mut state);
    state
        .world
        .set_block_only_chunks(columns.into_iter().collect());
    let mut drain = |at: u64| state.fluid_ticks.drain(REOPEN + at, &state.world, 16, 0);
    assert!(drain(4).is_empty());
    assert_eq!(drain(5), owned(owner, REOPEN).due);
    assert!(drain(8).is_empty());
    let native = local_fluid(1 - owner);
    assert_eq!(
        drain(9),
        [FluidTickImage {
            pos: [native.pos.x, native.pos.y, native.pos.z],
            fluid: native.fluid,
            deadline: REOPEN + 9,
            priority: native.priority,
            sequence: 3,
        }]
    );
    assert_eq!(state.fluid_ticks.pending_count(), 0);
    for pos in columns {
        state
            .world
            .set_block_only_chunks([pos].into_iter().collect());
        let due = state.block_ticks.drain_loaded(REOPEN + 7, 16, &state.world);
        assert_eq!(
            due.iter()
                .map(|row| (row.pos, row.trigger_tick, row.priority))
                .collect::<Vec<_>>(),
            local_blocks(pos.x).map(|row| (row.pos, REOPEN + 7, row.priority))
        );
    }
}

fn convert(capture: bool) {
    let directory = tempfile::tempdir().unwrap();
    let config = CoreConfig::new(directory.path().to_owned(), 42);
    let identity = seed(&config, capture);
    let report = write_converted_checkpoint(&config, fixture_store(&config).unwrap()).unwrap();
    assert_eq!(
        (report.tick, report.held_since, report.tail_held_ticks),
        (CUT, Some(CUT), CUT - CHECKPOINT)
    );
    // Inspect the first cold read before any live queue can mask a stale local row.
    let saved = recover_offline(&config).unwrap();
    let registry = &saved.registry;
    let read = |dimension, x| {
        saved
            .reader
            .read_chunk(
                dimension_id(dimension),
                ChunkPos { x, z: 0 },
                &registry.blocks,
                &registry.items,
                &registry.chest_loot,
            )
            .unwrap()
    };
    assert!(read(Dimension::Overworld, SKIPPED[0]).is_none());
    assert!(saved.manifest.unprojected_tick_chunks.contains(&SKIPPED));
    assert_eq!(
        saved.manifest.block_ticks.chunks[0].ticks[0].trigger_tick,
        91
    );
    let mut stale = Vec::new();
    for (dimension, owner) in OWNERS {
        assert_eq!(saved.dimensions[&dimension].fluid_ticks, owned(owner, CUT));
        for x in [0, 1, EMPTY] {
            let chunk = read(dimension, x).expect("converted column must be readable");
            let marker = if capture {
                registry.states.stone
            } else {
                registry.states.air
            };
            assert_eq!(chunk.get_block(12, 70, 4), Some(BlockStateId(marker)));
            assert_eq!(chunk.scheduled_block_ticks(), local_blocks(x));
            if x == 1 - owner {
                assert_eq!(chunk.scheduled_fluid_ticks(), [local_fluid(x)]);
            } else if let Some(row) = chunk.scheduled_fluid_ticks().first() {
                stale.push((dimension, x, row.pos, row.trigger_tick));
            }
        }
    }
    drop(saved);
    let mut writer = JournalWriter::open(&config.world_dir, 1, identity).unwrap();
    writer.append(CUT + 1, REOPEN, &[]).unwrap();
    writer.flush().unwrap();
    drop(writer);
    for (dimension, owner) in OWNERS {
        check_reopened(&config, dimension, owner);
    }
    assert!(
        stale.is_empty(),
        "converted covered columns still contain local FLUID: {stale:?}"
    );
}

#[test]
fn capture_clears_only_replay_owned_fluids_before_startup_hydration() {
    convert(true);
}

#[test]
fn direct_copy_clears_only_replay_owned_fluids_in_cold_columns() {
    convert(false);
}
