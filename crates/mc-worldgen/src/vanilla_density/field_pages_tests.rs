use super::*;
use std::sync::Barrier;

// Verify actual directory residency, not a second copy of the hash function.
fn residency(keys: impl Iterator<Item = Key>) -> (usize, Vec<usize>) {
    let columns = Columns::new(49);
    let held: Vec<_> = keys.map(|key| (key, columns.page(key))).collect();
    let counts = columns
        .shards
        .iter()
        .map(|s| s.lock().unwrap().pages.len())
        .collect();
    let hits = held
        .iter()
        .filter(|(key, old)| Arc::ptr_eq(&columns.page(*key), old))
        .count();
    (hits, counts)
}

#[test]
fn diagonals_and_strided_regions_keep_half_a_directory_hot() {
    let mut losses = Vec::new();
    for step in [1, 4, 16, 32] {
        for (dx, dz) in [(1, 1), (1, -1), (1, 0), (0, 1)] {
            let (hits, counts) = residency((-256..256).map(|i| (i * step * dx, i * step * dz)));
            if hits != 512 || !counts.iter().all(|n| (16..=48).contains(n)) {
                losses.push(format!(
                    "step {step}, ({dx},{dz}): {hits}/512 warm {counts:?}"
                ));
            }
        }
        let (hits, counts) =
            residency((-16..16).flat_map(|x| (-8..8).map(move |z| (step * x, step * z))));
        if hits != 512 || !counts.iter().all(|n| (16..=48).contains(n)) {
            losses.push(format!("grid step {step}: {hits}/512 warm {counts:?}"));
        }
    }
    assert!(losses.is_empty(), "{}", losses.join("\n"));
}

#[test]
fn neighbouring_requests_stay_spread_across_tile_boundaries() {
    for x in -8..8 {
        for z in -8..8 {
            let spread = |n| {
                let (_, counts) =
                    residency((x..x + n).flat_map(|i| (z..z + n).map(move |j| (i, j))));
                counts.iter().filter(|&&v| v > 0).count()
            };
            assert_eq!(spread(3), 9, "{x},{z}");
            let four = spread(4);
            if x % 4 == 0 && z % 4 == 0 {
                assert_eq!(four, 16);
            } else {
                assert!(four >= 12, "{x},{z}: {four}");
            }
        }
    }
}

#[test]
fn concurrent_eviction_preserves_a_single_published_numeric_column() {
    // At this router height the budget holds exactly one page. Start with a
    // cold key; all four readers must pin the same slot before any publish.
    let levels = MAX_BYTES / (size_of::<f32>() * SLOTS);
    let columns = Columns::new(levels);
    let gate = Barrier::new(4);
    let key = (-16, 32);
    let observed = std::thread::scope(|scope| {
        let readers: Vec<_> = (0..4)
            .map(|id| {
                let gate = &gate;
                let columns = &columns;
                scope.spawn(move || {
                    gate.wait();
                    let page = columns.page(key);
                    let empty = page[3].get().is_none();
                    let mut values: Arc<[f32]> = std::iter::repeat_n(-1.0, levels).collect();
                    Arc::get_mut(&mut values).unwrap()[id] = 1.0;
                    gate.wait();
                    let mut won = false;
                    page[3].get_or_init(|| {
                        won = true;
                        Column {
                            values,
                            cells: id + 1,
                        }
                    });
                    columns.page((id as i32, -1));
                    gate.wait();
                    let column = page[3].get().unwrap();
                    assert!(empty);
                    for (i, &v) in column.values.iter().enumerate() {
                        assert_eq!(
                            v.to_bits(),
                            if i + 1 == column.cells {
                                1.0_f32
                            } else {
                                -1.0_f32
                            }
                            .to_bits()
                        );
                        assert_eq!(v > 0.0, i + 1 == column.cells);
                    }
                    (page, won)
                })
            })
            .collect();
        readers
            .into_iter()
            .map(|r| r.join().unwrap())
            .collect::<Vec<_>>()
    });
    assert_eq!(observed.iter().filter(|(_, won)| *won).count(), 1);
    assert!(
        observed
            .iter()
            .all(|(page, _)| Arc::ptr_eq(page, &observed[0].0))
    );
    assert!(
        columns.page(key)[3].get().is_none(),
        "evicted key reused a retired page"
    );
}

#[test]
fn recycled_scratch_releases_the_page_and_does_not_skip_a_new_destination() {
    let columns = Columns::new(MAX_BYTES / (size_of::<f32>() * SLOTS));
    let mut window = Window::new(0, 0, 3, 3, Vec::new());
    let key = (0, 0);
    window.resolve(&columns, key);
    let page = Arc::downgrade(&columns.page(key));
    let scratch = window.release();
    columns.page((1, 0));
    assert!(
        page.upgrade().is_none(),
        "scratch retained the evicted page"
    );
    let mut next = Window::new(0, 0, 3, 3, scratch);
    let (_, copied) = next.resolve(&columns, key);
    assert!(!copied, "a new destination needs its own copy");
}

#[test]
fn oversized_pages_are_private_and_small_directories_evict_in_order() {
    let one = MAX_BYTES / (size_of::<f32>() * SLOTS);
    let large = Columns::new(one + 1);
    let first = large.page((2, 3));
    assert!(!Arc::ptr_eq(&first, &large.page((2, 3))));
    let small = Columns::new(one / 2);
    let a = small.page((2, 3));
    let b = small.page((3, 2));
    assert!(Arc::ptr_eq(&a, &small.page((2, 3))));
    small.page((4, 4));
    assert!(Arc::ptr_eq(&b, &small.page((3, 2))));
    assert!(!Arc::ptr_eq(&a, &small.page((2, 3))));
}
