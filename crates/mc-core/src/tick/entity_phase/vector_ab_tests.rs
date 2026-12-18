//! Interleaved same-world comparison. The reference uses the original
//! `consider` with its candidate-order running distance limit.
use super::*;
use mc_target_grid::{Nearest, Target, TargetGrid};

// The timed scalar control materializes both mature position lists as on the
// preimage; the independent slot-walk oracle checks both arms outside timing.
fn scalar_collect(state: &TickState, out: &mut Vec<Intent>) {
    scalar_from(
        state.entities.bodies(),
        state.entities.positions(),
        state
            .entities
            .player_slots()
            .filter(|slot| !state.entity_session_locked(state.entities.body(*slot).id)),
        state.entities.item_slots(),
        |player, item| state.can_pickup_item(player, item),
        &state.seq_counter,
        out,
    );
}

fn scalar_from(
    bodies: &[Body],
    positions: &[[f64; 3]],
    player_slots: impl Iterator<Item = EntitySlot>,
    item_slots: impl Iterator<Item = EntitySlot>,
    can_pickup: impl Fn(EntityId, EntityId) -> bool,
    seq_counter: &HashMap<EntityId, u32>,
    out: &mut Vec<Intent>,
) {
    let mut players = Vec::new();
    let mut items = Vec::new();
    for slot in player_slots {
        let body = &bodies[slot.0 as usize];
        if body.alive {
            players.push((body.id, positions[slot.0 as usize]));
        }
    }
    for slot in item_slots {
        let body = &bodies[slot.0 as usize];
        if body.alive && body.pickup_delay == 0 {
            items.push((body.id, positions[slot.0 as usize]));
        }
    }
    for (player, [x, y, z]) in players {
        for &(item, [a, b, c]) in &items {
            let dy = b - y;
            if (a - x).abs() >= 1.425 || (c - z).abs() >= 1.425 || dy <= -0.75 || dy >= 2.3 {
                continue;
            }
            if !can_pickup(player, item) {
                continue;
            }
            out.push(Intent {
                actor: player,
                seq: seq_counter.get(&player).copied().unwrap_or(0),
                kind: IntentKind::PickupItem {
                    item,
                    count: i32::MAX,
                },
                footprint: Footprint {
                    entity_reads: vec![player],
                    item_take: Some(item),
                    ..Default::default()
                },
            });
            break;
        }
    }
}

fn pickup_work(state: &TickState) {
    let bodies = state.entities.bodies();
    let positions = state.entities.positions();
    let start = Instant::now();
    let tiles = pickup_tiles::Tile::pack(state.entities.item_slots().filter_map(|slot| {
        let body = &bodies[slot.0 as usize];
        (body.alive && body.pickup_delay == 0).then(|| (body.id, positions[slot.0 as usize]))
    }));
    let setup = start.elapsed();
    let mut seen = 0;
    let mut near = 0;
    for slot in state.entities.player_slots() {
        let player = state.entities.body(slot).id;
        let pos = state.entities.pos(slot);
        for tile in &tiles {
            seen += 1;
            near += usize::from(!tile.outside(pos));
            if tile
                .first(pos, |id| state.can_pickup_item(player, id))
                .is_some()
            {
                break;
            }
        }
    }
    eprintln!(
        "TILE packed={} visited={seen} near={near} mask_lanes={} organization_ns={}",
        tiles.len(),
        near * 8,
        setup.as_nanos()
    );
}

#[test]
#[ignore = "small in-memory A/B including organization, capacity and intent allocation"]
fn vector_pickup_pairs() {
    for (n, items) in [
        (1, 5),
        (11, 187),
        (16, 64),
        (31, 65),
        (32, 64),
        (33, 63),
        (67, 997),
    ] {
        let state = populate(n, items);
        let (hits, pairs) = pickup_reference(&state);
        if pickup_tiles::use_tiles(n, items) {
            pickup_work(&state);
        }
        let mut expected = Vec::new();
        let mut actual = Vec::new();
        scalar_collect(&state, &mut expected);
        collect_pickup_intents(&state, &mut actual);
        assert_eq!(pickups(&expected), hits);
        assert_eq!(expected, actual);
        for pair in 0..4 {
            for candidate in [pair % 2 == 0, pair % 2 != 0] {
                let collect = if candidate {
                    collect_pickup_intents
                } else {
                    scalar_collect
                };
                let start = Instant::now();
                for _ in 0..64 {
                    actual.clear();
                    collect(std::hint::black_box(&state), &mut actual);
                    std::hint::black_box(&actual);
                }
                let elapsed = start.elapsed();
                assert_eq!(expected, actual);
                eprintln!(
                    "PICK players={n} items={items} pair={pair} candidate={candidate} scalar_pairs={pairs} hits={} total_ns={}",
                    hits.len(),
                    elapsed.as_nanos() / 64,
                );
            }
        }
    }
}

// Only the untimed parity pass reads a clock for each ray. Its residual
// includes ranking, row lookup, scatter and stopwatch overhead, not just sqrt.
fn sense<const SPLIT: bool>(
    state: &TickState,
    players: &[Target],
    observers: &[EntitySlot],
    candidate: bool,
    results: &mut Vec<Nearest>,
) -> (u128, u128, usize) {
    let queries = || {
        observers.iter().map(|&slot| {
            (
                state.entities.pos(slot),
                f64::from(state.entities.row(slot).sight_range),
            )
        })
    };
    results.clear();
    let los = Cell::new(0);
    let ray_ns = Cell::new(0);
    let start = Instant::now();
    let mut grid = TargetGrid::for_consumers(players, observers.len());
    grid.batch(queries());
    let built = start.elapsed();
    for (&observer, (from, range)) in observers.iter().zip(queries()) {
        let visible = |&(id, _): &Target| {
            los.set(los.get() + 1);
            let at = SPLIT.then(Instant::now);
            let seen = crate::hostile::sees(
                &state.world,
                &state.registry,
                &state.entities,
                observer,
                state.entities.slot_of(id).unwrap(),
            );
            if let Some(at) = at {
                ray_ns.set(ray_ns.get() + at.elapsed().as_nanos());
            }
            seen
        };
        let mut nearest = None;
        if candidate {
            grid.consider_visible(&mut nearest, from, range, visible);
        } else {
            grid.consider(&mut nearest, from, range, visible);
        }
        results.push(nearest);
    }
    drop(grid);
    let total = start.elapsed().as_nanos();
    if SPLIT {
        eprintln!(
            "SPLIT players={} candidate={candidate} rays={} build_ns={} ray_ns={} distance_dispatch_and_clock_ns={}",
            players.len(),
            los.get(),
            built.as_nanos(),
            ray_ns.get(),
            total - built.as_nanos() - ray_ns.get(),
        );
    }
    (total, built.as_nanos(), los.get())
}

#[test]
#[ignore = "small in-memory A/B; same real rays, actor positions and observer order"]
fn vector_acquisition_pairs() {
    for (n, items, occluded) in [
        (1, 5, false),
        (11, 187, false),
        (67, 997, false),
        (67, 997, true),
    ] {
        let mut state = populate(n, items);
        let observers: Vec<_> = state
            .entities
            .slots()
            .filter(|&slot| matches!(state.entities.body(slot).kind, EntityKind::Mob { .. }))
            .collect();
        let players = targets(&state);
        if occluded {
            // Unfolded opaque strips cause both near misses and longer failed rays.
            for x in (0..64).step_by(4) {
                for z in 0..64 {
                    state.world.set_block(x, 65, z, state.registry.states.stone);
                }
            }
        }
        let mut expected = Vec::with_capacity(observers.len());
        let mut actual = Vec::with_capacity(observers.len());
        let (_, _, old_rays) = sense::<true>(&state, &players, &observers, false, &mut expected);
        let (_, _, new_rays) = sense::<true>(&state, &players, &observers, true, &mut actual);
        assert!(new_rays <= old_rays);
        assert_eq!(actual, expected);
        let hits = expected.iter().filter(|target| target.is_some()).count();
        for pair in 0..4 {
            for candidate in [pair % 2 == 0, pair % 2 != 0] {
                let (total, build, rays) =
                    sense::<false>(&state, &players, &observers, candidate, &mut actual);
                assert_eq!(actual, expected);
                eprintln!(
                    "ACQUIRE players={n} occluded={occluded} pair={pair} candidate={candidate} observers={} hits={hits} rays={rays} build_ns={build} total_ns={total}",
                    observers.len(),
                );
            }
        }
    }
}
