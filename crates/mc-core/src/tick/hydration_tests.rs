use crate::bees::tests::{POS, place, state};
use crate::boundary::ChunkPos;

#[test]
fn scheduled_work_from_a_chunk_without_block_entities_keeps_its_deadline() {
    let mut state = state(None);
    let column = ChunkPos { x: 1, z: 0 };
    let pos = mc_world::BlockPos {
        x: 17,
        y: 201,
        z: 4,
    };
    let repeater = mc_data::Identifier::parse("minecraft:repeater").unwrap();
    let mut chunk = mc_world::Chunk::empty(
        column,
        mc_world::BlockStateId(state.registry.states.air),
        mc_data::Identifier::parse("minecraft:plains").unwrap(),
    );
    let block = state.registry.blocks.block(&repeater).unwrap().default;
    chunk.set_block(1, pos.y, 4, block);
    chunk.load_scheduled_block_ticks(vec![mc_world::ScheduledBlockTick::new(
        pos,
        repeater.clone(),
        7,
        0,
    )]);
    state.world.admit_prebuilt_test_chunk(chunk);
    state.tick = 100;

    super::sync_chunk_block_entities(&mut state);
    state.world.mark_block_entity_dirty(pos);
    state.tick += 1;
    super::sync_chunk_block_entities(&mut state);
    assert!(state.block_ticks.drain_ready(106, 1, |_| true).is_empty());
    let due = state.block_ticks.drain_ready(107, 1, |_| true);
    assert_eq!(due.len(), 1);
    assert_eq!(due[0].pos, pos);
    assert_eq!(due[0].block, repeater);
    assert!(state.block_ticks.drain_ready(200, 1, |_| true).is_empty());
}

/// A corrupt record installed in a resident chunk (the setter marks the chunk
/// for hydration) must unload that chunk with a load error, never crash the
/// tick thread (formerly `panic!`/`expect` or a silent skip in each owner).
#[test]
fn corrupt_block_entity_rejects_its_chunk_instead_of_panicking() {
    for block in [
        "jukebox",
        "crafter",
        "oak_shelf",
        "beacon",
        "lectern",
        "campfire",
        "brewing_stand",
        "hopper",
        "decorated_pot",
    ] {
        let mut state = state(None);
        place(&mut state, POS, &format!("minecraft:{block}"));
        let cell = (POS.x, POS.y, POS.z);
        state.jukeboxes.remove(&cell);
        state.crafters.remove(&cell);
        state.lecterns.remove(&cell);
        state.campfires.remove(&cell);
        state.brewing.remove(&cell);
        state.block_entities.remove(&cell);
        state
            .world
            .set_opaque_block_entity(POS, Some(vec![mc_nbt::tag_type::COMPOUND]));
        super::sync_chunk_block_entities(&mut state);
        let chunk = ChunkPos {
            x: POS.x.div_euclid(16),
            z: POS.z.div_euclid(16),
        };
        assert!(!state.world.has_chunk(chunk.x, chunk.z), "{block}");
        assert!(state.world.load_error(chunk).is_some(), "{block}");
    }
}

#[test]
fn corrupt_target_block_entities_are_rejected_before_ticks() {
    for block in [
        "jukebox",
        "oak_shelf",
        "chiseled_bookshelf",
        "crafter",
        "conduit",
        "beacon",
        "sculk_shrieker",
    ] {
        let mut state = state(None);
        place(&mut state, POS, &format!("minecraft:{block}"));
        let chunk = ChunkPos {
            x: POS.x.div_euclid(16),
            z: POS.z.div_euclid(16),
        };
        state
            .world
            .set_opaque_block_entity(POS, Some(vec![mc_nbt::tag_type::COMPOUND]));
        crate::tick::run_tick(&mut state, &[]);
        assert!(!state.world.has_chunk(chunk.x, chunk.z), "{block}");
        assert!(state.world.load_error(chunk).is_some(), "{block}");
        for _ in 0..80 {
            crate::tick::run_tick(&mut state, &[]);
        }
        assert!(!state.world.has_chunk(chunk.x, chunk.z), "{block}");
        assert!(state.world.load_error(chunk).is_some(), "{block}");
    }
}

/// A write path that skips hydration leaves its record in a resident chunk and
/// a runtime reader meets it first: the reader must refuse the chunk like
/// hydration does instead of panicking the tick thread.
#[test]
fn runtime_readers_refuse_the_chunk_of_an_unvalidated_record() {
    for block in [
        "conduit",
        "beacon",
        "sculk_shrieker",
        "sculk_sensor",
        "sculk_catalyst",
    ] {
        let mut state = state(None);
        place(&mut state, POS, &format!("minecraft:{block}"));
        let chunk = ChunkPos {
            x: POS.x.div_euclid(16),
            z: POS.z.div_euclid(16),
        };
        state.tick = 80;
        state.refresh_active_chunks(state.tick + 1);
        state
            .world
            .set_opaque_block_entity(POS, Some(vec![mc_nbt::tag_type::COMPOUND]));
        match block {
            "conduit" => crate::conduit::run(&mut state, &mut Vec::new()),
            "beacon" => crate::beacon::run(&mut state),
            "sculk_shrieker" => crate::shrieker::changed(&mut state, POS),
            _ => crate::sculk::changed(&mut state, POS),
        }
        assert!(!state.world.has_chunk(chunk.x, chunk.z), "{block}");
        assert!(state.world.load_error(chunk).is_some(), "{block}");
    }
}
