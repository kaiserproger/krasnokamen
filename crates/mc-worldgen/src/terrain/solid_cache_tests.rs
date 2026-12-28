use super::*;
use crate::vanilla_density::VanillaDensity;
use std::sync::Barrier;
use std::sync::atomic::{AtomicUsize, Ordering};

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
