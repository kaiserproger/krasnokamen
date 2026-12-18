//! Small constant-work comparisons. Use the same fixture and iteration counts on both trees.
use super::*;
use std::cell::Cell;
use std::time::Instant;

#[path = "vector_ab_tests.rs"]
mod ab;
#[path = "vector_edge_tests.rs"]
mod edge;

fn populate(players: usize, items: usize) -> TickState {
    let mut state = scene(players as u64);
    let slots: Vec<_> = state.entities.player_slots().collect();
    for (i, slot) in slots.into_iter().enumerate() {
        let pos = [3.5 + (i % 9) as f64 * 7.0, 64.0, 3.5 + (i / 9) as f64 * 7.0];
        state.entities.set_pos(slot, pos);
    }
    let apple = state
        .registry
        .items
        .id_of(&mc_data::Identifier::parse("minecraft:apple").unwrap())
        .unwrap();
    for i in 0..items {
        let pos = [
            0.5 + (i % 32) as f64 * 2.0,
            64.0,
            0.5 + (i / 32) as f64 * 2.0,
        ];
        let id = spawn_item_entity(&mut state, pos, mc_data::ItemStack::new(apple, 1));
        let slot = state.entities.slot_of(id).unwrap();
        state.entities.body_mut(slot).pickup_delay = u32::from(i % 11 == 0);
    }
    state
}

fn targets(state: &TickState) -> Vec<mc_target_grid::Target> {
    state
        .entities
        .player_slots()
        .map(|slot| (state.entities.body(slot).id, state.entities.pos(slot)))
        .collect()
}

// A scalar first-fit oracle in slot order, independent of the broad phase.
fn pickup_reference(state: &TickState) -> (Vec<(EntityId, EntityId)>, usize) {
    let mut pairs = 0;
    let mut hits = Vec::new();
    for player in state.entities.player_slots() {
        let actor = state.entities.body(player);
        if !actor.alive || state.entity_session_locked(actor.id) {
            continue;
        }
        let [x, y, z] = state.entities.pos(player);
        for slot in state.entities.item_slots() {
            let item = state.entities.body(slot);
            if !item.alive || item.pickup_delay != 0 {
                continue;
            }
            pairs += 1;
            let [a, b, c] = state.entities.pos(slot);
            if (x - a).abs() >= 1.425 || (z - c).abs() >= 1.425 || b - y <= -0.75 || b - y >= 2.3 {
                continue;
            }
            if state.can_pickup_item(actor.id, item.id) {
                hits.push((actor.id, item.id));
                break;
            }
        }
    }
    (hits, pairs)
}

fn pickups(intents: &[Intent]) -> Vec<(EntityId, EntityId)> {
    intents
        .iter()
        .filter_map(|intent| match intent.kind {
            IntentKind::PickupItem { item, .. } => Some((intent.actor, item)),
            _ => None,
        })
        .collect()
}

#[test]
#[ignore = "paired, bounded sensor and pickup profile"]
fn vector_work_profile() {
    for (n, items) in [(1, 5), (11, 187), (67, 997)] {
        let mut state = populate(n, items);
        let players = targets(&state);
        let observers: Vec<_> = state
            .entities
            .slots()
            .filter(|&s| matches!(state.entities.body(s).kind, EntityKind::Mob { .. }))
            .collect();
        let queries = || {
            observers.iter().map(|&s| {
                (
                    state.entities.pos(s),
                    f64::from(state.entities.row(s).sight_range),
                )
            })
        };
        let start = Instant::now();
        let mut grid = mc_target_grid::TargetGrid::for_consumers(&players, observers.len());
        grid.batch(queries());
        let setup = start.elapsed();
        let los = Cell::new(0);
        let mut chosen = Vec::with_capacity(observers.len());
        let start = Instant::now();
        for (&slot, (from, reach)) in observers.iter().zip(queries()) {
            let mut best = None;
            grid.consider_visible(&mut best, from, reach, |&(id, _)| {
                los.set(los.get() + 1);
                crate::hostile::sees(
                    &state.world,
                    &state.registry,
                    &state.entities,
                    slot,
                    state.entities.slot_of(id).unwrap(),
                )
            });
            chosen.push(best);
        }
        let sense = start.elapsed();
        let (reference, pairs) = pickup_reference(&state);
        let mut out = Vec::new();
        let start = Instant::now();
        for _ in 0..64 {
            out.clear();
            collect_pickup_intents(std::hint::black_box(&state), &mut out);
            std::hint::black_box(&out);
        }
        let pickup = start.elapsed();
        assert_eq!(pickups(&out), reference);
        let start = Instant::now();
        let intents = run_entity_phase(&mut state, true);
        let elapsed = start.elapsed();
        let mut hits = 0;
        for (slot, expected) in observers.iter().zip(chosen) {
            let id = state.entities.body(*slot).id;
            let actual = state
                .hostile
                .targets
                .get(&id)
                .map(|m| ((m.id, m.last_seen), m.distance));
            assert_eq!(actual, expected, "observer={id:?}");
            hits += usize::from(expected.is_some());
        }
        eprintln!(
            "VECTOR_PROFILE players={n} mobs={} items={items} setup_ns={} sense_ns={} los={} hits={hits} scalar_pairs={pairs} pickup_ns={} pickups={} entity_ns={} commands={}",
            observers.len(),
            setup.as_nanos(),
            sense.as_nanos(),
            los.get(),
            pickup.as_nanos() / 64,
            out.len(),
            elapsed.as_nanos(),
            intents.len(),
        );
    }
}
