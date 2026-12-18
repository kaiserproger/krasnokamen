use super::*;

const SOURCE: i32 = 14;
const OUTLET: i32 = 33;
const Z: i32 = 8;
const FAR: ChunkPos = ChunkPos { x: 2, z: 0 };

// The source column (0), last warm edge owner (1) and far side (2) are
// different. There is no surface path between the two one-cell wells.
fn store_pipe(config: &CoreConfig) {
    let registry = CoreRegistry::load(None).unwrap();
    let b = registry.states;
    let chunks = [0, 1, 2].map(|cx| {
        let mut chunk = mc_world::Chunk::empty(
            ChunkPos { x: cx, z: 0 },
            BlockStateId(b.air),
            mc_data::Identifier::parse("minecraft:plains").unwrap(),
        );
        for dx in 0..16u8 {
            let x = cx * 16 + i32::from(dx);
            for dz in 7..=9u8 {
                for dy in -2..=2 {
                    let id = if dz == 8 && dy == -1 && (SOURCE..=OUTLET).contains(&x) {
                        b.water
                    } else if dz == 8 && matches!(x, SOURCE | OUTLET) && matches!(dy, 0 | 1) {
                        b.air
                    } else {
                        b.stone
                    };
                    chunk.set_block(dx, Y + dy, dz, BlockStateId(id));
                }
            }
        }
        chunk.status = "minecraft:full".into();
        chunk
    });
    fixture_store(config)
        .unwrap()
        .fill_generated(
            crate::native_checkpoint::dimension_id(Dimension::Overworld),
            &chunks,
            &registry.blocks,
            &registry.items,
        )
        .unwrap();
}

fn geometry(s: &TickState) -> Vec<u32> {
    let mut ids = Vec::new();
    for x in SOURCE - 1..=OUTLET + 1 {
        for z in 7..=9 {
            for y in Y - 2..=Y + 2 {
                ids.push(get(s, BlockPos { x, y, z }));
            }
        }
    }
    ids
}

fn stock(s: &TickState) -> [u32; 2] {
    for x in SOURCE..=OUTLET {
        assert_eq!(
            water(s, BlockPos { x, y: Y - 1, z: Z }),
            BUCKET,
            "pipe x={x}"
        );
    }
    let ends = [SOURCE, OUTLET].map(|x| water(s, at(x, Z)));
    assert_eq!(ends[0] + ends[1], BUCKET, "t={}", s.tick);
    ends
}

fn sleeping(config: &CoreConfig, writer: &mut JournalWriter) -> TickState {
    let mut s = load(config);
    ticket(&mut s, FAR.x, FAR.z);
    admit(&mut s);
    s.tickets.remove("test:bed_2_0");
    s.refresh_active_chunks(s.tick);
    assert!(s.world.has_chunk(FAR.x, FAR.z));
    assert!(!s.world.is_block_active(FAR.x, FAR.z));
    // One actual block change creates the original row. No direct queue
    // mutation, reissued schedule or edit will occur after this point.
    s.write_block(at(SOURCE, Z), s.registry.states.water);
    durable_ticks(&mut s, writer, 1);
    let due = s.fluid_ticks.image().due;
    let inlet: Vec<_> = due.iter().filter(|r| r.pos == [SOURCE, Y, Z]).collect();
    assert_eq!(inlet.len(), 1, "initial ordinary water row {due:?}");
    assert_eq!(inlet[0].priority, 0);
    durable_ticks(&mut s, writer, 7);
    assert!(s.world.is_block_active(0, 0) && s.world.is_block_active(1, 0));
    assert!(!s.world.is_block_active(FAR.x, FAR.z));
    assert_eq!(stock(&s), [BUCKET, 0]);
    assert!(s.fluid_ticks.image().due.is_empty());
    s
}

fn open_far(s: &mut TickState) {
    ticket(s, FAR.x, FAR.z);
    admit(s);
    for x in 0..=2 {
        assert!(s.world.has_chunk(x, 0) && s.world.is_block_active(x, 0));
    }
}

// Keep every active tick in the check, including a missing first issue.
// Emit the failure only after checking all 64 volumes and all three tickets.
fn follow(s: &mut TickState, tag: &str, opened: u64, after_issue: bool) {
    let mut next = s.fluid_ticks.image().next_sequence;
    let mut initial = s.fluid_ticks.image().due;
    let mut first = None;
    let mut published = false;
    let mut early = 0;
    let mut payments = 0;
    let mut issued_clock = after_issue.then(|| s.tick_control.session_tick(s.tick));
    if after_issue {
        assert_eq!(s.tick, opened + 1);
        assert_eq!(initial.len(), 1);
        next -= 1;
    } else {
        assert_eq!(s.tick, opened);
        assert!(initial.is_empty());
    }
    while s.tick - opened < 64 {
        let (out, _, _) = run_tick(s, &[]);
        let step = s.tick - opened;
        assert!((0..=2).all(|x| s.world.is_block_active(x, 0)));
        let ends = stock(s);
        let queue = s.fluid_ticks.image();
        if step == 1 {
            issued_clock = Some(s.tick_control.session_tick(s.tick));
            initial.clone_from(&queue.due);
        }
        if step <= 5 {
            assert_eq!(ends, [BUCKET, 0]);
            assert_eq!(queue.due, initial, "replaced or duplicated deadline {step}");
            assert!(queue.due.len() <= 1);
            early += s.world.hydro.stats.water_moved_q;
        }
        if ends[1] > 0 && first.is_none() {
            first = Some((step, ends));
            published = out.changes.blocks.iter().any(|row| {
                row.position == at(OUTLET, Z) && row.state == s.registry.states.water_levels[7]
            });
        }
        if step == 6 {
            payments = s.world.hydro.stats.water_moved_q;
        }
    }
    let end = stock(s);
    let admitted = issued_clock.unwrap();
    assert_eq!(admitted, opened + 1);
    eprintln!(
        "CLOCK150 {tag} prior={opened} first_active={admitted} expected_due={}",
        admitted + 5
    );
    eprintln!(
        "PIPE150 {tag} opened={opened} final={} first={first:?} published={published} initial={initial:?} end={end:?} pending={:?} seq_before={next} seq_after={} early={early} wave6={payments}",
        s.tick,
        s.fluid_ticks.image().due,
        s.fluid_ticks.image().next_sequence
    );
    assert_eq!(
        first,
        Some((6, [BUCKET - LAYER, LAYER])),
        "{tag}: 64 active ticks, no edits: {end:?}"
    );
    assert_eq!(payments, u64::from(LAYER));
    assert_eq!(early, 0);
    assert!(published);
    assert_eq!(initial.len(), 1);
    let row = &initial[0];
    assert_eq!(row.pos, [SOURCE, Y, Z]);
    assert_eq!(
        row.fluid,
        mc_data::Identifier::parse("minecraft:water").unwrap()
    );
    // `opened` was the committed tick before the ticket. Admission issues
    // on the next output tick, then the ordinary water delay is five.
    assert_eq!(s.tick_control.held_since_open(), 0);
    assert_eq!(
        (row.sequence, row.deadline, row.priority),
        (next, admitted + 5, 0)
    );
    assert_eq!(end, [BUCKET / 2; 2]);
    assert!(s.fluid_ticks.image().due.is_empty());
}

fn demand(target: i32, unload: bool, tag: &str) {
    let dir = tempfile::tempdir().unwrap();
    let config = CoreConfig::new(dir.path().to_owned(), 42);
    store_pipe(&config);
    let mut writer = JournalWriter::open_test(dir.path(), 32).unwrap();
    let mut s = sleeping(&config, &mut writer);
    let image = geometry(&s);
    let pos = ChunkPos { x: target, z: 0 };
    s.tickets.remove(&format!("test:bed_{target}_0"));
    durable_ticks(&mut s, &mut writer, 1);
    assert!(!s.world.is_block_active(target, 0));
    assert!(s.world.has_chunk(target, 0));
    let mut manifest = read_manifest(&config).unwrap();
    checkpoint(&mut s, dir.path(), &mut writer, &mut manifest);
    let mut keep = s.desired_chunks();
    assert!(!keep.contains_key(&pos));
    // The far side remains resident but cold; only the named column can
    // leave. A ticket-only control goes through the identical checkpoint.
    keep.insert(FAR, 0);
    if unload {
        let removed = s.world.evict_outside(&keep);
        assert_eq!(removed, [pos]);
        crate::fluids::hydrate(&mut s, &[], &removed);
    }
    assert_eq!(s.world.has_chunk(target, 0), !unload);
    assert!(s.world.has_chunk(1 - target, 0) && s.world.has_chunk(2, 0));
    assert!(!s.world.is_block_active(2, 0));
    ticket(&mut s, target, 0);
    let demand = s.desired_chunks();
    assert!(demand.contains_key(&pos));
    let loaded = s.world.ensure_blocking(&demand);
    assert_eq!(loaded.contains(&pos), unload);
    s.refresh_active_chunks(s.tick);
    crate::fluids::hydrate(&mut s, &loaded, &[]);
    assert!(s.world.has_chunk(target, 0));
    assert_eq!(geometry(&s), image);
    assert_eq!(stock(&s), [BUCKET, 0]);
    eprintln!(
        "SEAM150 {tag} evicted={unload} target={pos:?} readmitted={loaded:?} blocks={}",
        image.len()
    );
    let opened = s.tick;
    open_far(&mut s);
    follow(&mut s, tag, opened, false);
}

#[test]
fn source_ticket_only() {
    demand(0, false, "source-ticket");
}

#[test]
fn owner_ticket_only() {
    demand(1, false, "owner-ticket");
}

#[test]
fn evicted_source_resumes_on_new_demand() {
    demand(0, true, "source-evict");
}

#[test]
fn evicted_edge_owner_resumes_on_new_demand() {
    demand(1, true, "owner-evict");
}

fn restart(issued: bool, tag: &str) {
    let dir = tempfile::tempdir().unwrap();
    let config = CoreConfig::new(dir.path().to_owned(), 42);
    store_pipe(&config);
    let mut writer = JournalWriter::open_test(dir.path(), 32).unwrap();
    let mut s = sleeping(&config, &mut writer);
    let image = geometry(&s);
    let opened = s.tick;
    if issued {
        open_far(&mut s);
        durable_ticks(&mut s, &mut writer, 1);
    }
    let queued = s.fluid_ticks.image();
    let cut = s.tick;
    assert_eq!(queued.due.len(), usize::from(issued));
    let clock = s.tick_control.session_tick(cut);
    assert_eq!(clock, cut);
    if issued {
        assert_eq!(queued.due[0].deadline, clock + 5);
        assert_eq!(queued.next_sequence, queued.due[0].sequence + 1);
    }
    assert_eq!(stock(&s), [BUCKET, 0]);
    let mut manifest = read_manifest(&config).unwrap();
    checkpoint(&mut s, dir.path(), &mut writer, &mut manifest);
    drop((s, writer, manifest));
    let mut reopened = load(&config);
    assert_eq!(reopened.tick, cut);
    assert_eq!(reopened.tick_control.session_tick(reopened.tick), clock);
    eprintln!(
        "RECOVERY150 {tag} clock={clock} reopened_clock={} next={}",
        reopened.tick_control.session_tick(reopened.tick),
        queued.next_sequence
    );
    assert_eq!(reopened.fluid_ticks.image().due, queued.due);
    assert_eq!(
        reopened.fluid_ticks.image().next_sequence,
        queued.next_sequence
    );
    open_far(&mut reopened);
    assert_eq!(geometry(&reopened), image);
    assert_eq!(stock(&reopened), [BUCKET, 0]);
    assert_eq!(reopened.fluid_ticks.image().due, queued.due);
    eprintln!(
        "SEAM150 {tag} checkpoint={cut} reopen={} due={:?} blocks={}",
        reopened.tick,
        queued.due,
        image.len()
    );
    follow(&mut reopened, tag, opened, issued);
}

#[test]
fn reopening_a_sleeping_pipe_rediscovers_the_head() {
    restart(false, "reopen-before-issue");
}

#[test]
fn reopening_a_queued_pipe_keeps_the_one_ordinary_water_deadline() {
    restart(true, "reopen-after-issue");
}
