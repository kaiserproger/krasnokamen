use super::{conversion_tests::state, generated};
use crate::boundary::{ChangeSet, ChunkPos};
use mc_villager::{VillagerKind, VillagerProfession};
use std::sync::Arc;
struct MarkerGenerator(mc_worldgen::TerrainGenerator, &'static str, bool);
impl mc_world::ChunkGenerator for MarkerGenerator {
    fn generate(&self, pos: mc_world::ChunkPos) -> mc_world::Chunk {
        let mut chunk = mc_world::ChunkGenerator::generate(&self.0, pos);
        chunk.set_generated_entities(&[mc_world::GeneratedEntityMarker {
            claim: if self.1 == "minecraft:item_frame" {
                "minecraft:end_city/ship@0:80:0#elytra"
            } else if self.1 == "minecraft:chest_minecart" {
                "mineshaft:0:32:0#0"
            } else {
                "village:0:0:resident:1"
            }
            .into(),
            entity_type: self.1.into(),
            position: [0.5, 80., 0.5],
            persistent: self.2,
            villager_kind: "minecraft:savanna".into(),
            profession: "minecraft:farmer".into(),
            level: 2,
            age: -12000,
            yaw: if self.1 == "minecraft:item_frame" {
                180.0
            } else {
                93.0
            },
            pitch: 7.,
        }]);
        chunk
    }
}
fn fixture() -> crate::tick::TickState {
    fixture_for("minecraft:villager", false)
}

fn fixture_for(entity_type: &'static str, persistent: bool) -> crate::tick::TickState {
    let mut state = state();
    state.world = crate::world::ChunkWorld::new(
        42,
        Arc::new(MarkerGenerator(
            mc_worldgen::TerrainGenerator::new(42, Arc::clone(&state.registry.blocks)),
            entity_type,
            persistent,
        )),
        &state.registry,
        mc_world::BlockStateId(state.registry.states.air),
        [0, 80, 0],
        mc_world::OVERWORLD_GEOMETRY,
    );
    let chunk = ChunkPos { x: 0, z: 0 };
    state
        .world
        .ensure_blocking(&[(chunk, 0)].into_iter().collect());
    if entity_type == "minecraft:item_frame" {
        state.world.set_block(0, 80, 0, state.registry.states.air);
        state.world.set_block(0, 80, 1, state.registry.states.stone);
    }
    state
}

#[test]
fn fresh_overworld_admission_populates_passive_creatures_without_players() {
    let registry = Arc::new(
        crate::registry::CoreRegistry::load(Some(
            &std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../data/vanilla"),
        ))
        .unwrap(),
    );
    let mut state = state();
    state.registry = registry;
    state.world = crate::world::ChunkWorld::new(
        42,
        Arc::new(mc_worldgen::TerrainGenerator::new(
            42,
            Arc::clone(&state.registry.blocks),
        )),
        &state.registry,
        mc_world::BlockStateId(state.registry.states.air),
        [0, 80, 0],
        mc_world::OVERWORLD_GEOMETRY,
    );
    let wanted = (-4..4)
        .flat_map(|x| (-4..4).map(move |z| (ChunkPos { x, z }, 0)))
        .collect();
    let loaded = state.world.ensure_blocking(&wanted);
    assert_eq!(loaded.len(), 64);
    let mut changes = ChangeSet::default();
    generated::load(&mut state, &loaded, &mut changes);
    let animals = changes
        .entities_spawned
        .iter()
        .filter(|id| {
            let slot = state.entities.slot_of(**id).unwrap();
            let crate::entities::EntityKind::Mob { type_id } = state.entities.body(slot).kind
            else {
                return false;
            };
            let sheep = state
                .registry
                .entity_types
                .id_of(&mc_data::Identifier::parse("minecraft:sheep").unwrap())
                .unwrap();
            [state.registry.cow_type_id, sheep].contains(&type_id)
        })
        .count();
    assert!(
        animals > 0,
        "fresh playerless overworld admission produced no cows or sheep"
    );
}

struct FlatCreatureBiome {
    biome: mc_data::Identifier,
    air: mc_world::BlockStateId,
    floor: mc_world::BlockStateId,
}

impl mc_world::ChunkGenerator for FlatCreatureBiome {
    fn generate(&self, pos: ChunkPos) -> mc_world::Chunk {
        let mut chunk = mc_world::Chunk::empty(pos, self.air, self.biome.clone());
        let mut height = mc_world::chunk::Heightmap::zeroed();
        for x in 0..16 {
            for z in 0..16 {
                chunk.set_block(x, 64, z, self.floor);
                height.set(x, z, 129);
            }
        }
        chunk.highest_opaque = height.clone();
        chunk.heightmaps.insert("MOTION_BLOCKING".into(), height);
        chunk
    }
}

fn horse_pasture(seed: i64) -> crate::tick::TickState {
    use crate::natural_spawn_tests::horse_spawns;
    let mut source = state();
    let registry = Arc::get_mut(&mut source.registry).unwrap();
    registry.biome_spawns = horse_spawns();
    let air = mc_world::BlockStateId(registry.states.air);
    source.world = crate::world::ChunkWorld::new(
        seed,
        Arc::new(FlatCreatureBiome {
            biome: mc_data::Identifier::parse("minecraft:plains").unwrap(),
            air,
            floor: mc_world::BlockStateId(registry.states.grass_block),
        }),
        registry,
        air,
        [0, 65, 0],
        mc_world::OVERWORLD_GEOMETRY,
    );
    source
}

fn generated_horses(
    seed: i64,
    columns: [ChunkPos; 2],
) -> std::collections::BTreeMap<String, crate::natural_spawn_tests::HorseTraits> {
    let mut source = horse_pasture(seed);
    let mut changes = ChangeSet::default();
    // Consume the resident scan first, then exercise the requested admission order.
    generated::load(&mut source, &[], &mut changes);
    let wanted = columns.into_iter().map(|pos| (pos, 0)).collect();
    source.world.ensure_blocking(&wanted);
    generated::load(&mut source, &columns, &mut changes);
    let mut sample = std::collections::BTreeMap::new();
    for pos in columns {
        let markers = source.world.chunk(pos).unwrap().generated_entities();
        assert!(markers.len() >= 2, "seed {seed}, {pos:?}");
        let mut coats = std::collections::BTreeMap::new();
        for marker in markers {
            let uuid = generated::generated_uuid(&marker.claim);
            let slot = source.entities.slot_of_uuid(uuid).unwrap();
            let horse =
                crate::natural_spawn_tests::horse_traits(&source, source.entities.body(slot).id);
            let (_, suffix) = marker.claim.split_once(':').unwrap();
            let (_, member) = suffix.split_once(':').unwrap();
            let group = member.rsplit_once(':').unwrap().0;
            if let Some(coat) = coats.insert(group.to_owned(), horse.coat) {
                assert_eq!(horse.coat, coat);
            } else {
                assert!(!horse.baby, "the first admitted member must be adult");
            }
            sample.insert(member.to_owned(), horse);
        }
    }
    assert_eq!(changes.entities_spawned.len(), sample.len());
    sample
}

#[test]
fn generated_horse_herds_follow_seed_not_chunk_admission_order() {
    // Both seeds pass the creature probability at these same two columns.
    let a = ChunkPos { x: 0, z: 3 };
    let b = ChunkPos { x: 1, z: 2 };
    let first = generated_horses(42, [a, b]);
    assert_eq!(first, generated_horses(42, [b, a]));
    let other = generated_horses(102, [a, b]);
    assert!(first.iter().any(|(key, horse)| {
        other
            .get(key)
            .is_some_and(|next| next.speed != horse.speed && next.jump != horse.jump)
    }));
    let mut coats = std::collections::BTreeSet::new();
    let mut markings = std::collections::BTreeSet::new();
    let mut health = std::collections::BTreeSet::new();
    for horse in first.values().chain(other.values()) {
        coats.insert(horse.coat);
        markings.insert(horse.markings);
        health.insert(horse.health as u32);
    }
    assert!(coats.len() > 1 && markings.len() > 1 && health.len() > 1);
}

#[test]
fn natural_overworld_horse_herds_vary_and_survive_restart() {
    use crate::natural_spawn_tests::horse_traits;
    use std::collections::BTreeSet;

    let data = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../data/vanilla");
    let registry = Arc::new(crate::registry::CoreRegistry::load(Some(&data)).unwrap());
    let mut coats = BTreeSet::new();
    let mut markings = BTreeSet::new();
    let mut health = BTreeSet::new();
    let mut speed = BTreeSet::new();
    let mut jump = BTreeSet::new();
    // Natural groups on real 26.3 terrain, including non-contiguous member
    // numbers where population discarded a placement and groups with foals.
    for (seed, columns) in [
        (
            42,
            &[
                ChunkPos { x: -30, z: 13 },
                ChunkPos { x: 24, z: -23 },
                ChunkPos { x: 26, z: -24 },
                ChunkPos { x: -150, z: 3 },
                ChunkPos { x: -123, z: -21 },
                ChunkPos { x: -114, z: -45 },
            ][..],
        ),
        (
            102,
            &[
                ChunkPos { x: -11, z: -6 },
                ChunkPos { x: -18, z: -5 },
                ChunkPos { x: -138, z: -39 },
                ChunkPos { x: -102, z: -129 },
                ChunkPos { x: -54, z: -99 },
            ][..],
        ),
    ] {
        let mut terrain = mc_worldgen::TerrainGenerator::new(seed, Arc::clone(&registry.blocks));
        terrain.load_vanilla_worldgen(&data).unwrap();
        let world = crate::world::ChunkWorld::new(
            seed,
            Arc::new(terrain),
            &registry,
            mc_world::BlockStateId(registry.states.air),
            [0, 80, 0],
            mc_world::OVERWORLD_GEOMETRY,
        );
        let mut source = crate::tick::TickState::new(Arc::clone(&registry), world, 0, 512);
        for &pos in columns {
            source
                .tickets
                .insert(format!("herd:{}:{}", pos.x, pos.z), (pos, 0));
        }
        source.world.ensure_blocking(&source.desired_chunks());
        let (output, _, _) = crate::tick::run_tick(&mut source, &[]);
        let mut groups = std::collections::BTreeMap::new();
        for &pos in columns {
            for marker in source.world.chunk(pos).unwrap().generated_entities() {
                if !marker.claim.starts_with("creature:") || marker.entity_type != "minecraft:horse"
                {
                    continue;
                }
                let uuid = generated::generated_uuid(&marker.claim);
                let slot = source.entities.slot_of_uuid(uuid).unwrap();
                let id = source.entities.body(slot).id;
                assert!(output.changes.entities_spawned.contains(&id));
                let horse = horse_traits(&source, id);
                eprintln!("{} {horse:?}", marker.claim);
                let group = marker.claim.rsplit_once(':').unwrap().0;
                let (coat, count) = groups.entry(group.to_owned()).or_insert((horse.coat, 0));
                assert_eq!(horse.coat, *coat);
                if *count == 0 {
                    assert!(!horse.baby, "first admitted member of {group}");
                }
                *count += 1;
                coats.insert(horse.coat);
                markings.insert(horse.markings);
                health.insert(horse.health as u32);
                speed.insert(horse.speed.to_bits());
                jump.insert(horse.jump.to_bits());
            }
        }
        assert!(
            groups.values().filter(|(_, count)| *count >= 2).count() >= 2,
            "seed {seed}: {groups:?}"
        );
        generated_creatures_survive_restart(&source, columns);
    }
    assert!(coats.len() > 1 && markings.len() > 1 && health.len() > 1);
    assert!(speed.len() > 1 && jump.len() > 1);
}

#[test]
fn generated_horses_retain_individual_traits_in_native_checkpoint_and_spawn_wal() {
    use crate::journal::{JournalWriter, Replay, read_complete_batches_after_test, replay_batches};
    let mut source = horse_pasture(42);
    // These columns include foals as well as the two adult herd leaders.
    let columns = [ChunkPos { x: 3, z: 6 }, ChunkPos { x: 6, z: 4 }];
    for pos in columns {
        source
            .tickets
            .insert(format!("herd:{}:{}", pos.x, pos.z), (pos, 0));
    }
    source.world.ensure_blocking(&source.desired_chunks());
    let (output, _, _) = crate::tick::run_tick(&mut source, &[]);
    assert!(output.changes.entities_spawned.len() >= 4);
    let mut foal = false;
    for &id in &output.changes.entities_spawned {
        foal |= crate::natural_spawn_tests::horse_traits(&source, id).baby;
    }
    assert!(foal, "ageable herd data was not passed to later members");
    generated_creatures_survive_restart(&source, &columns);
    // Independent recovery from an empty base: the real spawn tick must carry
    // each full entity and its once-only claim in the same durable batch.
    let entries = crate::core::journal_entries_for_tick(&mut source, &output).unwrap();
    let dir = tempfile::tempdir().unwrap();
    let mut writer = JournalWriter::open_test(dir.path(), 1).unwrap();
    writer.append(1, output.tick, &entries).unwrap();
    writer.flush().unwrap();
    drop(writer);
    let batches = read_complete_batches_after_test(&dir.path().join("journal"), 0).unwrap();
    let replay = replay_batches(Replay::default(), &batches);
    assert_eq!(
        replay.generated_entity_claims,
        source.generated_entity_claims
    );
    let mut restored = state();
    for (&id, record) in &replay.entities {
        crate::core::restore_entity(&mut restored, id, record).unwrap();
    }
    assert_eq!(replay.entities.len(), source.entities.len());
    assert_horse_restore(&source, &restored);
}

fn assert_horse_restore(source: &crate::tick::TickState, restored: &crate::tick::TickState) {
    use crate::natural_spawn_tests::horse_traits;
    for slot in source.entities.slots() {
        let row = source.entities.row(slot);
        if crate::mounts::name(source, slot) != "minecraft:horse" {
            continue;
        }
        let other = restored
            .entities
            .slot_of_uuid(row.uuid)
            .expect("saved horse");
        assert_eq!(
            horse_traits(source, source.entities.body(slot).id),
            horse_traits(restored, restored.entities.body(other).id),
        );
        let saved = restored.entities.row(other);
        assert_eq!(row.loot.attributes, saved.loot.attributes);
        assert_eq!(
            row.appearance.synced_attributes, saved.appearance.synced_attributes,
            "joining riders must get the same bases after reopening"
        );
    }
}

#[test]
fn generation_creature_groups_follow_biomes_and_are_claimed_once() {
    let registry = Arc::new(
        crate::registry::CoreRegistry::load(Some(
            &std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../data/vanilla"),
        ))
        .unwrap(),
    );
    for biome_name in ["plains", "savanna", "desert", "ocean"] {
        let biome = mc_data::Identifier::parse(format!("minecraft:{biome_name}")).unwrap();
        let floor_name = if biome_name == "desert" {
            "minecraft:sand"
        } else {
            "minecraft:grass_block"
        };
        let floor = registry
            .blocks
            .block(&mc_data::Identifier::parse(floor_name).unwrap())
            .unwrap()
            .default;
        let mut state = state();
        state.registry = Arc::clone(&registry);
        state.world = crate::world::ChunkWorld::new(
            42,
            Arc::new(FlatCreatureBiome {
                biome: biome.clone(),
                air: mc_world::BlockStateId(registry.states.air),
                floor,
            }),
            &registry,
            mc_world::BlockStateId(registry.states.air),
            [0, 80, 0],
            mc_world::OVERWORLD_GEOMETRY,
        );
        let wanted = (0..8)
            .flat_map(|x| (0..8).map(move |z| (ChunkPos { x, z }, 0)))
            .collect();
        let loaded = state.world.ensure_blocking(&wanted);
        assert_eq!(loaded.len(), 64);
        let entries = registry.biome_spawns.exact_entries(&biome, "creature");
        let mut populated = 0;
        let mut checked_determinism = false;
        for pos in &loaded {
            let chunk = state.world.chunk(*pos).unwrap();
            let markers = chunk.generated_entities();
            if !markers.is_empty() {
                populated += 1;
                if !checked_determinism {
                    let (again, fresh) = state.world.chunk_source().load_or_generate(*pos).unwrap();
                    assert!(fresh);
                    assert_eq!(
                        markers,
                        again.generated_entities(),
                        "{biome_name} determinism"
                    );
                    checked_determinism = true;
                }
            }
            let mut groups = std::collections::BTreeMap::new();
            for marker in &markers {
                let entry = entries
                    .iter()
                    .find(|entry| entry.entity_type.as_str() == marker.entity_type)
                    .expect("authored creature entry");
                let group = marker.claim.rsplit_once(':').unwrap().0;
                let (kind, count, maximum) =
                    groups
                        .entry(group)
                        .or_insert((&marker.entity_type, 0, entry.max_count));
                assert_eq!(*kind, &marker.entity_type);
                assert_eq!(*maximum, entry.max_count);
                *count += 1;
                assert!(*count <= *maximum);
                assert_eq!(marker.position[1], 65.0);
            }
        }
        if entries.is_empty() {
            assert_eq!(populated, 0, "{biome_name}");
        } else {
            assert!(
                (1..=20).contains(&populated),
                "{biome_name}: {populated} populated chunks"
            );
        }
        let mut changes = ChangeSet::default();
        generated::load(&mut state, &loaded, &mut changes);
        if !entries.is_empty() {
            assert!(!changes.entities_spawned.is_empty(), "{biome_name}");
        }
        if biome_name == "plains" {
            generated_creatures_survive_restart(&state, &loaded);
            let (mut output, _, _) = crate::tick::run_tick(&mut state, &[]);
            let ids = changes.entities_spawned.clone();
            output.changes = Arc::new(std::mem::take(&mut changes));
            let entries = crate::core::journal_entries_for_tick(&mut state, &output).unwrap();
            let replay = crate::journal::replay_batches(
                crate::journal::Replay::default(),
                &[(output.tick, output.tick, entries)],
            );
            assert_eq!(
                replay.generated_entity_claims,
                state.generated_entity_claims
            );
            assert!(ids.iter().all(|id| replay.entities.contains_key(&id.0)));
        }
        changes.entities_spawned.clear();
        generated::load(&mut state, &loaded, &mut changes);
        assert!(
            changes.entities_spawned.is_empty(),
            "{biome_name} spawned twice"
        );
    }
}

fn generated_creatures_survive_restart(source: &crate::tick::TickState, loaded: &[ChunkPos]) {
    let dir = tempfile::tempdir().unwrap();
    let config = crate::CoreConfig::new(dir.path().to_path_buf(), source.world.seed());
    let store = crate::native_checkpoint::tests::fixture_store(&config).unwrap();
    let chunks: Vec<_> = loaded
        .iter()
        .map(|pos| source.world.chunk(*pos).unwrap().clone())
        .collect();
    store
        .fill_generated(0, &chunks, &source.registry.blocks, &source.registry.items)
        .unwrap();
    let (_, regions, _) = crate::core::checkpoint_data_for(source, source.tick);
    let tick = source.tick.max(1);
    let entities = crate::native_checkpoint::encode_entities(
        crate::dimensions::Dimension::Overworld,
        &regions,
        &source.registry.items,
        tick,
    )
    .unwrap();
    let mut checkpoint = store.read_checkpoint().unwrap();
    let mut manifest: crate::journal::CheckpointManifest =
        serde_json::from_slice(&checkpoint.globals["checkpoint"].payload).unwrap();
    manifest.tick = tick;
    manifest.generated_entity_claims = source.generated_entity_claims.clone();
    for child in manifest.dimensions.values_mut() {
        child.tick = tick;
    }
    for record in checkpoint.globals.values_mut() {
        record.captured_tick = tick;
    }
    checkpoint.globals.get_mut("checkpoint").unwrap().payload =
        serde_json::to_vec(&manifest).unwrap();
    store
        .commit_checkpoint(
            mc_world::native::NativeCheckpoint {
                tick,
                previous_tick: checkpoint.tick,
                chunks: &[],
                entities: &entities,
                players: &[],
                globals: &checkpoint.globals,
            },
            &source.registry.blocks,
            &source.registry.items,
        )
        .unwrap();
    drop(store);
    let mut recovered = crate::native_checkpoint::recover_offline(&config).unwrap();
    let replay = recovered
        .dimensions
        .remove(&crate::dimensions::Dimension::Overworld)
        .unwrap();
    drop(recovered);
    let store = crate::native_checkpoint::tests::fixture_store(&config).unwrap();
    let mut restored = state();
    restored.registry = Arc::clone(&source.registry);
    restored.world = crate::world::ChunkWorld::new_native(
        source.world.seed(),
        Arc::clone(&store),
        0,
        source.world.generator(),
        &source.registry,
        mc_world::BlockStateId(source.registry.states.air),
        [0, 80, 0],
        mc_world::OVERWORLD_GEOMETRY,
    );
    restored.generated_entity_claims = replay.generated_entity_claims.clone();
    for (&id, record) in &replay.entities {
        crate::core::restore_entity(&mut restored, id, record).unwrap();
    }
    let before = restored.entities.len();
    assert_eq!(before, source.entities.len());
    let want = loaded.iter().map(|pos| (*pos, 0)).collect();
    let reloaded = restored.world.ensure_blocking(&want);
    assert_eq!(reloaded.len(), loaded.len());
    let mut changes = ChangeSet::default();
    generated::load(&mut restored, &reloaded, &mut changes);
    assert!(changes.entities_spawned.is_empty());
    assert_eq!(restored.entities.len(), before);
    assert_horse_restore(source, &restored);
}

#[test]
fn disabled_mob_spawning_consumes_generation_groups_permanently() {
    let mut state = state();
    let biome = mc_data::Identifier::parse("minecraft:plains").unwrap();
    state.world = crate::world::ChunkWorld::new(
        42,
        Arc::new(FlatCreatureBiome {
            biome,
            air: mc_world::BlockStateId(state.registry.states.air),
            floor: mc_world::BlockStateId(state.registry.states.grass_block),
        }),
        &state.registry,
        mc_world::BlockStateId(state.registry.states.air),
        [0, 80, 0],
        mc_world::OVERWORLD_GEOMETRY,
    );
    let want = (0..8)
        .flat_map(|x| (0..8).map(move |z| (ChunkPos { x, z }, 0)))
        .collect();
    let loaded = state.world.ensure_blocking(&want);
    assert!(loaded.iter().any(|pos| {
        !state
            .world
            .chunk(*pos)
            .unwrap()
            .generated_entities()
            .is_empty()
    }));
    state.gamerules.insert("spawn_mobs".into(), "false".into());
    let mut changes = ChangeSet::default();
    generated::load(&mut state, &loaded, &mut changes);
    assert!(changes.entities_spawned.is_empty());
    assert!(!state.new_generated_entity_claims.is_empty());
    state.gamerules.insert("spawn_mobs".into(), "true".into());
    generated::load(&mut state, &loaded, &mut changes);
    assert!(changes.entities_spawned.is_empty());
}

#[test]
fn preloaded_village_resident_spawns_once_and_claim_survives_death() {
    let mut state = fixture();
    let chunk = ChunkPos { x: 0, z: 0 };
    let mut changes = ChangeSet::default();
    generated::load(&mut state, &[], &mut changes);
    assert_eq!(changes.entities_spawned.len(), 1);
    let id = changes.entities_spawned[0];
    let slot = state.entities.slot_of(id).unwrap();
    let uuid = state.entities.row(slot).uuid;
    assert_eq!(state.entities.slot_of_uuid(uuid), Some(slot));
    let villager = state.entities.row(slot).villager.as_ref().unwrap();
    assert_eq!(villager.data.kind, VillagerKind::Savanna);
    assert_eq!(villager.data.profession, VillagerProfession::Farmer);
    assert_eq!(villager.data.level, 2);
    assert_eq!(villager.age, -12000);
    assert!(
        !villager.offers.is_empty(),
        "template babies retain merchant offers"
    );
    assert!(
        !super::trades::can_trade(villager),
        "babies cannot open a merchant"
    );
    assert_eq!(
        villager.activity,
        super::brain::schedule(villager.age, villager.data.profession, state.day_time)
    );
    assert_eq!(state.entities.rot(slot)[..2], [93., 7.]);
    assert_eq!(state.new_generated_entity_claims.len(), 1);
    state.remove_entity(slot);
    changes.entities_spawned.clear();
    generated::load(&mut state, &[chunk], &mut changes);
    assert!(changes.entities_spawned.is_empty());
    assert_eq!(state.generated_entity_claims.len(), 1);
}

#[test]
fn generated_mineshaft_cart_has_unopened_loot_and_is_claimed_once() {
    let mut state = fixture_for("minecraft:chest_minecart", true);
    let mut changes = ChangeSet::default();
    generated::load(&mut state, &[], &mut changes);
    assert_eq!(changes.entities_spawned.len(), 1);
    let slot = state.entities.slot_of(changes.entities_spawned[0]).unwrap();
    let vehicle = state
        .entities
        .row(slot)
        .entity_life
        .vehicle
        .as_ref()
        .unwrap();
    assert_eq!(
        vehicle.loot_table.as_ref().unwrap().as_str(),
        "minecraft:chests/abandoned_mineshaft"
    );
    changes.entities_spawned.clear();
    generated::load(&mut state, &[ChunkPos { x: 0, z: 0 }], &mut changes);
    assert!(changes.entities_spawned.is_empty());
}

#[test]
fn generated_end_city_guard_is_persistent_and_never_reissued_after_death() {
    let mut state = fixture_for("minecraft:shulker", true);
    let mut changes = ChangeSet::default();
    generated::load(&mut state, &[], &mut changes);
    assert_eq!(changes.entities_spawned.len(), 1);
    let slot = state.entities.slot_of(changes.entities_spawned[0]).unwrap();
    assert!(state.entities.row(slot).persistent);
    let expected_type = state
        .registry
        .entity_types
        .id_of(&mc_data::Identifier::parse("minecraft:shulker").unwrap())
        .unwrap();
    assert!(matches!(state.entities.body(slot).kind,
        crate::entities::EntityKind::Mob { type_id } if type_id == expected_type));
    assert_eq!(
        state.entities.row(slot).uuid,
        generated::generated_uuid("village:0:0:resident:1")
    );
    state.remove_entity(slot);
    changes.entities_spawned.clear();
    generated::load(&mut state, &[ChunkPos { x: 0, z: 0 }], &mut changes);
    assert!(changes.entities_spawned.is_empty());
    assert_eq!(state.generated_entity_claims.len(), 1);
}

#[test]
fn generated_uuid_lookup_and_claim_survive_checkpoint_restart() {
    checkpoint_roundtrip("minecraft:villager");
}

#[test]
fn end_city_guard_claim_and_persistence_survive_checkpoint_restart() {
    checkpoint_roundtrip("minecraft:shulker");
}

#[test]
fn end_ship_elytra_and_claim_survive_checkpoint_restart() {
    checkpoint_roundtrip("minecraft:item_frame");
}

#[test]
fn generated_end_ship_reward_is_obtainable_once() {
    use crate::boundary::PlayerInput;
    use mc_domain::ConnectionId;
    let mut state = fixture_for("minecraft:item_frame", true);
    let mut changes = ChangeSet::default();
    generated::load(&mut state, &[], &mut changes);
    let frame = state.hostile.spawned[0];
    crate::tick::run_tick(
        &mut state,
        &[PlayerInput::Join {
            connection: ConnectionId(1),
            uuid: uuid::Uuid::new_v4(),
            name: "end-explorer".into(),
            permission_level: 0,
        }],
    );
    let actor = state.connections.entity_of(ConnectionId(1)).unwrap();
    let mut drops = ChangeSet::default();
    assert!(crate::item_frame::attack(
        &mut state, actor, frame, &mut drops
    ));
    assert_eq!(drops.entities_spawned.len(), 1);
    let dropped = state
        .entities
        .row(state.entities.slot_of(drops.entities_spawned[0]).unwrap())
        .item
        .as_ref()
        .unwrap()
        .full_stack();
    assert_eq!(
        state
            .registry
            .items
            .name_of(dropped.item_id)
            .unwrap()
            .as_str(),
        "minecraft:elytra"
    );
    assert_eq!(dropped.count, 1);
    assert!(crate::item_frame::attack(
        &mut state, actor, frame, &mut drops
    ));
    assert!(state.entities.slot_of(frame).is_none());
    changes.entities_spawned.clear();
    state.hostile.spawned.clear();
    generated::load(&mut state, &[ChunkPos { x: 0, z: 0 }], &mut changes);
    assert!(changes.entities_spawned.is_empty());
    assert!(state.hostile.spawned.is_empty());
}

fn checkpoint_roundtrip(entity_type: &'static str) {
    let mut source = fixture_for(entity_type, entity_type != "minecraft:villager");
    let mut changes = ChangeSet::default();
    generated::load(&mut source, &[], &mut changes);
    changes.entities_spawned.append(&mut source.hostile.spawned);
    let id = changes.entities_spawned[0];
    let uuid = source
        .entities
        .row(source.entities.slot_of(id).unwrap())
        .uuid;
    let (_, regions, _) = crate::core::checkpoint_data_for(&source, source.tick);
    let dir = tempfile::tempdir().unwrap();
    let config = crate::CoreConfig::new(dir.path().to_path_buf(), 42);
    let store = crate::native_checkpoint::tests::fixture_store(&config).unwrap();
    let mut checkpoint = store.read_checkpoint().unwrap();
    let tick = source.tick.max(1);
    let entities = crate::native_checkpoint::encode_entities(
        crate::dimensions::Dimension::Overworld,
        &regions,
        &source.registry.items,
        tick,
    )
    .unwrap();
    let mut manifest: crate::journal::CheckpointManifest =
        serde_json::from_slice(&checkpoint.globals["checkpoint"].payload).unwrap();
    manifest.tick = tick;
    manifest.generated_entity_claims = source.generated_entity_claims.clone();
    for child in manifest.dimensions.values_mut() {
        child.tick = tick;
    }
    for record in checkpoint.globals.values_mut() {
        record.captured_tick = tick;
    }
    checkpoint.globals.get_mut("checkpoint").unwrap().payload =
        serde_json::to_vec(&manifest).unwrap();
    store
        .commit_checkpoint(
            mc_world::native::NativeCheckpoint {
                tick,
                previous_tick: checkpoint.tick,
                chunks: &[],
                entities: &entities,
                players: &[],
                globals: &checkpoint.globals,
            },
            &source.registry.blocks,
            &source.registry.items,
        )
        .unwrap();
    drop(store);
    let recovered = crate::native_checkpoint::recover_offline(&config).unwrap();
    let mut restored = fixture_for(entity_type, entity_type != "minecraft:villager");
    restored.tick = recovered.manifest.tick;
    let replay = &recovered.dimensions[&crate::dimensions::Dimension::Overworld];
    restored.generated_entity_claims = replay.generated_entity_claims.clone();
    for (&id, record) in &replay.entities {
        crate::core::restore_entity(&mut restored, id, record).unwrap();
    }
    assert!(restored.entities.slot_of_uuid(uuid).is_some());
    let mut changes = ChangeSet::default();
    generated::load(&mut restored, &[], &mut changes);
    assert!(changes.entities_spawned.is_empty());
    assert_eq!(restored.entities.len(), 1);
    let slot = restored.entities.slot_of_uuid(uuid).unwrap();
    assert_eq!(restored.entities.row(slot).uuid, uuid);
    if entity_type == "minecraft:item_frame" {
        assert!(restored.entities.row(slot).persistent);
        assert!(restored.entities.row(slot).controls.no_ai);
        assert_eq!(
            restored.entities.body(slot).movement,
            mc_blueprint::MovementClass::Stationary
        );
        assert_eq!(
            restored.entities.row(slot).appearance.extra,
            source
                .entities
                .row(source.entities.slot_of(id).unwrap())
                .appearance
                .extra
        );
        assert_eq!(restored.generated_entity_claims.len(), 1);
        assert!(restored.hostile.spawned.is_empty());
        return;
    }
    if entity_type == "minecraft:shulker" {
        assert!(restored.entities.row(slot).persistent);
        return;
    }
    let original = source
        .entities
        .row(source.entities.slot_of(id).unwrap())
        .villager
        .as_ref()
        .unwrap();
    let loaded = restored.entities.row(slot).villager.as_ref().unwrap();
    assert_eq!(loaded.offers, original.offers);
    assert_eq!(loaded.age, original.age);
    assert_eq!(loaded.activity, original.activity);
}

#[test]
fn uuid_rekey_removes_old_alias_and_swap_remove_preserves_new_lookup() {
    let mut state = fixture();
    let first = state.spawn_mob(state.registry.cow_type_id, [0.5, 80.0, 0.5], 20.0);
    let second = state.spawn_mob(state.registry.cow_type_id, [1.5, 80.0, 0.5], 20.0);
    let slot = state.entities.slot_of(second).unwrap();
    let old = state.entities.row(slot).uuid;
    let uuid = uuid::Uuid::from_u128(42);
    state.entities.set_uuid(slot, uuid);
    assert!(state.entities.slot_of_uuid(old).is_none());
    assert_eq!(state.entities.slot_of_uuid(uuid), Some(slot));
    state.remove_entity(state.entities.slot_of(first).unwrap());
    let moved = state.entities.slot_of(second).unwrap();
    assert_eq!(state.entities.slot_of_uuid(uuid), Some(moved));
    state.entities.set_uuid(moved, uuid);
    assert_eq!(state.entities.slot_of_uuid(uuid), Some(moved));
}

#[test]
fn generated_brain_schedule_and_merchant_cover_adult_baby_and_unemployed() {
    let registry = crate::registry::CoreRegistry::load(None).unwrap();
    for age in [-12000, 0] {
        for profession in VillagerProfession::ALL {
            let mut resident = super::VillagerState::default();
            resident.data.profession = profession;
            resident.data.level = 3;
            resident.age = age;
            resident.activity = super::brain::schedule(age, profession, 4000);
            super::trades::initialize_offers(&mut resident, &registry);
            let employed = !matches!(
                profession,
                VillagerProfession::None | VillagerProfession::Nitwit
            );
            assert_eq!(
                !resident.offers.is_empty(),
                employed,
                "{profession:?}, age {age}"
            );
            assert_eq!(
                resident.activity,
                if age < 0 {
                    mc_villager::Activity::Play
                } else if profession == VillagerProfession::Nitwit {
                    mc_villager::Activity::Idle
                } else {
                    mc_villager::Activity::Work
                }
            );
            let offers = resident.offers.clone();
            super::trades::initialize_offers(&mut resident, &registry);
            assert_eq!(resident.offers, offers, "initialization is idempotent");
        }
    }
}

#[test]
fn structure_monsters_use_native_blueprints_and_once_only_persistent_claims() {
    for name in [
        "minecraft:piglin",
        "minecraft:piglin_brute",
        "minecraft:witch",
        "minecraft:pillager",
        "minecraft:vindicator",
        "minecraft:evoker",
        "minecraft:elder_guardian",
        "minecraft:zombie_villager",
        "minecraft:shulker",
    ] {
        for persistent in [false, true] {
            let mut state = fixture_for(name, persistent);
            let mut changes = ChangeSet::default();
            generated::load(&mut state, &[], &mut changes);
            assert_eq!(changes.entities_spawned.len(), 1, "{name}");
            let id = changes.entities_spawned[0];
            let slot = state.entities.slot_of(id).unwrap();
            let row = state.entities.row(slot);
            assert_eq!(
                row.uuid,
                generated::generated_uuid("village:0:0:resident:1")
            );
            if persistent {
                assert!(row.persistent, "{name}");
            }
            assert_eq!(state.entities.rot(slot)[..2], [93.0, 7.0]);
            assert_eq!(state.new_generated_entity_claims.len(), 1);
            state.remove_entity(slot);
            changes.entities_spawned.clear();
            generated::load(&mut state, &[ChunkPos { x: 0, z: 0 }], &mut changes);
            assert!(changes.entities_spawned.is_empty(), "{name} resurrected");
        }
    }
}
