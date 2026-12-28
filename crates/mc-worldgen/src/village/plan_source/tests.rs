use std::cell::Cell;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::mpsc;
use std::time::Duration;

use super::*;
use crate::village::RandomSpreadPlacement;
use crate::village_plan_source_tests::synthetic_source_with_template;

// One projected rigid piece at every ninth chunk. Chunk (8, 0) looks
// up exactly (0, 0) and (9, 0), and is reached by the second piece.
fn fixture() -> Arc<VillagePlanSource> {
    synthetic_source_with_template(
        7,
        [3, 4, 3],
        RandomSpreadPlacement {
            spacing: 9,
            separation: 8,
            salt: 42,
            triangular: false,
        },
        Vec::new(),
        Vec::new(),
    )
    .0
}

fn plains(_: i32, _: i32, _: i32) -> Identifier {
    Identifier::parse("minecraft:plains").unwrap()
}

#[test]
fn pending_rejection_does_not_block_or_duplicate_the_other_start() {
    let source = fixture();
    let (began, first) = mpsc::channel();
    let (progress, second) = mpsc::channel();
    let projections = AtomicUsize::new(0);
    let projected = |x: i32| {
        projections.fetch_add(1, Ordering::Relaxed);
        if x > 100 { 75 } else { 320 }
    };
    std::thread::scope(|scope| {
        let source = source.as_ref();
        let owner = scope.spawn(move || {
            source.plan_for_start_chunk(
                0,
                0,
                &|x, _| {
                    began.send(()).unwrap();
                    second.recv_timeout(Duration::from_secs(10)).unwrap();
                    projected(x)
                },
                &plains,
            )
        });
        first.recv().unwrap();
        let height = |x: i32, _: i32| {
            if x > 100 {
                progress.send(()).unwrap();
            }
            projected(x)
        };
        let set = source.plans_for_chunk(8, 0, &height, &plains).unwrap();
        assert!(owner.join().unwrap().is_none());
        assert_eq!(set.plans().len(), 1);
        assert_eq!(set.plans()[0].start_chunk(), (9, 0));
        assert_eq!(set.plans()[0].assembly().origin.y, 75);
        let again = source.plans_for_chunk(8, 0, &height, &plains).unwrap();
        assert!(Arc::ptr_eq(&set.plans()[0], &again.plans()[0]));
    });
    assert_eq!(projections.load(Ordering::Relaxed), 2);
}

#[test]
fn waiting_chunk_can_finish_two_reserved_but_unstarted_solves_inline() {
    let source = fixture();
    let claims = [(0, 0), (9, 0)].map(|start| source.plans.lookup(start));
    let projections = Cell::new(0);
    let height = |_, _| {
        projections.set(projections.get() + 1);
        73
    };
    let set = source.plans_for_chunk(8, 0, &height, &plains).unwrap();
    let [left, right] = claims.map(|lookup| source.resolve(lookup, &height, &plains).unwrap());
    assert!(!left.affects_chunk(8, 0));
    assert_eq!(set.plans(), &[right]);
    assert_eq!(projections.get(), 2);
}

#[test]
fn recursive_height_fails_before_wait_and_unwind_leaves_the_start_solvable() {
    let source = fixture();
    let recursive = |_, _| {
        source
            .plan_for_start_chunk(0, 0, &|_, _| 72, &plains)
            .unwrap()
            .assembly()
            .origin
            .y
    };
    assert!(
        catch_unwind(AssertUnwindSafe(|| {
            source.plan_for_start_chunk(0, 0, &recursive, &plains)
        }))
        .is_err()
    );
    let plan = source
        .plan_for_start_chunk(0, 0, &|_, _| 72, &plains)
        .unwrap();
    assert_eq!(plan.assembly().origin.y, 72);
}

#[test]
fn incompatible_terrain_is_separate_even_with_identical_seed_and_assets() {
    let a = fixture();
    let b = VillagePlanSource::new(
        Arc::clone(&a.closure),
        Arc::clone(&a.decor),
        a.seed,
        Arc::clone(&a.blocks),
        Arc::clone(&a.block_tags),
        Arc::clone(&a.biome_tags),
    )
    .unwrap();
    let low = |_, _| 72;
    let high = |_, _| 91;
    std::thread::scope(|scope| {
        let left = scope.spawn(|| a.plan_for_start_chunk(0, 0, &low, &plains).unwrap());
        let right = b.plan_for_start_chunk(0, 0, &high, &plains).unwrap();
        assert_eq!(left.join().unwrap().assembly().origin.y, 72);
        assert_eq!(right.assembly().origin.y, 91);
    });
}

#[test]
fn saturation_cannot_evict_a_claim_or_prevent_an_independent_solve() {
    let source = fixture();
    let start = |i: usize| (9 * i as i32, 0);
    let mut pinned: Vec<_> = (0..memo::CAPACITY)
        .map(|i| source.plans.lookup(start(i)))
        .collect();
    let calls = Cell::new(0);
    let height = |_, _| {
        calls.set(calls.get() + 1);
        72
    };
    let resolve = |i| {
        let lookup = source.plans.lookup(start(i));
        source.resolve(lookup, &height, &plains).unwrap()
    };
    let extra = resolve(memo::CAPACITY);
    let first = resolve(0);
    // Releasing one slot admits a new key without invalidating any other
    // ticket. A delayed consumer must see the original shared plan.
    drop(pinned.pop());
    assert_eq!(resolve(memo::CAPACITY), extra);
    assert_eq!(resolve(memo::CAPACITY), extra);
    let again = source.resolve(pinned.remove(0), &height, &plains).unwrap();
    assert!(Arc::ptr_eq(&first, &again));
    assert_eq!(calls.get(), 3);
}
