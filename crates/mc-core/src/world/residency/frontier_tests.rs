use super::*;
use crate::boundary::PlayerInput;
use crate::tick::{TickState, run_tick};
use mc_domain::ConnectionId;
use mc_world::ChunkGenerator;
use std::cell::Cell;
use std::sync::{Mutex, mpsc};
use std::time::{Duration, Instant};

thread_local! {
    static COMPARISONS: Cell<usize> = const { Cell::new(0) };
}

pub(super) fn record_comparison() {
    COMPARISONS.set(COMPARISONS.get() + 1);
}

fn join(id: u64) -> PlayerInput {
    PlayerInput::Join {
        connection: ConnectionId(id),
        uuid: uuid::Uuid::from_u128(u128::from(id)),
        name: format!("viewer{id}"),
        permission_level: 0,
    }
}

fn move_viewer(state: &mut TickState, id: u64, x: i32) {
    let player = state.connections.entity_of(ConnectionId(id)).unwrap();
    let slot = state.entities.slot_of(player).unwrap();
    state
        .entities
        .set_pos(slot, [f64::from(x * 16 + 8), 120.0, 8.0]);
}

struct Work {
    reused_keys: usize,
    old_comparisons: usize,
    comparisons: usize,
}

impl Work {
    fn assert_cold_saving(&self) {
        assert!(
            self.comparisons < self.old_comparisons,
            "re-ranked the cold tail"
        );
    }
}

// Complete precisely the preceding window before each tick. Worker speed
// cannot choose a different readiness cut or train a different next budget.
// Reconstruct the old full-tail sort from pre-tick membership and check both
// consumers: published positions and ticket order, not just set equality.
fn frames(
    state: &mut TickState,
    name: &str,
    count: usize,
    mut step: impl FnMut(&mut TickState, usize),
) -> Work {
    let mut old_comparisons = 0;
    let mut old_maps = 0;
    let mut new_maps = 0;
    let mut admitted = 0;
    let mut sent = 0;
    COMPARISONS.set(0);
    for i in 0..count {
        step(state, i);
        state.refresh_active_chunks(state.tick + 1);
        let want = state.desired_chunks();
        let world = &mut state.world;
        while world.loader.pending() > 0 {
            world.ready.extend(world.loader.recv_event());
        }
        // Use a fixed adversarial completion order for reproducible counts.
        world
            .ready
            .sort_unstable_by_key(|(_, ticket, _)| Reverse(*ticket));
        let mut missing: Vec<_> = want
            .iter()
            .filter(|(pos, _)| !world.chunks.contains_key(pos) && !world.failed.contains_key(pos))
            .map(|(pos, priority)| (*priority, *pos))
            .collect();
        missing.sort_unstable_by(|(a, p), (b, q)| {
            old_comparisons += 1;
            (*a, p.x, p.z).cmp(&(*b, q.x, q.z))
        });
        old_maps += want.len();
        let positions = missing.iter().map(|&(_, pos)| pos);
        let available =
            |p: &ChunkPos| world.in_flight.contains_key(p) || world.recent.chunks.contains_key(p);
        let expected: Vec<_> = positions.clone().filter(available).take(4).collect();
        let retained = world
            .in_flight
            .keys()
            .filter(|p| want.contains_key(p) && !expected.contains(p))
            .count();
        let requests: Vec<_> = positions
            .filter(|p| !available(p))
            .take(mc_chunk_loader::READY_LOADS_MAX - retained)
            .collect();
        let last_ticket = world.next_ticket;
        let previous = Arc::clone(&world.demand.as_ref().unwrap().want);
        world.admission_us_per_chunk = ADMISSION_BUDGET_US / 4;
        let (output, _, _) = run_tick(state, &[]);
        let world = &state.world;
        let actual = &world.demand.as_ref().unwrap().want;
        assert_eq!(**actual, want, "{name} frame {i} priorities");
        if !Arc::ptr_eq(&previous, actual) {
            new_maps += actual.len();
        }
        assert_eq!(
            output.changes.chunks_loaded, expected,
            "{name} frame {i} admissions"
        );
        assert_eq!(world.next_ticket, last_ticket + requests.len() as u64);
        for (n, p) in requests.iter().enumerate() {
            assert_eq!(
                world.in_flight[p],
                last_ticket + n as u64 + 1,
                "{name} frame {i} request {p:?}"
            );
        }
        assert!(world.in_flight.keys().all(|p| want.contains_key(p)));
        assert_eq!(
            world.ready.len() + world.loader.pending(),
            retained + requests.len()
        );
        admitted += expected.len();
        sent += requests.len();
    }
    eprintln!(
        "{name}: ticks={count} admitted={admitted} sent={sent} union_keys={old_maps}->{new_maps} comparisons={old_comparisons}->{}",
        COMPARISONS.get()
    );
    Work {
        reused_keys: old_maps - new_maps,
        old_comparisons,
        comparisons: COMPARISONS.get(),
    }
}

#[test]
fn frontier_matches_full_sort_through_overlap_movement_teleport_and_settlement() {
    let registry = Arc::new(crate::registry::CoreRegistry::load(None).unwrap());
    let mut state = TickState::new(
        registry,
        crate::world::world_tests::test_world(None),
        2,
        512,
    );
    state.config_view_distance = 10;
    run_tick(&mut state, &[join(1), join(2)]);
    let cold = frames(&mut state, "cold", 5, |_, _| {});
    let overlap = frames(&mut state, "overlap", 4, |s, _| move_viewer(s, 2, -4));
    let crossings = frames(&mut state, "crossings", 3, |s, i| {
        move_viewer(s, 1, i as i32 + 1)
    });
    crossings.assert_cold_saving();
    let teleport = frames(&mut state, "teleport", 4, |s, _| {
        move_viewer(s, 1, 512);
        move_viewer(s, 2, 512);
    });
    for work in [cold, overlap, teleport] {
        work.assert_cold_saving();
        assert!(work.reused_keys > 0);
    }
    for id in [1, 2] {
        state.connections.set_view_distance(ConnectionId(id), 2);
    }
    let settled = state.desired_chunks();
    state.world.ensure_blocking(&settled);
    run_tick(&mut state, &[]);
    let resident = frames(&mut state, "resident", 5, |_, _| {});
    assert!(resident.reused_keys > 0);
    assert_eq!(resident.comparisons, 0);
    let warm = frames(&mut state, "warm_strip", 3, |s, i| {
        for id in [1, 2] {
            move_viewer(s, id, 513 + i as i32);
        }
    });
    assert!(
        warm.comparisons <= warm.old_comparisons,
        "sorted the ready subset twice"
    );
}

#[test]
fn frontier_reoffers_a_displaced_recent_while_admitting_the_remaining_hit() {
    let mut world = crate::world::world_tests::test_world(None);
    let positions = std::array::from_fn::<_, 3, _>(|x| ChunkPos { x: x as i32, z: -3 });
    let want = world.remember_demand(
        Vec::new(),
        Vec::new(),
        Vec::new(),
        positions.into_iter().map(|pos| (pos, pos.x)).collect(),
    );
    for pos in positions {
        let chunk = world.source.load_or_generate(pos).unwrap().0;
        world.recent.insert(pos, Arc::new(chunk));
    }
    assert_eq!(world.ensure(&want), [positions[0]]);
    let displaced = positions[1];
    drop(world.recent.take(displaced));
    assert_eq!(world.ensure(&want), [positions[2]]);
    assert!(world.in_flight.contains_key(&displaced));
    world.wait_for_ready_for_test(displaced);
    assert_eq!(world.ensure(&want), [displaced]);
}

#[test]
fn full_ready_window_refills_even_when_one_load_fails_and_a_recent_hit_wins() {
    let mut world = crate::world::world_tests::test_world(None);
    let max = mc_chunk_loader::READY_LOADS_MAX as i32;
    let at = |x| ChunkPos { x, z: -1 };
    let want = (-1..2 * max).map(|x| (at(x), x + 1)).collect();
    let recent = world.source.load_or_generate(at(-1)).unwrap().0;
    world.recent.insert(at(-1), Arc::new(recent));
    let geometry_mismatch = crate::world::worker_source(
        world.seed(),
        None,
        0,
        world.generator(),
        &crate::registry::CoreRegistry::load(None).unwrap(),
        crate::dimensions::Dimension::Nether.geometry(),
    );
    for x in 0..max {
        let pos = at(x);
        world.next_ticket += 1;
        world.in_flight.insert(pos, world.next_ticket);
        let source = if x == 0 {
            &geometry_mismatch
        } else {
            &world.source
        };
        world
            .ready
            .push((pos, world.next_ticket, source.load_or_generate(pos)));
    }
    world.admission_us_per_chunk = 1;
    let loaded = world.ensure(&want);
    assert_eq!(
        loaded,
        (-1..max).filter(|&x| x != 0).map(at).collect::<Vec<_>>()
    );
    assert!(world.load_error(at(0)).is_some());
    assert_eq!(world.loader.pending(), max as usize);
    for x in max..2 * max {
        assert_eq!(world.in_flight[&at(x)], x as u64 + 1);
    }
}

// Stop the one worker after real worldgen, before its light and 24-neighbour
// survey. Route changes never race a guessed sleep or a pre-populated result.
struct Gate {
    terrain: mc_worldgen::NetherGenerator,
    calls: mpsc::Sender<ChunkPos>,
    resume: Mutex<std::vec::IntoIter<mpsc::Receiver<()>>>,
}

impl ChunkGenerator for Gate {
    fn generate(&self, pos: ChunkPos) -> Chunk {
        let chunk = self.terrain.generate(pos);
        let pause = self.resume.lock().unwrap().next();
        self.calls.send(pos).unwrap();
        if let Some(resume) = pause {
            resume.recv_timeout(Duration::from_secs(30)).unwrap();
        }
        chunk
    }
}

fn column(x: i32) -> ChunkPos {
    ChunkPos { x, z: -8 }
}

fn route(xs: impl IntoIterator<Item = i32>) -> HashMap<ChunkPos, i32> {
    xs.into_iter()
        .enumerate()
        .map(|(rank, x)| (column(x), rank as i32))
        .collect()
}

fn gated_world(
    registry: &crate::registry::CoreRegistry,
    directory: &std::path::Path,
) -> (ChunkWorld, mpsc::Receiver<ChunkPos>, mpsc::Sender<()>) {
    let (resume, wait) = mpsc::channel();
    let (world, seen) = gated_workers(registry, directory, vec![wait]);
    (world, seen, resume)
}

fn gated_workers(
    registry: &crate::registry::CoreRegistry,
    directory: &std::path::Path,
    waits: Vec<mpsc::Receiver<()>>,
) -> (ChunkWorld, mpsc::Receiver<ChunkPos>) {
    let store = crate::world::world_tests::native_store(directory, registry);
    let terrain = mc_worldgen::NetherGenerator::new(42, Arc::clone(&registry.blocks));
    let mut stored = terrain.generate(column(1));
    mc_light::bake_missing(&mut stored, &registry.light);
    store
        .fill_generated(1, &[stored], &registry.blocks, &registry.items)
        .unwrap();
    let (calls, seen) = mpsc::channel();
    let gate = Gate {
        terrain,
        calls,
        resume: Mutex::new(waits.into_iter()),
    };
    let mut world = ChunkWorld::new_native(
        42,
        store,
        1,
        Arc::new(gate),
        registry,
        mc_world::BlockStateId(registry.states.air),
        [8, 65, 8],
        crate::dimensions::Dimension::Nether.geometry(),
    );
    world.loader = ChunkLoader::spawn(world.chunk_source(), 1);
    (world, seen)
}

#[test]
fn one_idle_turn_serves_two_busy_worlds_with_native_and_generated_columns() {
    let registry = crate::registry::CoreRegistry::load(None).unwrap();
    let left = tempfile::tempdir().unwrap();
    let right = tempfile::tempdir().unwrap();
    let mut worlds = [
        gated_world(&registry, left.path()),
        gated_world(&registry, right.path()),
    ];
    let mut helper = mc_chunk_loader::IdleLoader::spawn(worlds.iter().map(|w| w.0.chunk_loader()));
    let timeout = Duration::from_secs(30);
    assert!(helper.lend_until(Instant::now() + timeout).is_none());
    for (i, (world, seen, _)) in worlds.iter_mut().enumerate() {
        assert!(world.ensure(&route([0, 1, 2 + i as i32])).is_empty());
        assert_eq!(seen.recv_timeout(timeout).unwrap(), column(0));
    }
    assert!(helper.lend_until(Instant::now()).is_none());
    let grant = helper.lend_until(Instant::now() + timeout).unwrap();
    for (i, (world, seen, _)) in worlds.iter_mut().enumerate() {
        let pos = column(2 + i as i32);
        assert_eq!(seen.recv_timeout(timeout).unwrap(), pos);
        world.wait_for_ready_for_test(pos);
        assert_eq!(world.loader.pending(), 1);
        assert_eq!(world.ready.len(), 2);
        assert_eq!(world.ready[0].0, column(1));
        assert!(!world.ready[0].2.as_ref().unwrap().1);
        assert_eq!(world.ready[1].0, pos);
        assert!(world.ready[1].2.as_ref().unwrap().1);
        assert!(world.chunk(pos).is_none());
    }
    drop(grant);
    for (i, (world, _, resume)) in worlds.iter_mut().enumerate() {
        let x = 2 + i as i32;
        let want = route([x, 1]);
        // A fresh world has one admission credit, regardless of how many
        // jobs finished while the owner was waiting. New priority wins.
        assert_eq!(world.ensure(&want), [column(x)]);
        assert!(world.chunk(column(1)).is_none());
        assert_eq!(world.ensure(&want), [column(1)]);
        resume.send(()).unwrap();
        assert!(world.loader.recv_event().is_none());
        assert!(world.ensure(&want).is_empty());
        assert!(!world.chunk_load_active());
        assert!(world.chunk(column(0)).is_none());
        assert_eq!(world.take_generated().unwrap().chunks.len(), 1);
    }
}

#[test]
fn ending_a_turn_leaves_the_busy_claim_charged_until_its_revoked_completion() {
    let registry = crate::registry::CoreRegistry::load(None).unwrap();
    let dir = tempfile::tempdir().unwrap();
    let (resume, wait) = mpsc::channel();
    let (finish, busy) = mpsc::channel();
    let (mut world, seen) = gated_workers(&registry, dir.path(), vec![wait, busy]);
    let mut helper = mc_chunk_loader::IdleLoader::spawn([world.chunk_loader()]);
    let limit = mc_chunk_loader::READY_LOADS_MAX as i32;
    let timeout = Duration::from_secs(30);
    assert!(world.ensure(&route(0..limit)).is_empty());
    assert_eq!(seen.recv_timeout(timeout).unwrap(), column(0));
    let grant = helper.lend_until(Instant::now() + timeout).unwrap();
    assert_eq!(seen.recv_timeout(timeout).unwrap(), column(2));
    drop(grant);

    let want = route([0, 1, 128].into_iter().chain(3..limit));
    assert_eq!(world.ensure(&want), [column(1)]);
    assert_eq!(world.loader.pending(), limit as usize);
    assert!(!world.loader.try_submit(column(129), 999, 0));
    finish.send(()).unwrap();
    assert!(world.loader.recv_event().is_none());
    drop(helper);
    assert_eq!(world.loader.pending(), limit as usize - 1);
    assert!(seen.try_recv().is_err());

    let want = route([0, 1, 128, 129].into_iter().chain(3..limit));
    assert!(world.ensure(&want).is_empty());
    assert_eq!(world.loader.pending(), limit as usize);
    resume.send(()).unwrap();
    let loaded = world.ensure_blocking(&want);
    let expected: Vec<_> = [0, 128, 129]
        .into_iter()
        .chain(3..limit)
        .map(column)
        .collect();
    assert_eq!(loaded, expected);
    assert!(world.chunk(column(2)).is_none());
    assert!(!world.chunk_load_active());
}

#[test]
fn repeated_crossings_keep_overlapping_probes_but_never_reuse_a_revoked_ticket() {
    let registry = crate::registry::CoreRegistry::load(None).unwrap();
    for change in [false, true] {
        let dir = tempfile::tempdir().unwrap();
        let (mut world, seen, resume) = gated_world(&registry, dir.path());
        let initial = route(0..if change { 32 } else { 4 });
        assert!(world.ensure(&initial).is_empty());
        assert_eq!(
            seen.recv_timeout(Duration::from_secs(30)).unwrap(),
            column(0)
        );
        let before = world.in_flight.clone();
        let probes = world.fortresses.probes;
        let left = route(1..=31);
        let right = route(2..=32);
        let final_x = if change { [128, 0, 2, 1] } else { [0, 1, 2, 3] };
        let want = route(final_x);
        let start = Instant::now();
        for turn in 0..32 {
            let next = match (change, turn % 2) {
                (false, _) => &initial,
                (true, 0) => &right,
                (true, _) => &left,
            };
            assert!(world.ensure(next).is_empty());
            assert_eq!(world.loader.pending(), initial.len());
        }
        assert!(world.ensure(&want).is_empty());
        let owner = start.elapsed();
        let held = world.in_flight[&column(2)] == before[&column(2)];
        let returned = world.in_flight[&column(0)] != before[&column(0)];
        assert_eq!(world.loader.pending(), want.len() + usize::from(change));
        let release = Instant::now();
        resume.send(()).unwrap();
        world.wait_for_ready_for_test(column(final_x[0]));
        let nearest = release.elapsed();
        world.wait_for_ready_for_test(column(final_x[3]));
        let elapsed = release.elapsed();
        let completed: Vec<_> = world
            .ready
            .iter()
            .map(|(pos, _, result)| (pos.x, result.as_ref().unwrap().1))
            .collect();
        let generated: Vec<_> = seen.try_iter().map(|p| p.x).collect();
        let probes_added = world.fortresses.probes - probes;
        let issued = world.next_ticket - initial.len() as u64;
        let admitted = world.ensure_blocking(&want);
        let mut digest = crc32fast::Hasher::new();
        for p in &admitted {
            let payload = mc_world::anvil::chunk_nbt::chunk_to_payload_with_items(
                world.chunk(*p).unwrap(),
                &registry.blocks,
                Some(&registry.items),
                0,
            )
            .unwrap();
            digest.update(&payload.uncompressed_nbt);
        }
        eprintln!(
            "crossings={change} tickets={issued} probes={probes_added} held={held} returned={returned} gen={generated:?} completed={completed:?} owner={owner:?} nearest={nearest:?} all={elapsed:?} nbt={:08x}",
            digest.finalize()
        );
        assert_eq!(admitted, final_x.map(column));
        assert!(world.in_flight.is_empty() && world.ready.is_empty());
        assert_eq!(world.loader.pending(), 0);
        assert_eq!(world.load_errors().count(), 0);
        assert_eq!(world.take_generated().unwrap().chunks.len(), 3);
        let expected: &[i32] = if change { &[128, 0, 2] } else { &[2, 3] };
        assert_eq!(generated, expected);
        assert_eq!(returned, change);
        assert!(held, "rebuilt the overlapping neighbourhood");
        assert_eq!(completed, final_x.map(|x| (x, x != 1)));
        #[cfg(target_os = "linux")]
        if let Ok(status) = std::fs::read_to_string("/proc/self/status") {
            for line in status
                .lines()
                .filter(|line| line.starts_with("VmHWM:") || line.starts_with("Threads:"))
            {
                eprintln!("crossings={change} process {line}");
            }
        }
    }
}

#[test]
fn urgent_prefix_displaces_only_the_tail_even_when_the_head_is_running() {
    let registry = crate::registry::CoreRegistry::load(None).unwrap();
    let dir = tempfile::tempdir().unwrap();
    let (mut world, seen, resume) = gated_world(&registry, dir.path());
    let limit = mc_chunk_loader::READY_LOADS_MAX as i32;
    assert!(world.ensure(&route(0..limit)).is_empty());
    assert_eq!(
        seen.recv_timeout(Duration::from_secs(30)).unwrap(),
        column(0)
    );
    let old = world.in_flight.clone();
    let want = route([0, 128].into_iter().chain(1..limit));
    assert!(world.ensure(&want).is_empty());
    let before_release = world.in_flight.clone();
    resume.send(()).unwrap();
    world.wait_for_ready_for_test(column(128));
    assert_eq!(world.ready.len(), 2, "urgent prefix waited for the tail");
    assert_eq!(world.ready[0].0, column(0));
    assert_eq!(world.ready[1].0, column(128));
    assert_eq!(before_release.len(), old.len());
    assert!(!before_release.contains_key(&column(limit - 1)));
    for x in 0..limit - 1 {
        assert_eq!(before_release[&column(x)], old[&column(x)]);
    }
    let start = Instant::now();
    let reserve = Arc::new(AtomicU64::new(0));
    world.begin_admission_tick(start, &reserve);
    assert_eq!(world.ensure_with_clock(&want, || start), [column(0)]);
    assert_eq!(reserve.load(Ordering::Relaxed), 0);
    assert!(world.in_flight[&column(limit - 1)] > old[&column(limit - 1)]);
    assert_eq!(
        world.loader.pending() + world.ready.len(),
        mc_chunk_loader::READY_LOADS_MAX
    );
    let loaded = world.ensure_blocking(&want);
    assert_eq!(loaded[0], column(128));
    assert_eq!(loaded[1..], (1..limit).map(column).collect::<Vec<_>>());
    assert!(world.in_flight.is_empty() && !world.chunk_load_active());
}

#[test]
fn revoked_generation_returns_one_empty_credit_and_never_reads_its_private_probe() {
    use mc_chunk_loader::StartProbe;
    let registry = crate::registry::CoreRegistry::load(None).unwrap();
    let dir = tempfile::tempdir().unwrap();
    let (mut world, seen, resume) = gated_world(&registry, dir.path());
    let loader = &mut world.loader;
    let stale = Arc::new(StartProbe::new(column(-1), "minecraft:fortress"));
    let live = Arc::new(StartProbe::new(column(2), "minecraft:fortress"));
    let ready = mc_chunk_loader::READY_LOADS_MAX - 3;
    assert!(loader.try_submit_with_starts(column(0), 1, ready, vec![stale.clone()]));
    assert_eq!(
        seen.recv_timeout(Duration::from_secs(30)).unwrap(),
        column(0)
    );
    loader.revoke(column(0), 1);
    // Same coordinate and low ticket bits, but independent ownership.
    assert!(loader.try_submit(column(0), 33, ready));
    assert!(loader.try_survey(column(1), 34, ready, vec![live.clone()]));
    assert!(!loader.try_submit(column(3), 35, ready));
    assert!(loader.drain().is_empty());
    assert_eq!(loader.pending(), 2);
    resume.send(()).unwrap();
    assert!(loader.recv_event().is_none());
    assert!(stale.result().is_none());
    assert_eq!(loader.pending(), 1);
    let (pos, ticket, result) = loader.recv_event().unwrap();
    assert_eq!((pos, ticket), (column(0), 33));
    assert!(result.unwrap().1);
    assert_eq!(loader.join_survey(false), Some((column(1), 34)));
    assert!(live.result().unwrap().is_ok());
    assert_eq!(loader.pending(), 0);
    assert!(!loader.surveying());
}

#[test]
fn return_trip_can_join_the_replacement_before_the_old_worker_releases_its_credit() {
    let registry = crate::registry::CoreRegistry::load(None).unwrap();
    let dir = tempfile::tempdir().unwrap();
    let (mut world, seen, resume) = gated_world(&registry, dir.path());
    world.loader = ChunkLoader::spawn(world.chunk_source(), 2);
    let want = route([0]);
    assert!(world.ensure(&want).is_empty());
    assert_eq!(
        seen.recv_timeout(Duration::from_secs(30)).unwrap(),
        column(0)
    );
    let old = world.in_flight[&column(0)];
    assert!(world.ensure(&HashMap::default()).is_empty());
    assert!(world.ensure(&want).is_empty());
    let fresh = world.in_flight[&column(0)];
    assert_ne!(fresh, old);
    world.wait_for_ready_for_test(column(0));
    assert_eq!(world.ready[0].1, fresh);
    assert_eq!(world.ensure(&want), [column(0)]);
    assert_eq!(world.loader.pending(), 1);
    let revision = world.chunk_revision(0, -8);
    resume.send(()).unwrap();
    assert!(world.loader.recv_event().is_none());
    assert!(world.ensure(&want).is_empty());
    assert_eq!(world.chunk_revision(0, -8), revision);
    assert_eq!(world.take_generated().unwrap().chunks.len(), 1);
    assert!(!world.chunk_load_active());
}

#[test]
fn completed_native_error_cannot_quarantine_a_new_ticket_or_fall_back_to_generation() {
    let registry = crate::registry::CoreRegistry::load(None).unwrap();
    let dir = tempfile::tempdir().unwrap();
    let (mut world, seen, resume) = gated_world(&registry, dir.path());
    let pos = column(4);
    let mut invalid = world.source.load_native(column(1)).unwrap().unwrap();
    invalid.pos = pos;
    let at = mc_world::BlockPos {
        x: pos.x * 16,
        y: 64,
        z: pos.z * 16,
    };
    let mut bytes = Vec::new();
    use mc_nbt::Tag;
    mc_nbt::write_network(
        &mut bytes,
        &Tag::Compound(vec![
            ("id".into(), Tag::String("minecraft:conduit".into())),
            ("x".into(), Tag::Int(at.x)),
            ("y".into(), Tag::Int(at.y)),
            ("z".into(), Tag::Int(at.z)),
            ("Target".into(), Tag::IntArray(vec![1, 2, 3])),
        ]),
    )
    .unwrap();
    invalid.block_entities.insert(at, bytes);
    world
        .source
        .native
        .as_ref()
        .unwrap()
        .import_chunk(1, &invalid, &registry.blocks, &registry.items)
        .unwrap();
    let want = route([4, 0, 2]);
    assert!(world.ensure(&want).is_empty());
    // One worker reaching generation of the second job proves the failed
    // native read has already been sent, without consuming its channel entry.
    assert_eq!(
        seen.recv_timeout(Duration::from_secs(30)).unwrap(),
        column(0)
    );
    world.cancel_load(pos);
    assert!(world.ensure(&HashMap::default()).is_empty());
    assert!(world.in_flight.is_empty() && world.load_error(pos).is_none());
    assert_eq!(world.loader.pending(), 1);
    let again = route([4]);
    assert!(world.ensure(&again).is_empty());
    resume.send(()).unwrap();
    assert!(world.ensure_blocking(&again).is_empty());
    let error = world.load_error(pos).unwrap();
    assert_eq!((error.dimension, error.pos), (1, pos));
    assert!(
        error
            .reason
            .contains("conduit Target: expected TAG_Int_Array[4]"),
        "{error}"
    );
    assert!(seen.try_recv().is_err());
    assert!(world.chunk(pos).is_none() && world.take_generated().is_none());
    assert!(!world.chunk_load_active() && world.in_flight.is_empty());
}
