use super::*;
use crate::boundary::PlayerInput;
use crate::tick::{TickState, run_tick};
use mc_domain::ConnectionId;
use std::cell::Cell;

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
            world.ready.push(world.loader.recv());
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
