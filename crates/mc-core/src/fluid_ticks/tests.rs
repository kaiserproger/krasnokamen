use super::*;
use crate::boundary::TickOutput;
use crate::core::{journal_entries_for_tick, recover_dimension_state};
use crate::dimensions::Dimension;
use crate::fluids::hydro;
use crate::journal::JournalWriter;
use crate::native_checkpoint::tests::{fixture_store, read_manifest, write_capture_with_fluids};
use crate::registry::CoreRegistry;
use crate::tick::{TickState, run_tick};
use crate::world::ChunkWorld;
use mc_world::{BlockStateId, Chunk};

const HOT: ChunkPos = ChunkPos { x: 0, z: 0 };
const NEIGHBOUR: ChunkPos = ChunkPos { x: 1, z: 0 };
const COLD: ChunkPos = ChunkPos { x: -3, z: 0 };

fn world(chunks: &[ChunkPos]) -> ChunkWorld {
    let mut world = crate::horde_bench::flat_world(&CoreRegistry::load(None).unwrap());
    world.ensure_blocking(&chunks.iter().map(|&pos| (pos, 0)).collect());
    world.set_active_chunks([HOT].into_iter().collect(), 6);
    world
}

fn cell(chunk: ChunkPos, index: i32) -> BlockPos {
    BlockPos {
        x: chunk.x * 16 + index % 16,
        y: index / 256,
        z: (index / 16) % 16,
    }
}

#[test]
fn overdue_1025th_waits_ahead_of_fresh_work_but_not_behind_inactive_prefix() {
    let mut world = world(&[COLD, HOT, NEIGHBOUR]);
    world.set_block_only_chunks([NEIGHBOUR].into_iter().collect());
    let mut queue = FluidTicks::default();
    let water = Fluid::Water.tick_id(7);
    let lava = Fluid::Lava.tick_id(0);
    for i in 0..1025 {
        assert!(queue.schedule(cell(COLD, i), water, 1, -3));
    }
    let missing = BlockPos {
        y: 320,
        ..cell(HOT, 0)
    };
    assert!(queue.schedule(missing, lava, 1, -3));
    for i in 0..1022 {
        assert!(queue.schedule(cell(HOT, i), water, 2, 3));
    }
    for (chunk, index, when, priority) in [
        (HOT, 1022, 5, 2),
        (NEIGHBOUR, 0, 5, 2),
        (NEIGHBOUR, 1, 5, -2),
        (HOT, 1023, 6, -3),
        (HOT, 1024, 9, -3),
    ] {
        assert!(queue.schedule(cell(chunk, index), lava, when, priority));
    }
    let before = queue.image();
    let first = queue.drain(6, &world, 65_536, 0);
    assert_eq!(
        first.len(),
        1024,
        "only available overdue cells spend the allowance"
    );
    assert_eq!(first, before.due[1026..2050]);
    assert!(queue.queued_at(cell(NEIGHBOUR, 0)));
    assert!(!queue.queued_at(cell(HOT, 1022)));
    assert!(!queue.schedule(cell(NEIGHBOUR, 0), lava, 5, 2));
    assert_eq!(queue.drain(7, &world, 65_536, 0), before.due[2050..2052]);
    assert!(queue.drain(8, &world, 65_536, 0).is_empty());
    world.set_active_chunks([HOT, COLD].into_iter().collect(), 9);
    assert_eq!(queue.drain(9, &world, 65_536, 0), before.due[..1024]);
    assert_eq!(
        queue.drain(10, &world, 65_536, 0),
        [before.due[1024].clone(), before.due[2052].clone()]
    );
    let tail = queue.image();
    assert_eq!(tail.due, before.due[1025..1026]);
    assert_eq!(tail.next_sequence, before.next_sequence);
}

#[test]
fn a_column_run_yields_to_the_next_priority_and_tied_sequence() {
    let mut w = world(&[HOT, NEIGHBOUR]);
    w.set_active_chunks([HOT, NEIGHBOUR].into_iter().collect(), 9);
    let mut q = FluidTicks::default();
    let water = Fluid::Water.tick_id(0);
    for (i, (chunk, deadline, priority)) in [
        (HOT, 2, 0),
        (HOT, 2, 0),
        (NEIGHBOUR, 2, 0),
        (HOT, 2, 0),
        (NEIGHBOUR, 2, -1),
        (HOT, 1, 1),
        (NEIGHBOUR, 3, -2),
        (HOT, 2, 1),
    ]
    .into_iter()
    .enumerate()
    {
        assert!(q.schedule(cell(chunk, i as i32), water, deadline, priority));
    }
    let mut first = q.drain(2, &w, 4, 0);
    assert!(first.iter().map(|r| r.sequence).eq([5, 4, 0, 1]));
    q.defer(first.pop().unwrap());
    let second = q.drain(2, &w, 8, 0);
    assert!(second.iter().map(|r| r.sequence).eq([1, 2, 3, 7]));
    let last = q.drain(3, &w, 8, 0);
    assert!(last.iter().map(|r| r.sequence).eq([6]));
}

#[test]
fn holes_and_returns_resume_in_order_across_sequence_pages_and_columns() {
    let mut w = world(&[HOT, NEIGHBOUR]);
    w.set_active_chunks([HOT, NEIGHBOUR].into_iter().collect(), 9);
    let mut q = FluidTicks::default();
    let mut hidden = Vec::new();
    for i in 0..140 {
        let other = matches!(i, 11 | 62 | 63 | 66 | 127 | 132);
        let mut p = cell(if other { NEIGHBOUR } else { HOT }, i);
        if matches!(i, 0 | 64 | 128) {
            p.y = 320;
            hidden.push(p);
        }
        assert!(q.schedule(p, Fluid::Water.tick_id(0), 8, if i == 139 { -1 } else { 0 }));
    }
    let mut image = q.image();
    image.due.reverse();
    let mut restored = FluidTicks::from_image(image, None);
    let first = restored.drain(9, &w, 67, 0);
    assert!(
        first
            .iter()
            .map(|row| row.sequence)
            .eq([139].into_iter().chain(1..64).chain(65..68))
    );
    for row in first
        .into_iter()
        .rev()
        .filter(|r| matches!(r.sequence, 2 | 62 | 65))
    {
        restored.defer(row);
    }
    let revision = w.active_revision();
    for p in hidden {
        w.set_block(p.x, p.y, p.z, w.block_at(0, 0, 0).unwrap());
    }
    assert_eq!(revision, w.active_revision());
    let remainder = restored.drain(9, &w, 140, 0);
    assert!(
        remainder
            .iter()
            .map(|row| row.sequence)
            .eq([0, 2, 62, 64, 65].into_iter().chain(68..139))
    );
    assert_eq!(restored.pending_count(), 0);
}

#[test]
fn skipped_head_returns_before_the_next_readable_row_without_readmission() {
    let mut w = world(&[HOT]);
    let mut q = FluidTicks::default();
    let hidden = BlockPos {
        y: 320,
        ..cell(HOT, 0)
    };
    let water = Fluid::Water.tick_id(0);
    for (pos, deadline) in [(hidden, 1), (cell(HOT, 2), 2), (cell(HOT, 3), 3)] {
        assert!(q.schedule(pos, water, deadline, 0));
    }
    let original = q.image();
    let revision = w.active_revision();
    assert!(w.block_at(hidden.x, hidden.y, hidden.z).is_none());
    assert_eq!(q.drain(3, &w, 1, 0), original.due[1..2]);

    // A pending overlay can change readability without a residency change.
    w.set_block(hidden.x, hidden.y, hidden.z, w.block_at(0, 0, 0).unwrap());
    assert_eq!(w.active_revision(), revision);
    assert_eq!(q.drain(3, &w, 1, 0), original.due[..1]);
    assert_eq!(q.drain(3, &w, 1, 0), original.due[2..]);
    assert_eq!(q.pending_count(), 0);
}

#[test]
fn exactly_1024_overdue_can_share_the_vanilla_ceiling_with_current_ticks() {
    let world = world(&[HOT]);
    let mut queue = FluidTicks::default();
    for i in 0..65_537 {
        let deadline = if i < 1024 { 5 } else { 6 };
        assert!(queue.schedule(cell(HOT, i), Fluid::Water.tick_id(0), deadline, 0));
    }
    let first = queue.drain(6, &world, 65_536, 0);
    assert_eq!(first.len(), 65_536);
    assert!(
        first
            .iter()
            .enumerate()
            .all(|(i, row)| row.sequence == i as u64)
    );
    let tail = queue.drain(7, &world, 65_536, 0);
    assert_eq!(tail.len(), 1);
    assert_eq!((tail[0].sequence, tail[0].deadline), (65_536, 6));
    assert!(queue.drain(8, &world, 65_536, 0).is_empty());
}

// Separated on every face, with an air receiver inside a stone cup below.
fn isolated(chunk: ChunkPos, i: i32) -> BlockPos {
    BlockPos {
        x: chunk.x * 16 + 2 + 2 * (i % 6),
        y: 100 + 3 * (i / 36),
        z: 2 + 2 * ((i / 6) % 6),
    }
}

fn below(pos: BlockPos) -> BlockPos {
    BlockPos {
        y: pos.y - 1,
        ..pos
    }
}

fn load(state: &mut TickState, chunk: ChunkPos) {
    let admitted = state
        .world
        .ensure_blocking(&[(chunk, 0)].into_iter().collect());
    crate::fluids::hydrate(state, &admitted, &[]);
}

fn activate(state: &mut TickState, chunk: ChunkPos) {
    state
        .tickets
        .insert(format!("test:{}", chunk.x), (chunk, 0));
    load(state, chunk);
}

fn assert_stock(state: &TickState, chunk: ChunkPos, count: i32, fallen: i32) {
    let s = state.registry.states;
    for i in 0..count {
        let upper = isolated(chunk, i);
        let lower = below(upper);
        let wet = (6000, s.water_levels[7]);
        let dry = (0, s.air);
        let expected = if i < fallen { [dry, wet] } else { [wet, dry] };
        for (pos, (q, block)) in [upper, lower].into_iter().zip(expected) {
            assert_eq!(hydro::free(state, pos, Fluid::Water), Some(q), "{pos:?}");
            assert_eq!(
                state.world.block_at(pos.x, pos.y, pos.z),
                Some(block),
                "{pos:?}"
            );
        }
    }
}

fn assert_falls(
    state: &TickState,
    out: &TickOutput,
    chunk: ChunkPos,
    indices: std::ops::Range<i32>,
    first_sequence: u64,
) {
    let s = state.registry.states;
    let count = indices.len();
    let changes = &out.changes.blocks;
    assert_eq!(
        changes.len(),
        2 * count,
        "tick {} {chunk:?} {indices:?}: expect one debit and credit per due cell; changes: {:?}",
        out.tick,
        &changes[..changes.len().min(40)],
    );
    let after = state.fluid_ticks.image();
    assert_eq!(after.next_sequence, first_sequence + count as u64);
    let new_rows = &after.due[after.due.len() - count..];
    for ((i, pair), (sequence, row)) in indices
        .zip(changes.as_chunks::<2>().0)
        .zip((first_sequence..after.next_sequence).zip(new_rows))
    {
        let upper = isolated(chunk, i);
        let lower = below(upper);
        assert_eq!(
            [
                (pair[0].position, pair[0].state),
                (pair[1].position, pair[1].state),
            ],
            [(upper, s.air), (lower, s.water_levels[7])],
        );
        assert_eq!(row.pos, [lower.x, lower.y, lower.z]);
        assert_eq!(row.fluid, *Fluid::Water.tick_id(7));
        assert_eq!(row.priority, 0);
        assert_eq!(row.deadline, out.tick + 5);
        assert_eq!(row.sequence, sequence);
    }
}

#[test]
fn native_and_imported_level_seven_backlog_survives_checkpoint_then_wal_reopen() {
    const COLD_COUNT: i32 = 2050;
    const HOT_COUNT: i32 = 1025;
    const SLICE: usize = 1024;
    let dir = tempfile::tempdir().unwrap();
    let config = crate::CoreConfig::new(dir.path().to_owned(), 42);
    let registry = CoreRegistry::load(None).unwrap();
    let air = registry.states.air;
    let shallow = registry.states.water_levels[7];
    let stone = registry.states.stone;
    let water = Fluid::Water.tick_id(7);
    let store = fixture_store(&config).unwrap();
    for (column, count) in [(HOT, HOT_COUNT), (COLD, COLD_COUNT)] {
        let mut chunk = Chunk::empty(
            column,
            BlockStateId(air),
            Identifier::parse("minecraft:plains").unwrap(),
        );
        chunk.status = "minecraft:full".into();
        // Atmospheric service is tested separately. An opaque roof keeps
        // evaporation from changing a 6000-q layer into a film during replay.
        for i in 0..36 {
            let pos = isolated(column, i);
            chunk.set_block(
                pos.x.rem_euclid(16) as u8,
                280,
                pos.z as u8,
                BlockStateId(stone),
            );
        }
        let mut imported = Vec::new();
        for i in 0..count {
            let pos = isolated(column, i);
            chunk.set_block(
                pos.x.rem_euclid(16) as u8,
                pos.y,
                pos.z as u8,
                BlockStateId(shallow),
            );
            for (dx, dy, dz) in [(0, -2, 0), (1, -1, 0), (-1, -1, 0), (0, -1, 1), (0, -1, -1)] {
                chunk.set_block(
                    (pos.x + dx).rem_euclid(16) as u8,
                    pos.y + dy,
                    (pos.z + dz) as u8,
                    BlockStateId(stone),
                );
            }
            if column == COLD {
                imported.push(ScheduledFluidTick::from_storage(
                    pos,
                    water.clone(),
                    0,
                    -3,
                    i as u64,
                ));
            }
        }
        chunk.load_scheduled_fluid_ticks(imported);
        store
            .import_chunk(0, &chunk, &registry.blocks, &registry.items)
            .unwrap();
    }
    drop(store);
    let open = || recover_dimension_state(&config, Dimension::Overworld).unwrap();
    let mut state = open();
    load(&mut state, COLD);
    load(&mut state, HOT);
    for i in 0..HOT_COUNT {
        assert!(state.fluid_ticks.schedule(isolated(HOT, i), water, 0, 1));
    }
    let initial = state.fluid_ticks.image();
    let (cold, hot) = initial.due.split_at(COLD_COUNT as usize);
    assert_eq!(hot.len(), HOT_COUNT as usize);
    assert_eq!(initial.next_sequence, (COLD_COUNT + HOT_COUNT) as u64);
    for (column, priority, rows) in [(COLD, -3, cold), (HOT, 1, hot)] {
        for (i, row) in rows.iter().enumerate() {
            let p = isolated(column, i as i32);
            assert_eq!(row.pos, [p.x, p.y, p.z]);
            assert_eq!(row.fluid, *water);
            assert_eq!((row.deadline, row.priority), (0, priority));
            let prefix = if column == COLD { 0 } else { COLD_COUNT as u64 };
            assert_eq!(row.sequence, prefix + i as u64);
        }
    }
    assert!(run_tick(&mut state, &[]).0.changes.blocks.is_empty());
    assert_eq!(state.fluid_ticks.image(), initial, "no active tickets yet");
    // Clean, unticketed columns can be evicted by the tick. Readmit for
    // inspection only; this does not make either column simulation-active.
    load(&mut state, COLD);
    load(&mut state, HOT);
    assert_stock(&state, COLD, COLD_COUNT, 0);
    assert_stock(&state, HOT, HOT_COUNT, 0);

    activate(&mut state, HOT);
    let (out, _, _) = run_tick(&mut state, &[]);
    assert_falls(&state, &out, HOT, 0..SLICE as i32, initial.next_sequence);
    assert_stock(&state, HOT, HOT_COUNT, SLICE as i32);
    assert!(!state.world.is_block_active(COLD.x, COLD.z));
    let frozen = state.fluid_ticks.capture();
    let remaining = frozen.image();
    assert_eq!(&remaining.due[..cold.len()], cold);
    assert_eq!(remaining.due[cold.len()], hot[SLICE]);
    assert_eq!(remaining.due.len(), cold.len() + 1 + SLICE);
    let mut capture = state.world.capture_dirty(&Default::default());
    state
        .world
        .capture_scheduled_fluid_ticks(&mut capture, &state.fluid_ticks);
    let mut manifest = read_manifest(&config).unwrap();
    manifest.tick = state.tick;
    write_capture_with_fluids(
        &config,
        &manifest,
        &[(Dimension::Overworld, &remaining)],
        Some(&capture),
    )
    .unwrap();
    drop(capture);
    state.fluid_ticks.acknowledge_flushed(&frozen);
    drop(state);

    let mut state = open();
    load(&mut state, COLD);
    activate(&mut state, HOT);
    assert_eq!(state.fluid_ticks.image(), remaining);
    assert_stock(&state, HOT, HOT_COUNT, SLICE as i32);
    assert_stock(&state, COLD, COLD_COUNT, 0);
    for pos in [HOT, COLD] {
        assert!(
            state
                .world
                .chunk(pos)
                .unwrap()
                .scheduled_fluid_ticks()
                .is_empty()
        );
    }
    assert_eq!(
        crate::native_checkpoint::tests::read_fluids(&config, Dimension::Overworld),
        remaining
    );
    let (out, _, _) = run_tick(&mut state, &[]);
    assert_falls(
        &state,
        &out,
        HOT,
        SLICE as i32..HOT_COUNT,
        remaining.next_sequence,
    );
    let entries = journal_entries_for_tick(&mut state, &out).unwrap();
    let mut writer =
        JournalWriter::open_recovered_test(dir.path(), 1, manifest.tick, manifest.tick).unwrap();
    writer.append(out.tick, out.tick, &entries).unwrap();
    writer.flush().unwrap();
    let tail = state.fluid_ticks.image();
    assert_eq!(&tail.due[..cold.len()], cold);
    assert_eq!(
        &tail.due[cold.len()..cold.len() + SLICE],
        &remaining.due[cold.len() + 1..],
    );
    assert_eq!(tail.due.len(), cold.len() + hot.len());
    drop(writer);
    drop(state);

    let mut state = open();
    load(&mut state, COLD);
    activate(&mut state, HOT);
    assert_eq!(state.fluid_ticks.image(), tail);
    assert_stock(&state, HOT, HOT_COUNT, HOT_COUNT);
    assert_stock(&state, COLD, COLD_COUNT, 0);
    assert!(run_tick(&mut state, &[]).0.changes.blocks.is_empty());
    assert_eq!(state.fluid_ticks.image(), tail);
    load(&mut state, COLD);
    assert_stock(&state, COLD, COLD_COUNT, 0);

    activate(&mut state, COLD);
    let mut next_sequence = tail.next_sequence;
    for range in [0..1024, 1024..2048, 2048..COLD_COUNT] {
        let fallen = range.end;
        let (out, _, _) = run_tick(&mut state, &[]);
        assert_falls(&state, &out, COLD, range, next_sequence);
        assert_stock(&state, COLD, COLD_COUNT, fallen);
        assert_stock(&state, HOT, HOT_COUNT, HOT_COUNT);
        let after = state.fluid_ticks.image();
        let overdue = after.due.partition_point(|row| row.deadline == 0);
        assert_eq!(&after.due[..overdue], &cold[fallen as usize..]);
        next_sequence = after.next_sequence;
    }
    assert!(run_tick(&mut state, &[]).0.changes.blocks.is_empty());
    assert_stock(&state, COLD, COLD_COUNT, COLD_COUNT);
    assert_stock(&state, HOT, HOT_COUNT, HOT_COUNT);
}

#[test]
fn cold_coordinates_and_signed_priorities_do_not_alias_after_reopen() {
    let mut q = FluidTicks::default();
    let water = Fluid::Water.tick_id(0);
    let at = BlockPos {
        x: -1,
        y: -64,
        z: -1,
    };
    let cells = [
        at,
        BlockPos { x: i32::MAX, ..at },
        BlockPos { z: i32::MAX, ..at },
        BlockPos { y: 4032, ..at },
        BlockPos {
            x: -1 - (1 << 26),
            ..at
        },
        BlockPos {
            z: -1 - (1 << 26),
            ..at
        },
    ];
    for pos in cells {
        for priority in [i32::MIN, 0, i32::MAX, -1] {
            assert!(q.schedule(pos, water, u64::MAX - 1, priority));
        }
    }
    let image = q.image();
    image.validate().unwrap();
    let mut reopened = FluidTicks::from_image(image, None);
    for pos in cells {
        assert!(!reopened.schedule(pos, water, u64::MAX - 1, -1));
        assert!(reopened.schedule(pos, water, u64::MAX - 65, -1));
    }
    let saved = reopened.image();
    assert!(
        saved
            .due
            .iter()
            .take(cells.len())
            .map(|r| r.pos)
            .eq(cells.map(|p| [p.x, p.y, p.z]))
    );
    for (group, priority) in
        saved.due[cells.len()..]
            .chunks_exact(cells.len())
            .zip([i32::MIN, -1, 0, i32::MAX])
    {
        assert!(
            group
                .iter()
                .all(|r| r.priority == priority && r.deadline == u64::MAX - 1)
        );
        assert!(
            group
                .iter()
                .map(|r| r.pos)
                .eq(cells.map(|p| [p.x, p.y, p.z]))
        );
    }
    assert_eq!(saved.due.len(), cells.len() * 5);
}

#[test]
fn a_later_deadline_on_the_same_cell_survives_reopen_and_return() {
    let w = world(&[HOT]);
    let p = cell(HOT, 7);
    let water = Fluid::Water.tick_id(0);
    let mut q = FluidTicks::default();
    for (time, priority) in [(17, 0), (1, 0), (17, -1), (2, 0)] {
        assert!(q.schedule(p, water, time, priority));
        assert!(!q.schedule(p, water, time, priority));
    }
    let mut loaded = FluidTicks::from_image(q.image(), None);
    let mut due = loaded.drain(16, &w, 4, 0);
    assert!(due.iter().map(|r| r.deadline).eq([1, 2]));
    loaded.defer(due.pop().unwrap());
    assert!(!loaded.schedule(p, water, 17, 0));
    assert!(!loaded.schedule(p, water, 2, 0));
    assert!(loaded.schedule(p, water, 33, 0));
    let reopened = loaded.image();
    let mut q = FluidTicks::from_image(reopened, None);
    let due = q.drain(17, &w, 8, 0);
    assert!(
        due.iter()
            .map(|v| (v.sequence, v.deadline, v.priority))
            .eq([(3, 2, 0), (2, 17, -1), (0, 17, 0)])
    );
    assert!(q.queued_at(p));
    assert!(q.drain(33, &w, 8, 0).iter().map(|r| r.sequence).eq([4]));
    assert!(!q.queued_at(p));
}

#[test]
fn invisible_film_and_named_flow_share_one_deadline_but_not_the_source_tick() {
    let registry = std::sync::Arc::new(CoreRegistry::load(None).unwrap());
    let mut state = TickState::new(registry, world(&[HOT]), 0, 512);
    activate(&mut state, HOT);
    let pos = isolated(HOT, 0);
    let lower = below(pos);
    state
        .world
        .set_block(pos.x, pos.y + 1, pos.z, state.registry.states.stone);
    let mut writes = Vec::new();
    hydro::write(&mut state, pos, Fluid::Water, 5_999, &mut writes);
    assert!(writes.is_empty());
    let flow = Identifier::parse("minecraft:flowing_water").unwrap();
    let source = Identifier::parse("minecraft:water").unwrap();
    let foreign = Identifier::parse("example:flowing_water").unwrap();
    let deadline = state.tick + 5;
    assert!(!state.fluid_ticks.schedule(pos, &flow, deadline, 0));
    // The empty receiver needs this exact slot when the film falls.
    let next_deadline = deadline + 5;
    assert!(
        !state
            .fluid_ticks
            .schedule(lower, &foreign, next_deadline, 0)
    );
    assert!(state.fluid_ticks.schedule(pos, &source, deadline, 0));
    let before = state.fluid_ticks.image();
    assert_eq!(before.next_sequence, 2);
    assert!(before.due.iter().map(|r| &r.fluid).eq([&flow, &source]));
    for _ in 0..4 {
        run_tick(&mut state, &[]);
    }
    assert_eq!(hydro::free(&state, pos, Fluid::Water), Some(5_999));
    assert_eq!(hydro::free(&state, lower, Fluid::Water), Some(0));
    run_tick(&mut state, &[]);
    assert_eq!(hydro::free(&state, pos, Fluid::Water), Some(0));
    assert_eq!(hydro::free(&state, lower, Fluid::Water), Some(5_999));
    let after = state.fluid_ticks.image();
    let [next] = &after.due[..] else {
        panic!("expected one new deadline for the fallen film: {after:?}");
    };
    assert_eq!(next.pos, [lower.x, lower.y, lower.z]);
    assert_eq!(next.fluid, flow);
    assert_eq!(
        (next.deadline, next.priority, next.sequence),
        (next_deadline, 0, before.next_sequence)
    );
    assert_eq!(after.next_sequence, before.next_sequence + 1);
}

#[test]
fn one_cell_keeps_each_deadline_across_return_replacement_and_reopen() {
    let w = world(&[HOT]);
    let mut q = FluidTicks::default();
    let p = cell(HOT, 7);
    let water = Fluid::Water.tick_id(0);
    let times = [0, 63, 64, 126, 127, 128, u64::MAX];
    for t in times {
        assert!(q.schedule(p, water, t, 0));
    }
    assert!(q.schedule(p, water, 63, -1));
    assert!(q.schedule(p, Fluid::Water.tick_id(7), 63, 0));
    assert!(q.schedule(p, Fluid::Lava.tick_id(0), 63, 0));
    let old = q.drain(63, &w, 1, 0).pop().unwrap();
    assert_eq!(old.deadline, 0);
    assert_eq!(q.pending_count(), 9);
    q.defer(old);
    for t in times {
        assert!(!q.schedule(p, water, t, 0));
    }
    assert_eq!(q.pending_count(), 10);
    let first = q.drain(64, &w, 10, 0);
    assert!(first.iter().map(|r| r.sequence).eq([0, 7, 1, 8, 9, 2]));
    assert_eq!(q.pending_count(), 4);
    assert!(q.schedule(p, water, 63, 0));
    assert!(!q.schedule(p, water, 127, 0));
    let image = q.image();
    image.validate().unwrap();
    let mut reopened = FluidTicks::from_image(image, None);
    assert_eq!(reopened.pending_count(), 5);
    assert!(!reopened.schedule(p, water, u64::MAX, 0));
    let tail = reopened.drain(u64::MAX, &w, 10, 0);
    assert!(tail.iter().map(|r| (r.deadline, r.sequence)).eq([
        (63, 10),
        (126, 3),
        (127, 4),
        (128, 5),
        (u64::MAX, 6),
    ]));
    assert_eq!(reopened.pending_count(), 0);
    assert!(reopened.schedule(p, water, 127, 0));
    assert_eq!(reopened.drain(127, &w, 1, 0)[0].sequence, 11);
}

#[test]
fn coincident_fluid_kinds_survive_ack_and_a_partial_return() {
    use crate::journal::{Replay, replay_batches, validate_replay};
    let w = world(&[HOT]);
    let at = cell(HOT, 1);
    let mut q = FluidTicks::default();
    let names = [
        "minecraft:water",
        "minecraft:flowing_water",
        "minecraft:lava",
        "minecraft:flowing_lava",
    ];
    for name in names {
        let id = Identifier::parse(name).unwrap();
        assert!(q.schedule(at, &id, 5, -1));
        assert!(!q.schedule(at, &id, 5, -1));
    }
    let mut entries = Vec::new();
    q.journal(&mut entries, 1, 0).unwrap();
    let frozen = q.capture();
    let snapshot = frozen.image();
    assert!(snapshot.due.iter().map(|t| t.fluid.as_str()).eq(names));
    // Same positions, orders and lengths, but the wrong two identifiers.
    let mut stale = snapshot.clone();
    let (first, rest) = stale.due.split_at_mut(1);
    std::mem::swap(&mut first[0].fluid, &mut rest[0].fluid);
    q.acknowledge_flushed(&FluidTicks::index(stale).capture());
    assert!(q.pending_clears().eq([HOT]));
    q.acknowledge_flushed(&frozen);
    assert!(q.pending_clears().next().is_none());
    let mut due = q.drain(5, &w, 4, 0);
    assert_eq!(due, snapshot.due);
    q.defer(due.pop().unwrap());
    q.journal(&mut entries, 5, 0).unwrap();
    let replay = replay_batches(Replay::default(), &[(1, 5, entries)]);
    validate_replay(&replay).unwrap();
    assert_eq!(replay.fluid_ticks.due, snapshot.due[3..]);
    let mut restored = FluidTicks::from_image(replay.fluid_ticks, None);
    assert_eq!(restored.drain(6, &w, 4, 0), snapshot.due[3..]);
}

#[test]
fn defer_preserves_published_order_and_same_tick_consumption_only_advances_sequence() {
    use crate::journal::{JournalEntry, Replay, replay_batches, validate_replay};
    let world = world(&[HOT]);
    let water = Fluid::Water.tick_id(7);
    let mut queue = FluidTicks::default();
    let mut entries = Vec::new();
    assert!(queue.schedule(cell(HOT, 0), water, 2, 1));
    queue.journal(&mut entries, 1, 0).unwrap();
    let base = queue.image();
    let old = queue.drain(2, &world, 1, 0).pop().unwrap();
    queue.defer(old);
    queue.journal(&mut entries, 2, 0).unwrap();
    assert_eq!(
        entries.len(),
        1,
        "defer must not reset the published anchor"
    );
    assert_eq!(queue.image(), base);
    assert!(queue.schedule(cell(HOT, 1), water, 1, -2));
    assert_eq!(queue.drain(3, &world, 1, 0)[0].sequence, 1);
    queue.journal(&mut entries, 3, 0).unwrap();
    let Some(JournalEntry::FluidTicks { delta }) = entries.last() else {
        panic!("no sequence fence")
    };
    assert_eq!(delta.next_sequence, 2);
    assert!(
        delta.added.is_empty()
            && delta.removed.is_empty()
            && delta.covered.is_empty()
            && delta.retired.is_empty()
    );
    assert!(queue.schedule(cell(HOT, 2), water, 4, -1));
    let mut both = queue.drain(4, &world, 2, 0);
    assert_eq!(both.remove(0), base.due[0]);
    queue.defer(both.pop().unwrap());
    queue.journal(&mut entries, 4, 0).unwrap();
    let replay = replay_batches(Replay::default(), &[(1, 4, entries)]);
    validate_replay(&replay).unwrap();
    assert_eq!(replay.fluid_ticks, queue.image());
    let mut restored = FluidTicks::from_image(replay.fluid_ticks, None);
    let next = restored.drain(5, &world, 2, 0);
    assert_eq!(next.len(), 1);
    assert_eq!(
        (next[0].deadline, next[0].priority, next[0].sequence),
        (4, -1, 2)
    );
    assert!(restored.schedule(cell(HOT, 0), water, 6, 0));
    assert_eq!(restored.drain(6, &world, 1, 0)[0].sequence, 3);
}

#[test]
fn unpublished_fluid_rows_keep_sequence_holes_across_rejection_and_replay() {
    use crate::journal::{JournalEntry, Replay, replay_batches, validate_replay};
    let w = world(&[HOT]);
    let mut q = FluidTicks::default();
    let mut entries = Vec::new();
    // A nonzero publication fence; the new rows are not indexed from zero.
    assert!(q.schedule(cell(COLD, 0), Fluid::Water.tick_id(0), 5, 0));
    q.journal(&mut entries, 1, 0).unwrap();
    let at = cell(HOT, 7);
    let water = Fluid::Water.tick_id(7);
    assert!(q.schedule(at, water, 2, -1));
    assert!(q.schedule(at, Fluid::Water.tick_id(0), 2, 0));
    let mut batch = q.drain(2, &w, 2, 0);
    q.defer(batch.pop().unwrap());
    // Same cell, family and deadline as the consumed row, but a new identity.
    assert!(q.schedule(at, water, 2, -1));
    assert!(q.schedule(cell(COLD, 1), Fluid::Lava.tick_id(0), u64::MAX - 1, 1));
    let expected = q.image();
    let error = q.journal(&mut entries, 2, 2).unwrap_err();
    assert!(error.to_string().contains("overflows"));
    assert_eq!(entries.len(), 1);
    q.journal(&mut entries, 2, 0).unwrap();
    let [_, JournalEntry::FluidTicks { delta }] = entries.as_slice() else {
        panic!("missing additions")
    };
    assert!(delta.added.iter().map(|r| r.sequence).eq([2, 3, 4]));
    assert!(delta.removed.is_empty());
    let replay = replay_batches(Replay::default(), &[(1, 2, entries)]);
    validate_replay(&replay).unwrap();
    assert_eq!(replay.fluid_ticks, expected);
    let mut reopened = FluidTicks::from_image(replay.fluid_ticks, None);
    let ready = reopened.drain(3, &w, 2, 0);
    assert!(ready.iter().map(|r| r.sequence).eq([3, 2]));
}

#[test]
fn a_single_consumed_row_does_not_charge_a_batch_to_the_journal() {
    use crate::journal::JournalEntry;
    use crate::journal_budget::entries_bytes;
    let world = world(&[HOT]);
    let mut q = FluidTicks::default();
    for i in 0..64 {
        assert!(q.schedule(cell(HOT, i), Fluid::Water.tick_id(0), 1, 0));
    }
    q.start_from_checkpoint();
    for count in 1..=3 {
        for row in q.drain(2, &world, 64, 0).into_iter().skip(count) {
            q.defer(row);
        }
        let mut entries = Vec::new();
        q.journal(&mut entries, 1 + count as u64, 0).unwrap();
        // The WAL reserves heap capacity, not serialized length. No part of
        // the returned suffix should be charged to this publication.
        let reserved = entries_bytes(&entries);
        let [JournalEntry::FluidTicks { delta }] = entries.as_mut_slice() else {
            panic!("expected removal delta")
        };
        assert_eq!(delta.removed.len(), count);
        delta.removed.shrink_to_fit();
        assert_eq!(reserved, entries_bytes(&entries));
    }
}

#[test]
fn partial_returns_publish_only_consumed_rows_in_sequence_order() {
    use crate::journal::{JournalEntry, Replay, replay_batches, validate_replay};
    let w = world(&[HOT]);
    let mut q = FluidTicks::default();
    let water = Fluid::Water.tick_id(0);
    for (i, deadline) in [7, 3, 2, 6, 1, 5, 4].into_iter().enumerate() {
        assert!(q.schedule(cell(HOT, i as i32), water, deadline, 0));
    }
    let mut entries = Vec::new();
    q.journal(&mut entries, 1, 0).unwrap();
    // Separate drains share one publication. The second one mixes fresh
    // and published rows, with a consumed row between two returned ones.
    let first = q.drain(8, &w, 2, 0);
    assert_eq!([first[0].sequence, first[1].sequence], [4, 2]);
    assert!(q.schedule(cell(HOT, 7), water, 4, 1));
    for tick in q.drain(8, &w, 6, 0) {
        if matches!(tick.sequence, 6 | 7 | 3 | 0) {
            q.defer(tick);
        }
    }
    q.journal(&mut entries, 8, 0).unwrap();
    let Some(JournalEntry::FluidTicks { delta }) = entries.last() else {
        panic!("missing ordered removals")
    };
    assert_eq!(delta.removed, [1, 2, 4, 5]);
    let replay = replay_batches(Replay::default(), &[(1, 8, entries)]);
    validate_replay(&replay).unwrap();
    assert_eq!(replay.fluid_ticks, q.image());
    let mut restored = FluidTicks::from_image(replay.fluid_ticks, None);
    let next = restored.drain(9, &w, 6, 0);
    assert!(next.iter().map(|t| t.sequence).eq([6, 7, 3, 0]));
}

#[test]
fn returning_coverage_before_publication_cancels_retirement_but_not_new_work() {
    use crate::journal::{JournalEntry, Replay, replay_batches, validate_replay};
    let base = FluidTicksImage {
        covered: vec![[0, 0]],
        ..Default::default()
    };
    let mut queue = FluidTicks::from_image(base.clone(), Some(&base));
    queue.evict_flushed(|_, _| true);
    assert!(queue.image().covered.is_empty());
    assert!(queue.schedule(cell(HOT, 1), Fluid::Water.tick_id(0), 4, 0));
    queue.acknowledge_flushed(&FluidTicks::index(base.clone()).capture());
    let mut entries = Vec::new();
    queue.journal(&mut entries, 1, 0).unwrap();
    assert!(
        matches!(&entries[..], [JournalEntry::FluidTicks { delta }] if delta.covered.is_empty() && delta.retired.is_empty() && delta.added.len()==1)
    );
    let replay = replay_batches(
        Replay {
            fluid_ticks: base,
            ..Default::default()
        },
        &[(1, 1, entries)],
    );
    validate_replay(&replay).unwrap();
    assert_eq!(replay.fluid_ticks, queue.image());
    assert_eq!(queue.pending_clears().collect::<Vec<_>>(), [HOT]);
    assert_eq!(replay.fluid_ticks.due[0].deadline, 4);
}

#[test]
fn replay_projects_only_changed_held_and_quarantined_cold_columns() {
    use crate::journal::{
        JournalEntry, Replay, ReplayGameClock, TEST_BLOCKS, advance_replay_clocks_with_clock,
        apply_batch_images_with_clock, fluid_ticks::Delta, validate_replay,
    };
    use crate::weather::GameClockImage;
    let water = Fluid::Water.tick_id(0);
    let row = |x: i32, sequence: u64, deadline: u64| FluidTickImage {
        pos: [x * 16, 80, 0],
        fluid: water.clone(),
        deadline,
        priority: 1,
        sequence,
    };
    let base = FluidTicksImage {
        due: vec![
            row(20, 0, 30),
            row(21, 1, 30),
            row(22, 2, 30),
            row(24, 3, 30),
        ],
        covered: vec![
            [20, 0],
            [21, 0],
            [22, 0],
            [23, 0],
            [24, 0],
            [27, 0],
            [28, 0],
            [29, 0],
        ],
        next_sequence: 4,
    };
    let skipped = BTreeSet::from([[24, 0], [27, 0]]);
    let mut projected = base.clone();
    projected.covered.retain(|key| !skipped.contains(key));
    projected
        .due
        .retain(|r| !skipped.contains(&chunk_of_tick(r)));
    for held in [false, true] {
        let clock = held.then_some(GameClockImage::Held {
            game_ticks: 8,
            held_since: Some(9),
        });
        let mut game = ReplayGameClock::new(20, clock).unwrap();
        // 20 returns to its original membership. 21 has equal cardinality
        // and identity but a fresh sequence. 22 becomes an explicit clear.
        // 23 is re-admitted empty; 25 was never projected. 28 stays retired.
        let entries = [
            Delta {
                tick: 21,
                next_sequence: 5,
                ..Default::default()
            },
            Delta {
                tick: 22,
                next_sequence: 6,
                added: vec![row(20, 5, 60)],
                retired: vec![[23, 0], [28, 0]],
                ..Default::default()
            },
            Delta {
                tick: 23,
                next_sequence: 8,
                added: vec![row(21, 6, if held { 33 } else { 30 }), row(26, 7, 40)],
                removed: vec![1, 2, 5],
                covered: vec![[23, 0], [25, 0], [26, 0]],
                ..Default::default()
            },
        ]
        .map(|delta| JournalEntry::FluidTicks { delta });
        let frames = [(21, 25, Vec::from(entries))];
        game.observe_batches(&frames, false).unwrap();
        let initial = Replay {
            tick: 20,
            checkpoint_tick: 20,
            fluid_ticks: base.clone(),
            ..Default::default()
        };
        let mut replay = apply_batch_images_with_clock(
            initial,
            &frames,
            &game,
            &TEST_BLOCKS,
            crate::dimensions::Dimension::Overworld,
        );
        advance_replay_clocks_with_clock(&mut replay, &game, 25 - game.game_ticks(25), false);
        validate_replay(&replay).unwrap();
        let reference = FluidTicks::from_image(replay.fluid_ticks.clone(), Some(&projected));
        let mut queue = FluidTicks::from_replay(replay.fluid_ticks, &replay.fluid_tail, &skipped);
        let pending: Vec<_> = queue.pending_clears().collect();
        assert!(reference.pending_clears().eq(pending.iter().copied()));
        let image = queue.image();
        let actual: Vec<_> = pending
            .iter()
            .map(|key| {
                (
                    key.x,
                    image
                        .due
                        .iter()
                        .filter(|row| chunk_of_tick(row) == [key.x, key.z])
                        .map(|t| (t.sequence, t.deadline - 25))
                        .collect::<Vec<_>>(),
                )
            })
            .collect();
        let delay = if held { 10 } else { 5 };
        let mut expected = vec![
            (21, vec![(6, delay)]),
            (22, vec![]),
            (24, vec![(3, delay)]),
            (25, vec![]),
            (26, vec![(7, if held { 17 } else { 15 })]),
            (27, vec![]),
        ];
        if held {
            expected.insert(0, (20, vec![(0, 10)]));
        }
        assert_eq!(actual, expected);
        queue.acknowledge_flushed(&FluidTicks::index(projected.clone()).capture());
        assert_eq!(
            queue.pending_clears().collect::<Vec<_>>(),
            pending,
            "a stale ACK released changed rows"
        );
        queue.evict_flushed(|_, _| true);
        assert_eq!(
            queue.image().covered,
            [
                [20, 0],
                [21, 0],
                [22, 0],
                [24, 0],
                [25, 0],
                [26, 0],
                [27, 0]
            ]
        );
        let captured = queue.capture();
        queue.acknowledge_flushed(&captured);
        assert!(queue.pending_clears().next().is_none());
    }
}

#[test]
fn a_returned_older_row_cannot_satisfy_an_equal_length_projection() {
    let w = world(&[HOT, NEIGHBOUR]);
    let mut q = FluidTicks::default();
    let at = cell(HOT, 0);
    for time in [1, 2] {
        assert!(q.schedule(at, Fluid::Water.tick_id(0), time, 0));
    }
    assert!(q.schedule(cell(NEIGHBOUR, 0), Fluid::Lava.tick_id(0), 3, -1));
    let old = q.drain(1, &w, 1, 0).pop().unwrap();
    let mut stale = q.capture();
    stale.retain_projected(&BTreeSet::from([[1, 0]]));
    let newer = q.drain(2, &w, 1, 0).pop().unwrap();
    assert_eq!(newer.deadline, 2);
    q.defer(old);
    // No new sequence since capture, same position, kind and column length.
    // The captured column contains deadline 2; the live one contains 1.
    q.acknowledge_flushed(&stale);
    assert!(q.pending_clears().eq([HOT, NEIGHBOUR]));
    let mut exact = q.capture();
    exact.retain_projected(&BTreeSet::from([[1, 0]]));
    let same = q.drain(2, &w, 1, 0).pop().unwrap();
    assert_eq!(same.deadline, 1);
    q.defer(same);
    q.acknowledge_flushed(&exact);
    assert!(q.pending_clears().eq([NEIGHBOUR]));
    let both = q.capture();
    q.acknowledge_flushed(&both);
    assert!(q.pending_clears().next().is_none());
}
