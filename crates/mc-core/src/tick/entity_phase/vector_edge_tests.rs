use super::*;
use mc_target_grid::TargetGrid;

#[test]
fn vector_visibility_uses_table_ties_across_chunks_and_tests_each_ray_at_most_once() {
    let from = [0.5, 64.0, 0.5];
    let mut targets = vec![
        (EntityId(1), [16.5, 64.0, 0.5]),
        (EntityId(2), [-15.5, 64.0, 0.5]),
        (EntityId(3), [0.5, 64.0, 1.5]),
    ];
    targets.extend((4..=33).map(|id| (EntityId(id), [14.5, 64.0, 14.5])));
    let mut batch = TargetGrid::indexed(&targets);
    batch.batch(std::iter::once((from, 16.0)));
    // Generic calls must keep chunk order, even when it is the reverse of
    // both table order and distance order.
    let mut visited = Vec::new();
    let result = batch.nearest(from, 16.0, |&(id, _)| {
        visited.push(id);
        Some(1.0)
    });
    let mut expected = vec![EntityId(2), EntityId(3)];
    expected.extend((4..=33).map(EntityId));
    expected.push(EntityId(1));
    assert_eq!(visited, expected);
    assert_eq!(result, Some((0, 1.0)));

    let calls = std::cell::RefCell::new(Vec::new());
    let visible = |&(id, _): &mc_target_grid::Target| {
        calls.borrow_mut().push(id);
        id != EntityId(3)
    };
    let mut best = None;
    batch.consider_visible(&mut best, from, 16.0, visible);
    assert_eq!(best, Some((targets[0], 16.0)));
    assert_eq!(*calls.borrow(), [EntityId(3), EntityId(1)]);
    let previous = Some(((EntityId(99), targets[1].1), 16.0));
    let mut chain = previous;
    batch.consider_visible(&mut chain, from, 16.0, |t| t.0 != EntityId(3));
    assert_eq!(chain, previous);
    for grid in [
        TargetGrid::linear(&targets),
        TargetGrid::indexed(&targets),
        batch,
    ] {
        for reach in [16.0, 17.0] {
            let mut chosen = None;
            grid.consider_visible(&mut chosen, from, reach, |t| t.0 != EntityId(3));
            assert_eq!(chosen, best);
        }
        let mut chosen = None;
        grid.consider_visible(&mut chosen, from, 16.0_f64.next_down(), |t| {
            t.0 != EntityId(3)
        });
        assert!(chosen.is_none());
    }
}

#[test]
fn vector_visibility_matches_scalar_unordered_values_infinities_and_tail_sizes() {
    // A squared-distance shortcut would reject the first, whereas exact
    // sqrt rounds both scores to 1 and preserves the earlier table entry.
    let mut ties = vec![(EntityId(9), [9.0; 3]); 8];
    ties[0] = (EntityId(1), [1.0, 2.0_f64.powi(-26), 0.0]);
    ties[7] = (EntityId(2), [1.0, 0.0, 0.0]);
    let mut batch = TargetGrid::indexed(&ties);
    batch.batch(std::iter::once(([0.0; 3], 1.0)));
    let mut result = None;
    batch.consider_visible(&mut result, [0.0; 3], 1.0, |_| true);
    assert_eq!(result, Some((ties[0], 1.0)));
    for count in [7, 8, 9, 127, 128, 129] {
        let mut table: Vec<_> = (0..count)
            .map(|i| (EntityId(i), [1.0, f64::NAN, 1.0]))
            .collect();
        table[0].1 = [-0.0, f64::INFINITY, 0.0];
        table.last_mut().unwrap().1 = [-0.0, 0.0, 0.0];
        let mut batch = TargetGrid::indexed(&table);
        batch.batch(std::iter::once(([0.0; 3], f64::INFINITY)));
        let scalar = TargetGrid::linear(&table);
        for (from, range, reject_last) in [
            ([0.0; 3], -0.0, false),
            ([0.0; 3], f64::NAN, false),
            ([f64::NAN, 0.0, 0.0], 1.0, false),
            ([0.0; 3], f64::INFINITY, true),
            ([f64::INFINITY, 0.0, 0.0], f64::INFINITY, false),
        ] {
            let accepts = |t: &mc_target_grid::Target| !reject_last || t.0 != EntityId(count - 1);
            let expected = scalar
                .nearest_within(from, range, accepts)
                .map(|(idx, distance)| (table[idx].0, distance.to_bits()));
            let mut answer = None;
            batch.consider_visible(&mut answer, from, range, accepts);
            assert_eq!(answer.map(|((id, _), d)| (id, d.to_bits())), expected);
        }
    }
}

#[test]
fn vector_pickup_mask_matches_callback_order_and_rejects_a_disappeared_slot() {
    let mut state = populate(67, 66);
    let players = targets(&state);
    let items: Vec<_> = state.entities.item_slots().collect();
    for &(id, _) in &players {
        let slot = state.entities.slot_of(id).unwrap();
        state.entities.set_pos(slot, [0.0; 3]);
    }
    for (i, &slot) in items.iter().enumerate() {
        state.entities.body_mut(slot).pickup_delay = 0;
        let pos = match i {
            8 => [f64::NAN, 0.0, 0.0],
            64 => [0.0, f64::NAN, 0.0],
            65 => [0.0, 0.0, -0.0],
            _ => [f64::INFINITY, 0.0, 0.0],
        };
        state.entities.set_pos(slot, pos);
    }
    let wanted = state.entities.body(items[64]).id;
    for (n, count) in [
        (1, 65),
        (11, 66),
        (31, 66),
        (32, 63),
        (32, 64),
        (33, 65),
        (67, 66),
    ] {
        let calls = std::cell::RefCell::new(Vec::new());
        let mut intents = Vec::new();
        collect_pickup_intents_from(
            state.entities.bodies(),
            state.entities.positions(),
            state.entities.player_slots().take(n),
            state.entities.item_slots().take(count),
            |p, item| {
                calls.borrow_mut().push((p, item));
                item == wanted
            },
            &state.seq_counter,
            &mut intents,
        );
        let mut expected = Vec::new();
        for &(p, _) in &players[..n] {
            expected.push((p, state.entities.body(items[8]).id));
            if count > 64 {
                expected.push((p, wanted));
            }
        }
        assert_eq!(calls.into_inner(), expected);
        assert_eq!(intents.len(), if count > 64 { n } else { 0 });
        if count > 64 {
            assert_eq!(
                pickups(&intents),
                players[..n]
                    .iter()
                    .map(|p| (p.0, wanted))
                    .collect::<Vec<_>>()
            );
        }
        if n == 67 {
            assert!(state.merge_pickups.is_empty());
            let survivor = state.entities.body(items[65]).id;
            state.remove_entity(items[64]);
            assert_eq!(state.merge(&mut intents), 0);
            assert!(state.merge_pickups.is_empty());
            let (_, events, _, _) = state.commit_merge_effects();
            assert!(
                !events
                    .iter()
                    .any(|e| matches!(e, crate::boundary::EntityEvent::Pickup { .. }))
            );
            assert!(state.entities.slot_of(survivor).is_some());
            assert!(
                state
                    .players
                    .values()
                    .all(|p| p.inventory.slots[0].is_empty())
            );
        }
    }
}

#[test]
fn vector_pickup_uses_unordered_actor_coordinates_like_scalar() {
    let mut state = populate(33, 65);
    let players = targets(&state);
    for &(id, _) in &players {
        let slot = state.entities.slot_of(id).unwrap();
        state.entities.set_pos(slot, [f64::NAN, 64.0, 0.5]);
    }
    let mut intents = Vec::new();
    collect_pickup_intents(&state, &mut intents);
    let expected = pickup_reference(&state).0;
    assert_eq!(expected.len(), players.len());
    assert_eq!(pickups(&intents), expected);
}

#[test]
fn vector_chaser_rejects_hidden_nearest_and_rechecks_pending_edits_and_absence() {
    let mut state = scene(11);
    let mob = state
        .entities
        .slots()
        .find(|&slot| matches!(state.entities.body(slot).kind, EntityKind::Mob { .. }))
        .unwrap();
    let actor = state.entities.body(mob).id;
    let players = targets(&state);
    for (index, &(id, _)) in players.iter().enumerate() {
        let slot = state.entities.slot_of(id).unwrap();
        let pos = match index {
            0 => [2.5, 64.0, 0.5],
            1 => [0.5, 64.0, 4.5],
            2 => [-3.5, 64.0, 0.5],
            _ => [15.5, 64.0, 15.5],
        };
        state.entities.set_pos(slot, pos);
    }
    state.world.set_block(1, 65, 0, state.registry.states.stone);
    run_entity_phase(&mut state, true);
    assert_eq!(
        state.hostile.targets[&actor].id, players[1].0,
        "equal visible distances use table order"
    );
    state.players.get_mut(&players[1].0).unwrap().game_mode = crate::commands::GameMode::Creative;
    state.world.set_block(1, 65, 0, state.registry.states.air);
    state.tick += 1;
    run_entity_phase(&mut state, true);
    assert_eq!(
        state.hostile.targets[&actor].id, players[0].0,
        "opening exists in the pending overlay"
    );
    for &(id, _) in &players {
        state.players.get_mut(&id).unwrap().game_mode = crate::commands::GameMode::Creative;
    }
    state.tick += 1;
    run_entity_phase(&mut state, true);
    assert!(
        !state.hostile.targets.contains_key(&actor),
        "a now-empty table cannot retain a hit"
    );
}

#[test]
fn vector_pickup_retains_slot_priority_strict_edges_capacity_and_tail_after_compaction() {
    let mut state = populate(35, 83);
    let players = targets(&state);
    let items: Vec<_> = state
        .entities
        .item_slots()
        .map(|slot| state.entities.body(slot).id)
        .collect();
    let apple = state
        .registry
        .items
        .id_of(&mc_data::Identifier::parse("minecraft:apple").unwrap())
        .unwrap();
    for (i, &(id, _)) in players.iter().enumerate() {
        let slot = state.entities.slot_of(id).unwrap();
        state.entities.set_pos(slot, [0.0; 3]);
        state.seq_counter.insert(id, (17 * i) as u32);
    }
    for (i, &id) in items.iter().enumerate() {
        let slot = state.entities.slot_of(id).unwrap();
        state.entities.body_mut(slot).pickup_delay = 0;
        let pos = match i {
            0 => {
                state.entities.body_mut(slot).alive = false;
                [0.0; 3]
            }
            1 => {
                state.entities.body_mut(slot).pickup_delay = 1;
                [0.0; 3]
            }
            81 => [0.0, -0.749, 0.0],
            82 => [-1.424, 2.299, 1.424],
            _ => [
                [-1.425, 0.0, 0.0],
                [0.0, 2.3, 0.0],
                [0.0, 0.0, 1.425],
                [0.0, -0.75, 0.0],
            ][i % 4],
        };
        state.entities.set_pos(slot, pos);
    }
    for stack in &mut state
        .players
        .get_mut(&players[0].0)
        .unwrap()
        .inventory
        .slots
    {
        *stack = mc_data::ItemStack::new(apple, 64);
    }
    let mut intents = Vec::new();
    for expected in [items[81], items[82]] {
        intents.clear();
        collect_pickup_intents(&state, &mut intents);
        let hits = pickups(&intents);
        assert_eq!(hits, pickup_reference(&state).0);
        assert_eq!(hits.len(), players.len() - 1);
        assert!(
            hits.iter()
                .all(|&(actor, item)| actor != players[0].0 && item == expected)
        );
        for intent in &intents {
            assert_eq!(intent.seq, state.seq_counter[&intent.actor]);
            assert_eq!(intent.footprint.entity_reads, [intent.actor]);
            assert_eq!(intent.footprint.item_take, Some(expected));
        }
        if expected == items[81] {
            let slot = state.entities.slot_of(items[7]).unwrap();
            state.remove_entity(slot);
        }
    }
    // The first eligible claimant loses inventory capacity after the scan.
    for stack in &mut state
        .players
        .get_mut(&players[1].0)
        .unwrap()
        .inventory
        .slots
    {
        *stack = mc_data::ItemStack::new(apple, 64);
    }
    intents.reverse();
    assert_eq!(state.merge(&mut intents), 1);
    let (_, events, _, removed) = state.commit_merge_effects();
    assert!(removed.contains(&items[82]));
    assert!(events.iter().any(|event| matches!(
        event,
        crate::boundary::EntityEvent::Pickup { item, collector, count: 1 }
            if *item == items[82] && *collector == players[2].0
    )));
    assert!(state.entities.slot_of(items[81]).is_some());
}
