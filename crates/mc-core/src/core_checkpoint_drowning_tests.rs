use super::*;

#[test]
fn checkpoint_drowning_clock_reopens_then_converts_with_one_equipment_owner() {
    use crate::entity_life::drowning::Drowning;
    let directory = tempfile::tempdir().unwrap();
    let mut world = World::new(directory.path());
    world.tick(|state| {
        state.world.ensure_blocking(
            &[(mc_world::ChunkPos { x: 0, z: 0 }, 0)]
                .into_iter()
                .collect(),
        );
        state.tickets.insert(
            "drowning-test".into(),
            (mc_world::ChunkPos { x: 0, z: 0 }, 0),
        );
        state.refresh_active_chunks(state.tick);
        state.world.set_block(4, 81, 4, state.registry.states.water);
        state.world.fold_overlay();
    });
    let old = world.spawn("minecraft:zombie", [4.5, 80.0, 4.5]);
    let old_slot = slot(&world.state, old);
    let old_uuid = world.state.entities.row(old_slot).uuid;
    let sword = mc_data::ItemStack::new(
        world
            .state
            .registry
            .items
            .id_of(&mc_data::Identifier::parse("minecraft:golden_sword").unwrap())
            .unwrap(),
        1,
    );
    {
        let row = world.state.entities.row_mut(old_slot);
        row.persistent = true;
        row.controls.no_gravity = true;
        row.entity_life.drowning = Some(Box::new(Drowning {
            in_water: 600,
            remaining: Some(22),
            immersed: true,
        }));
        Arc::make_mut(&mut row.appearance).equipment[0] = Some(sword.clone());
        crate::entity_life::drowning::sync_appearance(row);
    }
    world.checkpoint();
    world = world.crash();
    let slot = world.state.entities.slot_of_uuid(old_uuid).unwrap();
    assert_eq!(
        world
            .state
            .entities
            .row(slot)
            .entity_life
            .drowning
            .as_deref()
            .unwrap()
            .remaining,
        Some(22)
    );
    assert!(
        world
            .state
            .entities
            .row(slot)
            .appearance
            .extra
            .iter()
            .any(|(index, value)| *index == 18
                && *value == mc_data::entity_data_value::EntityDataValue::Boolean(true))
    );
    world.state.world.ensure_blocking(
        &[(mc_world::ChunkPos { x: 0, z: 0 }, 0)]
            .into_iter()
            .collect(),
    );
    world.state.tickets.insert(
        "drowning-test".into(),
        (mc_world::ChunkPos { x: 0, z: 0 }, 0),
    );
    world.state.refresh_active_chunks(world.state.tick);
    assert!(world.state.world.is_active(0, 0));
    assert_eq!(
        world.state.world.block_at(4, 81, 4),
        Some(world.state.registry.states.water)
    );
    for _ in 0..20 {
        world.tick(|_| {});
    }
    // Restart from the sparse WAL without taking another checkpoint. The
    // active-chunk clock must reconstruct the unjournaled countdown ticks.
    let last_tick = world.state.tick;
    let config = world.config.clone();
    drop(world);
    world = World::open(config);
    assert_eq!(world.state.tick, last_tick);
    let slot = world.state.entities.slot_of_uuid(old_uuid).unwrap();
    assert_eq!(
        world
            .state
            .entities
            .row(slot)
            .entity_life
            .drowning
            .as_ref()
            .unwrap()
            .remaining,
        Some(2)
    );
    world.state.world.ensure_blocking(
        &[(mc_world::ChunkPos { x: 0, z: 0 }, 0)]
            .into_iter()
            .collect(),
    );
    world.state.tickets.insert(
        "drowning-test".into(),
        (mc_world::ChunkPos { x: 0, z: 0 }, 0),
    );
    world.state.refresh_active_chunks(world.state.tick);
    for _ in 0..3 {
        world.tick(|_| {});
    }
    assert!(world.state.entities.slot_of_uuid_any(old_uuid).is_none());
    let drowned = type_id(&world.state, "minecraft:drowned");
    let new_slot = world.state.entities.mob_slots(drowned).next().unwrap();
    let new_uuid = world.state.entities.row(new_slot).uuid;
    assert_eq!(
        world.state.entities.row(new_slot).appearance.equipment[0],
        Some(sword.clone())
    );
    // Ordinary mob motion is checkpoint-only, so this test compares custody
    // after the WAL reopen rather than demanding a transient velocity match.
    let last_tick = world.state.tick;
    let config = world.config.clone();
    drop(world);
    world = World::open(config);
    assert_eq!(world.state.tick, last_tick);
    assert!(world.state.entities.slot_of_uuid_any(old_uuid).is_none());
    let slot = world.state.entities.slot_of_uuid(new_uuid).unwrap();
    assert_eq!(
        world.state.entities.row(slot).appearance.equipment[0],
        Some(sword)
    );
}

#[test]
fn checkpoint_drowning_sparse_tail_replays_without_intermediate_reopen() {
    use crate::entity_life::drowning::Drowning;
    let directory = tempfile::tempdir().unwrap();
    let mut world = World::new(directory.path());
    world.tick(|state| {
        state.world.ensure_blocking(
            &[(mc_world::ChunkPos { x: 0, z: 0 }, 0)]
                .into_iter()
                .collect(),
        );
        state.tickets.insert(
            "drowning-test".into(),
            (mc_world::ChunkPos { x: 0, z: 0 }, 0),
        );
        state.refresh_active_chunks(state.tick);
        for x in [4, 8] {
            state.world.set_block(x, 81, 4, state.registry.states.water);
        }
        state.world.fold_overlay();
    });
    let warm = world.spawn("minecraft:zombie", [4.5, 80.0, 4.5]);
    let converting = world.spawn("minecraft:zombie", [8.5, 80.0, 4.5]);
    let mut cases = Vec::new();
    for (id, initial, expected) in [
        (
            warm,
            Drowning {
                in_water: 199,
                remaining: None,
                immersed: true,
            },
            Drowning {
                in_water: 220,
                remaining: None,
                immersed: true,
            },
        ),
        (
            converting,
            Drowning {
                in_water: 600,
                remaining: Some(101),
                immersed: true,
            },
            Drowning {
                in_water: 600,
                remaining: Some(80),
                immersed: true,
            },
        ),
    ] {
        let slot = slot(&world.state, id);
        let row = world.state.entities.row_mut(slot);
        row.persistent = true;
        row.controls.no_gravity = true;
        row.speed = 0.0;
        row.entity_life.drowning = Some(Box::new(initial));
        crate::entity_life::drowning::sync_appearance(row);
        cases.push((row.uuid, expected));
    }
    // Journal spawn before the checkpoint, so the tail cannot mask a lost
    // checkpoint anchor with a queued full entity image.
    world.tick(|_| {});
    world.checkpoint();
    for _ in 0..20 {
        world.tick(|_| {});
    }
    for (uuid, expected) in &cases {
        let slot = world.state.entities.slot_of_uuid(*uuid).unwrap();
        assert_eq!(
            world
                .state
                .entities
                .row(slot)
                .entity_life
                .drowning
                .as_deref(),
            Some(expected)
        );
    }
    let last_tick = world.state.tick;
    let config = world.config.clone();
    drop(world);
    world = World::open(config);
    assert_eq!(world.state.tick, last_tick);
    for (uuid, expected) in &cases {
        let slot = world.state.entities.slot_of_uuid(*uuid).unwrap();
        assert_eq!(
            world
                .state
                .entities
                .row(slot)
                .entity_life
                .drowning
                .as_deref(),
            Some(expected)
        );
    }
}
