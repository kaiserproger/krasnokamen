use super::*;
use crate::farming_tests::{Y, block, put, saturated, setup};
use rustc_hash::FxHashSet;
use std::time::{Duration, Instant};

#[test]
fn eligibility_reuses_revision_and_invalidates_edits_and_reloads() {
    let registry = crate::registry::CoreRegistry::load(None).expect("registry");
    let pos = mc_world::ChunkPos { x: -1, z: 2 };
    let mut chunk = Chunk::empty(
        pos,
        BlockStateId(registry.states.air),
        mc_data::Identifier::parse("minecraft:plains").expect("biome"),
    );
    let mut cache = FarmSections::default();
    assert_eq!(cache.mask(&registry.farming, &chunk, 1), 0);
    chunk.sections[0].set(0, 0, 0, BlockStateId(registry.states.grass_block));
    assert_eq!(
        cache.mask(&registry.farming, &chunk, 1),
        0,
        "unchanged revision reuses eligibility"
    );
    assert_eq!(
        cache.mask(&registry.farming, &chunk, 2),
        1,
        "committed edit enables section"
    );
    // A different chunk at the same position must not inherit eligibility.
    let inert = Chunk::empty(
        pos,
        BlockStateId(registry.states.air),
        mc_data::Identifier::parse("minecraft:plains").expect("biome"),
    );
    assert_eq!(
        cache.mask(&registry.farming, &inert, 3),
        0,
        "reload invalidates positive cache"
    );
    assert_eq!(
        cache.mask(&registry.farming, &chunk, 4),
        1,
        "reload invalidates negative cache"
    );
    assert_eq!(cache.chunks.len(), 1);
}

#[test]
fn active_projection_tracks_membership_admission_and_preserves_chunk_order() {
    use std::sync::Arc;

    let registry = crate::registry::CoreRegistry::load(None).expect("registry");
    let generator = Arc::new(mc_worldgen::TerrainGenerator::new(
        42,
        Arc::clone(&registry.blocks),
    ));
    let mut world = crate::world::ChunkWorld::new(
        42,
        generator,
        &registry,
        BlockStateId(registry.states.air),
        [0, 64, 0],
        mc_world::OVERWORLD_GEOMETRY,
    );
    let origin = ChunkPos { x: 0, z: 0 };
    let later = ChunkPos { x: 1, z: 0 };
    world.ensure_blocking(&FxHashMap::from_iter([(origin, 0)]));
    let mut cache = FarmSections::default();
    cache.refresh_active(&world);
    assert!(cache.active_chunks.is_empty());
    world.set_active_chunks(rustc_hash::FxHashSet::from_iter([origin, later]), 0);
    cache.refresh_active(&world);
    assert_eq!(cache.active_chunks, [origin]);
    world.ensure_blocking(&FxHashMap::from_iter([(origin, 0), (later, 0)]));
    world.refresh_active_clock(1);
    cache.refresh_active(&world);
    let ordered: Vec<_> = world
        .chunks()
        .filter(|chunk| world.is_block_active(chunk.pos.x, chunk.pos.z))
        .map(|chunk| chunk.pos)
        .collect();
    assert_eq!(cache.active_chunks, ordered);
    assert_eq!(cache.active_chunks.len(), 2);
    let revision = cache.active_revision;
    world.set_block(0, 64, 0, registry.states.stone);
    world.fold_overlay();
    cache.refresh_active(&world);
    assert_eq!(cache.active_revision, revision);
    assert_eq!(cache.active_chunks, ordered);
    world.set_active_chunks(rustc_hash::FxHashSet::default(), 2);
    cache.refresh_active(&world);
    assert!(cache.active_chunks.is_empty());
}

#[test]
fn block_only_reloads_and_overlay_commit_rebuild_the_same_draw() {
    let (mut state, _) = setup();
    let pos = ChunkPos { x: 21, z: -13 };
    let keep = state.world.chunks().map(|c| (c.pos, 0)).collect();
    let air = BlockStateId(state.registry.states.air);
    let grass = state.registry.states.grass_block;
    let stone = state.registry.states.stone;
    let dirt = state.registry.states.dirt;
    let empty = Chunk::empty(
        pos,
        air,
        mc_data::Identifier::parse("minecraft:plains").unwrap(),
    );
    let mut covered = empty.clone();
    // Seed 42, tick 5, section 16: the first draw is local (11, 10, 4).
    let at = BlockPos {
        x: pos.x * 16 + 11,
        y: 202,
        z: pos.z * 16 + 4,
    };
    covered.set_block(11, at.y, 4, BlockStateId(grass));
    covered.set_block(11, at.y + 1, 4, BlockStateId(stone));
    state.tick = 5;
    state
        .world
        .set_active_chunks(FxHashSet::default(), state.tick);
    state
        .world
        .set_block_only_chunks([pos].into_iter().collect());
    state
        .gamerules
        .insert("random_tick_speed".into(), "1".into());
    let draw = |state: &mut TickState| {
        let mut writes = Vec::new();
        run(state, &mut writes, &mut Vec::new());
        writes
    };
    assert!(draw(&mut state).is_empty());
    state.world.admit_prebuilt_test_chunk(covered);
    let changes = sample(&mut state, 1, 0);
    assert_eq!(changes.len(), 1);
    assert_eq!(changes[0].at, at);
    assert_eq!(state.world.evict_outside(&keep), [pos]);
    state.world.admit_prebuilt_test_chunk(empty);
    assert!(draw(&mut state).is_empty());
    state.world.set_block(at.x, at.y, at.z, grass);
    state.world.set_block(at.x, at.y + 1, at.z, stone);
    assert!(draw(&mut state).is_empty(), "overlay cannot enable ticks");
    state.world.fold_overlay();
    assert_eq!(draw(&mut state), [(at, dirt)]);
    assert!(draw(&mut state).is_empty(), "overlay hides the grass");
}

#[test]
fn committed_crops_survive_separate_checkpoint_acks_while_random_ticks_are_off() {
    use crate::world::world_tests::{native_store, write_capture};

    let directory = tempfile::tempdir().unwrap();
    let (fixture, _) = setup();
    let pos = ChunkPos { x: -3, z: -7 };
    let air = fixture.registry.states.air;
    let wheat = block(&fixture, "wheat", &[("age", "2")]);
    let geometry = fixture.world.geometry();
    let mut world = crate::world::ChunkWorld::new_native(
        42,
        native_store(directory.path(), &fixture.registry),
        0,
        fixture.world.generator(),
        &fixture.registry,
        BlockStateId(air),
        [0, Y, 0],
        geometry,
    );
    world.ensure_blocking(&[(pos, 0)].into_iter().collect());
    world.take_generated().unwrap().fill_generated().unwrap();
    world.set_active_chunks([pos].into_iter().collect(), 1);
    let mut state = TickState::new(fixture.registry.clone(), world, 2, 512);
    let targets = [0, geometry.section_count() - 1].map(|index| {
        let mut roll = Roll::new(hash(&[
            state.world.seed() as u64,
            state.tick,
            pos.x as u64,
            pos.z as u64,
            index as u64,
            0,
        ]));
        BlockPos {
            x: pos.x * 16 + roll.below(16) as i32,
            y: geometry.min_y() + index as i32 * 16 + roll.below(16) as i32,
            z: pos.z * 16 + roll.below(16) as i32,
        }
    });
    assert!(sample(&mut state, 1, 0).is_empty());
    for at in targets {
        state.world.set_block(at.x, at.y, at.z, wheat);
        state.world.fold_overlay();
        let capture = state.world.capture_dirty(&Default::default());
        let written = write_capture(&capture).unwrap();
        assert!(written.iter().any(|(chunk, _)| *chunk == pos));
        state.world.mark_flushed(&written);
        assert!(sample(&mut state, 0, 0).is_empty());
    }
    state
        .gamerules
        .insert("random_tick_speed".into(), "1".into());
    let mut writes = Vec::new();
    let mut spawned = Vec::new();
    run(&mut state, &mut writes, &mut spawned);
    assert_eq!(
        writes,
        targets.map(|at| (at, air)),
        "both unsupported crops pop"
    );
    assert_eq!(spawned.len(), 2);
    for id in spawned {
        let slot = state.entities.slot_of(id).unwrap();
        let item = state.entities.row(slot).item.as_ref().unwrap();
        let name = state.registry.items.name_of(item.item_id).unwrap();
        assert_eq!((name.path(), item.count), ("wheat_seeds", 1));
    }
    state.world.fold_overlay();
    assert!(sample(&mut state, 1, 0).is_empty());
}

#[test]
fn competing_stems_across_block_only_boundary_keep_the_first_resident_plan() {
    let (mut state, _) = setup();
    let wet = block(&state, "farmland", &[("moisture", "7")]);
    let stems = ["melon_stem", "pumpkin_stem"].map(|name| block(&state, name, &[("age", "7")]));
    let fruits = ["melon", "pumpkin"].map(|name| block(&state, name, &[]));
    let chunks = [ChunkPos { x: -1, z: 0 }, ChunkPos { x: 0, z: 0 }];
    // Seed 42, two paid beds: both mature stems pass the growth gate
    // on tick 34, draws 2863 and 3456. Only the shared dirt can bear fruit.
    state.tick = 34;
    for (i, x) in [-1, 1].into_iter().enumerate() {
        for (dx, dz) in [(0, -1), (0, 1), (x, 0)] {
            state
                .world
                .set_block(x + dx, Y, 7 + dz, state.registry.states.air);
        }
        state.world.set_block(x, Y, 7, wet);
        saturated(&mut state, x, 7);
        state.world.set_block(x, Y + 1, 7, stems[i]);
    }
    state.world.fold_overlay();
    state
        .world
        .set_active_chunks([chunks[0]].into_iter().collect(), state.tick);
    state
        .world
        .set_block_only_chunks([chunks[1]].into_iter().collect());
    let target = BlockPos {
        x: 0,
        y: Y + 1,
        z: 7,
    };
    let first = state
        .world
        .chunks()
        .find(|c| chunks.contains(&c.pos))
        .unwrap()
        .pos;
    let winner = usize::from(first == chunks[1]);
    for threshold in [usize::MAX, 0] {
        let plans = sample(&mut state, 4096, threshold);
        let contenders: Vec<_> = plans
            .iter()
            .filter_map(|change| {
                let Outcome::Plants(plan) = &change.outcome else {
                    return None;
                };
                plan.writes
                    .iter()
                    .find(|(pos, _)| *pos == target)
                    .map(|&(_, id)| id)
            })
            .collect();
        assert_eq!(contenders, [fruits[winner], fruits[1 - winner]]);
    }
    state
        .gamerules
        .insert("random_tick_speed".into(), "4096".into());
    let mut writes = Vec::new();
    run(&mut state, &mut writes, &mut Vec::new());
    assert_eq!(state.world.block_at(0, Y + 1, 7), Some(fruits[winner]));
    assert_eq!(
        state.world.block_at([1, -1][winner], Y + 1, 7),
        Some(stems[1 - winner])
    );
    assert_eq!(writes.iter().filter(|(p, _)| *p == target).count(), 1);
    let paid = [-1, 1].map(|x| state.world.hydro.soil.get(BlockPos { x, y: Y, z: 7 }));
    assert_eq!(paid[winner], Some(536));
    assert_eq!(paid[1 - winner], Some(576));
    assert_eq!(state.world.hydro.vapour.rows.values().sum::<u64>(), 40);
}

#[test]
fn aquatic_plants_irrigate_across_the_seam_but_other_fluids_do_not() {
    use crate::fluids::{Fluid, hydro};

    // Seed 42, tick 42: the first draw hits the bed, four diagonal
    // steps from the bank in the block-only neighbour.
    let bed = BlockPos { x: -3, y: Y, z: -7 };
    let bank = BlockPos { x: 1, y: Y, z: -3 };
    let from = BlockPos { y: Y + 1, ..bank };
    let seam = || {
        let (mut state, _) = setup();
        state.tick = 42;
        state
            .gamerules
            .insert("random_tick_speed".into(), "1".into());
        state.world.set_active_chunks(
            [ChunkPos { x: -1, z: -1 }].into_iter().collect(),
            state.tick,
        );
        state
            .world
            .set_block_only_chunks([ChunkPos { x: 0, z: -1 }].into_iter().collect());
        state
    };
    let mut state = seam();
    let dry = state.registry.farming.farmland[0];
    let wet = state.registry.farming.farmland[7];
    let dirt = state.registry.states.dirt;
    let air = state.registry.states.air;
    let kelp = block(&state, "kelp", &[("age", "24")]);
    let slab = block(
        &state,
        "oak_slab",
        &[("type", "bottom"), ("waterlogged", "true")],
    );
    let lower = block(&state, "tall_seagrass", &[("half", "lower")]);
    let upper = block(&state, "tall_seagrass", &[("half", "upper")]);
    // A closed carrier owns its bucket. No draw may debit it or hydrate
    // the soil from its appearance; lava is never a water donor either.
    for (id, head) in [
        (block(&state, "kelp_plant", &[]), kelp),
        (block(&state, "seagrass", &[]), air),
        (lower, upper),
        (slab, air),
        (block(&state, "bubble_column", &[("drag", "true")]), air),
        (state.registry.states.lava_levels[0], air),
        (kelp, air),
    ] {
        put(&mut state, bed.x, bed.y, bed.z, dry);
        state.world.set_block(from.x, from.y, from.z, id);
        state.world.set_block(from.x, from.y + 1, from.z, head);
        let mut writes = Vec::new();
        run(&mut state, &mut writes, &mut Vec::new());
        assert_eq!(writes, [(bed, dirt)], "closed donor {id}");
        assert_eq!(state.world.block_at(from.x, from.y, from.z), Some(id));
        assert_eq!(state.world.block_at(from.x, from.y + 1, from.z), Some(head));
        assert_eq!(hydro::free(&state, from, Fluid::Water), None);
        assert_eq!(state.world.hydro.soil.get(bed), None);
        assert!(state.world.hydro.vapour.rows.is_empty());
    }

    // Removing kelp's support releases its actual bucket. Restore the bank
    // so it can conduct the water. A falling trace pays from one layer only.
    state.world.set_block(bank.x, bank.y, bank.z, air);
    crate::tick::pop_unsupported(&mut state, &mut vec![(bank, air)], &mut Vec::new());
    state.world.set_block(bank.x, bank.y, bank.z, dirt);
    let mut falling = seam();
    let trace = falling.registry.states.water_levels[15];
    falling.world.set_block(from.x, from.y, from.z, trace);
    for (mut state, initial) in [(state, 48_000), (falling, 6_000)] {
        put(&mut state, bed.x, bed.y, bed.z, dry);
        assert_eq!(hydro::free(&state, from, Fluid::Water), Some(initial));
        let mut writes = Vec::new();
        run(&mut state, &mut writes, &mut Vec::new());
        assert_eq!(writes.last(), Some(&(bed, wet)));
        state.world.fold_overlay();
        assert_eq!(state.world.block_at(bed.x, bed.y, bed.z), Some(wet));
        assert_eq!(hydro::free(&state, from, Fluid::Water), Some(initial - 720));
        assert_eq!(state.world.hydro.soil.get(bed), Some(576));
        assert_eq!(state.world.hydro.vapour.rows.values().sum::<u64>(), 144);
    }
}

#[test]
fn sample_roll_prefix_matches_full_hash_fold() {
    // `sample` folds the (seed, tick, chunk, section) prefix once and mixes
    // in the sample index per draw; the seed must equal the historical
    // six-part fold so RNG draws, order and distribution are unchanged.
    for (seed, tick, cx, cz, index, sample) in [
        (42u64, 7u64, -1i32, 2i32, 0u64, 0u64),
        (42u64, 7u64, -1i32, 2i32, 3u64, 5u64),
        (1u64, 0u64, 0i32, 0i32, 15u64, 4095u64),
    ] {
        let prefix = hash(&[seed, tick, cx as u64, cz as u64, index]);
        assert_eq!(
            hash(&[seed, tick, cx as u64, cz as u64, index, sample]),
            mix(prefix ^ sample),
            "seed/tick/chunk/section/sample hash fold"
        );
    }
}
/// The pre-parallel `sample`: one serial pass drawing, classifying and ticking
/// each cell in turn.
fn sample_reference(state: &mut TickState, speed: u32) -> Vec<super::Change> {
    let farming = &state.registry.farming;
    let overlay = !state.world.overlay_is_empty();
    let mut changes = Vec::new();
    if speed == 0 {
        return changes;
    }
    state.farm_sections.refresh_active(&state.world);
    for active in 0..state.farm_sections.active_chunks.len() {
        let pos = state.farm_sections.active_chunks[active];
        let chunk = state
            .world
            .chunk(pos)
            .expect("cached active resident chunk");
        let mut ticking = state.farm_sections.mask(
            farming,
            chunk,
            state.world.chunk_revision(chunk.pos.x, chunk.pos.z),
        );
        while ticking != 0 {
            let index = ticking.trailing_zeros() as usize;
            ticking &= ticking - 1;
            let section = &chunk.sections[index];
            let prefix = hash(&[
                state.world.seed() as u64,
                state.tick,
                chunk.pos.x as u64,
                chunk.pos.z as u64,
                index as u64,
            ]);
            let base_y = chunk.geometry().min_y() + (index * mc_world::SECTION_DIM) as i32;
            for sample in 0..u64::from(speed) {
                let mut roll = Roll::new(mix(prefix ^ sample));
                let local = [roll.below(16), roll.below(16), roll.below(16)];
                let at = BlockPos {
                    x: chunk.pos.x * 16 + local[0] as i32,
                    y: base_y + local[1] as i32,
                    z: chunk.pos.z * 16 + local[2] as i32,
                };
                let mut id = section
                    .get(local[0] as u8, local[1] as u8, local[2] as u8)
                    .0;
                if overlay {
                    id = state.world.block_at(at.x, at.y, at.z).unwrap_or(id);
                }
                let kind = farming.kind(id);
                if kind.ticks() {
                    super::tick_cell(state, at, id, kind, &mut roll, &mut changes);
                }
            }
        }
    }
    changes
}

fn describe(changes: &[super::Change]) -> Vec<String> {
    changes
        .iter()
        .map(|change| {
            let outcome = match &change.outcome {
                super::Outcome::Set(cells) => format!("set {cells:?}"),
                super::Outcome::Irrigate => "irrigate".to_owned(),
                super::Outcome::Plants(plan) => {
                    format!("plants {:?} {:?}", plan.expects, plan.writes)
                }
                super::Outcome::LeafDecay => "decay".to_owned(),
                super::Outcome::LeafRefresh => "refresh".to_owned(),
                super::Outcome::Lava(target) => format!("lava {target:?}"),
                super::Outcome::Pop => "pop".to_owned(),
                super::Outcome::Hatch { cells, spawn } => {
                    format!("hatch {} cells, {} spawn", cells.len(), spawn.len())
                }
            };
            format!("{:?} {} {outcome}", change.at, change.was)
        })
        .collect()
}

#[test]
fn parallel_sample_matches_serial_reference_order_and_rolls() {
    let (mut state, _) = setup();
    let wet = block(&state, "farmland", &[("moisture", "7")]);
    let dry = block(&state, "farmland", &[("moisture", "0")]);
    let grass = state.registry.states.grass_block;
    let kinds = [
        wet,
        dry,
        grass,
        block(&state, "wheat", &[("age", "2")]),
        block(&state, "oak_sapling", &[("stage", "0")]),
        block(
            &state,
            "oak_leaves",
            &[
                ("distance", "7"),
                ("persistent", "false"),
                ("waterlogged", "false"),
            ],
        ),
        block(&state, "sugar_cane", &[("age", "0")]),
        block(&state, "copper_block", &[]),
    ];
    for x in -10_i32..=10 {
        for z in -10_i32..=10 {
            let pick = ((x * 31 + z * 17).rem_euclid(8)) as usize;
            put(&mut state, x, Y, z, kinds[pick % 3]);
            put(&mut state, x, Y + 1, z, kinds[3 + pick % 5]);
        }
    }
    // Chunk activity (and so eligibility) is established by a real tick.
    let _ = crate::tick::run_tick(&mut state, &[]);
    let mut total = 0;
    for tick in 0..6 {
        state.tick += 1;
        let speed = [3, 40, 700][tick % 3];
        let expected = describe(&sample_reference(&mut state, speed));
        total += expected.len();
        assert_eq!(
            describe(&super::sample(&mut state, speed, usize::MAX)),
            expected
        );
        assert_eq!(describe(&super::sample(&mut state, speed, 0)), expected);
    }
    assert!(total > 100, "fixture must produce ticking cells: {total}");
    // Unfolded edits sit in chunk (0, 0) only: its samples read through the
    // overlay (a removed crop, a crop above bare air), the other chunks read
    // committed cells. Both must match the overlay-for-all reference.
    let air = state.registry.states.air;
    let sprout = block(&state, "wheat", &[("age", "0")]);
    state.world.set_block(1, Y + 1, 1, air);
    state.world.set_block(2, Y + 2, 2, sprout);
    assert!(!state.world.overlay_is_empty());
    for _ in 0..3 {
        state.tick += 1;
        let expected = describe(&sample_reference(&mut state, 700));
        assert_eq!(
            describe(&super::sample(&mut state, 700, usize::MAX)),
            expected
        );
        assert_eq!(describe(&super::sample(&mut state, 700, 0)), expected);
    }
}

/// B,A,B,A micro: `cargo test -p mc-core --release farming::cache_tests::parallel_sample_micro -- --ignored --nocapture`.
#[test]
#[ignore = "prints a measurement"]
fn parallel_sample_micro() {
    let (mut state, _) = setup();
    let radius = 12;
    let mut active = rustc_hash::FxHashSet::default();
    let mut want = FxHashMap::default();
    for cx in -radius..=radius {
        for cz in -radius..=radius {
            active.insert(ChunkPos { x: cx, z: cz });
            want.insert(ChunkPos { x: cx, z: cz }, 0);
        }
    }
    state.world.ensure_blocking(&want);
    state.world.set_active_chunks(active, 0);
    let grass = state.registry.states.grass_block;
    let leaves = block(
        &state,
        "oak_leaves",
        &[
            ("distance", "1"),
            ("persistent", "true"),
            ("waterlogged", "false"),
        ],
    );
    for x in -radius * 16..(radius + 1) * 16 {
        for z in -radius * 16..(radius + 1) * 16 {
            state.world.set_block(x, Y, z, grass);
            if (x + z) % 7 == 0 {
                state.world.set_block(x, Y + 1, z, leaves);
            }
        }
    }
    // Native-like: every section of every chunk is eligible, most samples miss.
    for cx in -radius..=radius {
        for cz in -radius..=radius {
            for y in (-64..320).step_by(16) {
                state.world.set_block(cx * 16, y, cz * 16, grass);
            }
        }
    }
    state.world.fold_overlay();
    let first = state.tick;
    let after = |state: &mut TickState, speed| sample(state, speed, PARALLEL_MIN_CHUNKS);
    let expected = describe(&sample_reference(&mut state, 3));
    assert_eq!(describe(&sample_before(&mut state, 3)), expected);
    assert_eq!(describe(&after(&mut state, 3)), expected);
    let mut bench = |name: &str, draw: fn(&mut TickState, u32) -> Vec<Change>| {
        state.tick = first;
        let start = Instant::now();
        let mut hits = 0;
        for _ in 0..40 {
            state.tick += 1;
            hits += std::hint::black_box(draw(&mut state, 3)).len();
        }
        let ms = start.elapsed().as_secs_f64() * 1000.0 / 40.0;
        assert!(hits > 0);
        println!("{name} sample: {ms:.3} ms/tick, {hits} changes");
    };
    for _ in 0..2 {
        bench("after", after);
        bench("before", sample_before);
        bench("serial reference", sample_reference);
    }
}

/// The production traversal before batching (not the older serial oracle).
/// Keep the per-chunk allocations, five-part prefix, overlay double read,
/// no-op grass hits and ordered cache publication in the timed baseline.
fn sample_before(state: &mut TickState, speed: u32) -> Vec<Change> {
    struct OldHit {
        at: BlockPos,
        id: u32,
        kind: Kind,
        roll: u64,
        settled: Option<Option<Outcome>>,
    }
    type Visit = (Vec<OldHit>, Option<(ChunkPos, u64, TickMask)>);
    let mut changes = Vec::new();
    if speed == 0 {
        return changes;
    }
    let world = &state.world;
    let registry: &crate::registry::CoreRegistry = &state.registry;
    state.farm_sections.refresh_active(world);
    let sections = &state.farm_sections;
    let overlays: FxHashSet<_> = world
        .overlay_entries()
        .map(|((x, _, z), _)| (x.div_euclid(16), z.div_euclid(16)))
        .collect();
    let (seed, tick) = (world.seed() as u64, state.tick);
    let visit = |pos: &ChunkPos| -> Visit {
        let chunk = world.chunk(*pos).expect("resident");
        let revision = world.chunk_revision(pos.x, pos.z);
        let (mut ticking, fresh) = match sections.cached(*pos, revision) {
            Some(mask) => (mask.sections, None),
            None => {
                let mask = FarmSections::compute(&registry.farming, chunk);
                (mask.sections, Some((*pos, revision, mask)))
            }
        };
        let mut hits = Vec::new();
        if ticking != 0 {
            let overlay = overlays.contains(&(pos.x, pos.z));
            while ticking != 0 {
                let index = ticking.trailing_zeros() as usize;
                ticking &= ticking - 1;
                let section = &chunk.sections[index];
                let prefix = hash(&[seed, tick, pos.x as u64, pos.z as u64, index as u64]);
                let base_y = chunk.geometry().min_y() + (index * SECTION_DIM) as i32;
                for sample in 0..u64::from(speed) {
                    let mut roll = Roll::new(mix(prefix ^ sample));
                    let local = [roll.below(16), roll.below(16), roll.below(16)];
                    let at = BlockPos {
                        x: pos.x * 16 + local[0] as i32,
                        y: base_y + local[1] as i32,
                        z: pos.z * 16 + local[2] as i32,
                    };
                    let mut id = section
                        .get(local[0] as u8, local[1] as u8, local[2] as u8)
                        .0;
                    if overlay {
                        id = world.block_at(at.x, at.y, at.z).unwrap_or(id);
                    }
                    let kind = registry.farming.kind(id);
                    if kind.ticks() {
                        let settled = matches!(kind, Kind::Grass | Kind::Mycelium)
                            .then(|| grass(world, registry, id, at, &mut Roll::new(roll.seed())));
                        hits.push(OldHit {
                            at,
                            id,
                            kind,
                            roll: roll.seed(),
                            settled,
                        });
                    }
                }
            }
        }
        (hits, fresh)
    };
    let active = &sections.active_chunks;
    let visited: Vec<_> = if active.len() >= PARALLEL_MIN_CHUNKS {
        active.par_iter().with_min_len(16).map(visit).collect()
    } else {
        active.iter().map(visit).collect()
    };
    for (slot, (_, fresh)) in visited.iter().enumerate() {
        if let Some((pos, revision, mask)) = fresh {
            state.farm_sections.chunks.insert(
                *pos,
                CachedMask {
                    revision: *revision,
                    mask: *mask,
                    slot,
                },
            );
        }
    }
    for hit in visited.into_iter().flat_map(|(hits, _)| hits) {
        match hit.settled {
            Some(Some(outcome)) => changes.push(Change {
                at: hit.at,
                was: hit.id,
                outcome,
            }),
            Some(None) => {}
            None => tick_cell(
                state,
                hit.at,
                hit.id,
                hit.kind,
                &mut Roll::new(hit.roll),
                &mut changes,
            ),
        }
    }
    changes
}

fn run_before(
    state: &mut TickState,
    writes: &mut Vec<(BlockPos, u32)>,
    spawned: &mut Vec<EntityId>,
) {
    let speed =
        crate::command_rules::integer(state, crate::command_rules::IntRule::RANDOM_TICK_SPEED)
            .max(0) as u32;
    let changes = sample_before(state, speed);
    let mut staged = Vec::new();
    apply(state, changes, spawned, &mut staged);
    for (pos, new) in staged {
        writes.retain(|(written, _)| *written != pos);
        writes.push((pos, new));
    }
}

#[test]
fn every_sample_keeps_coordinates_order_and_next_roll_across_sections() {
    let (state, _) = setup();
    let wheat = block(&state, "wheat", &[("age", "2")]);
    let air = BlockStateId(state.registry.states.air);
    let pos = ChunkPos { x: -2, z: 1 };
    let mut chunk = Chunk::empty(
        pos,
        air,
        mc_data::Identifier::parse("minecraft:plains").unwrap(),
    );
    let indices = [0, 1, 2, chunk.sections.len() - 1];
    for index in indices {
        if index == 2 {
            // Adjacent one-bit matches, including the final offsets in a
            // band. Empty columns and rows skip different draws.
            for y in (0..16).step_by(2) {
                for x in [0, 1, 14, 15] {
                    chunk.sections[index].set(x, y, 3, BlockStateId(wheat));
                }
            }
        } else {
            chunk.sections[index] = ChunkSection::filled(BlockStateId(wheat), air);
        }
    }
    let mask = FarmSections::compute(&state.registry.farming, &chunk);
    for (seed, tick, speed) in [0, 1, 2, 3, 4, 7, 8, 9, 40, 700]
        .into_iter()
        .map(|speed| (42, 7, speed))
        .chain([(u64::MAX, u64::MAX, 41)])
    {
        let mut hits = Vec::new();
        sample_chunk(
            &state.world,
            &state.registry,
            0,
            crate::fire::lava_columns(&state)(pos),
            hash(&[seed, tick]),
            speed,
            &chunk,
            &mask,
            &mut hits,
        );
        let mut hits = hits.into_iter();
        for index in indices {
            for sample in 0..u64::from(speed) {
                let mut roll = Roll::new(hash(&[
                    seed,
                    tick,
                    pos.x as u64,
                    pos.z as u64,
                    index as u64,
                    sample,
                ]));
                let expected = BlockPos {
                    x: pos.x * 16 + roll.below(16) as i32,
                    y: chunk.geometry().min_y() + index as i32 * 16 + roll.below(16) as i32,
                    z: pos.z * 16 + roll.below(16) as i32,
                };
                if chunk.sections[index]
                    .get(
                        expected.x.rem_euclid(16) as u8,
                        expected.y.rem_euclid(16) as u8,
                        expected.z.rem_euclid(16) as u8,
                    )
                    .0
                    != wheat
                {
                    continue;
                }
                let Some(Hit::Pending {
                    at, id, roll: next, ..
                }) = hits.next()
                else {
                    panic!("missing crop draw {index}/{sample}");
                };
                assert_eq!((at, id, next), (expected, wheat, roll.seed()));
            }
        }
        assert!(hits.next().is_none());
    }
}

#[test]
fn packed_layer_edges_and_ticking_slot_zero_keep_all_crop_pops() {
    let (mut state, _) = setup();
    let pos = ChunkPos { x: 20, z: -17 };
    let air = BlockStateId(state.registry.states.air);
    let wheat = BlockStateId(block(&state, "wheat", &[("age", "2")]));
    let mut chunk = Chunk::empty(
        pos,
        air,
        mc_data::Identifier::parse("minecraft:plains").unwrap(),
    );
    let bottom = chunk.geometry().min_y();
    // Five slots: three-bit entries, 21 cells per packed word. The word
    // starting at cell 252 straddles Y=0/1; the final word has padding.
    let section = &mut chunk.sections[0];
    section.set(0, 7, 0, BlockStateId(state.registry.states.dirt));
    section.set(1, 7, 0, BlockStateId(state.registry.states.stone));
    section.set(2, 7, 0, BlockStateId(block(&state, "cobblestone", &[])));
    for x in 0..16 {
        section.set(x, 1, 0, wheat);
        section.set(x, 15, 15, wheat);
    }
    chunk.sections[1] = ChunkSection::filled(wheat, air);
    chunk.sections[1].set(0, 0, 0, air);
    // A full section with two inert slots and two ticking ones. Both crops
    // must pop on stone, on opposite sides of the Z=3/4 band boundary.
    let carrots = BlockStateId(block(&state, "carrots", &[("age", "1")]));
    let section = &mut chunk.sections[2];
    *section = ChunkSection::filled(BlockStateId(state.registry.states.stone), air);
    section.set(0, 0, 0, BlockStateId(state.registry.states.dirt));
    for x in 0..16 {
        section.set(x, 1, 3, wheat);
        section.set(x, 1, 4, carrots);
    }
    state.world.admit_prebuilt_test_chunk(chunk);
    state
        .world
        .set_active_chunks(FxHashSet::from_iter([pos]), 0);

    let actual = sample(&mut state, 4096, 0);
    let expected = sample_reference(&mut state, 4096);
    for y in [bottom + 1, bottom + 15, bottom + 17] {
        assert!(expected.iter().any(|change| change.at.y == y));
    }
    for id in [wheat, carrots] {
        assert!(
            expected
                .iter()
                .any(|change| change.at.y == bottom + 33 && change.was == id.0)
        );
    }
    let pops = |change: &Change| {
        assert!(matches!(change.outcome, Outcome::Pop));
        (change.at, change.was)
    };
    assert!(actual.iter().map(pops).eq(expected.iter().map(pops)));
}

#[test]
fn pending_wheat_in_filled_section_with_unused_crop_slot_still_drops_seeds() {
    let (mut state, _) = setup();
    let pos = ChunkPos { x: -3, z: 5 };
    let air = BlockStateId(state.registry.states.air);
    let stone = BlockStateId(state.registry.states.stone);
    let wheat = block(&state, "wheat", &[("age", "2")]);
    let mut chunk = Chunk::empty(
        pos,
        air,
        mc_data::Identifier::parse("minecraft:plains").unwrap(),
    );
    let section = &mut chunk.sections[0];
    *section = ChunkSection::filled(stone, air);
    for y in 0..16 {
        section.set(0, y, 0, BlockStateId(state.registry.states.dirt));
    }
    section.set(1, 0, 0, BlockStateId(wheat));
    section.set(1, 0, 0, stone);
    state.world.admit_prebuilt_test_chunk(chunk);
    state
        .world
        .set_active_chunks(FxHashSet::from_iter([pos]), 0);
    assert!(sample(&mut state, 3, 0).is_empty());

    let mut roll = Roll::new(hash(&[
        state.world.seed() as u64,
        state.tick,
        pos.x as u64,
        pos.z as u64,
        0,
        1,
    ]));
    let at = BlockPos {
        x: pos.x * 16 + roll.below(16) as i32,
        y: state.world.geometry().min_y() + roll.below(16) as i32,
        z: pos.z * 16 + roll.below(16) as i32,
    };
    state.world.set_block(at.x, at.y, at.z, wheat);
    let mut writes = Vec::new();
    let mut spawned = Vec::new();
    run(&mut state, &mut writes, &mut spawned);
    assert_eq!(writes, [(at, air.0)]);
    assert_eq!(state.world.block_at(at.x, at.y, at.z), Some(air.0));
    assert_eq!(spawned.len(), 1);
    let slot = state.entities.slot_of(spawned[0]).unwrap();
    let item = state.entities.row(slot).item.as_ref().unwrap();
    let name = state.registry.items.name_of(item.item_id).unwrap();
    assert_eq!((name.path(), item.count), ("wheat_seeds", 1));
}

#[test]
fn default_draws_pop_unsupported_crops_in_order_before_and_after_overlay_fold() {
    let (mut state, _) = setup();
    let pos = ChunkPos { x: -1, z: -1 };
    state
        .world
        .set_active_chunks(FxHashSet::from_iter([pos]), 0);
    let wheat = block(&state, "wheat", &[("age", "2")]);
    let air = state.registry.states.air;
    let [a, b, c] = [0, 1, 2].map(|sample| {
        let mut roll = Roll::new(hash(&[
            state.world.seed() as u64,
            state.tick,
            pos.x as u64,
            pos.z as u64,
            0,
            sample,
        ]));
        BlockPos {
            x: pos.x * 16 + roll.below(16) as i32,
            y: state.world.geometry().min_y() + roll.below(16) as i32,
            z: pos.z * 16 + roll.below(16) as i32,
        }
    });
    for at in [a, c] {
        state.world.set_block(at.x, at.y, at.z, wheat);
    }
    state.world.fold_overlay();
    let check = |state: &mut TickState, expected| {
        let changes = sample(state, 3, 0);
        assert_eq!(describe(&changes), describe(&sample_reference(state, 3)));
        let pops: Vec<_> = changes
            .into_iter()
            .filter_map(|change| matches!(change.outcome, Outcome::Pop).then_some(change.at))
            .collect();
        assert_eq!(pops, expected);
    };
    check(&mut state, [a, c]);
    state.world.set_block(a.x, a.y, a.z, air);
    state.world.set_block(b.x, b.y, b.z, wheat);
    check(&mut state, [b, c]);
    state.world.fold_overlay();
    check(&mut state, [b, c]);
    let mut writes = Vec::new();
    run(&mut state, &mut writes, &mut Vec::new());
    assert_eq!(writes, [(b, air), (c, air)]);
}

#[test]
fn lava_motion_and_overlay_keep_ordered_ignitions_and_crop_drops() {
    use crate::commands::GameMode;
    let (mut state, player) = setup();
    let slot = state.entities.slot_of(player).unwrap();
    let pos = ChunkPos { x: -1, z: 0 };
    state
        .world
        .set_active_chunks([pos].into_iter().collect(), 0);
    let planks = block(&state, "oak_planks", &[]);
    let lava = state.registry.states.lava_levels[0];
    let wheat = block(&state, "wheat", &[("age", "0")]);
    for x in -2..=0 {
        for z in 6..=8 {
            state
                .world
                .set_block(x, Y + 4, z, if (x, z) == (-1, 7) { lava } else { planks });
        }
    }
    state.world.fold_overlay();
    let check = |state: &mut TickState, ignite: bool, pop: bool| {
        let expected = sample_reference(state, 65536);
        assert_eq!(
            expected
                .iter()
                .any(|c| matches!(c.outcome, Outcome::Lava(_))),
            ignite
        );
        assert_eq!(
            expected.iter().any(|c| matches!(c.outcome, Outcome::Pop)),
            pop
        );
        for threshold in [0, usize::MAX] {
            assert_eq!(
                describe(&sample(state, 65536, threshold)),
                describe(&expected)
            );
        }
    };
    let rule = "fire_spread_radius_around_player";
    state.gamerules.insert(rule.into(), "1".into());
    state.entities.set_pos(slot, [0.0, f64::from(Y + 4), 7.0]);
    check(&mut state, false, false);
    // Unchanged blocks: moving just inside must reactivate the lava.
    state.entities.set_pos(slot, [-0.01, f64::from(Y + 4), 7.0]);
    check(&mut state, true, false);
    state.players.get_mut(&player).unwrap().game_mode = GameMode::Spectator;
    check(&mut state, false, false);
    state.gamerules.insert(rule.into(), "-1".into());
    check(&mut state, true, false);
    state.gamerules.insert(rule.into(), "0".into());
    state.world.set_block(-6, Y + 6, 8, wheat);
    check(&mut state, false, true);
    state.world.fold_overlay();
    check(&mut state, false, true);
}

// A surface at the last cell of a section. Its cover and plant support
// cross the vertical seam; all other sections have sparse eligible palettes.
const SURFACE: i32 = Y + 7;

struct Field {
    air: u32,
    grass: u32,
    dirt: u32,
}

impl mc_world::ChunkGenerator for Field {
    fn generate(&self, pos: ChunkPos) -> Chunk {
        let mut chunk = Chunk::empty(
            pos,
            BlockStateId(self.air),
            mc_data::Identifier::parse("minecraft:plains").unwrap(),
        );
        for section in &mut chunk.sections {
            section.set(1, 0, 0, BlockStateId(self.grass));
        }
        for x in 0_u8..16 {
            for z in 0_u8..16 {
                let id = if (x + z).is_multiple_of(2) {
                    self.grass
                } else {
                    self.dirt
                };
                chunk.set_block(x, SURFACE, z, BlockStateId(id));
                if (x + z).is_multiple_of(8) {
                    chunk.set_block(x, SURFACE + 1, z, BlockStateId(self.dirt));
                }
            }
        }
        chunk.status = "minecraft:full".into();
        chunk
    }
}

fn field_pair(centers: &[ChunkPos], view: i32, sim: i32) -> [TickState; 2] {
    use std::sync::Arc;

    let registry = Arc::new(crate::tick_tests::full_registry());
    let generator = Arc::new(Field {
        air: registry.states.air,
        grass: registry.states.grass_block,
        dirt: registry.states.dirt,
    });
    let square = |radius| {
        centers
            .iter()
            .flat_map(move |&center| crate::world::chunks_in_radius(center, radius))
    };
    let want = square(view).map(|pos| (pos, 0)).collect();
    let active: FxHashSet<_> = square(sim).collect();
    std::array::from_fn(|_| {
        let mut world = crate::world::ChunkWorld::new(
            42,
            generator.clone(),
            &registry,
            BlockStateId(registry.states.air),
            [0, SURFACE + 1, 0],
            mc_world::OVERWORLD_GEOMETRY,
        );
        world.ensure_blocking(&want);
        assert_eq!(world.resident_count(), want.len());
        world.set_active_chunks(active.clone(), 0);
        let mut state = TickState::new(Arc::clone(&registry), world, sim, 512);
        state.config_view_distance = view;
        let wheat = block(&state, "wheat", &[("age", "2")]);
        let leaves = block(
            &state,
            "oak_leaves",
            &[
                ("distance", "1"),
                ("persistent", "false"),
                ("waterlogged", "false"),
            ],
        );
        for x in -8..8 {
            for z in -8..8 {
                let id = match (x + z) & 3 {
                    0 => registry.states.stone,
                    1 => wheat,
                    2 => leaves,
                    _ => registry.states.air,
                };
                state.world.set_block(x, SURFACE + 1, z, id);
            }
        }
        state
    })
}

/// Time only farming. Independent, identical worlds advance together; verify
/// ordered post-images, scheduling and drop payloads outside both timers.
fn paired_tick(states: &mut [TickState; 2], tick: u64) -> [Duration; 2] {
    let mut elapsed = [Duration::ZERO; 2];
    let mut results = [(Vec::new(), Vec::new()), (Vec::new(), Vec::new())];
    let order = if tick.is_multiple_of(2) {
        [1, 0]
    } else {
        [0, 1]
    };
    for i in order {
        let state = &mut states[i];
        state.tick = tick;
        let (writes, spawned) = &mut results[i];
        writes.extend(
            state
                .world
                .overlay_entries()
                .map(|((x, y, z), id)| (BlockPos { x, y, z }, id)),
        );
        let start = Instant::now();
        if i == 0 {
            run_before(state, writes, spawned);
        } else {
            run(state, writes, spawned);
        }
        elapsed[i] = start.elapsed();
    }
    let [old, new] = states;
    assert_eq!(
        old.farm_sections.active_chunks,
        new.farm_sections.active_chunks
    );
    assert_eq!(results[0], results[1], "tick {tick}");
    assert_eq!(old.block_ticks.image(), new.block_ticks.image());
    for &id in &results[0].1 {
        let a = old.entities.slot_of(id).unwrap();
        let b = new.entities.slot_of(id).unwrap();
        assert_eq!(old.entities.pos(a), new.entities.pos(b));
        assert_eq!(old.entities.vel(a), new.entities.vel(b));
        assert_eq!(old.entities.row(a).item, new.entities.row(b).item);
    }
    assert_eq!(
        old.world.overlay_entries().collect::<FxHashMap<_, _>>(),
        new.world.overlay_entries().collect::<FxHashMap<_, _>>()
    );
    old.world.fold_overlay();
    new.world.fold_overlay();
    elapsed
}

#[test]
fn ordered_writes_drops_and_leaf_schedule_match_before_across_overlay_seams() {
    let mut states = field_pair(&[ChunkPos { x: 0, z: 0 }], 2, 2);
    for (tick, speed) in [4096, 0, 3, 31, 300].into_iter().enumerate() {
        for state in &mut states {
            state
                .gamerules
                .insert("random_tick_speed".into(), speed.to_string());
        }
        paired_tick(&mut states, tick as u64);
        if tick == 0 {
            let old = &states[0];
            assert!(old.block_ticks.image().next_sequence > 0, "stale leaves");
            assert!(
                old.entities
                    .slots()
                    .any(|slot| old.entities.row(slot).item.is_some()),
                "wheat drops"
            );
            // These cells were open grass before the same-tick stone overlay.
            assert!(
                (-8..8).any(|x| (-8..8).any(|z| {
                    (x + z) & 7 == 4
                        && old.world.block_at(x, SURFACE + 1, z) == Some(old.registry.states.stone)
                        && old.world.block_at(x, SURFACE, z) == Some(old.registry.states.dirt)
                })),
                "cover in the next section kills sampled grass"
            );
        }
    }
}

/// Four overlapping simulation squares, 16/8 residency/activity, default speed.
/// This measures farming alone; no player, networking or other phase time.
#[test]
#[ignore = "matched before/after farming microbenchmark"]
fn friends_run_micro() {
    let centers = [
        ChunkPos { x: -4, z: -4 },
        ChunkPos { x: -4, z: 4 },
        ChunkPos { x: 4, z: -4 },
        ChunkPos { x: 4, z: 4 },
    ];
    let mut states = field_pair(&centers, 16, 8);
    paired_tick(&mut states, 0);
    let active = states[0].farm_sections.active_chunks.len();
    assert_eq!(active, 625);
    let mut times = [Vec::new(), Vec::new()];
    for tick in 1..=40 {
        let [old, new] = paired_tick(&mut states, tick);
        times[0].push(old);
        times[1].push(new);
    }
    for (name, mut samples) in ["before", "after"].into_iter().zip(times) {
        samples.sort_unstable();
        let mean = samples.iter().sum::<Duration>() / samples.len() as u32;
        let p95 = samples[(95 * samples.len()).div_ceil(100) - 1];
        println!("{name} farming::run: {active} active, 40 ticks, mean={mean:?} p95={p95:?}");
    }
}

/// Run the same test executable from each revision on the four-CPU lane.
/// Time only sample (including Rayon workers); compare the ordered digest
/// and draw count across builds. Mutations and observations are not timed.
#[cfg(target_os = "linux")]
#[test]
#[ignore = "cross-revision CPU microbenchmark"]
fn sample_cpu_micro() {
    use mc_world::ChunkGenerator;
    use rustix::time::{ClockId, clock_gettime};
    use sha2::{Digest, Sha256};
    use std::sync::Arc;

    let cpu = || {
        let t = clock_gettime(ClockId::ProcessCPUTime);
        Duration::new(t.tv_sec as u64, t.tv_nsec as u32)
    };
    let registry = Arc::new(crate::tick_tests::full_registry());
    let field = Arc::new(Field {
        air: registry.states.air,
        grass: registry.states.grass_block,
        dirt: registry.states.dirt,
    });
    let mut world = crate::world::ChunkWorld::new(
        42,
        field.clone(),
        &registry,
        BlockStateId(field.air),
        [0, SURFACE + 1, 0],
        mc_world::OVERWORLD_GEOMETRY,
    );
    let mut active = FxHashSet::default();
    for x in -19..=20 {
        for z in -19..=20 {
            let pos = ChunkPos { x, z };
            active.insert(pos);
            // Give every section its own packed storage, not shared clones.
            world.admit_prebuilt_test_chunk(field.generate(pos));
        }
    }
    world.set_active_chunks(active, 0);
    let mut state = TickState::new(registry, world, 19, 512);
    let air = BlockStateId(field.air);
    let stone = BlockStateId(state.registry.states.stone);
    let mycelium = block(&state, "mycelium", &[("snowy", "false")]);
    let biome = mc_data::Identifier::parse("minecraft:plains").unwrap();
    for mode in [
        "warm",
        "sparse",
        "filled",
        "scattered",
        "mixed",
        "saturated",
    ] {
        if !matches!(mode, "warm" | "sparse") {
            // 4096 non-air cells. 16 grass blocks on one shelf or across
            // all Y, then 64 mixed grass/mycelium or 256 (all bands hit).
            let width = match mode {
                "mixed" => 4,
                "saturated" => 16,
                _ => 1,
            };
            for &pos in &state.farm_sections.active_chunks {
                let mut chunk = Chunk::empty(pos, air, biome.clone());
                for (i, section) in chunk.sections.iter_mut().enumerate() {
                    *section = ChunkSection::filled(stone, air);
                    for y in 0..16 {
                        for z in 0..16 {
                            section.set(15, y, z, BlockStateId(field.dirt));
                        }
                        let height = if mode == "filled" { i as u8 % 16 } else { y };
                        for step in 0..width {
                            let id = if step % 2 == 0 { field.grass } else { mycelium };
                            section.set(1 + y % 13, height, (y + step) % 16, BlockStateId(id));
                        }
                    }
                    assert_eq!(section.non_air_count(), 4096);
                }
                chunk.status = "minecraft:full".into();
                state.world.admit_prebuilt_test_chunk(chunk);
            }
        }
        let mut times = Vec::new();
        let mut wall = Vec::new();
        let mut changes = 0;
        let mut draws = 0;
        let mut digest = Sha256::new();
        for tick in 0..104 {
            state.tick = tick;
            if mode != "warm" {
                // Eight committed edits plus eight still in the overlay.
                for pending in [false, true] {
                    for i in 0..8 {
                        let cx = ((tick as i32 * 13 + i * 7) % 40) - 19;
                        let cz = (i * 5 + i32::from(pending)) - 19;
                        let id = if (tick / 40) % 2 == 0 {
                            field.dirt
                        } else {
                            field.grass
                        };
                        state.world.set_block(cx * 16, SURFACE, cz * 16 + 2, id);
                    }
                    if !pending {
                        state.world.fold_overlay();
                    }
                }
            }
            let start = cpu();
            let clock = Instant::now();
            let out = sample(&mut state, 3, PARALLEL_MIN_CHUNKS);
            let elapsed = clock.elapsed();
            let used = cpu() - start;
            if tick >= 8 {
                times.push(used);
                wall.push(elapsed);
                changes += out.len();
                draws += state
                    .farm_sections
                    .chunks
                    .values()
                    .map(|cached| 3 * cached.mask.sections.count_ones())
                    .sum::<u32>();
                digest.update(tick.to_le_bytes());
                for change in describe(&out) {
                    digest.update(change.as_bytes());
                }
            }
            state.world.fold_overlay();
        }
        assert_eq!(state.farm_sections.active_chunks.len(), 1600);
        assert!(changes > 0);
        times.sort_unstable();
        wall.sort_unstable();
        let n = times.len();
        let mean = times.iter().sum::<Duration>() / n as u32;
        let p95 = (95 * n).div_ceil(100) - 1;
        println!(
            "{mode} workers={} chunks=1600 ticks={n} draws={draws} changes={changes} \
             digest={:x} cpu_mean={mean:?} cpu_p50={:?} cpu_p95={:?} wall_p50={:?} wall_p95={:?}",
            rayon::current_num_threads(),
            digest.finalize(),
            times[n / 2],
            times[p95],
            wall[n / 2],
            wall[p95],
        );
    }
}
