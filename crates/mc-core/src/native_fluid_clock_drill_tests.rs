//! Frozen frames, real scheduler images and per-world recovery boundaries.
use super::*;
use crate::dimensions::Dimension;
use crate::fluids::{Fluid, hydro};
use crate::journal::{Replay, ReplayGameClock, advance_replay_clocks_with_clock};
use crate::weather::GameClockImage;
use mc_world::ChunkPos;

#[path = "native_fluid_wave_tests.rs"]
mod wave;

const COLD: ChunkPos = ChunkPos { x: 8, z: 8 };
const FIRST: BlockPos = BlockPos {
    x: 136,
    y: 200,
    z: 136,
};
const SECOND: BlockPos = BlockPos {
    x: 40,
    y: 200,
    z: 40,
};
const PROBE: BlockPos = BlockPos {
    x: 40,
    y: 150,
    z: 40,
};
const TAIL: BlockPos = BlockPos { z: 44, ..PROBE };

fn pin(state: &mut TickState, key: &str, chunk: ChunkPos) {
    state.tickets.insert(key.into(), (chunk, 0));
    let loaded = state
        .world
        .ensure_blocking(&[(chunk, 0)].into_iter().collect());
    for pos in loaded {
        let chunk = state.world.chunk(pos).unwrap();
        // This helper runs only at open, before the first frame. It also
        // exercises native admission when a manifest already covers the cell.
        state.fluid_ticks.hydrate(chunk, state.tick);
    }
}

fn isolated(state: &mut TickState, p: BlockPos, fluid: u32) {
    let s = state.registry.states;
    // A closed receiver makes the due transfer observable without losing liquid.
    for y in [p.y - 1, p.y] {
        for (dx, dz) in [(1, 0), (-1, 0), (0, 1), (0, -1)] {
            state.write_block(
                BlockPos {
                    x: p.x + dx,
                    y,
                    z: p.z + dz,
                },
                s.stone,
            );
        }
    }
    state.write_block(BlockPos { y: p.y - 2, ..p }, s.stone);
    state.write_block(BlockPos { y: p.y + 1, ..p }, s.stone);
    state.write_block(BlockPos { y: p.y - 1, ..p }, s.air);
    state.write_block(p, fluid);
}

fn nether_lane(state: &mut TickState) {
    // The five original cells can share 186,000 q with one dry cell at either end.
    // The probe transitions from level three to four on the first lava wave.
    let s = state.registry.states;
    for dx in -6..=2 {
        let p = BlockPos {
            x: PROBE.x + dx,
            ..PROBE
        };
        for dz in [-1, 1] {
            state.write_block(BlockPos { z: p.z + dz, ..p }, s.stone);
        }
        state.write_block(BlockPos { y: p.y - 1, ..p }, s.stone);
        state.write_block(BlockPos { y: p.y + 1, ..p }, s.air);
        let block = match dx {
            -6 | 2 => s.stone,
            -5 | 1 => s.air,
            _ => s.lava_levels[(dx + 4).min(3) as usize],
        };
        state.write_block(p, block);
    }
}

fn check(state: &TickState, p: BlockPos, expected: u32, step: u64) {
    assert_eq!(
        state.world.block_at(p.x, p.y, p.z),
        Some(expected),
        "{:?} {p:?} after simulation step {step}",
        state.dimension
    );
}

fn publishes_queue(entries: &[JournalEntry]) -> bool {
    entries.iter().any(|entry| match entry {
        JournalEntry::FluidTicks { .. } => true,
        JournalEntry::Dimension { entries, .. } => publishes_queue(entries),
        _ => false,
    })
}

fn hold(drill: &mut Drill, frames: usize) {
    for _ in 0..frames {
        let batch = drill.capture_tick(&[]);
        assert!(
            !publishes_queue(&batch.entries),
            "a hold must not rewrite the queue"
        );
        drill.append(&batch).unwrap();
    }
}

fn step(drill: &mut Drill, n: u64) {
    assert!(drill.state.tick_control.step(1));
    drill.run(&[]).unwrap();
    let state = &drill.state;
    assert_eq!(state.tick_control.game_ticks(state.tick), n);
    let s = state.registry.states;
    let nether = &state.other_dimensions[&Dimension::Nether];
    check(nether, PROBE, s.lava_levels[if n < 10 { 3 } else { 4 }], n);
    let mut total = 0_u32;
    for (i, before) in [0, 48_000, 42_000, 36_000, 30_000, 30_000, 0]
        .into_iter()
        .enumerate()
    {
        let p = BlockPos {
            x: PROBE.x - 5 + i as i32,
            ..PROBE
        };
        let q = hydro::free(nether, p, Fluid::Lava).unwrap();
        if n < 10 {
            assert_eq!(q, before, "{p:?} at step {n}");
        } else {
            assert!((26_571..=26_572).contains(&q), "{p:?} at step {n}: {q}");
        }
        total += u32::from(q);
    }
    assert_eq!(total, 186_000);
    let water = |p: BlockPos, due| {
        let receiver = BlockPos { y: p.y - 1, ..p };
        let (top, bottom) = if n < due { (42_000, 0) } else { (0, 42_000) };
        check(state, p, if n < due { s.water_levels[1] } else { s.air }, n);
        check(
            state,
            receiver,
            if n < due { s.air } else { s.water_levels[1] },
            n,
        );
        assert_eq!(hydro::free(state, p, Fluid::Water), Some(top));
        assert_eq!(hydro::free(state, receiver, Fluid::Water), Some(bottom));
    };
    if n != 3 {
        water(FIRST, 5);
    } else {
        assert!(!state.world.has_chunk(COLD.x, COLD.z));
    }
    if n >= 3 {
        water(SECOND, 7);
        let receiver = BlockPos {
            y: TAIL.y - 1,
            ..TAIL
        };
        let moved = if n < 12 { 0 } else { 12_000 };
        check(nether, TAIL, s.lava_levels[if n < 12 { 1 } else { 3 }], n);
        check(
            nether,
            receiver,
            if n < 12 { s.air } else { s.lava_levels[6] },
            n,
        );
        assert_eq!(hydro::free(nether, TAIL, Fluid::Lava), Some(42_000 - moved));
        assert_eq!(hydro::free(nether, receiver, Fluid::Lava), Some(moved));
    }
}

#[test]
fn fluid_deadlines_survive_cold_unload_child_wal_and_frozen_reopen() {
    let directory = tempfile::tempdir().unwrap();
    let mut drill = Drill::open(CoreConfig::new(directory.path().to_owned(), 42));
    drill.state.tick_control.set_frozen(true);
    let s = drill.state.registry.states;
    pin(&mut drill.state, "first", COLD);
    pin(&mut drill.state, "second", CHUNK);
    isolated(&mut drill.state, FIRST, s.water_levels[1]);
    let nether = drill
        .state
        .other_dimensions
        .get_mut(&Dimension::Nether)
        .unwrap();
    pin(nether, "lava", CHUNK);
    nether_lane(nether);
    drill.run(&[]).unwrap();
    hold(&mut drill, 13);
    step(&mut drill, 1);
    hold(&mut drill, 2);
    step(&mut drill, 2);

    isolated(&mut drill.state, SECOND, s.water_levels[1]);
    drill.state.tickets.remove("first");
    drill.run(&[]).unwrap();
    drill.checkpoint();
    let root = &drill.manifest;
    let ow = crate::native_checkpoint::tests::read_fluids(&drill.config, Dimension::Overworld);
    let nether = crate::native_checkpoint::tests::read_fluids(&drill.config, Dimension::Nether);
    for (world, queue, pos, delay) in [
        (&drill.state, &ow, FIRST, 3),
        (&drill.state, &ow, SECOND, 5),
        (
            &*drill.state.other_dimensions[&Dimension::Nether],
            &nether,
            PROBE,
            8,
        ),
    ] {
        let row = queue
            .due
            .iter()
            .find(|row| row.pos == [pos.x, pos.y, pos.z])
            .unwrap();
        assert_eq!(row.deadline, root.tick + delay, "manifest at {pos:?}");
        let chunk = world
            .world
            .chunk(ChunkPos {
                x: pos.x.div_euclid(16),
                z: pos.z.div_euclid(16),
            })
            .unwrap();
        assert!(
            chunk.scheduled_fluid_ticks().is_empty(),
            "second queue at {pos:?}"
        );
    }
    let want = drill.state.desired_chunks();
    assert!(drill.state.world.evict_outside(&want).contains(&COLD));
    hold(&mut drill, 3);

    // The root still uses the checkpoint. The child adds a new deadline
    // inside the held tail. Their elapsed held spans must differ on replay.
    let nether = drill
        .state
        .other_dimensions
        .get_mut(&Dimension::Nether)
        .unwrap();
    isolated(nether, TAIL, s.lava_levels[1]);
    let batch = drill.capture_tick(&[]);
    assert!(batch.entries.iter().any(|entry| matches!(entry,
        JournalEntry::Dimension { dimension: Dimension::Nether, entries } if publishes_queue(entries)
    )));
    drill.append(&batch).unwrap();
    step(&mut drill, 3);
    hold(&mut drill, 12);
    drill.writer.as_mut().unwrap().flush().unwrap();
    let mut drill = drill.crash();
    drill.state.tick_control.set_frozen(true);
    pin(&mut drill.state, "first", COLD);
    pin(
        drill
            .state
            .other_dimensions
            .get_mut(&Dimension::Nether)
            .unwrap(),
        "lava",
        CHUNK,
    );
    hold(&mut drill, 7);
    for n in 4..=12 {
        step(&mut drill, n);
        hold(&mut drill, 2);
    }
}

#[test]
fn fluid_deadlines_generated_nether_cold_overlay_preserves_paid_queue() {
    let directory = tempfile::tempdir().unwrap();
    let config = CoreConfig::new(directory.path().to_owned(), 42);
    let dim = Dimension::Nether;
    let mut drill = Drill::open(config.clone());
    let nether = drill.state.other_dimensions.get_mut(&dim).unwrap();
    pin(nether, "lava", CHUNK);
    assert!(
        nether
            .world
            .chunk(CHUNK)
            .unwrap()
            .scheduled_fluid_ticks()
            .is_empty()
    );
    let lava = nether.registry.states.lava_levels[1];
    isolated(nether, PROBE, lava);
    let batch = drill.capture_tick(&[]);
    while let Some(bases) = crate::dimensions::checkpoint::take_generated(&mut drill.state) {
        bases.fill_generated().unwrap();
    }
    drill.append(&batch).unwrap();
    drill
        .state
        .other_dimensions
        .get_mut(&dim)
        .unwrap()
        .tickets
        .remove("lava");
    drill.run(&[]).unwrap();
    drill.checkpoint();
    let old = crate::native_checkpoint::tests::read_fluids(&config, dim);
    let original = old
        .due
        .iter()
        .find(|row| row.pos == [PROBE.x, PROBE.y, PROBE.z])
        .expect("first deadline in the committed pages");
    assert!(old.covered.contains(&[CHUNK.x, CHUNK.z]) && original.deadline > drill.state.tick);
    let nether = drill.state.other_dimensions.get_mut(&dim).unwrap();
    assert!(
        nether
            .world
            .evict_outside(&nether.desired_chunks())
            .contains(&CHUNK)
    );
    drop(drill);

    let mut cold = Drill::open(config.clone());
    let nether = cold.state.other_dimensions.get_mut(&dim).unwrap();
    assert!(!nether.world.has_chunk(CHUNK.x, CHUNK.z));
    assert!(!nether.desired_chunks().contains_key(&CHUNK));
    assert_eq!(nether.fluid_ticks.image(), old);
    nether.write_block(TAIL, lava);
    cold.run(&[]).unwrap();
    let combined = cold.state.other_dimensions[&dim].fluid_ticks.image();
    assert_eq!(
        combined.due.iter().find(|row| row.pos == original.pos),
        Some(original)
    );
    assert!(
        combined
            .due
            .iter()
            .any(|row| row.pos == [TAIL.x, TAIL.y, TAIL.z] && row.sequence >= old.next_sequence)
    );
    drop(cold);
    let mut replay = Drill::open(config.clone());
    assert_eq!(
        replay.state.other_dimensions[&dim].fluid_ticks.image(),
        combined
    );
    replay.checkpoint();
    drop(replay);
    let mut restored = Drill::open(config);
    let nether = restored.state.other_dimensions.get_mut(&dim).unwrap();
    pin(nether, "return", CHUNK);
    assert_eq!(nether.world.block_at(TAIL.x, TAIL.y, TAIL.z), Some(lava));
    assert!(
        nether
            .world
            .chunk(CHUNK)
            .unwrap()
            .scheduled_fluid_ticks()
            .is_empty()
    );
    assert_eq!(nether.fluid_ticks.image(), combined);
}

#[test]
fn fluid_deadlines_old_native_rows_keep_overdue_order_and_separate_wal_cut() {
    let old = serde_json::json!({
        "covered": [[0, 0]], "next_sequence": 3,
        "due": [
            {"pos":[1,80,1],"fluid":"minecraft:water","deadline":1,"priority":2,"sequence":0},
            {"pos":[2,80,1],"fluid":"minecraft:water","deadline":2,"priority":-1,"sequence":1},
            {"pos":[3,80,1],"fluid":"minecraft:water","deadline":24,"priority":0,"sequence":2}
        ]
    });
    let mut replay = Replay {
        tick: 20,
        fluid_ticks: serde_json::from_value(old.clone()).unwrap(),
        ..Default::default()
    };
    let clock = GameClockImage::Held {
        game_ticks: 8,
        held_since: Some(9),
    };
    let mut game = ReplayGameClock::new(20, Some(clock)).unwrap();
    let entry: JournalEntry = serde_json::from_value(serde_json::json!({
        "FluidTicks": {"delta": {
            "tick": 23, "next_sequence": 3, "added": old["due"],
            "covered": old["covered"], "retired": [], "removed": []
        }}
    }))
    .unwrap();
    let tail = [
        (21, 22, Vec::new()),
        (
            23,
            23,
            vec![JournalEntry::Dimension {
                dimension: Dimension::Nether,
                entries: vec![entry],
            }],
        ),
        (24, 29, Vec::new()),
    ];
    game.observe_batches(&tail, false).unwrap();
    replay = crate::journal::apply_batch_images_with_clock(
        replay,
        &tail,
        &game,
        &crate::journal::TEST_BLOCKS,
        Dimension::Overworld,
    );
    advance_replay_clocks_with_clock(&mut replay, &game, 21, false);
    for (world, expected) in [
        (&replay, [10, 11, 33]),
        (&*replay.dimensions[&Dimension::Nether], [7, 8, 30]),
    ] {
        world.fluid_ticks.validate().unwrap();
        let rows = &world.fluid_ticks.due;
        assert_eq!(
            [rows[0].deadline, rows[1].deadline, rows[2].deadline],
            expected
        );
    }
}

#[test]
fn fluid_deadlines_unrepresentable_native_projection_refuses_recovery() {
    let mut replay = Replay {
        tick: 10,
        fluid_ticks: serde_json::from_value(serde_json::json!({
            "covered": [[0, 0]], "next_sequence": 1,
            "due": [{"pos":[1,80,1],"fluid":"minecraft:water","deadline":u64::MAX,"priority":0,"sequence":0}]
        })).unwrap(),
        ..Default::default()
    };
    let clock = GameClockImage::Held {
        game_ticks: 8,
        held_since: Some(9),
    };
    let game = ReplayGameClock::new(9, Some(clock)).unwrap();
    advance_replay_clocks_with_clock(&mut replay, &game, 2, false);
    let error = crate::journal::validate_replay(&replay)
        .unwrap_err()
        .to_string();
    assert!(
        error.contains("fluid_ticks: cell [1, 80, 1]") && error.contains("overflows"),
        "{error}"
    );
}

// The scheduler can have many overdue and future rows for the same cell. The
// on-disk backlog is intentionally larger than a single native global record.
fn frozen_backlog(dir: &std::path::Path, columns: i32) -> Drill {
    let mut drill = Drill::open(CoreConfig::new(dir.to_owned(), 42));
    drill.state.tick_control.set_frozen(true);
    let water = mc_data::Identifier::parse("minecraft:flowing_water").unwrap();
    for column in 0..columns {
        for i in 0..8192 {
            let p = BlockPos {
                x: (20 + column) * 16 + i % 16,
                y: 160 + i / 1024,
                z: i / 16 % 16,
            };
            assert!(
                drill
                    .state
                    .fluid_ticks
                    .schedule(p, &water, 20 + (i / 256 % 4) as u64, 1)
            );
        }
    }
    drill.run(&[]).unwrap();
    drill
}

#[test]
fn fluid_backlog_single_addition_keeps_wal_local_and_reopens() {
    let dir = tempfile::tempdir().unwrap();
    let mut drill = frozen_backlog(dir.path(), 1);
    hold(&mut drill, 2);
    let p = BlockPos {
        x: 320,
        y: 160,
        z: 0,
    };
    assert!(drill.state.fluid_ticks.schedule(
        p,
        &mc_data::Identifier::parse("minecraft:water").unwrap(),
        20,
        -1
    ));
    let batch = drill.capture_tick(&[]);
    drill.append(&batch).unwrap();
    let bytes = batch
        .entries
        .iter()
        .filter(|e| matches!(e, JournalEntry::FluidTicks { .. }))
        .map(|e| serde_json::to_vec(e).unwrap().len())
        .sum::<usize>();
    eprintln!("prior=8192 additions=1 fluid_wal_bytes={bytes}");
    assert!(
        (1..1024).contains(&bytes),
        "one deadline serialized {bytes} bytes"
    );
    hold(&mut drill, 3);
    let mut expected = drill.state.fluid_ticks.image();
    expected
        .shift_native(drill.state.tick_control.held_since_open())
        .unwrap();
    drill.writer.as_mut().unwrap().flush().unwrap();
    let resumed = drill.crash();
    let actual = resumed.state.fluid_ticks.image();
    assert_eq!(actual.due.len(), 8193);
    assert!(
        actual == expected,
        "a hold changed a due row, priority, coverage or sequence"
    );
}

#[test]
fn fluid_backlog_larger_than_one_record_checkpoints_then_replays() {
    let dir = tempfile::tempdir().unwrap();
    let mut drill = frozen_backlog(dir.path(), 32);
    let (job, _, _) = drill.capture_checkpoint();
    let image = job.fluid_ticks.image();
    let logical = serde_json::to_vec(&image).unwrap().len();
    assert!(logical > 16 * 1024 * 1024);
    eprintln!("captured={} logical_bytes={logical}", image.due.len());
    drop(image);
    write_checkpoint(
        &drill.config.world_dir,
        &job,
        &drill.state.plugins,
        drill.writer.as_mut().unwrap(),
        &mut drill.manifest,
    )
    .expect("the whole scheduler must fit across native records");
    drop(job);
    hold(&mut drill, 2);
    assert!(drill.state.fluid_ticks.schedule(
        FIRST,
        &mc_data::Identifier::parse("minecraft:water").unwrap(),
        3,
        -1
    ));
    drill.run(&[]).unwrap();
    hold(&mut drill, 2);
    let mut expected = drill.state.fluid_ticks.image();
    expected
        .shift_native(drill.state.tick_control.held_since_open())
        .unwrap();
    drill.writer.as_mut().unwrap().flush().unwrap();
    let resumed = drill.crash();
    let actual = resumed.state.fluid_ticks.image();
    assert_eq!(actual.due.len(), 262145);
    assert!(actual == expected, "checkpoint or tail lost a cold queue");
}

fn dense_native_roundtrip(count: usize) {
    let dir = tempfile::tempdir().unwrap();
    let mut drill = Drill::open(CoreConfig::new(dir.path().to_owned(), 24));
    let hot = ChunkPos { x: 3, z: -9 };
    drill.state.tick_control.set_frozen(true);
    pin(&mut drill.state, "dense-native", hot);
    assert!(drill.state.world.has_chunk(hot.x, hot.z));

    let fluids = [
        mc_data::Identifier::parse("minecraft:water").unwrap(),
        mc_data::Identifier::parse("minecraft:flowing_water").unwrap(),
    ];
    for i in 0..count {
        let cell = i % 1024;
        let pos = BlockPos {
            x: 48 + (cell % 16) as i32,
            y: 100 + (cell / 256) as i32,
            z: -144 + (cell / 16 % 16) as i32,
        };
        assert!(drill.state.fluid_ticks.schedule(
            pos,
            &fluids[cell % 2],
            20 + (i / 1024) as u64,
            (cell % 3) as i32 - 1,
        ));
    }
    drill.run(&[]).unwrap();
    assert_eq!(drill.state.fluid_ticks.pending_count(), count);
    drill.checkpoint();

    hold(&mut drill, 2);
    assert!(drill.state.fluid_ticks.schedule(
        BlockPos {
            x: 49,
            y: 152,
            z: -143
        },
        &fluids[0],
        5,
        -1,
    ));
    drill.run(&[]).unwrap();
    hold(&mut drill, 2);
    let mut expected = drill.state.fluid_ticks.image();
    assert_eq!(expected.due.len(), count + 1);
    expected
        .shift_native(drill.state.tick_control.held_since_open())
        .unwrap();
    drill.writer.as_mut().unwrap().flush().unwrap();
    let mut reopened = drill.crash();
    assert!(
        reopened.state.fluid_ticks.image() == expected,
        "checkpoint and WAL tail replay must preserve the exact scheduler image"
    );
    pin(&mut reopened.state, "dense-native", hot);
    assert!(
        reopened.state.world.has_chunk(hot.x, hot.z),
        "committed hot column failed admission: {:?}",
        reopened.state.world.load_error(hot)
    );
    assert!(
        reopened.state.fluid_ticks.image() == expected,
        "hot admission must not rehydrate covered fluid rows"
    );
    assert!(
        reopened
            .state
            .world
            .chunk(hot)
            .unwrap()
            .scheduled_fluid_ticks()
            .is_empty()
    );
    reopened
        .state
        .world
        .set_active_chunks([hot].into_iter().collect(), reopened.state.tick);
    let first = expected.due.first().unwrap();
    let delivered = reopened
        .state
        .fluid_ticks
        .drain(first.deadline, &reopened.state.world, 1, 0);
    assert_eq!(delivered, std::slice::from_ref(first));
    assert!(
        reopened
            .state
            .fluid_ticks
            .drain(first.deadline, &reopened.state.world, 1, 0)
            .is_empty()
    );
}

#[test]
fn dense_native_save_reopens_131097() {
    dense_native_roundtrip(131_097);
}

#[test]
fn dense_native_admission_reads_110000() {
    dense_native_roundtrip(110_000);
    dense_saved_column_roundtrip(110_000);
}

fn dense_saved_column_roundtrip(count: usize) {
    let dir = tempfile::tempdir().unwrap();
    let mut drill = Drill::open(CoreConfig::new(dir.path().to_owned(), 24));
    let hot = ChunkPos { x: 3, z: -9 };
    drill.state.tick_control.set_frozen(true);
    let fluids = [
        mc_data::Identifier::parse("minecraft:water").unwrap(),
        mc_data::Identifier::parse("minecraft:flowing_water").unwrap(),
    ];
    let stone_id = mc_world::BlockStateId(crate::crafter::tests::block(&drill.state, "stone", &[]));
    let mut saved = mc_world::Chunk::empty(
        hot,
        mc_world::BlockStateId(drill.state.registry.states.air),
        mc_data::Identifier::parse("minecraft:plains").unwrap(),
    );
    saved.status = "minecraft:full".into();
    saved.set_block(0, 90, 0, stone_id).unwrap();
    let mut local = Vec::with_capacity(count);
    for i in 0..count {
        let cell = i % 1024;
        let pos = BlockPos {
            x: 48 + (cell % 16) as i32,
            y: 100 + (cell / 256) as i32,
            z: -144 + (cell / 16 % 16) as i32,
        };
        local.push((
            pos,
            fluids[cell % 2].clone(),
            20 + (i / 1024) as u64,
            (cell % 3) as i32 - 1,
        ));
    }
    saved.load_scheduled_fluid_ticks(
        local
            .iter()
            .enumerate()
            .map(|(i, (pos, fluid, delay, priority))| {
                mc_world::ScheduledFluidTick::from_storage(
                    *pos,
                    fluid.clone(),
                    *delay,
                    *priority,
                    i as u64,
                )
            })
            .collect(),
    );
    {
        let registry = &drill.state.registry;
        crate::native_checkpoint::tests::fixture_store(&drill.config)
            .unwrap()
            .import_chunk(0, &saved, &registry.blocks, &registry.items)
            .unwrap();
    }
    let watcher = BlockPos {
        x: 17,
        y: 152,
        z: -143,
    };
    hold(&mut drill, 2);
    assert!(drill.state.fluid_ticks.schedule(watcher, &fluids[0], 5, -1));
    drill.run(&[]).unwrap();
    hold(&mut drill, 2);
    drill.checkpoint();
    hold(&mut drill, 2);
    assert!(drill.state.fluid_ticks.schedule(
        BlockPos {
            x: 33,
            y: 160,
            z: -143
        },
        &fluids[1],
        5,
        -1,
    ));
    drill.run(&[]).unwrap();
    hold(&mut drill, 2);
    drill.writer.as_mut().unwrap().flush().unwrap();
    let mut reopened = drill.crash();
    let before = reopened.state.fluid_ticks.image();
    assert_eq!(before.due.len(), 2, "checkpoint and WAL additions");
    let base = reopened.state.tick;
    pin(&mut reopened.state, "dense-native", hot);
    assert!(
        reopened.state.world.has_chunk(hot.x, hot.z),
        "saved dense column failed admission: {:?}",
        reopened.state.world.load_error(hot)
    );
    assert_eq!(
        reopened.state.world.block_at(48, 90, -144),
        Some(stone_id.0)
    );
    assert_eq!(
        reopened
            .state
            .world
            .chunk(hot)
            .unwrap()
            .scheduled_fluid_ticks()
            .len(),
        count
    );
    let after = reopened.state.fluid_ticks.image();
    assert_eq!(
        after.due.len(),
        count + 2,
        "missing or duplicated hydrated rows"
    );
    let mut got: Vec<_> = after
        .due
        .iter()
        .map(|row| {
            (
                row.pos,
                row.fluid.clone(),
                row.deadline,
                row.priority,
                row.sequence,
            )
        })
        .collect();
    got.sort_unstable();
    for row in &before.due {
        let row = (
            row.pos,
            row.fluid.clone(),
            row.deadline,
            row.priority,
            row.sequence,
        );
        assert!(got.contains(&row), "lost pre-admission row {row:?}");
        got.remove(got.binary_search(&row).unwrap());
    }
    let mut want: Vec<_> = local
        .iter()
        .map(|(pos, fluid, delay, priority)| {
            (
                [pos.x, pos.y, pos.z],
                fluid.clone(),
                base + *delay,
                *priority,
            )
        })
        .collect();
    want.sort_unstable();
    let mut got_local: Vec<_> = got
        .into_iter()
        .map(|(pos, fluid, deadline, priority, _)| (pos, fluid, deadline, priority))
        .collect();
    got_local.sort_unstable();
    assert_eq!(got_local, want);
    let mut sequences: Vec<_> = after.due.iter().map(|row| row.sequence).collect();
    sequences.sort_unstable();
    sequences.dedup();
    assert_eq!(sequences.len(), after.due.len(), "duplicate sequence");
}
