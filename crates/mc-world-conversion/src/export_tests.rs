use super::{ConversionReceipt, export_anvil, files, hashes, read_nbt};
use crate::test_support::{fixture_store, read_manifest, write_manifest};
use mc_block_ticks::{BlockTickChunkImage, BlockTickImage};
use mc_core::dimensions::Dimension;
use mc_core::journal::{JournalEntry, JournalWriter};
use mc_core::registry::CoreRegistry;
use mc_data::Identifier;
use mc_nbt::Tag;
use mc_world::{BlockStateId, Chunk, ChunkPos};
use std::path::Path;

pub(super) fn read_exported_chunk(
    root: &Path,
    dimension: Dimension,
    pos: ChunkPos,
    registry: &CoreRegistry,
) -> Chunk {
    let path = dimension.directory(root).join("region").join(format!(
        "r.{}.{}.mca",
        pos.x.div_euclid(32),
        pos.z.div_euclid(32)
    ));
    let payload =
        mc_world::anvil::read_chunk(path, pos.x.rem_euclid(32) as u8, pos.z.rem_euclid(32) as u8)
            .unwrap()
            .expect("exported chunk slot");
    let Tag::Compound(level) = read_nbt(&root.join("level.dat")).unwrap() else {
        panic!("level.dat root compound");
    };
    let Tag::Compound(data) = mc_data::item_nbt::field(&level, "Data").unwrap() else {
        panic!("level Data compound");
    };
    let Tag::Long(current_tick) = mc_data::item_nbt::field(data, "Time").unwrap() else {
        panic!("level Time long");
    };
    mc_world::anvil::chunk_from_payload_with_items_at_position_at_tick(
        &payload.uncompressed_nbt,
        pos,
        &registry.blocks,
        Some(&registry.items),
        &registry.chest_loot,
        dimension.geometry(),
        u64::try_from(*current_tick).unwrap(),
    )
    .unwrap()
}

#[test]
fn inhabited_time_child_dimension_replay_uses_empty_global_batch_clock() {
    let temporary = tempfile::tempdir().unwrap();
    let source = temporary.path().join("native-world");
    let destination = temporary.path().join("anvil-world");
    let config = crate::test_support::config(source.clone(), 42);
    let registry = std::sync::Arc::new(crate::test_support::registry().unwrap());
    let store = fixture_store(&config).unwrap();
    // Baseline custody commits the generated base before dependent WAL. A
    // pre-identity WAL-only chunk with external inputs refuses export instead
    // (`export_worldgen_tests`).
    store
        .fill_generated(
            mc_core::native_checkpoint::dimension_id(Dimension::Nether),
            &[Chunk::empty_with_geometry(
                ChunkPos { x: 0, z: 0 },
                BlockStateId(registry.states.air),
                Identifier::parse("minecraft:plains").unwrap(),
                Dimension::Nether.geometry(),
            )],
            &registry.blocks,
            &registry.items,
        )
        .unwrap();
    let mut writer =
        JournalWriter::open(&source, 1, mc_core::journal::test_wal_identity(&source)).unwrap();
    writer
        .append(
            1,
            1,
            &[JournalEntry::Dimension {
                dimension: Dimension::Nether,
                entries: vec![JournalEntry::InhabitedTime {
                    image: mc_core::journal::InhabitedTimeImage {
                        chunk: [0, 0],
                        value: 1,
                        tick: 1,
                        active: true,
                    },
                }],
            }],
        )
        .unwrap();
    writer.append(2, 9, &[]).unwrap();
    writer.flush().unwrap();
    let recovered = mc_core::native_checkpoint::recover_with_reader(
        &config,
        std::sync::Arc::clone(&registry),
        store.checkpoint_reader().unwrap(),
    )
    .unwrap();
    let nether = &recovered.dimensions[&Dimension::Nether];
    assert_eq!(nether.tick, 9);
    let mut chunk = Chunk::empty_with_geometry(
        ChunkPos { x: 0, z: 0 },
        BlockStateId(registry.states.air),
        Identifier::parse("minecraft:plains").unwrap(),
        Dimension::Nether.geometry(),
    );
    nether.inhabited_time[&[0, 0]].apply(&mut chunk, nether.tick);
    assert_eq!(chunk.inhabited_time(), 9);
    assert!(
        recovered.dimensions[&Dimension::Overworld]
            .inhabited_time
            .is_empty()
    );
    drop(recovered);
    drop(writer);
    drop(store);
    export_anvil(
        &config,
        &source,
        &destination,
        &temporary.path().join("export.json"),
    )
    .unwrap();
    assert_eq!(
        read_exported_chunk(
            &destination,
            Dimension::Nether,
            ChunkPos { x: 0, z: 0 },
            &registry
        )
        .inhabited_time(),
        9,
    );
}

#[test]
fn export_cold_inventory_follows_its_block_family_and_newer_wal_image() {
    let dir = tempfile::tempdir().unwrap();
    let source = dir.path().join("native-world");
    let target = dir.path().join("anvil-world");
    let config = crate::test_support::config(source.clone(), 42);
    let registry = crate::test_support::registry().unwrap();
    let block = |name: &str| {
        registry
            .blocks
            .block(&Identifier::parse(name).unwrap())
            .unwrap()
            .default
    };
    let chest = block("minecraft:chest");
    let barrel = block("minecraft:barrel");
    let column = ChunkPos { x: 0, z: 0 };
    let mut chunk = Chunk::empty(
        column,
        BlockStateId(registry.states.air),
        Identifier::parse("minecraft:plains").unwrap(),
    );
    let pos = |x| mc_world::BlockPos { x, y: 80, z: 1 };
    for x in 1..=4 {
        chunk.set_block(x as u8, 80, 1, chest).unwrap();
        let mut old = mc_world::ChestBlockEntity::default();
        old.slots[5] = mc_world::FurnaceSlot {
            count: 11,
            item_id: registry
                .items
                .id_of(&Identifier::parse("minecraft:emerald").unwrap())
                .unwrap(),
            ..mc_world::FurnaceSlot::EMPTY
        };
        chunk.chests.insert(pos(x), old);
    }
    fixture_store(&config)
        .unwrap()
        .fill_generated(0, &[chunk], &registry.blocks, &registry.items)
        .unwrap();
    let image = |x, count, tick| {
        let mut slots = vec![mc_data::ItemStack::EMPTY; 27];
        slots[5] = mc_data::ItemStack {
            count,
            item_id: registry
                .items
                .id_of(&Identifier::parse("minecraft:emerald").unwrap())
                .unwrap(),
            ..mc_data::ItemStack::EMPTY
        };
        JournalEntry::BlockEntity {
            pos: [x, 80, 1],
            slots,
            furnace: None,
            tick,
        }
    };
    let edit = |x, state: BlockStateId| JournalEntry::Block {
        pos: [x, 80, 1],
        state: state.0,
    };
    let mut writer =
        JournalWriter::open(&source, 1, mc_core::journal::test_wal_identity(&source)).unwrap();
    writer
        .append(
            1,
            1,
            &[
                image(1, 4, 1),
                image(2, 4, 1),
                image(3, 4, 1),
                image(4, 4, 1),
            ],
        )
        .unwrap();
    writer
        .append(
            2,
            2,
            &[
                edit(1, barrel),
                edit(2, chest),
                image(3, 3, 2),
                edit(3, barrel),
                JournalEntry::RemoveBlockEntity {
                    pos: [4, 80, 1],
                    tick: 2,
                },
                edit(4, chest),
            ],
        )
        .unwrap();
    writer.flush().unwrap();
    drop(writer);
    export_anvil(&config, &source, &target, &dir.path().join("receipt.json")).unwrap();
    let after = read_exported_chunk(&target, Dimension::Overworld, column, &registry);
    assert_eq!(after.get_block(1, 80, 1), Some(barrel));
    assert_eq!(after.get_block(3, 80, 1), Some(barrel));
    for x in [1, 4] {
        assert!(
            after
                .chests
                .get(&pos(x))
                .is_none_or(|owner| owner.slots.iter().all(mc_world::FurnaceSlot::is_empty)),
            "old inventory returned at {x}"
        );
    }
    assert_eq!(after.chests[&pos(2)].slots[5].count, 4);
    assert_eq!(after.chests[&pos(3)].slots[5].count, 3);
}

#[test]
fn metadata_chest_wal_distinguishes_missing_items_from_clear_and_replacement() {
    let dir = tempfile::tempdir().unwrap();
    let source = dir.path().join("native-world");
    let target = dir.path().join("anvil-world");
    let config = crate::test_support::config(source.clone(), 42);
    let registry = std::sync::Arc::new(crate::test_support::registry().unwrap());
    let state = |name, props: &[_]| {
        registry
            .blocks
            .by_name_and_props_or_default(&Identifier::parse(name).unwrap(), props)
            .unwrap()
    };
    let chest = state("minecraft:chest", &[]);
    let facing = state("minecraft:chest", &[("facing".into(), "east".into())]);
    let barrel = state("minecraft:barrel", &[]);
    assert_ne!(chest, facing);
    let emerald = registry
        .items
        .id_of(&Identifier::parse("minecraft:emerald").unwrap())
        .unwrap();
    let pos = |x| mc_world::BlockPos { x, y: 80, z: 1 };
    let column = ChunkPos { x: 0, z: 0 };
    let mut chunk = Chunk::empty(
        column,
        BlockStateId(registry.states.air),
        Identifier::parse("minecraft:plains").unwrap(),
    );
    let cases = [
        (1, facing, "minecraft:chest", "Renamed chest", false),
        (2, barrel, "minecraft:barrel", "Replacement barrel", false),
        (3, facing, "minecraft:chest", "Cleared chest", true),
        (4, facing, "minecraft:chest", "Stored contents", false),
    ];
    for (x, ..) in cases {
        chunk.set_block(x as u8, 80, 1, chest).unwrap();
        let mut base = mc_world::ChestBlockEntity::default();
        base.slots[5] = mc_world::FurnaceSlot {
            count: 11,
            item_id: emerald,
            ..mc_world::FurnaceSlot::EMPTY
        };
        chunk.chests.insert(pos(x), base);
    }
    fixture_store(&config)
        .unwrap()
        .fill_generated(0, &[chunk], &registry.blocks, &registry.items)
        .unwrap();

    // Historical WAL: a block edit, then opaque NBT. No typed slot image or
    // removal record can supply or clear the checkpoint inventory here.
    let mut edits = Vec::new();
    let mut metadata = Vec::new();
    for (x, block, id, name, clear) in cases {
        edits.push(JournalEntry::Block {
            pos: [x, 80, 1],
            state: block.0,
        });
        let mut fields = vec![
            ("id".into(), Tag::String(id.into())),
            ("x".into(), Tag::Int(x)),
            ("y".into(), Tag::Int(80)),
            ("z".into(), Tag::Int(1)),
            ("CustomName".into(), Tag::String(name.into())),
        ];
        if x == 4 {
            let mut slots = vec![mc_data::ItemStack::EMPTY; 27];
            slots[5] = mc_data::ItemStack::new(emerald, 5);
            mc_data::storage_blocks::encode_items(&mut fields, &slots, &registry.items);
            fields.push((
                "LootTable".into(),
                Tag::String("minecraft:chests/simple_dungeon".into()),
            ));
            fields.push(("LootTableSeed".into(), Tag::String("invalid".into())));
        }
        if clear {
            fields.push(("Items".into(), Tag::List(mc_nbt::ListTag::empty())));
        }
        let mut bytes = Vec::new();
        mc_nbt::write_network(&mut bytes, &Tag::Compound(fields)).unwrap();
        metadata.push(JournalEntry::OpaqueBlockEntity {
            pos: [x, 80, 1],
            nbt: Some(bytes),
        });
    }
    edits.extend(metadata);
    let mut writer =
        JournalWriter::open(&source, 1, mc_core::journal::test_wal_identity(&source)).unwrap();
    writer.append(1, 1, &edits).unwrap();
    writer.flush().unwrap();
    drop(writer);

    export_anvil(&config, &source, &target, &dir.path().join("receipt.json")).unwrap();
    let after = read_exported_chunk(&target, Dimension::Overworld, column, &registry);
    let observed = cases.map(|(x, ..)| {
        let slots = after
            .chests
            .get(&pos(x))
            .into_iter()
            .flat_map(|container| container.slots.iter().enumerate())
            .filter(|(_, slot)| !slot.is_empty())
            .map(|(index, slot)| (index, slot.item_id, slot.count))
            .collect::<Vec<_>>();
        let name = after.block_entities.get(&pos(x)).and_then(|bytes| {
            let Tag::Compound(fields) = mc_nbt::read_network(&mut bytes.as_slice()).unwrap() else {
                return None;
            };
            mc_data::item_nbt::field(&fields, "CustomName").cloned()
        });
        (after.get_block(x as u8, 80, 1), slots, name)
    });
    assert_eq!(
        observed,
        [
            (
                Some(facing),
                vec![(5, emerald, 11)],
                Some(Tag::String("Renamed chest".into())),
            ),
            (
                Some(barrel),
                vec![],
                Some(Tag::String("Replacement barrel".into())),
            ),
            (
                Some(facing),
                vec![],
                Some(Tag::String("Cleared chest".into())),
            ),
            (
                Some(facing),
                vec![(5, emerald, 5)],
                Some(Tag::String("Stored contents".into()))
            ),
        ],
        "reopened Anvil containers (name only, replacement, explicit empty Items, legacy merge)"
    );
}

#[test]
fn historical_command_tail_keeps_final_empty_slots_in_export() {
    let dir = tempfile::tempdir().unwrap();
    let source = dir.path().join("native-world");
    let target = dir.path().join("anvil-world");
    let config = crate::test_support::config(source.clone(), 42);
    let registry = crate::test_support::registry().unwrap();
    let column = ChunkPos { x: 2, z: 2 };
    let mut chunk = Chunk::empty(
        column,
        BlockStateId(registry.states.air),
        Identifier::parse("minecraft:plains").unwrap(),
    );
    let chest = registry
        .blocks
        .by_name_and_props_or_default(&Identifier::parse("minecraft:chest").unwrap(), &[])
        .unwrap();
    let pos = |x| mc_world::BlockPos { x, y: 200, z: 40 };
    for x in [34, 36] {
        chunk.set_block((x - 32) as u8, 200, 8, chest).unwrap();
        chunk
            .chests
            .insert(pos(x), mc_world::ChestBlockEntity::default());
    }
    // A chest with no saved block entity starts empty on first open.
    chunk.set_block(6, 200, 8, chest).unwrap();
    let table = Identifier::parse("minecraft:chests/simple_dungeon").unwrap();
    for x in 41..=47 {
        chunk.set_block((x - 32) as u8, 200, 8, chest).unwrap();
        chunk.chests.insert(
            pos(x),
            mc_world::ChestBlockEntity {
                loot_table: Some(table.clone()),
                loot_seed: if matches!(x, 41 | 45) { 0 } else { 123 },
                ..Default::default()
            },
        );
    }
    let store = fixture_store(&config).unwrap();
    store
        .fill_generated(0, &[chunk], &registry.blocks, &registry.items)
        .unwrap();
    let mut manifest = read_manifest(&store).unwrap();
    manifest.tick = 2;
    write_manifest(&config, &store, &manifest).unwrap();
    drop(store);
    // Old writers omitted unchanged final slots after /data + /item in one
    // tick, or /setblock with the same block state and a loot table.
    let mut first = Vec::new();
    let mut tail = Vec::new();
    for x in [34, 36, 38, 40, 41, 42, 43, 44, 45, 46, 47] {
        let mut fields = vec![
            ("id".into(), Tag::String("minecraft:chest".into())),
            ("x".into(), Tag::Int(x)),
            ("y".into(), Tag::Int(200)),
            ("z".into(), Tag::Int(40)),
        ];
        if x == 40 {
            // A newly placed chest does not inherit an implicit empty owner.
            tail.push(JournalEntry::Block {
                pos: [x, 200, 40],
                state: chest.0,
            });
        }
        // 41 added an explicit zero seed to the canonical no-seed image.
        // 43 and 45 removed LootTable, with and without a nonzero seed.
        // 46 was renamed twice. At 47 a seed change materialized the chest
        // before the second command restored the original seed.
        if x == 43 {
            fields.push(("LootTableSeed".into(), Tag::Long(123)));
        } else if matches!(x, 41 | 42 | 44 | 46 | 47) {
            fields.push(("LootTable".into(), Tag::String(table.to_string())));
            if x >= 46 {
                let mut earlier = fields.clone();
                earlier.push((
                    "LootTableSeed".into(),
                    Tag::Long(if x == 47 { 124 } else { 123 }),
                ));
                if x == 46 {
                    earlier.push(("CustomName".into(), Tag::String("first".into())));
                    fields.push(("CustomName".into(), Tag::String("kept".into())));
                }
                let mut bytes = Vec::new();
                mc_nbt::write_network(&mut bytes, &Tag::Compound(earlier)).unwrap();
                first.push(JournalEntry::OpaqueBlockEntity {
                    pos: [x, 200, 40],
                    nbt: Some(bytes),
                });
            }
            let seed = if x == 41 {
                Tag::Long(0)
            } else if x == 44 {
                Tag::String("invalid".into())
            } else {
                Tag::Long(123)
            };
            fields.push(("LootTableSeed".into(), seed));
        }
        if matches!(x, 34 | 38 | 40 | 42) {
            let stone = registry
                .items
                .id_of(&Identifier::parse("minecraft:stone").unwrap())
                .unwrap();
            mc_data::storage_blocks::encode_items(
                &mut fields,
                &[mc_data::ItemStack::new(stone, 3)],
                &registry.items,
            );
        } else if x == 36 {
            tail.push(JournalEntry::Block {
                pos: [x, 200, 40],
                state: chest.0,
            });
            fields.push((
                "LootTable".into(),
                Tag::String("minecraft:chests/simple_dungeon".into()),
            ));
            fields.push(("LootTableSeed".into(), Tag::Long(123)));
        }
        let mut bytes = Vec::new();
        mc_nbt::write_network(&mut bytes, &Tag::Compound(fields)).unwrap();
        tail.push(JournalEntry::OpaqueBlockEntity {
            pos: [x, 200, 40],
            nbt: Some(bytes),
        });
    }
    let mut writer =
        JournalWriter::open(&source, 1, mc_core::journal::test_wal_identity(&source)).unwrap();
    writer.append(3, 3, &first).unwrap();
    writer.append(4, 4, &tail).unwrap();
    writer.flush().unwrap();
    drop(writer);
    export_anvil(&config, &source, &target, &dir.path().join("receipt.json")).unwrap();
    let after = read_exported_chunk(&target, Dimension::Overworld, column, &registry);
    assert_eq!(after.chests[&pos(40)].slots[0].count, 3);
    assert_eq!(after.chests[&pos(46)].loot_table.as_ref(), Some(&table));
    assert_eq!(after.chests[&pos(46)].loot_seed, 123);
    for x in [34, 36, 38, 41, 42, 43, 44, 45, 47] {
        let saved = &after.chests[&pos(x)];
        assert!(
            saved.loot_table.is_none() && saved.slots.iter().all(|s| s.is_empty()),
            "reopened chest at {x} has items or pending loot: {saved:?}"
        );
    }
}

#[test]
fn historical_wal_retires_only_replaced_container_images_on_replay_and_export() {
    let dir = tempfile::tempdir().unwrap();
    let source = dir.path().join("native-world");
    let target = dir.path().join("anvil-world");
    let config = crate::test_support::config(source.clone(), 42);
    let registry = std::sync::Arc::new(crate::test_support::registry().unwrap());
    let state = |name, props: &[_]| {
        registry
            .blocks
            .by_name_and_props_or_default(&Identifier::parse(name).unwrap(), props)
            .unwrap()
    };
    let chest = state("minecraft:chest", &[]);
    let facing = state("minecraft:chest", &[("facing".into(), "east".into())]);
    let barrel = state("minecraft:barrel", &[]);
    let stone = state("minecraft:stone", &[]);
    let air = BlockStateId(registry.states.air);
    assert_ne!(chest, facing);
    let item_id = registry
        .items
        .id_of(&Identifier::parse("minecraft:emerald").unwrap())
        .unwrap();
    let pos = |x| mc_world::BlockPos { x, y: 80, z: 1 };
    let column = ChunkPos { x: 0, z: 0 };
    let mut chunk = Chunk::empty(
        column,
        BlockStateId(registry.states.air),
        Identifier::parse("minecraft:plains").unwrap(),
    );
    for x in 1..=15 {
        chunk.set_block(x, 80, 1, chest).unwrap();
    }
    // Only 8 also has WAL images of the original owner. At 11..=15 the
    // checkpoint is the only source of the old inventory.
    for x in [8, 11, 12, 13, 14, 15] {
        let mut base = mc_world::ChestBlockEntity::default();
        base.slots[5] = mc_world::FurnaceSlot {
            count: 11,
            item_id,
            ..mc_world::FurnaceSlot::EMPTY
        };
        chunk.chests.insert(pos(x), base);
    }
    let store = fixture_store(&config).unwrap();
    store
        .fill_generated(0, &[chunk], &registry.blocks, &registry.items)
        .unwrap();

    let slots = |count| {
        let mut slots = vec![mc_data::ItemStack::EMPTY; 27];
        slots[5] = mc_data::ItemStack::new(item_id, count);
        slots
    };
    let typed = |x, count, tick| JournalEntry::BlockEntity {
        pos: [x, 80, 1],
        slots: slots(count),
        furnace: None,
        tick,
    };
    let opaque = |x, id: &str, count| {
        let mut fields = vec![
            ("id".into(), Tag::String(id.into())),
            ("x".into(), Tag::Int(x)),
            ("y".into(), Tag::Int(80)),
            ("z".into(), Tag::Int(1)),
            ("test:owner".into(), Tag::Int(count)),
        ];
        mc_data::storage_blocks::encode_items(&mut fields, &slots(count), &registry.items);
        let mut bytes = Vec::new();
        mc_nbt::write_network(&mut bytes, &Tag::Compound(fields)).unwrap();
        JournalEntry::OpaqueBlockEntity {
            pos: [x, 80, 1],
            nbt: Some(bytes),
        }
    };
    let edit = |x, state: BlockStateId| JournalEntry::Block {
        pos: [x, 80, 1],
        state: state.0,
    };
    let mut writer =
        JournalWriter::open(&source, 1, mc_core::journal::test_wal_identity(&source)).unwrap();
    let mut old = Vec::new();
    for x in 1..=10 {
        if !matches!(x, 3 | 9) {
            old.push(typed(x, 4, 1));
        }
        if x != 1 {
            old.push(opaque(x, "minecraft:chest", 4));
        }
    }
    writer.append(1, 1, &old).unwrap();
    // Historical writes have no RemoveBlockEntity. As in the writer, a
    // same-tick typed post-image precedes Block; opaque NBT follows it.
    writer
        .append(
            2,
            2,
            &[
                typed(10, 6, 2),
                edit(0, stone),
                edit(1, facing),
                edit(2, barrel),
                edit(3, barrel),
                edit(4, facing),
                edit(5, barrel),
                edit(6, barrel),
                edit(7, facing),
                edit(8, facing),
                edit(9, facing),
                edit(10, barrel),
                edit(11, facing),
                edit(12, barrel),
                edit(13, facing),
                edit(14, barrel),
                edit(15, stone),
                opaque(5, "minecraft:barrel", 7),
            ],
        )
        .unwrap();
    writer
        .append(
            3,
            3,
            &[
                typed(6, 9, 3),
                typed(7, 6, 3),
                typed(14, 8, 3),
                edit(0, air),
                edit(1, barrel),
                edit(7, barrel),
                edit(8, barrel),
                edit(11, barrel),
                edit(12, chest),
                edit(13, chest),
                edit(14, chest),
                edit(15, chest),
                opaque(7, "minecraft:barrel", 6),
                opaque(14, "minecraft:chest", 5),
            ],
        )
        .unwrap();
    writer
        .append(4, 4, &[edit(8, chest), edit(11, chest)])
        .unwrap();
    writer.flush().unwrap();
    drop(writer);

    let owner = |bytes: &Vec<u8>| {
        let Tag::Compound(fields) = mc_nbt::read_network(&mut bytes.as_slice()).unwrap() else {
            panic!("container compound");
        };
        let Some(Tag::Int(marker)) = mc_data::item_nbt::field(&fields, "test:owner") else {
            panic!("lost opaque metadata");
        };
        *marker
    };
    let recovered = mc_core::native_checkpoint::recover_with_reader(
        &config,
        std::sync::Arc::clone(&registry),
        store.checkpoint_reader().unwrap(),
    )
    .unwrap();
    let replay = &recovered.dimensions[&Dimension::Overworld];
    let images = |x| {
        let cell = (x, 80, 1);
        (
            replay.block_entities.get(&cell).map(|be| be.slots[5].count),
            replay
                .opaque_block_entities
                .get(&cell)
                .and_then(Option::as_ref)
                .map(owner),
        )
    };
    let replayed = (1..=15).map(images).collect::<Vec<_>>();
    let cleared = (11..=15)
        .filter(|&x| matches!(replay.opaque_block_entities.get(&(x, 80, 1)), Some(None)))
        .collect::<Vec<_>>();
    assert!(!replay.opaque_block_entities.contains_key(&(0, 80, 1)));
    drop(recovered);
    drop(store);
    export_anvil(&config, &source, &target, &dir.path().join("receipt.json")).unwrap();
    let after = read_exported_chunk(&target, Dimension::Overworld, column, &registry);
    let observed = (1..=15)
        .zip(replayed)
        .map(|(x, (typed, opaque))| {
            let count = after.chests.get(&pos(x)).map_or(0, |be| be.slots[5].count);
            let metadata = after.block_entities.get(&pos(x)).map(owner);
            let block = after.get_block(x as u8, 80, 1).unwrap();
            (x, block, typed, opaque, count, metadata)
        })
        .collect::<Vec<_>>();
    assert_eq!(
        observed,
        [
            // x, final block, replay slots/NBT, exported count/NBT
            (1, barrel, None, None, 0, None),
            (2, barrel, None, None, 0, None),
            (3, barrel, None, None, 0, None),
            (4, facing, Some(4), Some(4), 4, Some(4)),
            (5, barrel, None, Some(7), 7, Some(7)),
            (6, barrel, Some(9), None, 9, None),
            (7, barrel, Some(6), Some(6), 6, Some(6)),
            (8, chest, None, None, 0, None),
            (9, facing, None, Some(4), 4, Some(4)),
            (10, barrel, Some(6), None, 6, None),
            (11, chest, None, None, 0, None),
            (12, chest, None, None, 0, None),
            (13, chest, None, None, 11, None),
            (14, chest, Some(8), Some(5), 8, Some(5)),
            (15, chest, None, None, 0, None),
        ],
        "recovery cleared checkpoint owners at {cleared:?}"
    );
    assert_eq!(cleared, [11, 12, 15]);
}

#[test]
fn export_replays_wal_without_mutating_native_or_journal_and_enumerates_all_dimensions() {
    let temporary = tempfile::tempdir().unwrap();
    let source = temporary.path().join("native-world");
    let destination = temporary.path().join("anvil-world");
    let receipt_path = temporary.path().join("export.json");
    let config = crate::test_support::config(source.clone(), 42);
    let registry = crate::test_support::registry().unwrap();
    let store = fixture_store(&config).unwrap();
    let stored_pos = ChunkPos { x: 2, z: 2 };
    // The edited chunk's base precedes its WAL, as baseline custody commits it.
    for dimension in Dimension::ALL {
        let chunks = [ChunkPos { x: 0, z: 0 }, stored_pos].map(|pos| {
            Chunk::empty_with_geometry(
                pos,
                BlockStateId(registry.states.air),
                Identifier::parse("minecraft:plains").unwrap(),
                dimension.geometry(),
            )
        });
        store
            .fill_generated(
                mc_core::native_checkpoint::dimension_id(dimension),
                &chunks,
                &registry.blocks,
                &registry.items,
            )
            .unwrap();
    }
    drop(store);
    let edits = Dimension::ALL
        .into_iter()
        .map(|dimension| {
            let entry = JournalEntry::Block {
                pos: [1, 80, 1],
                state: registry.states.stone,
            };
            if dimension == Dimension::Overworld {
                entry
            } else {
                JournalEntry::Dimension {
                    dimension,
                    entries: vec![entry],
                }
            }
        })
        .collect::<Vec<_>>();
    let mut writer =
        JournalWriter::open(&source, 1, mc_core::journal::test_wal_identity(&source)).unwrap();
    writer.append(1, 1, &edits).unwrap();
    writer.flush().unwrap();
    drop(writer);
    let before = hashes(&source).unwrap();
    let receipt = export_anvil(&config, &source, &destination, &receipt_path).unwrap();
    assert_eq!(receipt.status, "PASS");
    assert_eq!(receipt.checkpoint_tick, Some(0));
    assert_eq!(receipt.replay_tick, Some(1));
    assert_eq!(receipt.counts["chunks"], 6);
    assert_eq!(receipt.input_hashes, before);
    assert_eq!(hashes(&source).unwrap(), before);
    assert_eq!(receipt.output_hashes, hashes(&destination).unwrap());
    for dimension in Dimension::ALL {
        let changed =
            read_exported_chunk(&destination, dimension, ChunkPos { x: 0, z: 0 }, &registry);
        assert_eq!(
            changed.get_block(1, 80, 1),
            Some(BlockStateId(registry.states.stone))
        );
        assert!(matches!(
            changed.extras.iter().find(|(key, _)| key == "LastUpdate"),
            Some((_, Tag::Long(1)))
        ));
        let stored = read_exported_chunk(&destination, dimension, stored_pos, &registry);
        assert_eq!(
            stored.get_block(1, 80, 1),
            Some(BlockStateId(registry.states.air))
        );
    }
    let level = read_nbt(&destination.join("level.dat")).unwrap();
    let Tag::Compound(root) = level else {
        panic!("level.dat root compound");
    };
    let Tag::Compound(data) = mc_data::item_nbt::field(&root, "Data").unwrap() else {
        panic!("level Data compound");
    };
    assert_eq!(mc_data::item_nbt::field(data, "Time"), Some(&Tag::Long(1)));
    for path in files(&destination).unwrap() {
        assert!(!path.starts_with("native"));
        assert!(!path.starts_with("journal"));
        assert_ne!(path, Path::new("manifest.json"));
        assert_ne!(path, Path::new("world-contract.json"));
    }
    let persisted: ConversionReceipt =
        serde_json::from_slice(&std::fs::read(receipt_path).unwrap()).unwrap();
    assert_eq!(persisted.status, "PASS");
    assert_eq!(persisted.checkpoint_tick, Some(0));
    assert_eq!(persisted.replay_tick, Some(1));
}

fn assert_checkpoint_delay_overflow_refuses_publication(fluid: bool) {
    let temporary = tempfile::tempdir().unwrap();
    let source = temporary.path().join("native-world");
    let destination = temporary.path().join("anvil-world");
    let receipt_path = temporary.path().join("export.json");
    let config = crate::test_support::config(source.clone(), 42);
    let registry = crate::test_support::registry().unwrap();
    let store = fixture_store(&config).unwrap();
    let pos = ChunkPos { x: 0, z: 0 };
    let chunk = Chunk::empty(
        pos,
        BlockStateId(registry.states.air),
        Identifier::parse("minecraft:plains").unwrap(),
    );
    store
        .fill_generated(0, &[chunk], &registry.blocks, &registry.items)
        .unwrap();
    let mut manifest = read_manifest(&store).unwrap();
    manifest.tick = 1;
    let deadline = manifest.tick + i32::MAX as u64 + 1;
    let fluids = if fluid {
        Some(mc_core::fluids::FluidTicksImage {
            due: vec![mc_world::native::fluid_queue::FluidTickImage {
                pos: [1, 80, 1],
                fluid: Identifier::parse("minecraft:water").unwrap(),
                deadline,
                priority: 0,
                sequence: 0,
            }],
            covered: vec![[0, 0]],
            next_sequence: 1,
        })
    } else {
        manifest.block_ticks.next_sequence = 1;
        manifest.block_ticks.chunks = vec![BlockTickChunkImage {
            chunk: [0, 0],
            ticks: vec![BlockTickImage {
                pos: [1, 80, 1],
                block: Identifier::parse("minecraft:stone").unwrap(),
                trigger_tick: deadline,
                priority: 0,
                sequence: 0,
            }],
        }];
        None
    };
    crate::test_support::write_manifest_with_fluids(&config, &store, &manifest, fluids.as_ref())
        .unwrap();
    drop(store);
    let before = hashes(&source).unwrap();
    let error = export_anvil(&config, &source, &destination, &receipt_path).unwrap_err();
    assert!(
        error.to_string().contains("does not fit in Anvil int"),
        "unexpected error: {error}"
    );
    assert!(
        !destination.exists(),
        "overflow must not publish a partial world"
    );
    assert_eq!(hashes(&source).unwrap(), before);
    let receipt: ConversionReceipt =
        serde_json::from_slice(&std::fs::read(receipt_path).unwrap()).unwrap();
    assert_eq!(receipt.status, "FAIL");
    assert!(receipt.error.unwrap().contains("does not fit in Anvil int"));
    assert!(
        std::fs::read_dir(temporary.path()).unwrap().all(|entry| {
            !entry
                .unwrap()
                .file_name()
                .to_string_lossy()
                .starts_with(".krasnokamen-conversion-")
        }),
        "failed staging directory must be removed"
    );
}

#[test]
fn export_rejects_checkpoint_block_tick_delay_overflow_without_clamping() {
    assert_checkpoint_delay_overflow_refuses_publication(false);
}

#[test]
fn export_rejects_checkpoint_fluid_tick_delay_overflow_without_clamping() {
    assert_checkpoint_delay_overflow_refuses_publication(true);
}

#[tokio::test]
async fn export_import_does_not_respawn_claimed_dead_generated_villager() {
    use std::sync::Arc;
    let temporary = tempfile::tempdir().unwrap();
    let source = temporary.path().join("native-source");
    let anvil = temporary.path().join("anvil");
    let restored = temporary.path().join("native-restored");
    let config = crate::test_support::config(source.clone(), 42);
    let registry = Arc::new(crate::test_support::registry().unwrap());
    let store = fixture_store(&config).unwrap();
    let pos = ChunkPos { x: 0, z: 0 };
    let dead_claim = "village:0:0:resident:dead";
    let pending_claim = "village:0:0:resident:pending";
    let marker = |claim: &str, position| mc_world::GeneratedEntityMarker {
        claim: claim.into(),
        entity_type: "minecraft:villager".into(),
        position,
        persistent: false,
        villager_kind: "minecraft:plains".into(),
        profession: "minecraft:farmer".into(),
        level: 1,
        age: 0,
        yaw: 0.0,
        pitch: 0.0,
    };
    let mut chunk = Chunk::empty(
        pos,
        BlockStateId(registry.states.air),
        Identifier::parse("minecraft:plains").unwrap(),
    );
    for x in 0..16 {
        for z in 0..16 {
            chunk
                .set_block(x, 79, z, BlockStateId(registry.states.stone))
                .unwrap();
        }
    }
    chunk.set_generated_entities(&[
        marker(dead_claim, [1.5, 80.0, 1.5]),
        marker(pending_claim, [2.5, 80.0, 2.5]),
    ]);
    let (_, Tag::List(markers)) = chunk
        .extras
        .iter_mut()
        .find(|(key, _)| key == "KrasnokamenGeneratedEntities")
        .unwrap()
    else {
        panic!("generated marker list");
    };
    let Tag::Compound(pending) = &mut markers.elements[1] else {
        panic!("generated marker compound");
    };
    pending.push((
        "RetainedMarkerNote".into(),
        Tag::String("pending opaque field".into()),
    ));
    store
        .fill_generated(0, &[chunk], &registry.blocks, &registry.items)
        .unwrap();
    drop(store);
    // The claim survives its entity's death; no live UUID exists from which
    // import could reconstruct it. Put it in the WAL to cover replay claims.
    let mut writer =
        JournalWriter::open(&source, 1, mc_core::journal::test_wal_identity(&source)).unwrap();
    writer
        .append(
            1,
            1,
            &[JournalEntry::GeneratedEntityClaim {
                claim: dead_claim.into(),
            }],
        )
        .unwrap();
    writer.flush().unwrap();
    drop(writer);
    let before = hashes(&source).unwrap();
    let receipt = export_anvil(
        &config,
        &source,
        &anvil,
        &temporary.path().join("export.json"),
    )
    .unwrap();
    assert_eq!(receipt.replay_tick, Some(1));
    assert_eq!(hashes(&source).unwrap(), before);
    let exported = read_exported_chunk(&anvil, Dimension::Overworld, pos, &registry);
    let pending = exported.generated_entities();
    assert_eq!(pending.len(), 1);
    assert_eq!(pending[0].claim, pending_claim);
    let (_, Tag::List(markers)) = exported
        .extras
        .iter()
        .find(|(key, _)| key == "KrasnokamenGeneratedEntities")
        .unwrap()
    else {
        panic!("retained generated marker list");
    };
    let Tag::Compound(fields) = &markers.elements[0] else {
        panic!("retained marker compound");
    };
    assert_eq!(
        mc_data::item_nbt::field(fields, "RetainedMarkerNote"),
        Some(&Tag::String("pending opaque field".into()))
    );
    super::import_anvil(
        &config,
        &anvil,
        &restored,
        &temporary.path().join("import.json"),
    )
    .unwrap();
    let restored_config = crate::test_support::config(restored, config.seed);
    let recovered = mc_core::native_checkpoint::recover_offline(&restored_config).unwrap();
    assert!(
        recovered.dimensions[&Dimension::Overworld]
            .entities
            .is_empty()
    );
    assert!(
        !recovered.dimensions[&Dimension::Overworld]
            .generated_entity_claims
            .contains(dead_claim)
    );
    drop(recovered);
    async fn loaded_villager(
        runtime: &mut crate::test_support::Running,
        type_id: u32,
    ) -> uuid::Uuid {
        runtime
            .until(|output, _| {
                // A level-31 ticket also loads two rings. Do not let whichever
                // column finishes first decide the checkpoint population.
                if output
                    .snapshot
                    .chunks
                    .iter()
                    .filter(|c| (-2..=2).contains(&c.pos.x) && (-2..=2).contains(&c.pos.z))
                    .count()
                    != 25
                {
                    return None;
                }
                let mut villagers = output
                    .snapshot
                    .entities
                    .iter()
                    .filter(|entity| entity.type_id == type_id);
                let villager = villagers.next()?;
                assert!(
                    villagers.next().is_none(),
                    "only the unclaimed control marker may spawn"
                );
                Some(villager.uuid)
            })
            .await
    }
    let villager_type = registry
        .entity_types
        .id_of(&Identifier::parse("minecraft:villager").unwrap())
        .unwrap();
    let mut runtime = crate::test_support::Running::open(restored_config.clone());
    // Neighbour columns may have their own creature:* groups. Disable those
    // before loading the ring; structure inhabitants still require a claim.
    for text in ["gamerule spawn_mobs false", "forceload add 0 0"] {
        let (command, completed) = mc_core::command_console::ConsoleCommand::new(text.into());
        assert!(
            runtime
                .core
                .submit(mc_core::boundary::PlayerInput::ConsoleCommand(command))
        );
        tokio::time::timeout(std::time::Duration::from_secs(60), completed)
            .await
            .expect("console execution deadline")
            .expect("live command owner");
    }
    let uuid = loaded_villager(&mut runtime, villager_type).await;
    assert!(runtime.core.checkpoint());
    drop(runtime);
    let recovered = mc_core::native_checkpoint::recover_offline(&restored_config).unwrap();
    let replay = &recovered.dimensions[&Dimension::Overworld];
    assert_eq!(replay.entities.len(), 1);
    assert_eq!(
        replay.entities.values().next().unwrap().uuid,
        uuid.to_string()
    );
    assert!(replay.generated_entity_claims.contains(pending_claim));
    assert!(
        !replay.generated_entity_claims.contains(dead_claim),
        "dead placement must not respawn"
    );
    drop(recovered);

    // Reload the same resident chunk after a real checkpoint: its remaining
    // marker must not duplicate the surviving entity.
    let mut runtime = crate::test_support::Running::open(restored_config.clone());
    assert_eq!(loaded_villager(&mut runtime, villager_type).await, uuid);
    assert!(runtime.core.checkpoint());
    drop(runtime);
    let recovered = mc_core::native_checkpoint::recover_offline(&restored_config).unwrap();
    let replay = &recovered.dimensions[&Dimension::Overworld];
    assert_eq!(
        replay.entities.len(),
        1,
        "pending marker is still once-only"
    );
    assert_eq!(
        replay.entities.values().next().unwrap().uuid,
        uuid.to_string()
    );
    assert!(replay.generated_entity_claims.contains(pending_claim));
    assert!(!replay.generated_entity_claims.contains(dead_claim));
}

#[test]
fn export_hopper_deadlines_become_bounded_portable_remaining_cooldowns() {
    let temporary = tempfile::tempdir().unwrap();
    let source = temporary.path().join("native-world");
    let destination = temporary.path().join("anvil-world");
    let config = crate::test_support::config(source.clone(), 42);
    let registry = crate::test_support::registry().unwrap();
    let store = fixture_store(&config).unwrap();
    // The hopper chunk's base precedes its WAL, as baseline custody commits it.
    store
        .fill_generated(
            0,
            &[Chunk::empty(
                ChunkPos { x: 0, z: 0 },
                BlockStateId(registry.states.air),
                Identifier::parse("minecraft:plains").unwrap(),
            )],
            &registry.blocks,
            &registry.items,
        )
        .unwrap();
    drop(store);
    let hopper = registry
        .blocks
        .by_name_and_props(
            &Identifier::parse("minecraft:hopper").unwrap(),
            &[
                ("enabled".into(), "true".into()),
                ("facing".into(), "down".into()),
            ],
        )
        .unwrap()
        .0;
    let mut entries = Vec::new();
    for (index, deadline) in [103, 90, 1_000, -1].into_iter().enumerate() {
        let x = index as i32 + 1;
        let tag = Tag::Compound(vec![
            ("id".into(), Tag::String("minecraft:hopper".into())),
            ("x".into(), Tag::Int(x)),
            ("y".into(), Tag::Int(80)),
            ("z".into(), Tag::Int(1)),
            ("TransferCooldown".into(), Tag::Int(8)),
            (
                "krasnokamen:TransferCooldownUntil".into(),
                Tag::Long(deadline),
            ),
        ]);
        let mut bytes = Vec::new();
        mc_nbt::write_network(&mut bytes, &tag).unwrap();
        entries.push(JournalEntry::Block {
            pos: [x, 80, 1],
            state: hopper,
        });
        entries.push(JournalEntry::OpaqueBlockEntity {
            pos: [x, 80, 1],
            nbt: Some(bytes),
        });
    }
    let mut writer =
        JournalWriter::open(&source, 1, mc_core::journal::test_wal_identity(&source)).unwrap();
    writer.append(1, 100, &entries).unwrap();
    writer.flush().unwrap();
    drop(writer);
    let before = hashes(&source).unwrap();
    let receipt = export_anvil(
        &config,
        &source,
        &destination,
        &temporary.path().join("export.json"),
    )
    .unwrap();
    assert_eq!(receipt.replay_tick, Some(100));
    assert_eq!(hashes(&source).unwrap(), before);
    let chunk = read_exported_chunk(
        &destination,
        Dimension::Overworld,
        ChunkPos { x: 0, z: 0 },
        &registry,
    );
    for (index, remaining) in [3, 0, 8, 0].into_iter().enumerate() {
        let pos = mc_world::BlockPos {
            x: index as i32 + 1,
            y: 80,
            z: 1,
        };
        assert_eq!(chunk.hoppers[&pos].transfer_cooldown, remaining);
        if let Some(bytes) = chunk.block_entities.get(&pos) {
            let Tag::Compound(fields) = mc_nbt::read_network(&mut bytes.as_slice()).unwrap() else {
                panic!("hopper compound");
            };
            assert!(
                mc_data::item_nbt::field(&fields, "krasnokamen:TransferCooldownUntil").is_none()
            );
        }
    }
}

#[test]
fn export_refuses_ambiguous_player_tags_from_real_wal_without_publication() {
    let temporary = tempfile::tempdir().unwrap();
    let source = temporary.path().join("native-world");
    let destination = temporary.path().join("anvil-world");
    let receipt_path = temporary.path().join("export.json");
    let config = crate::test_support::config(source.clone(), 42);
    let registry = crate::test_support::registry().unwrap();
    drop(fixture_store(&config).unwrap());
    let player =
        mc_core::journal::player_from_tag(&Tag::Compound(Vec::new()), &registry.items).unwrap();
    let tags = Tag::List(mc_nbt::ListTag {
        element_type: mc_nbt::tag_type::STRING,
        elements: vec![Tag::String("a".into())],
    });
    let mut opaque_player_fields = Vec::new();
    mc_nbt::write_named(
        &mut opaque_player_fields,
        "",
        &Tag::Compound(vec![
            ("Tags".into(), tags),
            (
                "Tags".into(),
                Tag::List(mc_nbt::ListTag {
                    element_type: mc_nbt::tag_type::STRING,
                    elements: vec![Tag::String("b".into())],
                }),
            ),
        ]),
    )
    .unwrap();
    let entry = JournalEntry::Player {
        uuid: uuid::Uuid::from_u128(42).to_string(),
        opaque_player_fields,
        statistics: Box::new(player.statistics),
        advancement_progress: Some(player.advancement_progress),
        unlocked_recipes: Some(player.unlocked_recipes),
        dimension: player.dimension,
        pos: player.pos,
        yaw: player.yaw,
        pitch: player.pitch,
        health: player.health,
        food: player.food,
        saturation: player.saturation,
        exhaustion: player.exhaustion,
        air: player.air,
        experience_level: player.experience_level,
        experience_progress: player.experience_progress,
        experience_total: player.experience_total,
        game_mode: player.game_mode,
        selected: player.selected,
        inventory: player.inventory,
        carried: player.carried,
        grid: player.grid,
        respawn: player.respawn,
        respawn_dimension: player.respawn_dimension,
        respawn_forced: player.respawn_forced,
        respawn_yaw: player.respawn_yaw,
        respawn_pitch: player.respawn_pitch,
        active_effects: player.active_effects,
        enchantment_seed: player.enchantment_seed,
        enchantment_offer_seed: player.enchantment_offer_seed,
        warden_warning: player.warden_warning,
        current_impulse_impact_pos: player.current_impulse_impact_pos,
        fall_flying: player.fall_flying,
        burn_ticks: player.burn_ticks,
        fire_contact_ticks: player.fire_contact_ticks,
        portal: player.portal,
        tick: 1,
    };
    let mut writer =
        JournalWriter::open(&source, 1, mc_core::journal::test_wal_identity(&source)).unwrap();
    writer.append(1, 1, &[entry]).unwrap();
    writer.flush().unwrap();
    drop(writer);
    let before = hashes(&source).unwrap();
    // A tree without the fence publishes the duplicate key, so the plain assert!
    // (no message) is the row's own red.
    let exported = export_anvil(&config, &source, &destination, &receipt_path);
    assert!(exported.is_err());
    let error = exported.err().unwrap();
    assert!(error.to_string().contains("duplicate Tags field"));
    assert!(
        !destination.exists(),
        "corrupt player image must not be published"
    );
    assert_eq!(hashes(&source).unwrap(), before);
    let receipt: ConversionReceipt =
        serde_json::from_slice(&std::fs::read(receipt_path).unwrap()).unwrap();
    assert_eq!(receipt.status, "FAIL");
    assert!(receipt.error.unwrap().contains("duplicate Tags field"));
}

#[test]
fn same_state_setblock_on_sealed_checkpoint_export_does_not_restore_loot() {
    use mc_data::item_nbt::field;
    let dir = tempfile::tempdir().unwrap();
    let source = dir.path().join("native-world");
    let target = dir.path().join("anvil-world");
    let config = crate::test_support::config(source.clone(), 42);
    let registry = crate::test_support::registry().unwrap();
    let column = ChunkPos { x: 0, z: 0 };
    let pos = |x| mc_world::BlockPos { x, y: 80, z: 1 };
    let mut chunk = Chunk::empty(
        column,
        BlockStateId(registry.states.air),
        Identifier::parse("minecraft:plains").unwrap(),
    );
    let chest = registry
        .blocks
        .by_name_and_props_or_default(&Identifier::parse("minecraft:chest").unwrap(), &[])
        .unwrap();
    let table = "minecraft:chests/simple_dungeon";
    for x in 1..=5i32 {
        chunk.set_block(x as u8, 80, 1, chest).unwrap();
        chunk.chests.insert(
            pos(x),
            mc_world::ChestBlockEntity {
                loot_table: Some(Identifier::parse(table).unwrap()),
                loot_seed: if x == 2 { 0 } else { 123 },
                ..Default::default()
            },
        );
    }
    let store = fixture_store(&config).unwrap();
    store
        .fill_generated(0, &[chunk], &registry.blocks, &registry.items)
        .unwrap();
    let mut manifest = read_manifest(&store).unwrap();
    manifest.tick = 2;
    write_manifest(&config, &store, &manifest).unwrap();
    drop(store);
    let opaque = |x: i32, seed: Option<i64>, name: bool| {
        let mut fields = vec![
            ("id".into(), Tag::String("minecraft:chest".into())),
            ("x".into(), Tag::Int(x)),
            ("y".into(), Tag::Int(80)),
            ("z".into(), Tag::Int(1)),
            ("LootTable".into(), Tag::String(table.into())),
        ];
        if let Some(seed) = seed {
            fields.push(("LootTableSeed".into(), Tag::Long(seed)));
        }
        if name {
            fields.push(("CustomName".into(), Tag::String("renamed".into())));
        }
        let mut bytes = Vec::new();
        mc_nbt::write_network(&mut bytes, &Tag::Compound(fields)).unwrap();
        JournalEntry::OpaqueBlockEntity {
            pos: [x, 80, 1],
            nbt: Some(bytes),
        }
    };
    let edit = |x| JournalEntry::Block {
        pos: [x, 80, 1],
        state: chest.0,
    };
    let empty = |x| JournalEntry::BlockEntity {
        pos: [x, 80, 1],
        slots: vec![mc_data::ItemStack::EMPTY; 27],
        furnace: None,
        tick: 3,
    };
    let entries = vec![
        edit(1),
        opaque(1, Some(123), false),
        edit(2),
        opaque(2, None, false),
        opaque(3, Some(123), true),
        empty(4),
        edit(4),
        opaque(4, Some(123), false),
        edit(5),
        opaque(5, Some(456), false),
    ];
    let mut writer =
        JournalWriter::open(&source, 1, mc_core::journal::test_wal_identity(&source)).unwrap();
    writer.append(3, 3, &entries).unwrap();
    writer.flush().unwrap();
    drop(writer);
    export_anvil(&config, &source, &target, &dir.path().join("receipt.json")).unwrap();
    let after = read_exported_chunk(&target, Dimension::Overworld, column, &registry);
    assert!(
        after.chests[&pos(1)].loot_table.is_none(),
        "same-state setblock seed123 kept loot"
    );
    assert!(
        after.chests[&pos(2)].loot_table.is_none(),
        "same-state setblock seed0 kept loot"
    );
    assert_eq!(
        after.chests[&pos(3)]
            .loot_table
            .as_ref()
            .map(|id| id.as_str()),
        Some(table),
        "metadata rename must keep loot"
    );
    let renamed = after.block_entities.get(&pos(3)).and_then(|bytes| {
        let Tag::Compound(fields) = mc_nbt::read_network(&mut bytes.as_slice()).unwrap() else {
            return None;
        };
        field(&fields, "CustomName").cloned()
    });
    assert_eq!(renamed, Some(Tag::String("renamed".into())));
    assert!(
        after.chests[&pos(4)].loot_table.is_none(),
        "typed empty must win"
    );
    assert!(
        after.chests[&pos(5)].loot_table.is_none(),
        "changed seed must clear"
    );
}
