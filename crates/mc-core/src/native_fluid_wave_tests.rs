//! A real overdue transfer beyond the base wave, across a WAL crash and a native ACK.
use super::*;
use crate::fluids::FluidTicksImage;
use crate::native_checkpoint::tests::read_fluids;
use mc_data::Identifier;
use mc_world::native::fluid_queue::FluidTickImage;
use mc_world::{BlockStateId, Chunk, ScheduledFluidTick};

const BASE: usize = 1024;
const INLET: ChunkPos = ChunkPos { x: 5, z: 5 };
const DUE: usize = BASE + 2;
const TOTAL: usize = DUE + BASE + 1;

fn upper(column: ChunkPos, index: usize) -> BlockPos {
    let i = index as i32;
    BlockPos {
        x: column.x * 16 + 2 + 2 * (i % 6),
        y: 140 + 3 * (i / 36),
        z: column.z * 16 + 2 + 2 * (i / 6 % 6),
    }
}

fn lower(p: BlockPos) -> BlockPos {
    BlockPos { y: p.y - 1, ..p }
}

fn coords(p: BlockPos) -> [i32; 3] {
    [p.x, p.y, p.z]
}

// Supported, roofed pairs. Every due upper cell owns one full bucket, with
// exactly one dry receiver below; no atmospheric edits or shared neighbours.
fn import(drill: &Drill, column: ChunkPos, count: usize, delay: u64, priority: i32) {
    let r = &drill.state.registry;
    let mut chunk = Chunk::empty(
        column,
        BlockStateId(r.states.air),
        Identifier::parse("minecraft:plains").unwrap(),
    );
    chunk.status = "minecraft:full".into();
    let mut ticks = Vec::with_capacity(count);
    for i in 0..count + usize::from(column == INLET) {
        let p = upper(column, i);
        let mut put = |dx: i32, dy: i32, dz: i32, state| {
            chunk
                .set_block(
                    (p.x + dx).rem_euclid(16) as u8,
                    p.y + dy,
                    (p.z + dz).rem_euclid(16) as u8,
                    BlockStateId(state),
                )
                .unwrap();
        };
        for dy in [-1, 0] {
            for (dx, dz) in [(-1, 0), (1, 0), (0, -1), (0, 1)] {
                put(dx, dy, dz, r.states.stone);
            }
        }
        put(0, -2, 0, r.states.stone);
        put(0, 1, 0, r.states.stone);
        if i < count {
            put(0, 0, 0, r.states.water);
            ticks.push(ScheduledFluidTick::from_storage(
                p,
                Identifier::parse("minecraft:water").unwrap(),
                delay,
                priority,
                i as u64,
            ));
        }
    }
    chunk.load_scheduled_fluid_ticks(ticks);
    fixture_store(&drill.config)
        .unwrap()
        .import_chunk(0, &chunk, &r.blocks, &r.items)
        .unwrap();
}

fn admit(state: &mut TickState) {
    for (key, column) in [("late", COLD), ("earlier", CHUNK), ("inlet", INLET)] {
        pin(state, key, column);
    }
}

// The first row admitted to storage ranks *after* 1024 other overdue rows.
// The new input ranks ahead of the future wave despite its later sequence.
fn setup(dir: &std::path::Path) -> (Drill, FluidTicksImage) {
    let mut d = Drill::open(CoreConfig::new(dir.to_owned(), 42));
    import(&d, COLD, 1, 1, 2);
    import(&d, CHUNK, BASE, 1, 0);
    import(&d, INLET, BASE + 1, 7, -1);
    admit(&mut d.state);
    d.state.tickets.remove("late");
    d.state.tickets.remove("earlier");
    let BlockPos { x, y, z } = upper(INLET, BASE + 1);
    let (cmd, mut done) = crate::command_console::ConsoleCommand::new(format!(
        "setblock {x} {y} {z} minecraft:water"
    ));
    d.run(&[PlayerInput::ConsoleCommand(cmd)]).unwrap();
    assert!(done.try_recv().is_ok());
    for _ in 1..5 {
        d.run(&[]).unwrap();
    }
    assert_eq!(d.state.tick, 5);
    for p in [COLD, CHUNK] {
        assert!(!d.state.world.is_block_active(p.x, p.z));
    }
    let mut initial = FluidTicksImage {
        due: Vec::with_capacity(TOTAL),
        covered: vec![[CHUNK.x, CHUNK.z], [INLET.x, INLET.z], [COLD.x, COLD.z]],
        next_sequence: TOTAL as u64,
    };
    let mut expect = |p, deadline, priority, sequence| {
        initial.due.push(FluidTickImage {
            pos: coords(p),
            fluid: Identifier::parse("minecraft:water").unwrap(),
            deadline,
            priority,
            sequence: sequence as u64,
        })
    };
    for i in 0..BASE {
        expect(upper(CHUNK, i), 1, 0, i + 1);
    }
    expect(upper(COLD, 0), 1, 2, 0);
    expect(upper(INLET, BASE + 1), 6, 0, TOTAL - 1);
    for i in 0..=BASE {
        expect(upper(INLET, i), 7, -1, BASE + 1 + i);
    }
    assert_queue(&d.state.fluid_ticks.image(), &initial);
    d.checkpoint();
    assert_queue(&read_fluids(&d.config, Dimension::Overworld), &initial);
    admit(&mut d.state);
    (d, initial)
}

fn assert_queue(actual: &FluidTicksImage, expected: &FluidTicksImage) {
    assert_eq!(actual.next_sequence, expected.next_sequence);
    assert_eq!(actual.covered, expected.covered);
    assert_eq!(actual.due.len(), expected.due.len());
    for (a, b) in actual.due.iter().zip(&expected.due) {
        assert_eq!(a, b);
    }
}

fn assert_world(d: &Drill, expected: &FluidTicksImage, cells: &[BlockPos], fallen: usize) {
    let s = &d.state;
    assert_queue(&s.fluid_ticks.image(), expected);
    let mut stock = 0_u64;
    for (i, &p) in cells.iter().enumerate() {
        for (at, wet) in [(p, i >= fallen), (lower(p), i < fallen)] {
            let q = hydro::free(s, at, Fluid::Water).expect("readable water or empty receiver");
            assert_eq!(
                q,
                if wet { hydro::BUCKET } else { 0 },
                "{at:?} after {}",
                s.tick
            );
            assert_eq!(
                s.world.block_at(at.x, at.y, at.z),
                Some(if wet {
                    s.registry.states.water
                } else {
                    s.registry.states.air
                })
            );
            stock += u64::from(q);
        }
    }
    assert_eq!(stock, TOTAL as u64 * u64::from(hydro::BUCKET));
    eprintln!(
        "tick={} queue={} next={} fallen={fallen} total_q={stock}",
        s.tick,
        expected.due.len(),
        expected.next_sequence
    );
}

fn advance(
    d: &mut Drill,
    expected: &mut FluidTicksImage,
    cells: &[BlockPos],
    moved: std::ops::Range<usize>,
) {
    let (out, _, _) = crate::tick::run_tick(&mut d.state, &[]);
    let writes = &out.changes.blocks;
    let s = d.state.registry.states;
    let target = lower(cells[BASE]);
    let fresh = lower(cells[BASE + 1]);
    let wet = |pos: BlockPos| hydro::free(&d.state, pos, Fluid::Water).unwrap();
    eprintln!(
        "wave={} writes={} target_q={} inlet_q={}",
        out.tick,
        writes.len(),
        wet(target),
        wet(fresh)
    );
    if out.tick == 6 {
        assert_eq!(
            wet(target),
            if moved.end > BASE { hydro::BUCKET } else { 0 },
            "overdue pour at rank 1025"
        );
        assert_eq!(
            wet(fresh),
            if moved.end == DUE { hydro::BUCKET } else { 0 },
            "new on-time pour"
        );
    }
    assert_eq!(writes.len(), 2 * moved.len());
    let mut next = expected.next_sequence;
    for (row, (&p, pair)) in expected.due[..moved.len()]
        .iter_mut()
        .zip(cells[moved.clone()].iter().zip(writes.as_chunks::<2>().0))
    {
        assert_eq!(row.pos, coords(p));
        assert!(row.deadline <= out.tick);
        assert_eq!((pair[0].position, pair[0].state), (p, s.air));
        assert_eq!((pair[1].position, pair[1].state), (lower(p), s.water));
        row.pos = coords(lower(p));
        row.deadline = out.tick + 5;
        row.priority = 0;
        row.sequence = next;
        next += 1;
    }
    expected.due.rotate_left(moved.len());
    expected.next_sequence = next;
    assert_world(d, expected, cells, moved.end);
    let entries = journal_entries_for_tick(&mut d.state, &out).unwrap();
    assert!(publishes_queue(&entries));
    d.append(&Batch {
        tick: out.tick,
        entries,
    })
    .unwrap();
}

fn crash_and_ack(
    mut d: Drill,
    expected: &FluidTicksImage,
    cells: &[BlockPos],
    fallen: usize,
) -> Drill {
    let tick = d.state.tick;
    let cut = d.manifest.tick;
    d.writer.as_mut().unwrap().flush().unwrap();
    assert_eq!(read_manifest(&d.config).unwrap().tick, cut);
    assert!(cut < tick);
    let mut resumed = d.crash(); // Drop the writer without shutdown or another checkpoint.
    assert_eq!((resumed.manifest.tick, resumed.state.tick), (cut, tick));
    admit(&mut resumed.state);
    assert_world(&resumed, expected, cells, fallen);
    resumed.checkpoint();
    assert_queue(
        &read_fluids(&resumed.config, Dimension::Overworld),
        expected,
    );
    let config = resumed.config.clone();
    drop(resumed);
    assert!(!crate::native_checkpoint::tests::store_open(&config));
    assert!(
        crate::journal::read_complete_batches_after_test(&config.world_dir.join("journal"), 0)
            .unwrap()
            .is_empty()
    );
    let mut reopened = Drill::open(config);
    assert_eq!((reopened.manifest.tick, reopened.state.tick), (tick, tick));
    admit(&mut reopened.state);
    assert_world(&reopened, expected, cells, fallen);
    eprintln!("cut={cut} WAL={tick} ACK={tick} pruned=true reopen={tick} exact=true");
    reopened
}

fn exercise(extra: bool, crash_at_first: bool) {
    let dir = tempfile::tempdir().unwrap();
    let (mut d, mut expected) = setup(dir.path());
    let cells: Vec<_> = expected
        .due
        .iter()
        .map(|r| {
            let [x, y, z] = r.pos;
            BlockPos { x, y, z }
        })
        .collect();
    assert_world(&d, &expected, &cells, 0);
    let first = if extra { DUE } else { BASE };
    if extra {
        d.state
            .tick_control
            .replay_flow_allowance([4096, 0, 0])
            .unwrap();
    }
    advance(&mut d, &mut expected, &cells, 0..first);
    if crash_at_first {
        d = crash_and_ack(d, &expected, &cells, first);
    }
    // A second large wave is due on the very next tick. No new allowance:
    // its last pour must wait even without a restart between the two ticks.
    let second = first + BASE;
    advance(&mut d, &mut expected, &cells, first..second);
    if !crash_at_first {
        d = crash_and_ack(d, &expected, &cells, second);
    }
    advance(&mut d, &mut expected, &cells, second..TOTAL);
}

#[test]
fn base_wave_keeps_overdue_and_current_pours_across_wal_and_ack() {
    exercise(false, true);
}

#[test]
fn spare_wave_delivers_both_pours_before_crash_and_ack() {
    exercise(true, true);
}

#[test]
fn spare_wave_expires_before_next_backlog_and_two_tick_wal() {
    exercise(true, false);
}
