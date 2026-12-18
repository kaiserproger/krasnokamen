use super::*;
use crate::dimensions::Dimension;
use mc_world::{BlockPos, ChunkPos};

const WITHER: &str = "minecraft:wither_skeleton";
const BLAZE: &str = "minecraft:blaze";

fn block(state: &TickState, name: &str) -> u32 {
    state
        .registry
        .blocks
        .block(&mc_data::Identifier::parse(name).unwrap())
        .unwrap()
        .default
        .0
}

fn generated_start(state: &TickState) -> BlockPos {
    let source = state.world.chunk_source();
    let target = [mc_data::Identifier::parse("minecraft:fortress").unwrap()];
    for ring in 0..=3 {
        for pos in source
            .generator
            .structure_candidates_in_ring(&target, (0, 0), ring)
        {
            if let Some(site) = source.generator.structure_sites_at(&target, pos).first() {
                return site.position;
            }
        }
    }
    panic!("no fortress near the fixture origin");
}

fn fortress_at(state: &TickState, x: i32, y: i32, z: i32) -> bool {
    entries_at(state, x, y, z, MobCategory::Monster)
        .list
        .iter()
        .any(|entry| entry.entity_type.as_str() == WITHER)
}

struct Floor(mc_world::BlockStateId, mc_world::BlockStateId);

impl mc_world::ChunkGenerator for Floor {
    fn generate(&self, pos: ChunkPos) -> mc_world::Chunk {
        let mut chunk = mc_world::Chunk::empty_with_geometry(
            pos,
            self.0,
            mc_data::Identifier::parse("minecraft:nether_wastes").unwrap(),
            Dimension::Nether.geometry(),
        );
        chunk.has_skylight = false;
        for x in 0..16 {
            for z in 0..16 {
                chunk.set_block(x, 64, z, self.1);
            }
        }
        chunk
    }
}

fn room() -> TickState {
    use std::sync::Arc;
    let registry = Arc::new(crate::registry::CoreRegistry::load(None).unwrap());
    let air = mc_world::BlockStateId(registry.states.air);
    let mut world = crate::world::ChunkWorld::in_dimension(
        1234,
        Dimension::Nether,
        Arc::new(Floor(air, mc_world::BlockStateId(registry.states.stone))),
        &registry,
        air,
        [8, 65, 8],
    );
    let start = ChunkPos { x: 0, z: 0 };
    world.ensure_blocking(&[(start, 0)].into_iter().collect());
    world.set_active_chunks([start].into_iter().collect(), 0);
    let mut state = TickState::new(registry, world, 1, 512);
    state.dimension = Dimension::Nether;
    state
}

#[test]
fn nether_monsters_use_species_light_and_ground_rules() {
    let mut state = room();
    state
        .world
        .set_block(0, 65, 8, block(&state, "minecraft:glowstone"));
    state.world.fold_overlay();
    let permits = |state: &TickState, name: &str, x: i32| {
        let pos = [f64::from(x) + 0.5, 65.0, 8.5];
        let id = state.registry.entity_type_id(name).unwrap();
        let bp = state.registry.blueprint(id).unwrap();
        let at = [x, 65, 8];
        fits_habitat(state, bp, pos, at) && light_and_space_allow(state, bp, pos, at, &mut Rng(1))
    };
    assert_eq!(state.world.light_at(7, 65, 8).unwrap().1, 8);
    assert_eq!(state.world.light_at(8, 65, 8).unwrap().1, 7);
    for name in [WITHER, "minecraft:skeleton"] {
        assert!(permits(&state, name, 8));
        assert!(!permits(&state, name, 7), "{name} at light 8");
    }
    assert_eq!(state.world.light_at(3, 65, 8).unwrap().1, 12);
    assert_eq!(state.world.light_at(4, 65, 8).unwrap().1, 11);
    for name in [BLAZE, "minecraft:zombified_piglin"] {
        assert!(!permits(&state, name, 3), "{name} at light 12");
        assert!(permits(&state, name, 4), "{name} at light 11");
    }
    // Keep the emitter below the feet, clear of even a 2.08-wide spawn box.
    let glowstone = block(&state, "minecraft:glowstone");
    state.world.set_block(0, 65, 8, state.registry.states.air);
    state.world.set_block(1, 64, 8, glowstone);
    state.world.fold_overlay();
    assert_eq!(state.world.light_at(1, 65, 8).unwrap().1, 14);
    assert!(permits(&state, "minecraft:magma_cube", 1));
    state.world.set_block(1, 64, 8, state.registry.states.stone);
    state.world.set_block(0, 65, 8, glowstone);
    state.world.fold_overlay();
    state.world.set_block(8, 67, 8, state.registry.states.stone);
    assert!(!permits(&state, WITHER, 8), "two-block clearance");
    assert!(permits(&state, BLAZE, 8));
    state.world.set_block(8, 64, 8, state.registry.states.air);
    assert!(!permits(&state, BLAZE, 8), "natural blaze needs ground");
    state
        .world
        .set_block(8, 64, 8, block(&state, "minecraft:nether_wart_block"));
    assert!(!permits(&state, "minecraft:zombified_piglin", 8));
    state
        .gamerules
        .insert("spawn_monsters".into(), "false".into());
    assert!(!permits(&state, WITHER, 9));
    assert!(!permits(&state, BLAZE, 4));
    state.gamerules.remove("spawn_monsters");
    state.difficulty = mc_survival::Difficulty::Peaceful;
    assert!(!permits(&state, BLAZE, 4));
    assert!(!permits(&state, WITHER, 9));
}

fn with_start(chunk: &mc_world::Chunk, name: &str, y: i32, radius: i32) -> mc_world::Chunk {
    let mut other = chunk.clone();
    mc_world::structure_starts::insert(
        &mut other,
        &mc_world::chunk::GeneratedStructureSite {
            structure: mc_data::Identifier::parse(name).unwrap(),
            position: BlockPos { x: 8, y, z: 8 },
            start_chunk: (0, 0),
        },
        BlockPos {
            x: 8 - radius,
            y: 30,
            z: 8 - radius,
        },
        BlockPos {
            x: 8 + radius,
            y: 71,
            z: 8 + radius,
        },
    );
    other
}

#[test]
fn each_member_needs_its_own_spawn_entry_even_on_a_valid_floor() {
    fn pack(state: &mut TickState, column: [i32; 2], seed: u64) -> Vec<(String, [f64; 3])> {
        census(state, &[]);
        let mut changes = ChangeSet::default();
        spawn_group_in_column(
            state,
            &[],
            column,
            MobCategory::Monster,
            70,
            &mut Rng(seed),
            &mut changes,
        );
        changes
            .entities_spawned
            .into_iter()
            .map(|id| {
                let slot = state.entities.slot_of(id).unwrap();
                let EntityKind::Mob { type_id } = state.entities.body(slot).kind else {
                    panic!()
                };
                (
                    state.registry.entity_type_name(type_id).unwrap().to_owned(),
                    state.entities.pos(slot),
                )
            })
            .collect()
    }
    let mut state = room();
    let chunk = with_start(
        state.world.chunk(ChunkPos { x: 0, z: 0 }).unwrap(),
        "minecraft:fortress",
        65,
        32,
    );
    state.world.admit_prebuilt_test_chunk(chunk);
    // Four attempts outside the cross and one inside. Every cell has
    // identical support, light and air; only the structure rule differs.
    assert_eq!(
        pack(&mut state, [12, 10], 13051),
        [(WITHER.into(), [10.5, 65.0, 12.5])]
    );
    let group = pack(&mut state, [8, 8], 1303);
    assert!(group.iter().all(|(name, _)| name == WITHER));
    assert_eq!(group.len(), 4, "five attempts, four cluster admissions");
    state.dimension = Dimension::Overworld;
    assert!(!fortress_at(&state, 8, 65, 8));
    state.dimension = Dimension::End;
    assert!(!fortress_at(&state, 8, 65, 8));
}

#[test]
fn a_brick_floor_or_unrelated_start_does_not_create_a_fortress() {
    let mut state = room();
    state
        .world
        .set_block(8, 64, 8, block(&state, "minecraft:nether_bricks"));
    state.world.fold_overlay();
    let start = ChunkPos { x: 0, z: 0 };
    let chunk = state.world.chunk(start).unwrap().clone();
    assert!(!fortress_at(&state, 8, 65, 8));
    for (name, y, radius) in [
        ("minecraft:bastion_remnant", 65, 32),
        ("minecraft:fortress", 64, 32),
        ("minecraft:fortress", 65, 33),
    ] {
        state
            .world
            .admit_prebuilt_test_chunk(with_start(&chunk, name, y, radius));
        assert!(
            !fortress_at(&state, 8, 65, 8),
            "{name} y={y} radius={radius}"
        );
    }
}

fn saved_room(dir: &std::path::Path, alter: impl FnOnce(&mut mc_world::Chunk)) -> TickState {
    saved_pair(dir, |owner, _| alter(owner))
}

fn saved_pair(
    dir: &std::path::Path,
    alter: impl FnOnce(&mut mc_world::Chunk, &mut mc_world::Chunk),
) -> TickState {
    use mc_world::{BlockStateId, ChunkGenerator};
    use std::sync::Arc;
    let registry = Arc::new(crate::registry::CoreRegistry::load(None).unwrap());
    let air = BlockStateId(registry.states.air);
    let floor = Floor(air, BlockStateId(registry.states.stone));
    let origin = ChunkPos { x: 0, z: 0 };
    let mut start = with_start(&floor.generate(origin), "minecraft:fortress", 65, 32);
    let mut east = floor.generate(ChunkPos { x: 2, z: 0 });
    alter(&mut start, &mut east);
    let store = crate::world::world_tests::native_store(dir, &registry);
    store
        .fill_generated(1, &[start, east], &registry.blocks, &registry.items)
        .unwrap();
    drop(store);
    let world = crate::world::ChunkWorld::new_native(
        42,
        crate::world::world_tests::native_store(dir, &registry),
        1,
        Arc::new(floor),
        &registry,
        air,
        [8, 65, 8],
        Dimension::Nether.geometry(),
    );
    let mut state = TickState::new(registry, world, 1, 512);
    state.dimension = Dimension::Nether;
    state
}

#[test]
fn unlinked_saved_room_checks_distance_and_local_cap_for_each_member() {
    let dir = tempfile::tempdir().unwrap();
    let mut state = saved_room(dir.path(), |_| {});
    let east = ChunkPos { x: 2, z: 0 };
    state
        .world
        .ensure_blocking(&[(east, 0)].into_iter().collect());
    assert!(state.world.chunk(ChunkPos { x: 0, z: 0 }).is_none());
    assert!(state.world.take_generated().is_none());
    let zombie = state.registry.entity_type_id("minecraft:zombie").unwrap();
    for _ in 0..69 {
        state.spawn_mob(zombie, [46.5, 65.0, 14.5], 20.0);
    }

    // The farthest of five wither skeleton attempts is at (39.5, 65, 9.5).
    // At 24.01 it alone clears the player. Moving farther away would free
    // four other positions, but the first birth has filled the local cap.
    for (x, before, births) in [(15.5, 69, 0), (15.49, 69, 1), (8.5, 70, 0)] {
        let observers = [[x, 65.0, 9.5]];
        census(&mut state, &observers);
        assert_eq!(state.spawn_census.local_count(0, 0), before);
        let mut changes = ChangeSet::default();
        let count = spawn_group_in_column(
            &mut state,
            &observers,
            [36, 8],
            MobCategory::Monster,
            4,
            &mut Rng(1303),
            &mut changes,
        );
        assert_eq!(count, births);
        assert_eq!(changes.entities_spawned.len(), births);
        assert_eq!(state.spawn_census.local_count(0, 0), before + births);
        for id in changes.entities_spawned {
            let slot = state.entities.slot_of(id).unwrap();
            assert_eq!(state.entities.pos(slot), [39.5, 65.0, 9.5]);
            let EntityKind::Mob { type_id } = state.entities.body(slot).kind else {
                panic!("natural pack emitted a non-mob");
            };
            assert_eq!(state.registry.entity_type_name(type_id), Some(WITHER));
        }
    }
}

#[test]
fn checkpoint_overlay_supersedes_pending_ticket_and_surveys_without_reloading() {
    let dir = tempfile::tempdir().unwrap();
    let mut state = saved_room(dir.path(), |_| {});
    let room = ChunkPos { x: 2, z: 0 };
    let want = [(room, 0)].into_iter().collect();
    state.world.ensure(&want);
    state.world.wait_for_ready_for_test(room);
    assert!(state.world.chunk(room).is_none());
    // A WAL replay edit reaches checkpoint before the ready image can land.
    let replacement = state.registry.states.dirt;
    state.world.set_block(35, 64, 5, replacement);
    state.world.fold_overlay();
    assert!(!state.world.overlay_is_empty());
    assert_eq!(state.world.flush_dirty(&Default::default()).unwrap(), 1);
    let revision = state.world.chunk_revision(room.x, room.z);
    assert_eq!(state.world.block_at(35, 64, 5), Some(replacement));
    assert!(
        entries_at(&state, 35, 65, 5, MobCategory::Monster)
            .list
            .is_empty(),
        "no biome answer before the checkpoint-owned image has a survey"
    );
    // Normal admission must schedule a metadata-only survey for an already
    // resident column. The blocking initial-load path joins that same work.
    assert!(state.world.ensure(&want).is_empty());
    assert!(state.world.ensure_blocking(&want).is_empty());
    assert_eq!(state.world.chunk_revision(room.x, room.z), revision);
    assert_eq!(state.world.block_at(35, 64, 5), Some(replacement));
    assert!(fortress_at(&state, 35, 65, 5));
    assert!(!fortress_at(&state, 43, 65, 5));
    assert_eq!(state.world.resident_count(), 1);
    assert!(state.world.take_generated().is_none());
}

#[test]
fn failed_owner_before_any_neighbour_stays_quarantined_across_materialization() {
    let dir = tempfile::tempdir().unwrap();
    let mut state = saved_room(dir.path(), |_| {});
    let origin = ChunkPos { x: 0, z: 0 };
    state
        .world
        .set_opaque_block_entity(BlockPos { x: 8, y: 65, z: 8 }, None);
    assert!(state.world.chunk(origin).is_some());
    state
        .world
        .reject_resident(origin, "unreadable owner".into());
    assert!(state.world.load_error(origin).is_some());
    let room = ChunkPos { x: 2, z: 0 };
    state
        .world
        .set_opaque_block_entity(BlockPos { x: 35, y: 65, z: 5 }, None);
    assert!(state.world.chunk(room).is_some());
    assert!(
        entries_at(&state, 35, 65, 5, MobCategory::Monster)
            .list
            .is_empty()
    );
    state
        .world
        .ensure_blocking(&[(room, 0)].into_iter().collect());
    assert!(
        entries_at(&state, 35, 65, 5, MobCategory::Monster)
            .list
            .is_empty()
    );
    assert!(
        !entries_at(&state, 43, 65, 5, MobCategory::Monster)
            .list
            .is_empty()
    );
    assert_eq!(state.world.fortresses.probes, 23);
}

#[test]
fn corrupt_saved_start_never_turns_into_a_negative_biome_answer() {
    use mc_nbt::Tag;
    for malformed in [
        Tag::Int(1),
        Tag::Compound(vec![("starts".into(), Tag::Int(2))]),
        Tag::Compound(vec![(
            "starts".into(),
            Tag::Compound(vec![("minecraft:fortress".into(), Tag::Int(3))]),
        )]),
    ] {
        let dir = tempfile::tempdir().unwrap();
        let mut state = saved_room(dir.path(), |owner| {
            owner.extras = vec![("structures".into(), malformed)];
        });
        let source = state.world.chunk_source();
        let reader = source.native.as_ref().unwrap().checkpoint_reader().unwrap();
        let origin = ChunkPos { x: 0, z: 0 };
        assert!(reader.structure_starts_at(1, origin, false).is_err());
        assert!(
            reader
                .native_structure_bounds_at(1, origin, "minecraft:fortress")
                .is_err()
        );
        let room = ChunkPos { x: 2, z: 0 };
        state
            .world
            .ensure_blocking(&[(room, 0)].into_iter().collect());
        assert!(state.world.chunk(room).is_some());
        assert!(
            entries_at(&state, 35, 65, 5, MobCategory::Monster)
                .list
                .is_empty()
        );
        assert!(
            !entries_at(&state, 43, 65, 5, MobCategory::Monster)
                .list
                .is_empty()
        );
        assert!(state.world.chunk(origin).is_none());
    }
}

#[test]
fn memory_only_loader_refuses_start_probes_but_still_delivers_plain_jobs() {
    use mc_chunk_loader::{ChunkLoader, StartProbe};
    use std::sync::Arc;
    let state = room();
    let mut loader = ChunkLoader::spawn(state.world.chunk_source(), 1);
    let pos = ChunkPos { x: 2, z: 0 };
    let probe = Arc::new(StartProbe::new(
        ChunkPos { x: 0, z: 0 },
        "minecraft:fortress",
    ));
    assert!(!loader.try_submit_with_starts(pos, 1, 0, vec![Arc::clone(&probe)]));
    assert!(probe.result().is_none());
    assert_eq!(loader.pending(), 0);
    assert!(loader.try_submit(pos, 2, 0));
    let (key, ticket, result) = loader.recv();
    let (column, generated) = result.unwrap();
    assert!(generated);
    assert_eq!((key, ticket, column.pos), (pos, 2, pos));
}

#[test]
fn stored_start_outside_current_grid_survives_cancel_and_recent_readmission() {
    use mc_world::ChunkGenerator;
    use std::sync::Arc;

    let dir = tempfile::tempdir().unwrap();
    let registry = Arc::new(crate::registry::CoreRegistry::load(None).unwrap());
    let air = mc_world::BlockStateId(registry.states.air);
    let floor = Floor(air, mc_world::BlockStateId(registry.states.stone));
    let store = crate::world::world_tests::native_store(dir.path(), &registry);
    let origin = ChunkPos { x: 0, z: 0 };
    let old = with_start(&floor.generate(origin), "minecraft:fortress", 65, 32);
    let north = ChunkPos { x: 0, z: -2 };
    let east = ChunkPos { x: 2, z: 0 };
    let away = ChunkPos { x: 10, z: 0 };
    // The currently selected generator has no starts at all. No membership
    // can be inferred from its grid, from other chunks or from the floor.
    let mut columns = [
        old,
        floor.generate(north),
        floor.generate(east),
        floor.generate(away),
    ];
    // Match a completed Nether save. An omitted sky layer needs a repair
    // checkpoint, which would rightly prevent eviction of that column.
    for chunk in &mut columns {
        mc_light::bake_missing(chunk, &registry.light);
    }
    store
        .fill_generated(1, &columns, &registry.blocks, &registry.items)
        .unwrap();
    drop(store);
    let store = crate::world::world_tests::native_store(dir.path(), &registry);
    let world = crate::world::ChunkWorld::new_native(
        42,
        store,
        1,
        Arc::new(floor),
        &registry,
        air,
        [8, 65, 8],
        Dimension::Nether.geometry(),
    );
    let mut state = TickState::new(registry, world, 1, 512);
    state.dimension = Dimension::Nether;
    let first = [(north, 0), (east, 1)].into_iter().collect();
    state.world.ensure(&first);
    state.world.wait_for_ready_for_test(north);
    // Discard the original ticket after it completed. The other ticket
    // overlaps the required origin; it must not depend on that admission.
    let wanted = [(east, 0), (away, 1)].into_iter().collect();
    state.world.ensure_blocking(&wanted);
    assert!(state.world.chunk(north).is_none());
    assert!(state.world.chunk(origin).is_none());
    assert!(fortress_at(&state, 35, 65, 5));
    state
        .world
        .set_block(168, 64, 8, block(&state, "minecraft:nether_bricks"));
    assert!(state.world.biome_at(168, 65, 8).is_some());
    assert!(!fortress_at(&state, 168, 65, 8));
    assert!(state.world.take_generated().is_none());
    let probes = state.world.fortresses.probes;
    assert!(
        state
            .world
            .evict_outside(&Default::default())
            .contains(&east)
    );
    assert!(!fortress_at(&state, 35, 65, 5), "unloaded feet");
    state.world.ensure_blocking(&wanted);
    assert_eq!(state.world.fortresses.probes, probes);
    assert!(fortress_at(&state, 35, 65, 5));
    state
        .world
        .ensure_blocking(&[(origin, 0)].into_iter().collect());
    state
        .world
        .reject_resident(origin, "rejected structure metadata".into());
    assert!(
        entries_at(&state, 35, 65, 5, MobCategory::Monster)
            .list
            .is_empty()
    );

    // Churn out the last neighbour holding a reference to the quarantined
    // start. A subsequent load must neither reuse nor re-read its old image.
    let keep_away = [(away, 0)].into_iter().collect();
    assert!(state.world.evict_outside(&keep_away).contains(&east));
    for i in 0..crate::world::RECENT_CHUNKS {
        state
            .world
            .admit_prebuilt_test_chunk(mc_world::Chunk::empty_with_geometry(
                ChunkPos {
                    x: 100 + i as i32,
                    z: 0,
                },
                air,
                mc_data::Identifier::parse("minecraft:nether_wastes").unwrap(),
                Dimension::Nether.geometry(),
            ));
    }
    state.world.evict_outside(&keep_away);
    let probes = state.world.fortresses.probes;
    state.world.ensure_blocking(&wanted);
    assert_eq!(
        state.world.fortresses.probes - probes,
        23,
        "all but quarantined origin"
    );
    assert!(state.world.biome_at(35, 65, 5).is_some());
    assert!(
        entries_at(&state, 35, 65, 5, MobCategory::Monster)
            .list
            .is_empty()
    );
    assert!(
        !entries_at(&state, 168, 65, 8, MobCategory::Monster)
            .list
            .is_empty()
    );
}

#[test]
fn fortress_table_keeps_weighted_counts_but_not_weight_in_member_identity() {
    let state = room();
    let table = &state.registry.fortress.monsters;
    let authored = table
        .iter()
        .map(|entry| {
            (
                entry.entity_type.as_str(),
                entry.weight,
                entry.min_count,
                entry.max_count,
            )
        })
        .collect::<Vec<_>>();
    assert_eq!(
        authored,
        [
            (BLAZE, 10, 2, 3),
            ("minecraft:zombified_piglin", 5, 4, 4),
            (WITHER, 8, 5, 5),
            ("minecraft:skeleton", 2, 5, 5),
            ("minecraft:magma_cube", 3, 4, 4),
        ]
    );
    let habitat = entries_at(&state, 8, 65, 8, MobCategory::Monster);
    assert!(habitat.admits("minecraft:magma_cube", 4, 4, true));
    assert!(!habitat.admits("minecraft:magma_cube", 2, 5, true));
    assert!(!habitat.admits(WITHER, 5, 5, true));
    let fortress = PackEntries {
        list: table,
        fortress: true,
    };
    assert!(fortress.admits("minecraft:zombified_piglin", 4, 4, false));
    assert!(!fortress.admits("minecraft:zombified_piglin", 2, 4, false));
}

const CROSS: &str = "KrasnokamenFortressCross";

fn west_link(column: &mut mc_world::Chunk) -> &mut Vec<(String, mc_nbt::Tag)> {
    use mc_nbt::Tag;
    let Tag::Compound(structures) = &mut column.extras[0].1 else {
        unreachable!()
    };
    structures.push((CROSS.into(), Tag::IntArray(vec![-2, 0])));
    let Tag::Compound(starts) = &mut structures[0].1 else {
        unreachable!()
    };
    starts
}

#[test]
fn local_start_wins_over_competing_uncovered_cross_without_losing_its_own_piece() {
    let dir = tempfile::tempdir().unwrap();
    let mut state = saved_room(dir.path(), |column| {
        west_link(column);
    });
    let p = ChunkPos { x: 0, z: 0 };
    state.world.ensure_blocking(&[(p, 0)].into_iter().collect());
    assert!(
        state.world.take_generated().is_none(),
        "reopened native column"
    );
    let q = ChunkPos { x: -2, z: 0 };
    assert!(
        mc_worldgen::NetherGenerator::legacy_fortress_owners(state.world.chunk(p).unwrap()).eq([q])
    );
    assert!(state.world.chunk(q).is_none());
    // On stone, (3,5) is in the west owner's end room (+27,-3), but
    // outside both arms of the column's own cross (-5,-3).
    assert!(fortress_at(&state, 12, 65, 8));
    let gap = entries_at(&state, 3, 65, 5, MobCategory::Monster);
    assert!(
        !gap.fortress && !gap.list.is_empty(),
        "local gap uses biome"
    );
    state
        .world
        .set_block(3, 64, 5, block(&state, "minecraft:nether_bricks"));
    assert!(fortress_at(&state, 3, 65, 5), "local full-box fallback");
    eprintln!("saved P+cross reopened: own arm=fortress stone gap=biome brick gap=fortress");
}

#[test]
fn foreign_local_start_cannot_borrow_an_uncovered_native_cross() {
    use mc_nbt::{ListTag, Tag};
    let dir = tempfile::tempdir().unwrap();
    let mut state = saved_room(dir.path(), |column| {
        let Tag::Compound(start) = &mut west_link(column)[0].1 else {
            unreachable!()
        };
        start.push((
            "Children".into(),
            Tag::List(ListTag {
                element_type: 10,
                elements: vec![Tag::Compound(vec![(
                    "BB".into(),
                    Tag::IntArray(vec![-24, 30, -24, 40, 71, 40]),
                )])],
            }),
        ));
    });
    state
        .world
        .ensure_blocking(&[(ChunkPos { x: 0, z: 0 }, 0)].into_iter().collect());
    let gap = entries_at(&state, 3, 65, 5, MobCategory::Monster);
    assert!(!gap.fortress && !gap.list.is_empty());
}

#[test]
fn invalid_local_start_cannot_publish_a_cross_even_when_the_link_was_already_live() {
    use mc_nbt::Tag;
    let dir = tempfile::tempdir().unwrap();
    let mut state = saved_room(dir.path(), |column| {
        west_link(column).clear();
    });
    let p = ChunkPos { x: 0, z: 0 };
    let east = ChunkPos { x: 2, z: 0 };
    state
        .world
        .ensure_blocking(&[(p, 0), (east, 1)].into_iter().collect());
    let source = state.world.chunk_source();
    let q = ChunkPos { x: -2, z: 0 };
    let reader = source.native.as_ref().unwrap().checkpoint_reader().unwrap();
    assert_eq!(
        reader
            .native_structure_bounds_at(1, q, "minecraft:fortress")
            .unwrap(),
        mc_world::structure_starts::NativeStart::Uncovered
    );
    assert!(
        fortress_at(&state, 3, 65, 5),
        "empty local starts permit the link"
    );
    state
        .world
        .reject_resident(east, "unavailable unrelated owner".into());
    assert!(
        fortress_at(&state, 8, 65, 8),
        "unrelated failure is not a veto"
    );

    let mut ambiguous = with_start(state.world.chunk(p).unwrap(), "minecraft:fortress", 65, 32);
    let (_, Tag::Compound(structures)) = ambiguous
        .extras
        .iter_mut()
        .find(|(key, _)| key == "structures")
        .unwrap()
    else {
        unreachable!()
    };
    let (_, Tag::Compound(starts)) = structures
        .iter_mut()
        .find(|(key, _)| key == "starts")
        .unwrap()
    else {
        unreachable!()
    };
    starts.push(starts[0].clone());
    assert_eq!(
        mc_world::structure_starts::read(&ambiguous.extras, p, false)
            .unwrap()
            .len(),
        2
    );
    // A duplicate can reach observe in memory, but cannot be encoded in a
    // native checkpoint. Exercise admission, not a fabricated disk image.
    let other = tempfile::tempdir().unwrap();
    let store = crate::world::world_tests::native_store(other.path(), &state.registry);
    let err = store
        .fill_generated(
            1,
            std::slice::from_ref(&ambiguous),
            &state.registry.blocks,
            &state.registry.items,
        )
        .unwrap_err();
    assert!(err.to_string().contains("duplicate_field"), "{err}");
    eprintln!("duplicate P rejected by native writer: {err}; testing the in-memory admission");
    state.world.admit_prebuilt_test_chunk(ambiguous);
    assert_eq!(state.world.fortresses.contains(3, 65, 5, || false), None);
    assert!(
        entries_at(&state, 3, 65, 5, MobCategory::Monster)
            .list
            .is_empty()
    );
    // Inside the enclosing box, below every piece: the unreadable local
    // start matters only if there is an actual brick floor.
    assert_eq!(
        state.world.fortresses.contains(8, 30, 8, || false),
        Some(false)
    );
    let outside = entries_at(&state, 8, 30, 8, MobCategory::Monster);
    assert!(!outside.fortress && !outside.list.is_empty());
    let bricks = block(&state, "minecraft:nether_bricks");
    state.world.set_block(8, 29, 8, bricks);
    assert!(
        entries_at(&state, 8, 30, 8, MobCategory::Monster)
            .list
            .is_empty()
    );
}

#[test]
fn local_native_cross_never_overrides_an_import_or_a_corrupt_owner() {
    use mc_nbt::{ListTag, Tag};
    for corrupt in [false, true] {
        let dir = tempfile::tempdir().unwrap();
        let mut state = saved_pair(dir.path(), |owner, room| {
            room.extras.push((
                "structures".into(),
                Tag::Compound(vec![(CROSS.into(), Tag::IntArray(vec![0, 0]))]),
            ));
            let Tag::Compound(structures) = &mut owner.extras[0].1 else {
                unreachable!()
            };
            let Tag::Compound(starts) = &mut structures[0].1 else {
                unreachable!()
            };
            let Tag::Compound(fields) = &mut starts[0].1 else {
                unreachable!()
            };
            if corrupt {
                fields.retain(|(key, _)| key != "ChunkZ");
            } else {
                fields.push((
                    "Children".into(),
                    Tag::List(ListTag {
                        element_type: 10,
                        elements: vec![Tag::Compound(vec![(
                            "BB".into(),
                            Tag::IntArray(vec![-24, 30, -24, 40, 71, 40]),
                        )])],
                    }),
                ));
            }
        });
        state
            .world
            .ensure_blocking(&[(ChunkPos { x: 2, z: 0 }, 0)].into_iter().collect());
        let answer = entries_at(&state, 35, 65, 5, MobCategory::Monster);
        assert!(!answer.fortress);
        assert_eq!(answer.list.is_empty(), corrupt);
        assert_eq!(state.world.resident_count(), 1);
        assert!(state.world.take_generated().is_none());
    }
}

#[test]
fn local_cross_links_require_an_unambiguous_bounded_cardinal_owner() {
    use mc_nbt::Tag;
    use mc_world::{BlockStateId, ChunkGenerator};
    use mc_worldgen::NetherGenerator;
    let mut chunk = Floor(BlockStateId(0), BlockStateId(1)).generate(ChunkPos { x: -2, z: -7 });
    let read = |chunk: &mc_world::Chunk| {
        NetherGenerator::legacy_fortress_owners(chunk).collect::<Vec<_>>()
    };
    let link = |v| (CROSS.to_owned(), Tag::IntArray(v));
    let valid = || link(vec![-4, -7]);
    let foreign = || {
        (
            "References".to_owned(),
            Tag::Compound(vec![("minecraft:fortress".into(), Tag::LongArray(vec![1]))]),
        )
    };
    for invalid in [
        vec![foreign()],
        vec![valid(), valid()],
        vec![link(vec![-4, -7, -4, -7])],
        vec![link(vec![-4, -7, -5, -7])],
        vec![link(vec![-4, -7, -2])],
        vec![link(vec![-2, -7])],
        vec![link(vec![-3, -6])],
        vec![link(vec![i32::MAX, -7])],
        vec![link(vec![-4; 18])],
        vec![(CROSS.to_owned(), Tag::LongArray(vec![1]))],
    ] {
        chunk.extras = vec![("structures".into(), Tag::Compound(invalid))];
        assert!(read(&chunk).is_empty(), "{:?}", chunk.extras);
    }
    chunk.extras = vec![("structures".into(), Tag::Compound(vec![valid(), foreign()]))];
    assert_eq!(read(&chunk), [ChunkPos { x: -4, z: -7 }]);
    chunk
        .extras
        .push(("structures".into(), Tag::Compound(vec![valid()])));
    assert!(read(&chunk).is_empty());
}

#[test]
fn generated_outer_room_keeps_its_own_provenance_until_the_owner_exists() {
    use mc_world::{BlockStateId, ChunkGenerator};
    let dir = tempfile::tempdir().unwrap();
    let mut config = crate::CoreConfig::new(dir.path().to_owned(), 1234);
    config.vanilla_data_dir =
        Some(std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../data/vanilla"));
    config.simulation_distance = 1;
    config.view_distance = 1;
    let reopen = || crate::core::recover_dimension_state(&config, Dimension::Nether).unwrap();
    let mut state = reopen();
    let BlockPos { x, y, z } = generated_start(&state);
    let owner = ChunkPos {
        x: x.div_euclid(16),
        z: z.div_euclid(16),
    };
    assert_eq!((x, y, z), (232, 65, 136));
    // A diagonal upper chamber is two chunks out on both axes.
    let tower = ChunkPos {
        x: owner.x + 2,
        z: owner.z - 2,
    };
    let west = ChunkPos {
        x: owner.x - 2,
        z: owner.z,
    };
    let corner = ChunkPos {
        x: owner.x + 2,
        z: owner.z + 2,
    };
    let floor = Floor(
        BlockStateId(state.registry.states.air),
        BlockStateId(state.registry.states.stone),
    );
    // An already-saved neighbour on the same current grid has no native
    // layout provenance. Neither the grid nor a later edit can supply it.
    let store = crate::native_checkpoint::tests::fixture_store(&config).unwrap();
    store
        .fill_generated(
            1,
            &[floor.generate(west)],
            &state.registry.blocks,
            &state.registry.items,
        )
        .unwrap();
    drop(store);
    let want = [(tower, 0), (west, 1), (corner, 2)].into_iter().collect();
    state.world.ensure_blocking(&want);
    let bricks = block(&state, "minecraft:nether_bricks");
    assert_eq!(state.world.block_at(x + 31, 74, z - 28), Some(bricks));
    assert!(
        fortress_at(&state, x + 31, 75, z - 28),
        "fresh room with owner not yet generated"
    );
    let generated = state.world.take_generated().unwrap();
    generated.fill_generated().unwrap();
    state.world.set_block(x - 25, 64, z - 3, bricks);
    state
        .world
        .set_block(x + 31, 74, z - 28, state.registry.states.stone);
    state.world.set_block(x + 26, 64, z + 26, bricks);
    state.world.fold_overlay();
    assert_eq!(state.world.flush_dirty(&Default::default()).unwrap(), 3);
    let check = |state: &TickState| {
        assert!(state.world.chunk(owner).is_none());
        let source = state.world.chunk_source();
        let store = source.native.as_ref().unwrap();
        assert!(
            store
                .checkpoint_reader()
                .unwrap()
                .structure_starts_at(1, owner, false)
                .unwrap()
                .is_none()
        );
        assert!(fortress_at(state, x + 31, 75, z - 28));
        assert!(fortress_at(state, x + 38, 91, z - 32));
        assert!(!fortress_at(state, x + 39, 75, z - 25));
        assert!(!fortress_at(state, x + 31, 92, z - 28));
        for (dx, dz) in [(-25, -3), (26, 26)] {
            let habitat = entries_at(state, x + dx, y, z + dz, MobCategory::Monster);
            assert!(
                !habitat.fortress && !habitat.list.is_empty(),
                "not a written piece: {dx},{dz}"
            );
        }
        for pos in [tower, west, corner] {
            let chunk = state.world.chunk(pos).unwrap();
            let links = mc_worldgen::NetherGenerator::citadel_owners(chunk);
            assert!(links.eq((pos == tower).then_some(owner)));
            assert!(
                mc_world::structure_starts::read(&chunk.extras, pos, false)
                    .unwrap()
                    .iter()
                    .all(|s| s.structure.as_str() != "minecraft:fortress")
            );
            assert!(chunk.chests.is_empty());
        }
        assert_eq!(
            state.world.block_at(x + 31, 76, z - 25),
            Some(block(state, "minecraft:spawner"))
        );
        assert_eq!(state.world.resident_count(), 3);
        eprintln!(
            "outer-only P={tower:?} Q={owner:?} uncovered=true tower=fortress west+corner=biome"
        );
    };
    check(&state);
    drop(state);
    assert!(!crate::native_checkpoint::tests::store_open(&config));
    let mut state = reopen();
    state.world.ensure_blocking(&want);
    assert!(state.world.take_generated().is_none());
    check(&state);
    let registry = std::sync::Arc::clone(&state.registry);
    drop(state);

    // A saved empty owner wins over P even when the current generator would
    // place a fortress there. No new marker is synthesized on either side.
    let store = crate::native_checkpoint::tests::fixture_store(&config).unwrap();
    store
        .fill_generated(
            1,
            &[floor.generate(owner)],
            &registry.blocks,
            &registry.items,
        )
        .unwrap();
    drop(store);
    let mut state = reopen();
    state.world.ensure_blocking(&want);
    let after = entries_at(&state, x + 31, 75, z - 28, MobCategory::Monster);
    assert!(!after.fortress && !after.list.is_empty());
    assert!(state.world.chunk(owner).is_none());
    assert!(state.world.take_generated().is_none());
    eprintln!("outer-only Q=covered-empty tower=biome");
}

#[test]
fn natural_fortress_packs_reach_the_outer_room_after_native_reopen() {
    let dir = tempfile::tempdir().unwrap();
    let mut config = crate::CoreConfig::new(dir.path().to_owned(), 1234);
    config.vanilla_data_dir =
        Some(std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../data/vanilla"));
    config.simulation_distance = 1;
    config.view_distance = 1;
    let mut fresh = crate::core::recover_dimension_state(&config, Dimension::Nether).unwrap();
    let BlockPos { x, y, z } = generated_start(&fresh);
    let start = ChunkPos {
        x: x.div_euclid(16),
        z: z.div_euclid(16),
    };
    assert_eq!((x, y, z), (232, 65, 136));
    // The lantern is within simulation distance, the start is even
    // outside the one-chunk residency margin. The cage is >16 blocks away.
    let player = [f64::from(x + 55) + 0.5, 75.0, f64::from(z - 16) + 0.5];
    let center = ChunkPos {
        x: start.x + 3,
        z: start.z - 1,
    };
    let mut wanted: rustc_hash::FxHashMap<_, _> = crate::world::chunks_in_radius(center, 2)
        .into_iter()
        .map(|pos| (pos, 0))
        .collect();
    assert!(!wanted.contains_key(&start));
    wanted.insert(start, 0);
    fresh.world.ensure_blocking(&wanted);
    assert_eq!(fresh.world.resident_count(), wanted.len());
    let origin = fresh.world.chunk(start).unwrap();
    let sites = mc_world::structure_starts::read(&origin.extras, start, false).unwrap();
    assert!(
        sites
            .iter()
            .any(|site| site.structure.as_str() == "minecraft:fortress"
                && site.position == BlockPos { x, y, z })
    );
    let cage = (x + 31, 76, z - 25);
    assert_eq!(
        fresh.world.block_at(cage.0, cage.1, cage.2),
        Some(block(&fresh, "minecraft:spawner"))
    );
    let bricks = block(&fresh, "minecraft:nether_bricks");
    let stone = fresh.registry.states.stone;
    assert_eq!(fresh.world.block_at(x + 31, 74, z - 28), Some(bricks));
    eprintln!(
        "revision={} seed={} start={start:?} anchor={x},{y},{z} fresh={} cage={cage:?}",
        mc_worldgen::WORLDGEN_REVISION,
        config.seed,
        fortress_at(&fresh, x + 31, 75, z - 28)
    );
    // Compare the start and its outer room bytes across the negative
    // and positive runs without pinning future terrain to a test digest.
    use sha2::{Digest, Sha256};
    let mut hash = Sha256::new();
    let mut without_link = Sha256::new();
    for pos in [
        start,
        ChunkPos {
            x: start.x + 2,
            z: start.z - 2,
        },
    ] {
        let payload = mc_world::anvil::chunk_nbt::chunk_to_payload_with_items(
            fresh.world.chunk(pos).unwrap(),
            &fresh.registry.blocks,
            Some(&fresh.registry.items),
            0,
        )
        .unwrap();
        hash.update(&payload.uncompressed_nbt);
        if pos == start {
            assert!(
                mc_worldgen::NetherGenerator::citadel_owners(fresh.world.chunk(pos).unwrap())
                    .next()
                    .is_none()
            );
            without_link.update(&payload.uncompressed_nbt);
        } else {
            let mut room = fresh.world.chunk(pos).unwrap().clone();
            assert!(mc_worldgen::NetherGenerator::citadel_owners(&room).eq([start]));
            room.extras.retain_mut(|(key, tag)| {
                if key == "structures"
                    && let mc_nbt::Tag::Compound(fields) = tag
                {
                    fields.retain(|(name, _)| name != "KrasnokamenFortressCitadel");
                    return !fields.is_empty();
                }
                true
            });
            let original = mc_world::anvil::chunk_nbt::chunk_to_payload_with_items(
                &room,
                &fresh.registry.blocks,
                Some(&fresh.registry.items),
                0,
            )
            .unwrap();
            without_link.update(&original.uncompressed_nbt);
            eprintln!(
                "room raw NBT before={} after={} delta={}",
                original.uncompressed_nbt.len(),
                payload.uncompressed_nbt.len(),
                payload.uncompressed_nbt.len() - original.uncompressed_nbt.len()
            );
        }
    }
    eprintln!(
        "start+room sha256={:x} without-link={:x}",
        hash.finalize(),
        without_link.finalize()
    );
    let generated = fresh.world.take_generated().unwrap();
    assert_eq!(generated.written().len(), wanted.len());
    generated.fill_generated().unwrap();
    // Exercise the effective metadata layer too. A replacement floor inside
    // the piece is allowed; a player-built platform outside needs bricks.
    fresh.world.set_block(x, 64, z, stone);
    fresh.world.set_block(x + 31, 74, z - 28, stone);
    fresh.world.set_block(x + 20, 64, z + 20, bricks);
    fresh.world.set_block(x + 21, 64, z + 20, stone);
    fresh.world.set_block(x + 39, 64, z, bricks);
    fresh.world.set_block(x + 31, 91, z - 25, bricks);
    fresh.world.set_block(x + 31, 72, z - 28, stone);
    fresh.world.fold_overlay();
    assert!(fresh.world.flush_dirty(&Default::default()).unwrap() >= 2);
    drop(fresh);
    assert!(!crate::native_checkpoint::tests::store_open(&config));

    let mut state = crate::core::recover_dimension_state(&config, Dimension::Nether).unwrap();
    wanted.remove(&start);
    state.world.ensure_blocking(&wanted);
    assert_eq!(state.world.resident_count(), wanted.len());
    let probes = state.world.fortresses.probes;
    eprintln!(
        "cold chunks={} distinct neighbouring start probes={probes}",
        wanted.len()
    );
    // 9x9 distinct keys in 25 intersecting windows, minus up to 25
    // already-known owned cells. No worker may repeat another's read.
    assert!((56..=81).contains(&probes));
    assert!(
        state.world.take_generated().is_none(),
        "must load the saved terrain"
    );
    assert_eq!(state.world.block_at(x + 31, 74, z - 28), Some(stone));
    let saved = state
        .world
        .chunk_source()
        .load_native(start)
        .unwrap()
        .unwrap();
    assert_eq!(
        mc_world::structure_starts::read(&saved.extras, start, false).unwrap(),
        sites
    );
    state.world.set_world_spawn([x + 55, 75, z - 16], [0.0; 2]);
    let connection = mc_domain::ConnectionId(1);
    let _ = crate::tick::run_tick(
        &mut state,
        &[crate::boundary::PlayerInput::Join {
            connection,
            uuid: uuid::Uuid::from_u128(1),
            name: "observer".into(),
            permission_level: 0,
        }],
    );
    let id = state.connections.entity_of(connection).unwrap();
    let slot = state.entities.slot_of(id).unwrap();
    state.entities.set_pos(slot, player);
    state.refresh_active_chunks(state.tick + 1);
    assert!(!state.desired_chunks().contains_key(&start));
    assert!(state.world.chunk(start).is_none());
    let mut births = Vec::new();
    // Two deterministic rolls of the real hostile walk. At distance 1 the
    // nine active chunks admit only two monsters, even with more valid feet.
    for (tick, dx, dz, expected_roll, population) in [
        (1155, 26, -27, WITHER, 1),
        (1422, 32, -30, BLAZE, 2),
        (8616, 34, -31, WITHER, 2),
    ] {
        state.tick = tick;
        let mut rng = Rng((config.seed as u64) ^ tick.wrapping_mul(0x9E37_79B9_7F4A_7C15));
        assert_eq!(24 + rng.below(16) as i32, dx);
        assert_eq!(-40 + rng.below(16) as i32, dz);
        let height = hostile::height(&state, x + dx, z + dz, &mut rng).unwrap();
        assert_eq!(height, 75);
        let table = entries_at(&state, x + dx, height, z + dz, MobCategory::Monster);
        assert!(table.fortress);
        let roll = roll_spawn(&state.registry, table.list, &mut rng).unwrap();
        let mut changes = ChangeSet::default();
        eprintln!(
            "reopened tick={tick} biome={} sample=({dx},{height},{dz}) roll={} light={:?}",
            state.world.biome_at(x + dx, height, z + dz).unwrap(),
            roll.entity_type,
            state.world.light_at(x + dx, height, z + dz)
        );
        assert_eq!(roll.entity_type.as_str(), expected_roll);
        assert_eq!(state.world.light_at(x + dx, height, z + dz), Some((0, 0)));
        advance_ages_and_run(&mut state, &mut changes);
        assert_eq!(state.spawn_census.eligible.len(), 9);
        assert_eq!(state.spawn_census.global[0], population);
        for id in changes.entities_spawned {
            let slot = state.entities.slot_of(id).unwrap();
            let EntityKind::Mob { type_id } = state.entities.body(slot).kind else {
                continue;
            };
            let name = state.registry.entity_type_name(type_id).unwrap();
            let pos = state.entities.pos(slot);
            eprintln!(
                "tick={tick} admitted={name} feet={pos:?} population={}",
                state.spawn_census.global[0]
            );
            births.push((name.to_owned(), pos));
        }
    }
    assert_eq!(
        births,
        vec![
            (
                WITHER.into(),
                [f64::from(x + 27) + 0.5, 75.0, f64::from(z - 25) + 0.5]
            ),
            (
                BLAZE.into(),
                [f64::from(x + 33) + 0.5, 75.0, f64::from(z - 30) + 0.5]
            ),
        ]
    );
    assert_eq!(state.world.fortresses.probes, probes);
    assert!(state.world.chunk(start).is_none());
    assert!(fortress_at(&state, x + 38, 91, z - 32));
    assert!(!fortress_at(&state, x + 31, 73, z - 28));
    state.world.set_block(x + 20, 64, z + 20, stone);
    assert!(!fortress_at(&state, x + 20, y, z + 20));
    state.world.set_block(x + 20, 64, z + 20, bricks);
    assert!(fortress_at(&state, x + 20, y, z + 20));
    assert!(!fortress_at(&state, x + 21, y, z + 20));
    assert!(!fortress_at(&state, x + 39, y, z));
    assert!(!fortress_at(&state, x + 31, 92, z - 25));
    assert!(
        entries_at(&state, x + 31, 75, z - 28, MobCategory::Creature)
            .list
            .iter()
            .all(|entry| entry.entity_type.as_str() != WITHER)
    );
    state
        .world
        .ensure_blocking(&[(start, 0)].into_iter().collect());
    assert!(fortress_at(&state, x, y, z));
    assert!(fortress_at(&state, x + 31, 75, z - 28));
}

#[test]
fn stored_citadel_requires_the_complete_box_and_retires_stale_geometry() {
    use mc_worldgen::NetherGenerator;
    let dir = tempfile::tempdir().unwrap();
    let owner = ChunkPos { x: 0, z: 0 };
    let east = ChunkPos { x: 2, z: 0 };
    let (bounds, _) = NetherGenerator::citadel_geometry(42, owner);
    let install = |column: &mut mc_world::Chunk, min| {
        column.extras.clear();
        mc_world::structure_starts::insert(
            column,
            &mc_world::chunk::GeneratedStructureSite {
                structure: mc_data::Identifier::parse("minecraft:fortress").unwrap(),
                position: bounds.anchor,
                start_chunk: (0, 0),
            },
            min,
            bounds.max,
        );
    };
    let mut state = saved_room(dir.path(), |column| install(column, bounds.min));
    state
        .world
        .ensure_blocking(&[(east, 0)].into_iter().collect());
    assert!(state.world.take_generated().is_none());
    assert!(state.world.chunk(owner).is_none());
    // This saved column has neither bricks nor links. The real owner places
    // the lookout here, above the ceiling of a legacy cross.
    assert!(fortress_at(&state, 32, 76, 8));
    assert!(!fortress_at(&state, 32, 77, 8));
    let mut column = state
        .world
        .chunk_source()
        .load_native(owner)
        .unwrap()
        .unwrap();
    let mut wrong = bounds.min;
    wrong.z += 1;
    install(&mut column, wrong);
    state.world.admit_prebuilt_test_chunk(column.clone());
    assert!(!fortress_at(&state, 32, 76, 8));
    install(&mut column, bounds.min);
    state.world.admit_prebuilt_test_chunk(column);
    assert!(fortress_at(&state, 32, 76, 8));
    state
        .world
        .reject_resident(owner, "unreadable citadel".into());
    assert!(
        entries_at(&state, 32, 76, 8, MobCategory::Monster)
            .list
            .is_empty()
    );
    // The lookout ends at Y=76. Above it the enclosing citadel can
    // still affect selection, but only over actual nether bricks.
    let at = |state: &TickState, x, y| {
        let entry = entries_at(state, x, y, 8, MobCategory::Monster);
        assert!(!entry.fortress);
        entry.list.is_empty()
    };
    assert!(!at(&state, 32, 77));
    let bricks = block(&state, "minecraft:nether_bricks");
    state.world.set_block(32, 76, 8, bricks);
    assert!(at(&state, 32, 77));
    state.world.set_block(43, 64, 8, bricks);
    assert!(!at(&state, 43, 65));
    // The old cross extends beyond this seed's eastern wall. Even with
    // unknown metadata it can affect a gap only via its supporting bricks.
    assert!(!at(&state, 40, 61));
    state.world.set_block(40, 60, 8, bricks);
    assert!(at(&state, 40, 61));
    assert!(
        !entries_at(&state, 32, 92, 8, MobCategory::Monster)
            .list
            .is_empty()
    );
}
