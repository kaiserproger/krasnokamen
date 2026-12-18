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
