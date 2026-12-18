use super::{test_world, wants};
use crate::fluids::FluidTicks;
use mc_world::{BlockPos, Chunk, ChunkPos, ScheduledFluidTick};

#[test]
fn late_worker_metadata_cannot_restore_consumed_fluid_after_retirement() {
    for admit_first in [false, true] {
        for resident in [false, true] {
            check_writeback(admit_first, resident);
        }
    }
}

fn check_writeback(admit_first: bool, resident: bool) {
    let dir = tempfile::tempdir().unwrap();
    let mut world = test_world(Some(dir.path().to_owned()));
    let pos = ChunkPos { x: 0, z: 0 };
    let cell = BlockPos { x: 1, y: 100, z: 1 };
    let mut original = Chunk::empty(pos, world._air, world._biome.clone());
    original.load_scheduled_fluid_ticks(vec![ScheduledFluidTick::new(
        cell,
        mc_data::Identifier::parse("minecraft:water").unwrap(),
        3,
        -1,
    )]);
    let source = world.chunk_source();
    source
        .native
        .as_ref()
        .unwrap()
        .import_chunk(0, &original, &source.blocks, &source.items)
        .unwrap();
    let want = wants(&[pos]);
    world.ensure_blocking(&want);
    world.set_active_chunks([pos].into_iter().collect(), 100);
    world.flush_dirty(&Default::default()).unwrap();
    let mut queue = FluidTicks::default();
    queue.hydrate(world.chunk(pos).unwrap(), 100);
    assert!(queue.drain(102, &world, 1, 0).is_empty());
    let due = queue.drain(103, &world, 1, 0);
    assert_eq!(due.len(), 1);
    assert_eq!((due[0].deadline, due[0].priority), (103, -1));
    queue.journal(&mut Vec::new(), 103, 0).unwrap();
    assert!(world.evict_outside(&Default::default()).contains(&pos));
    let mut capture = world.capture_dirty(&Default::default());
    world.capture_scheduled_fluid_ticks(&mut capture, &queue);
    let image = queue.capture();
    assert!(world.ensure(&want).is_empty());
    let mut worker = Some(world.loader.recv());
    if admit_first {
        let (at, ticket, result) = worker.take().unwrap();
        assert!(world.accept(at, ticket, result, &want));
    }
    world.mark_flushed(&capture.write().unwrap());
    queue.acknowledge_flushed(&image);
    queue.evict_flushed(|x, z| world.unloaded_clean(x, z));
    assert!(queue.covers(&[0, 0]));
    assert_eq!(queue.pending_clears().count(), 0);
    if let Some((at, ticket, result)) = worker {
        assert!(world.accept(at, ticket, result, &want));
    }
    let cached = world.chunk(pos).unwrap();
    assert_eq!(cached.scheduled_fluid_ticks().len(), 1);
    queue.hydrate(cached, 104);
    assert!(queue.image().due.is_empty());
    if resident {
        world.tick_inhabited_time(pos, 105);
        world.finish_inhabited_tick(105);
        world.finish_inhabited_tick(106);
    } else {
        assert!(world.evict_outside(&Default::default()).contains(&pos));
        assert!(world.recent.chunks.contains_key(&pos));
        let mut replay = crate::journal::Replay {
            tick: 106,
            ..Default::default()
        };
        replay.inhabited_time.insert(
            [0, 0],
            crate::journal::InhabitedTimeImage {
                chunk: [0, 0],
                value: 1,
                tick: 106,
                active: false,
            },
        );
        world.restore_inhabited_time(&replay, None);
    }
    let mut capture = world.capture_dirty(&Default::default());
    assert_eq!(capture.chunks.len(), usize::from(resident));
    assert_eq!(capture.deferred.len(), usize::from(!resident));
    world.capture_scheduled_fluid_ticks(&mut capture, &queue);
    world.mark_flushed(&capture.write().unwrap());
    let saved = source.load_native(pos).unwrap().unwrap();
    assert_eq!(saved.inhabited_time(), 1);
    assert!(
        saved.scheduled_fluid_ticks().is_empty(),
        "resident={resident} admit_first={admit_first}"
    );
    assert_eq!(
        source.resolve_base(pos).unwrap().scheduled_fluid_ticks(),
        original.scheduled_fluid_ticks()
    );
    world.evict_outside(&Default::default());
    drop(world.recent.take(pos));
    queue.evict_flushed(|x, z| world.unloaded_clean(x, z));
    assert!(!queue.covers(&[0, 0]));
    world.ensure_blocking(&want);
    queue.hydrate(world.chunk(pos).unwrap(), 107);
    assert!(queue.image().due.is_empty());
}
