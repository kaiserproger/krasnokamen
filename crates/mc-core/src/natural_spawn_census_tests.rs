use super::*;

const OBSERVERS: [[f64; 3]; 3] = [
    [-120.0, 65.0, 8.0],
    [-120.0001, 65.0, 8.0],
    [72.0, 65.0, 8.0],
];
const HOLE: ChunkPos = ChunkPos { x: 0, z: 5 };
const CHARGED: [f64; 3] = [8.5, 65.0, 80.0];

fn populate(state: &mut TickState) -> [EntityId; 2] {
    state.day_time = 6_000;
    // Interleave charged cells across job boundaries, including a dead row
    // and a persistent mob. Only x=0 is warped forest in this fixture.
    mob(state, "enderman", CHARGED);
    mob(state, "cow", [-4096.0, 65.0, 1.0]);
    mob(state, "enderman", [8.5, 65.0, 0.0]);
    mob(state, "enderman", [9.5, 65.0, 81.0]);
    mob(state, "enderman", [9.5, 65.0, -0.01]);
    let dead = mob(state, "enderman", [9.5, 65.0, 84.0]);
    state.entities.set_half_width(dead, 128.0);
    state.entities.body_mut(dead).alive = false;
    let kept = mob(state, "enderman", [11.5, 65.0, 81.0]);
    state.entities.row_mut(kept).persistent = true;
    let stone = state
        .registry
        .items
        .id_of(&mc_data::Identifier::parse("minecraft:stone").unwrap())
        .unwrap();
    [7.5, 8.5].map(|x| {
        crate::tick::spawn_item_entity(state, [x, 65.0, 8.0], mc_data::ItemStack::new(stone, 1))
    })
}

fn pack(state: &mut TickState) -> (usize, u64, ChangeSet) {
    let mut rng = Rng(42);
    let mut changes = ChangeSet::default();
    let births = spawn_group_in_column(
        state,
        &OBSERVERS,
        [-32, 0],
        MobCategory::Creature,
        1,
        &mut rng,
        &mut changes,
    );
    (births, rng.0, changes)
}

fn rebuild_across_hole() {
    let [mut actual, mut reference] = pair();
    let [a, b] = populate(&mut actual);
    populate(&mut reference);
    let keep = crate::world::chunks_in_radius(ChunkPos { x: 0, z: 0 }, 4)
        .into_iter()
        .map(|pos| (pos, 0))
        .collect();
    for (stage, cutoff) in [usize::MAX, 0, 0, usize::MAX].into_iter().enumerate() {
        let resident = stage % 2 == 1;
        for state in [&mut actual, &mut reference] {
            state.tick = (stage / 2) as u64;
            if resident {
                state
                    .world
                    .ensure_blocking(&[(HOLE, 0)].into_iter().collect());
            } else if stage == 2 {
                // Admission bakes light. Acknowledge its exact revision before
                // evicting the otherwise clean in-memory column.
                let revision = state.world.storage_revision(HOLE);
                state.world.mark_flushed(&[(HOLE, revision)]);
                assert_eq!(state.world.evict_outside(&keep), vec![HOLE]);
                // Swap the later tied item ahead of the earlier one.
                state.remove_entity(EntitySlot(1));
            }
            assert_eq!(state.world.has_chunk(HOLE.x, HOLE.z), resident);
            assert!(!state.world.is_active(HOLE.x, HOLE.z));
        }
        let counts = census_with(&mut actual, &OBSERVERS, cutoff, 2);
        assert_eq!(counts, old_census(&mut reference, &OBSERVERS));
        assert_census(&actual, &reference);
        assert_eq!(counts[0], if resident { 4 } else { 2 });
        let census = &actual.spawn_census;
        assert!(census.max_half_width < 1.0);
        assert!(census.overlaps(&actual.entities, CHARGED, 0.3, 1.8));
        assert!(!census.overlaps(&actual.entities, [9.5, 65.0, 84.0], 0.3, 1.8));
        assert_eq!(census.local_count(0, 0), 1); // exactly 128 blocks
        assert_eq!(census.local_count(1, 0), 0);
        assert_eq!(
            crate::dimensions::spawning::admitted(&actual, "minecraft:enderman", CHARGED),
            !resident
        );
        // Equal-distance items use encounter order, not ascending IDs.
        let targets = census.nearby_entities([8.0, 65.0, 8.0], 32.0);
        let expected = if stage < 2 { [a, b] } else { [b, a] };
        assert!(targets.filter(|&id| id == a || id == b).eq(expected));
    }
    let (n, rng, changes) = pack(&mut actual);
    let (old_n, old_rng, old_changes) = pack(&mut reference);
    assert_eq!(n, 1);
    assert_eq!((n, rng), (old_n, old_rng));
    assert_state(&actual, &reference, &changes, &old_changes);
    assert_census(&actual, &reference);
    // Re-read a charged row after vertical and horizontal motion within
    // the resident chunk, and retain the just-admitted pack member once.
    for state in [&mut actual, &mut reference] {
        state.entities.set_pos(EntitySlot(0), [10.25, 66.0, 82.5]);
    }
    census(&mut actual, &OBSERVERS);
    old_census(&mut reference, &OBSERVERS);
    assert_census(&actual, &reference);
}

#[test]
fn warm_census_tracks_exact_observers_and_activity_without_body_writes() {
    let [mut actual, mut reference] = pair();
    for state in [&mut actual, &mut reference] {
        mob(state, "cow", [8.5, 65., 8.5]);
    }
    let edge = OBSERVERS[0];
    let outside = OBSERVERS[1];
    let across = [-136., 65., 8.];
    for (step, players) in [
        &[edge][..],
        &[outside],
        &[edge, outside],
        &[outside, edge],
        &[across, edge],
        &[across, edge],
        &[],
        &[edge],
    ]
    .into_iter()
    .enumerate()
    {
        if step == 5 {
            for state in [&mut actual, &mut reference] {
                state
                    .world
                    .set_active_chunks([ChunkPos { x: 0, z: 0 }].into_iter().collect(), 1);
            }
        }
        visits();
        let counts = census(&mut actual, players);
        assert_eq!(visits()[0], usize::from(step == 0), "observer step {step}");
        assert_eq!(counts, old_census(&mut reference, players));
        assert_census(&actual, &reference);
        if step == 5 {
            assert_eq!(actual.spawn_census.eligible.len(), 1);
        }
    }
}

#[test]
fn stationary_caps_match_across_a_whole_window_of_changed_cells() {
    let mut actual = fixture();
    let mut reference = fixture();
    // Every changed cell is in at least one observer's local cap.
    let players = [
        [-56., 250., -56.],
        [-56., 250., 72.],
        [72., 250., -56.],
        [72., 250., 72.],
    ];
    let cells = (-8..=8).flat_map(|x| (-8..=8).map(move |z| ChunkPos { x, z }));
    let wanted = cells.clone().map(|pos| (pos, 0)).collect();
    for state in [&mut actual, &mut reference] {
        state.world.ensure_blocking(&wanted);
        state
            .world
            .set_active_chunks(cells.clone().collect(), state.tick);
        for pos in cells.clone() {
            mob(
                state,
                "cow",
                [f64::from(pos.x * 16 + 8), 250., f64::from(pos.z * 16 + 8)],
            );
        }
    }
    // Prime, apply 288 individual deltas, then flip all 289 cells, then
    // change one more contribution against the rebuilt observer windows.
    for (changes, cows) in [(0, 289), (288, 1), (289, 288), (1, 287)] {
        for state in [&mut actual, &mut reference] {
            for index in 0..changes {
                let row = state.entities.row_mut(EntitySlot(index));
                row.persistent = !row.persistent;
            }
        }
        let counts = census(&mut actual, &players);
        assert_eq!(counts[1], cows);
        assert_eq!(counts, old_census(&mut reference, &players));
        assert_census(&actual, &reference);
    }
}

#[test]
fn warm_parallel_merge_keeps_rider_claims_across_words_and_compaction() {
    let mut actual = fixture();
    let mut reference = fixture();
    let players = [[8., 250., 8.], [136., 250., 8.]];
    let destination = [24., 250., 8.];
    let passenger = EntitySlot(63);
    let vehicle = EntitySlot(64);
    for state in [&mut actual, &mut reference] {
        for _ in 0..63 {
            mob(state, "cow", [8., 250., 8.]);
        }
        assert_eq!(mob(state, "zombie", destination), passenger);
        assert_eq!(mob(state, "horse", destination), vehicle);
        mob(state, "pig", [-8., 250., 8.]);
        mob(state, "cow", [40., 250., 8.]);
    }
    for step in 0..4 {
        for state in [&mut actual, &mut reference] {
            if step == 1 {
                // Merge entrants from two jobs around two old slots; the
                // tail from the second word also replaces a first-word cow.
                let rows = &mut state.entities;
                rows.set_riders(vehicle, vec![rows.row(passenger).uuid]);
                rows.set_pos(EntitySlot(0), destination);
                rows.set_pos(EntitySlot(65), destination);
                state.remove_entity(EntitySlot(1));
            } else if step >= 2 {
                // No vehicle write: only its renewed subscription can see this.
                state.entities.body_mut(passenger).alive = step == 3;
            }
        }
        let counts = census_with(&mut actual, &players, 0, 7);
        assert_eq!(counts[1], [66, 64, 65, 64][step]);
        assert_eq!(counts, old_census(&mut reference, &players));
        assert_census(&actual, &reference);
    }
}

#[test]
fn falling_distance_dirties_checkpoint_and_motion_but_not_wire_journal_or_census() {
    let mut state = fixture();
    let old = [1.5, 254., 1.5];
    let new = [1.5, 252.75, 1.5];
    let slot = mob(&mut state, "cow", old);
    state.entities.set_ground(slot, false);
    let players = [[8., 250., 8.]];
    let counts = census(&mut state, &players);
    let rows = &mut state.entities;
    rows.prepare_motion_hints(&state.registry);
    rows.checkpoint_captured(state.tick);
    rows.checkpoint_acknowledged(state.tick);
    rows.take_touched();
    let _ = rows.views();
    assert_eq!(rows.dirty_ids_len_for_test(), 0);
    assert_eq!(rows.checkpoint_changed_slots().next(), None);

    // Isolate distance growth from the position write's own wire mark.
    assert_eq!(
        crate::mob_fall::after_move(&mut state, slot, old, new, false, false, false),
        (0., false)
    );
    let rows = &state.entities;
    assert_eq!(rows.row(slot).controls.fall_distance, 1.25);
    assert!(rows.checkpoint_changed_slots().eq([slot]));
    assert_eq!(rows.dirty_ids_len_for_test(), 1);
    assert!(rows.touched_ids().is_empty());
    assert_eq!(rows.pending_wire_changes().next(), None);
    visits();
    assert_eq!(census(&mut state, &players), counts);
    assert_eq!(visits()[0], 0);
}

#[test]
fn census_preserves_charges_caps_and_target_order_across_reentry() {
    for threads in [1, 4] {
        rayon::ThreadPoolBuilder::new()
            .num_threads(threads)
            .build()
            .unwrap()
            .install(rebuild_across_hole);
    }
}
