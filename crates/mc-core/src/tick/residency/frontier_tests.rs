use super::*;

#[test]
fn dirty_only_demands_follow_egg_override_activation_and_ack() {
    let mut state = TickState::new(
        Arc::new(CoreRegistry::load(None).unwrap()),
        crate::world::world_tests::test_world(None),
        2,
        512,
    );
    let target = BlockPos {
        x: -1,
        y: 80,
        z: -17,
    };
    let pos = ChunkPos { x: -1, z: -2 };
    let empty = state.tick_demand();
    state.world.mark_block_entity_dirty(target);
    let pin = state.tick_demand();
    assert_eq!(pin[&pos], i32::MAX);
    assert!(!empty.contains_key(&pos));
    let loaded = state.world.ensure_blocking(&pin);
    assert_eq!(loaded, [pos]);
    assert_eq!(state.world.gameplay_admissions(&pin, &loaded).1, 0);
    state.pending_egg_teleports.push((
        target,
        crate::vanilla_interact::EggTeleport {
            target,
            source: state.registry.states.stone,
            actor: EntityId(1),
            deadline_tick: state.tick + 1,
        },
    ));
    let egg = state.tick_demand();
    assert_eq!(egg[&pos], 0);
    assert!(Arc::ptr_eq(&state.tick_demand(), &egg));
    state.complete_pending_egg_teleports();
    let retired = state.tick_demand();
    assert_eq!(retired[&pos], i32::MAX);
    state
        .world
        .set_active_chunks([pos].into_iter().collect(), 1);
    let active = state.tick_demand();
    let (arrivals, ready) = state.world.gameplay_admissions(&active, &[]);
    assert_eq!(&arrivals[..ready], &[pos]);
    state.world.set_active_chunks(HashSet::default(), 2);
    let revision = state.world.storage_revision(pos);
    state.world.mark_flushed(&[(pos, revision)]);
    let cleared = state.tick_demand();
    assert!(!cleared.contains_key(&pos));
    assert_eq!(state.world.evict_outside(&cleared), [pos]);
}

#[test]
fn external_eviction_reopens_a_retired_frontier_even_with_identical_sources() {
    let mut state = TickState::new(
        Arc::new(CoreRegistry::load(None).unwrap()),
        crate::world::world_tests::test_world(None),
        2,
        512,
    );
    let pos = ChunkPos { x: 3, z: -7 };
    state.tickets.insert("portal".into(), (pos, 0));
    let want = state.tick_demand();
    assert_eq!(state.world.ensure_blocking(&want), [pos]);
    assert!(state.world.ensure(&want).is_empty());
    assert!(state.world.evict_outside(&want).is_empty());
    assert_eq!(state.world.evict_outside(&HashMap::default()), [pos]);
    let revisit = state.tick_demand();
    assert_eq!(*revisit, *want);
    assert_eq!(state.world.ensure(&revisit), [pos]);
    assert!(state.world.chunk(pos).is_some());
}
