use super::*;
use crate::vanilla_density::VanillaDensity;
use std::sync::Barrier;
use std::sync::atomic::{AtomicUsize, Ordering};

fn runtime() -> Arc<DensityRuntime> {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../data/vanilla");
    Arc::new(DensityRuntime::new(813, &root).unwrap())
}

fn layer(offset: usize) -> ChunkSolids {
    ChunkSolids::from_words(vec![1 << offset; 256].into_boxed_slice(), 32)
}

#[test]
fn fifo_keeps_the_neighbour_and_the_reader_of_an_evicted_centre() {
    let router = runtime();
    let cache = SolidCache::default();
    let at = |x| ChunkPos { x, z: -2 };
    let pinned = cache.around(at(0), &router, || layer(3));
    for x in 1..CPU_MASKS as i32 {
        cache.around(at(x), &router, || layer(5));
    }
    // A hit is not a fresh insertion.
    assert!(
        cache
            .around(at(0), &router, || panic!("early eviction"))
            .chunk(at(0))
            .unwrap()
            .solid(0, 3)
    );
    cache.around(at(-1), &router, || layer(7));
    let neighbours = cache.around(at(1), &router, || panic!("wrong victim"));
    assert!(neighbours.chunk(at(0)).is_none());
    assert!(neighbours.chunk(at(1)).unwrap().solid(0, 5));
    assert!(pinned.chunk(at(0)).unwrap().solid(0, 3));
}

#[test]
fn oversized_mask_is_returned_but_not_retained() {
    let router = runtime();
    let cache = SolidCache::default();
    let center = ChunkPos { x: -4, z: 6 };
    let stride = CPU_BYTES / (256 * size_of::<u32>()) + 1;
    let fills = AtomicUsize::new(0);
    for _ in 0..2 {
        let grid = cache.around(center, &router, || {
            fills.fetch_add(1, Ordering::Relaxed);
            let mut data = vec![0; stride * 256];
            data[stride - 1] = 1 << 31;
            ChunkSolids::from_words(data.into_boxed_slice(), stride * 32)
        });
        assert!(grid.chunk(center).unwrap().solid(0, stride * 32 - 1));
    }
    assert_eq!(fills.into_inner(), 2);
}

#[test]
fn unwinding_owner_wakes_the_waiter_and_allows_the_next_fill() {
    use std::sync::mpsc;
    use std::time::Duration;
    let router = runtime();
    let cache = SolidCache::default();
    let center = ChunkPos { x: -3, z: 1 };
    let key = (center.x, center.z);
    let (ready, started) = mpsc::channel();
    let (release, blocked) = mpsc::channel();
    std::thread::scope(|scope| {
        let cache = &cache;
        let router = &router;
        let owner = scope.spawn(move || {
            cache.around(center, router, || {
                ready.send(()).unwrap();
                blocked.recv().unwrap();
                panic!("interrupted mask")
            })
        });
        started.recv().unwrap();
        // Signal while holding exactly the mutex required by Claim::drop.
        // The owner cannot release its claim before this wait is registered.
        let state = cache.lock();
        assert!(state.filling.contains(&key));
        release.send(()).unwrap();
        let (state, timeout) = cache
            .filled
            .wait_timeout_while(state, Duration::from_secs(3), |s| s.filling.contains(&key))
            .unwrap();
        assert!(!timeout.timed_out() && !state.filling.contains(&key));
        drop(state);
        assert!(owner.join().is_err());
    });
    let next = cache.around(center, &router, || layer(8));
    assert!(next.chunk(center).unwrap().solid(17, 8));
}

#[test]
fn hybrid_grid_overwrites_ring_and_keeps_external_columns_distinct() {
    let center = ChunkPos { x: -1, z: -1 };
    let outside = ChunkPos { x: 1, z: -1 };
    let mut snapshot = std::array::from_fn(|_| None);
    snapshot[4] = Some(Arc::new(layer(2)));
    let mut grid = SolidGrid::from_ring(ring(center)[0], snapshot);
    grid.insert(outside, Arc::new(layer(10)));
    assert_eq!(grid.surface_height(-1, -1, -64), Some(-62));
    grid.insert(center, Arc::new(layer(6)));
    grid.insert(ChunkPos { x: 0, z: -1 }, Arc::new(layer(4)));
    assert_eq!(grid.surface_height(-1, -1, -64), Some(-58));
    assert_eq!(grid.surface_height(0, -1, -64), Some(-60));
    assert_eq!(grid.surface_height(16, -1, -64), Some(-54));
    assert_eq!(grid.surface_height(16, 0, -64), None);
    assert!(grid.chunk(outside).unwrap().solid(255, 10));
}

#[cfg(feature = "gpu")]
#[test]
fn gpu_ring_consumes_nine_reads_without_invalidating_earlier_snapshots() {
    let keys = ring(ChunkPos { x: -3, z: 4 });
    let mut cache = HeldSolids::default();
    for (i, key) in keys.into_iter().enumerate() {
        cache.insert(key, layer(i));
    }
    let snapshot = cache.read(&keys);
    for _ in 1..9 {
        assert!(cache.contains(&keys[4]));
        cache.read(&keys);
    }
    for (i, (x, z)) in keys.into_iter().enumerate() {
        assert!(!cache.contains(&(x, z)));
        assert!(snapshot.chunk(ChunkPos { x, z }).unwrap().solid(7, i));
    }
}

#[test]
fn concurrent_centres_keep_their_ring_when_the_router_changes() {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../data/vanilla");
    let router = |seed| Arc::new(DensityRuntime::new(seed, &root).unwrap());
    let cache = SolidCache::default();
    let pos = ChunkPos { x: -1, z: 0 };
    let east = ChunkPos { x: 0, z: 0 };
    let first = router(813);
    let density = VanillaDensity::from_runtime(first.clone()).unwrap();
    let fill = |pos: ChunkPos| {
        density
            .solid_batch(std::iter::once((pos.x * 16, pos.z * 16)))
            .next()
            .unwrap()
    };
    cache.around(east, &first, || fill(east));
    let barrier = Barrier::new(4);
    let owners = AtomicUsize::new(0);
    let grids = std::thread::scope(|scope| {
        let readers: Vec<_> = (0..4)
            .map(|_| {
                scope.spawn(|| {
                    barrier.wait();
                    cache.around(pos, &first, || {
                        owners.fetch_add(1, Ordering::Relaxed);
                        fill(pos)
                    })
                })
            })
            .collect();
        readers
            .into_iter()
            .map(|t| t.join().unwrap())
            .collect::<Vec<_>>()
    });
    assert_eq!(owners.into_inner(), 1);
    let second = router(712816);
    let next = VanillaDensity::from_runtime(second.clone()).unwrap();
    let fresh = cache.around(pos, &second, || {
        next.solid_batch(std::iter::once((-16, 0))).next().unwrap()
    });
    assert!(fresh.chunk(east).is_none());
    for (source, views, positions) in [
        (&density, &grids[..], &[pos, east][..]),
        (&next, std::slice::from_ref(&fresh), &[pos][..]),
    ] {
        let mut full = vec![0.0; source.height() as usize * 256];
        for &p in positions {
            source.fill_density_chunk(p.x * 16, p.z * 16, &mut full);
            for view in views {
                let mask = view.chunk(p).unwrap();
                for (i, value) in full.iter().enumerate() {
                    assert_eq!(mask.solid(i % 256, i / 256), *value > 0.0, "{p:?} {i}");
                }
            }
        }
    }
}
