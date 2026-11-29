use super::*;
use crate::CoreConfig;
use crate::dimensions::Dimension;

fn checkpoint(state: &mut TickState, config: &CoreConfig) {
    use crate::native_checkpoint::{encode_entities, encode_players, record, refresh_metadata};
    use mc_world::native::NativeCheckpoint;
    let store = crate::native_checkpoint::tests::fixture_store(config).unwrap();
    let tick = state.tick;
    let (players, captured, block_entities) = crate::core::checkpoint_data_for(state, tick);
    let entities =
        encode_entities(Dimension::Overworld, &captured, &state.registry.items, tick).unwrap();
    let players = encode_players(players.iter(), &state.registry.items, tick).unwrap();
    let capture = state.world.capture_dirty(&block_entities);
    let written = capture.written();
    let mut image = store.read_checkpoint().unwrap();
    let mut manifest: crate::journal::CheckpointManifest =
        serde_json::from_slice(&image.globals["checkpoint"].payload).unwrap();
    manifest.tick = tick;
    for child in manifest.dimensions.values_mut() {
        child.tick = tick;
    }
    image
        .globals
        .extend(crate::settlements::persistence::checkpoint_rows(state, tick).unwrap());
    image.globals.insert(
        "plugins".into(),
        record(tick, serde_json::to_vec(&state.plugins).unwrap()),
    );
    image.globals.insert(
        "checkpoint".into(),
        record(tick, serde_json::to_vec(&manifest).unwrap()),
    );
    refresh_metadata(&mut image.globals, &manifest).unwrap();
    for global in image.globals.values_mut() {
        global.captured_tick = tick;
    }
    store
        .commit_checkpoint_stream(
            NativeCheckpoint {
                tick,
                previous_tick: image.tick,
                chunks: &[],
                entities: &[],
                players: &players,
                globals: &image.globals,
            },
            |write| {
                capture
                    .visit_native(|snapshot| {
                        write(snapshot)
                            .map_err(|error| crate::config::CoreError::Storage(error.to_string()))
                    })
                    .map_err(|error| mc_world::native::NativeError::Source(error.to_string()))
            },
            entities.iter().map(Ok),
            &state.registry.blocks,
            &state.registry.items,
        )
        .unwrap();
    state.world.mark_flushed(&written);
}

fn activate(state: &mut TickState) {
    let chunk = crate::boundary::ChunkPos { x: 0, z: 0 };
    state
        .world
        .ensure_blocking(&[(chunk, 0)].into_iter().collect());
    state.tickets.insert("smelt-restart".into(), (chunk, 0));
    state.refresh_active_chunks(0);
}

fn disk_setup(config: &CoreConfig) -> (TickState, EntityId, EntityId) {
    let mut native = crate::core::recover_dimension_state(config, Dimension::Overworld).unwrap();
    crate::tick::run_tick(&mut native, &[]);
    let (mut state, worker, sheep) = setup();
    state.world = native.world;
    activate(&mut state);
    for x in 0..16 {
        for z in 0..16 {
            for y in 190..206 {
                state.world.set_block(
                    x,
                    y,
                    z,
                    if y <= 200 {
                        state.registry.states.stone
                    } else {
                        state.registry.states.air
                    },
                );
            }
        }
    }
    state.world.set_block(
        CHEST.0,
        CHEST.1,
        CHEST.2,
        mining_tests::block(&state, "chest"),
    );
    state.world.set_block(
        FURNACE.0,
        FURNACE.1,
        FURNACE.2,
        mining_tests::block(&state, "furnace"),
    );
    state.world.fold_overlay();
    (state, worker, sheep)
}

#[test]
fn charcoal_review_short_fuel_cannot_strand_a_reopened_furnace() {
    use crate::settlements::construction::{cancel_pending, smelting_tests::start_bill};
    use mc_inventory::furnace::INPUT;
    let directory = tempfile::tempdir().unwrap();
    let config = CoreConfig::new(directory.path().to_path_buf(), 42);
    let (mut state, worker, _) = disk_setup(&config);
    let slot = state.entities.slot_of(worker).unwrap();
    let uuid = state.entities.row(slot).uuid;
    state.day_time = 3_000;
    let id = state
        .entities
        .row(slot)
        .villager
        .as_ref()
        .unwrap()
        .settlement
        .unwrap();
    cancel_pending(&mut state, id).unwrap();
    let item = |name| mining::item_id(&state, name).unwrap();
    let (log, stick, cobble, torch, stone, coal) = (
        item("oak_log"),
        item("stick"),
        item("cobblestone"),
        item("torch"),
        item("stone"),
        item("coal"),
    );
    let slots = &mut state.block_entities.get_mut(&CHEST).unwrap().slots;
    slots[..3].clone_from_slice(&[
        ItemStack::new(log, 1),
        ItemStack::new(stick, 2),
        ItemStack::EMPTY,
    ]);
    let mut writes = Vec::new();
    let mut loaded = false;
    for _ in 0..20 {
        if !loaded && let Some(at) = tend(&mut state, slot) {
            arrive(&mut state, slot, [at.x, at.y, at.z]);
        }
        // After insertion only the furnace clock runs out, without a tender.
        loaded |= !state.block_entities[&FURNACE].slots[INPUT].is_empty();
        crate::tick::tick_furnaces(
            &mut state,
            &mut writes,
            Some((mc_world::ChunkPos { x: 0, z: 0 }, 20)),
        );
        for (at, block) in writes.drain(..) {
            state.world.set_block(at.x, at.y, at.z, block);
        }
        state.world.fold_overlay();
        state.tick += 20;
    }
    let registry = std::sync::Arc::clone(&state.registry);
    checkpoint(&mut state, &config);
    drop(state);
    let mut state = crate::core::recover_dimension_state(&config, Dimension::Overworld).unwrap();
    state.registry = registry;
    activate(&mut state);
    crate::tick::sync_chunk_block_entities(&mut state);
    let stranded = !state.block_entities[&FURNACE].slots[INPUT].is_empty();
    let slots = &mut state.block_entities.get_mut(&CHEST).unwrap().slots;
    slots[3] = ItemStack::new(torch, 3);
    slots[4] = ItemStack::new(cobble, 1);
    slots[5] = ItemStack::new(coal, 1);
    let slot = state.entities.slot_of_uuid(uuid).unwrap();
    state
        .entities
        .row_mut(slot)
        .villager
        .as_mut()
        .unwrap()
        .activity = mc_villager::Activity::Work;
    state.day_time = 3_000;
    start_bill(&mut state, id, &[("minecraft:stone", 1)]);
    for _ in 0..50 {
        if let Some(at) = tend(&mut state, slot) {
            arrive(&mut state, slot, [at.x, at.y, at.z]);
        }
        crate::tick::tick_furnaces(
            &mut state,
            &mut writes,
            Some((mc_world::ChunkPos { x: 0, z: 0 }, 20)),
        );
        for (at, block) in writes.drain(..) {
            state.world.set_block(at.x, at.y, at.z, block);
        }
        state.world.fold_overlay();
        state.tick += 20;
    }
    assert!(
        state.block_entities[&CHEST]
            .slots
            .iter()
            .any(|s| s.item_id == stone && s.count == 1),
        "after torches arrive, the reopened furnace remains available to active stone (stranded={stranded})"
    );
    assert!(
        !stranded,
        "a lone spare stick cannot safely insert charcoal input across restart"
    );
}

#[test]
fn checkpoint_reopen_preserves_ore_mid_cook_and_ingots_in_delivery_carry() {
    for in_carry in [false, true] {
        let directory = tempfile::tempdir().unwrap();
        let config = CoreConfig::new(directory.path().to_path_buf(), 42);
        let (mut state, worker, sheep) = disk_setup(&config);
        let original = counts(&state);
        let raw = mining::item_id(&state, "raw_iron").unwrap();
        let iron = mining::item_id(&state, "iron_ingot").unwrap();
        let mut reached = false;
        for _ in 0..2_000 {
            crate::tick::run_tick(&mut state, &[]);
            let v = state
                .entities
                .row(state.entities.slot_of(worker).unwrap())
                .villager
                .as_ref()
                .unwrap();
            let f = &state.block_entities[&FURNACE];
            reached = if in_carry {
                v.smelting
                    .is_some_and(|task| task.phase == crate::villager::smelting::Phase::Deliver)
                    && v.inventory
                        .iter()
                        .flatten()
                        .any(|s| s.item_id == iron && s.count > 0)
            } else {
                f.slots[0].item_id == raw
                    && f.slots[0].count > 0
                    && f.furnace.as_ref().unwrap().cook_progress > 0
            };
            if reached {
                break;
            }
        }
        assert!(
            reached,
            "native scenario must reach restart phase carry={in_carry}"
        );
        assert_eq!(
            shear_yield(&state, sheep),
            None,
            "restart precedes the wool conversion"
        );
        let before = counts(&state);
        let before_furnace = state.block_entities[&FURNACE].clone();
        let worker_slot = state.entities.slot_of(worker).unwrap();
        let before_worker = crate::villager::persistence::journal_image(
            state.entities.row(worker_slot).villager.as_ref().unwrap(),
        );
        let uuid = state.entities.row(worker_slot).uuid;
        let registry = std::sync::Arc::clone(&state.registry);
        checkpoint(&mut state, &config);
        drop(state);
        let mut state =
            crate::core::recover_dimension_state(&config, Dimension::Overworld).unwrap();
        state.registry = registry;
        activate(&mut state);
        crate::tick::sync_chunk_block_entities(&mut state);
        assert_eq!(
            counts(&state),
            before,
            "no stock loss/duplication at checkpoint reopen"
        );
        assert_eq!(state.block_entities[&FURNACE].slots, before_furnace.slots);
        assert_eq!(
            state.block_entities[&FURNACE].furnace,
            before_furnace.furnace
        );
        let slot = state.entities.slot_of_uuid(uuid).unwrap();
        let restored = state.entities.row(slot).villager.as_ref().unwrap();
        assert!(crate::villager::persistence::journal_eq(
            restored,
            &before_worker
        ));
        let mut generated_wool = None;
        for _ in 0..3_000 {
            crate::tick::run_tick(&mut state, &[]);
            if generated_wool.is_none() {
                generated_wool = shear_yield(&state, sheep);
            }
            if stored_wool(&state) > 0 {
                break;
            }
        }
        let wool = generated_wool.expect("native shearing creates a lot after reopening");
        assert_eq!(
            stored_wool(&state),
            wool,
            "restart preserves the whole sheared lot"
        );
        assert!(
            wool > 0,
            "reopened tender must deliver and allow shepherd to finish"
        );
        let mut expected = original;
        for (name, delta) in [
            ("raw_iron", -2),
            ("coal", -1),
            ("shears", 1),
            ("white_wool", wool),
        ] {
            *expected
                .entry(mining::item_id(&state, name).unwrap())
                .or_default() += delta;
        }
        expected.retain(|_, count| *count > 0);
        assert_eq!(
            counts(&state),
            expected,
            "restart conservation includes all carry, drops and furnace"
        );
        assert_eq!(
            crate::tick::wool_of(
                &state
                    .entities
                    .row(state.entities.slot_of(sheep).unwrap())
                    .appearance
            ),
            0x10
        );
    }
}

#[test]
fn furnace_phase_round_trips_nbt_and_changes_the_worker_journal() {
    use crate::villager::{persistence, smelting};
    let (state, worker, _) = setup();
    let slot = state.entities.slot_of(worker).unwrap();
    let mut resident =
        persistence::journal_image(state.entities.row(slot).villager.as_ref().unwrap());
    let before = persistence::journal_image(&resident);
    resident.smelting = Some(smelting::Task {
        furnace: [FURNACE.0, FURNACE.1, FURNACE.2],
        phase: smelting::Phase::Deliver,
        product: smelting::Product::Iron,
        carried: Default::default(),
    });
    assert!(!persistence::journal_eq(&resident, &before));
    let fields =
        persistence::villager_to_fields(&state.registry.items, &resident, state.tick).unwrap();
    let loaded =
        persistence::villager_from_fields(&state.registry.items, &fields, state.tick).unwrap();
    assert_eq!(loaded.smelting, resident.smelting);
    assert!(persistence::journal_eq(&loaded, &resident));
}

#[test]
fn stone_smelting_wal_fetch_and_checkpoint_mid_cook_conserve_custody() {
    use crate::boundary::TickOutput;
    use crate::journal::{JournalEntry, JournalWriter};
    use crate::settlements::construction::smelting_tests::start_bill;
    use crate::villager::smelting::{Phase, Product};
    use mc_inventory::furnace::{FUEL, INPUT, OUTPUT};

    for mid_cook in [false, true] {
        let directory = tempfile::tempdir().unwrap();
        let config = CoreConfig::new(directory.path().to_path_buf(), 42);
        let (mut state, worker, _) = disk_setup(&config);
        let slot = state.entities.slot_of(worker).unwrap();
        let town = state
            .entities
            .row(slot)
            .villager
            .as_ref()
            .unwrap()
            .settlement
            .unwrap();
        let cobble = mining::item_id(&state, "cobblestone").unwrap();
        let stone = mining::item_id(&state, "stone").unwrap();
        let coal = mining::item_id(&state, "coal").unwrap();
        let diamond = mining::item_id(&state, "diamond").unwrap();
        let bank = &mut state.block_entities.get_mut(&CHEST).unwrap().slots;
        bank[0] = ItemStack::EMPTY;
        bank[2] = ItemStack::new(cobble, 20);
        let resident = state.entities.row_mut(slot).villager.as_mut().unwrap();
        resident.inventory[0] = Some(ItemStack::new(diamond, 1));
        start_bill(&mut state, town, &[("minecraft:stone", 12)]);
        let original = counts(&state);
        let base_tick = state.tick + 1;
        if !mid_cook {
            state.tick = base_tick;
            checkpoint(&mut state, &config);
        }
        assert!(tend(&mut state, slot).is_none());
        let v = state.entities.row(slot).villager.as_ref().unwrap();
        assert_eq!(
            v.smelting.map(|t| (t.product, t.phase)),
            Some((Product::Stone, Phase::Load))
        );
        assert!(
            v.inventory
                .iter()
                .flatten()
                .any(|s| s.item_id == cobble && s.count == 12)
        );
        state.tick += 1;
        if mid_cook {
            assert!(tend(&mut state, slot).is_none());
            arrive(&mut state, slot, [FURNACE.0, FURNACE.1, FURNACE.2]);
            state.tick += 1;
            assert!(tend(&mut state, slot).is_none());
            let mut writes = Vec::new();
            for _ in 0..201 {
                crate::tick::tick_furnaces(&mut state, &mut writes, None);
                for (at, block) in writes.drain(..) {
                    state.world.set_block(at.x, at.y, at.z, block);
                }
                state.tick += 1;
            }
            let f = &state.block_entities[&FURNACE];
            assert_eq!(f.slots[INPUT], ItemStack::new(cobble, 11));
            assert_eq!(f.slots[FUEL], ItemStack::new(coal, 1));
            assert_eq!(f.slots[OUTPUT], ItemStack::new(stone, 1));
            assert_eq!(f.furnace.as_ref().unwrap().cook_progress, 1);
        }
        let before = counts(&state);
        let before_furnace = state.block_entities[&FURNACE].clone();
        let row = state.entities.row(slot);
        let uuid = row.uuid;
        let before_worker =
            crate::villager::persistence::journal_image(row.villager.as_ref().unwrap());
        let registry = std::sync::Arc::clone(&state.registry);
        if mid_cook {
            checkpoint(&mut state, &config);
        } else {
            // The isolated work driver advances native time by hand; align
            // the live chunk clock with the WAL output boundary before capture.
            state.refresh_active_chunks(state.tick);
            let output = TickOutput {
                tick: state.tick,
                snapshot: Default::default(),
                changes: Default::default(),
                times: Default::default(),
            };
            let entries = crate::core::journal_entries_for_tick(&mut state, &output).unwrap();
            assert!(entries.iter().any(|entry| matches!(
                entry, JournalEntry::Entity { villager: Some(v), .. }
                if v.smelting == before_worker.smelting
            )));
            assert!(entries.iter().any(|entry| matches!(
                entry, JournalEntry::BlockEntity { pos, slots, .. }
                if *pos == [CHEST.0, CHEST.1, CHEST.2] && *slots == state.block_entities[&CHEST].slots
            )));
            let mut writer =
                JournalWriter::open_recovered_test(&config.world_dir, 1, base_tick, base_tick)
                    .unwrap();
            writer.append(output.tick, output.tick, &entries).unwrap();
            writer.flush().unwrap();
        }
        drop(state);
        let mut state =
            crate::core::recover_dimension_state(&config, Dimension::Overworld).unwrap();
        state.registry = registry;
        activate(&mut state);
        crate::tick::sync_chunk_block_entities(&mut state);
        let slot = state.entities.slot_of_uuid(uuid).unwrap();
        assert_eq!(counts(&state), before);
        assert_eq!(state.block_entities[&FURNACE].slots, before_furnace.slots);
        assert_eq!(
            state.block_entities[&FURNACE].furnace,
            before_furnace.furnace
        );
        let v = state.entities.row(slot).villager.as_ref().unwrap();
        assert_eq!(v.inventory, before_worker.inventory);
        assert_eq!(v.smelting, before_worker.smelting);

        state.day_time = 3000;
        let mut writes = Vec::new();
        for _ in 0..3_000 {
            if let Some(at) = tend(&mut state, slot) {
                arrive(&mut state, slot, [at.x, at.y, at.z]);
            }
            crate::tick::tick_furnaces(&mut state, &mut writes, None);
            for (at, block) in writes.drain(..) {
                state.world.set_block(at.x, at.y, at.z, block);
            }
            state.tick += 1;
        }
        let mut expected = original;
        *expected.get_mut(&cobble).unwrap() -= 12;
        *expected.get_mut(&coal).unwrap() -= 2;
        expected.insert(stone, 12);
        assert_eq!(
            counts(&state),
            expected,
            "restart must neither replay nor lose a transfer"
        );
        assert_eq!(
            state.block_entities[&CHEST]
                .slots
                .iter()
                .filter(|s| s.item_id == stone)
                .map(|s| s.count)
                .sum::<i32>(),
            12
        );
    }
}

#[test]
fn saved_smelting_task_converts_only_absent_product_and_preserves_receipts() {
    use crate::villager::{
        persistence,
        smelting::{Product, Task},
    };
    use mc_nbt::Tag;
    let (state, worker, _) = setup();
    let slot = state.entities.slot_of(worker).unwrap();
    let resident = state.entities.row(slot).villager.as_ref().unwrap();
    let mut fields =
        persistence::villager_to_fields(&state.registry.items, resident, state.tick).unwrap();
    let raw = mining::item_id(&state, "raw_iron").unwrap();
    let mut receipts = [0; 8];
    receipts[4] = 2;
    let carried = receipts
        .map(|count| serde_json::json!({"item": if count == 0 { 0 } else { raw }, "count": count}));
    let legacy = serde_json::json!({"furnace": [11, 201, 3], "phase": "Load", "carried": carried});
    let runtime_index = fields
        .iter()
        .position(|(name, _)| name == "krasnokamen:VillagerRuntime")
        .unwrap();
    let mut decode = |task: &serde_json::Value| {
        let Tag::Compound(runtime) = &mut fields[runtime_index].1 else {
            unreachable!()
        };
        runtime.retain(|(name, _)| name != "KrasnokamenSmelting");
        runtime.push(("KrasnokamenSmelting".into(), Tag::String(task.to_string())));
        persistence::villager_from_fields(&state.registry.items, &fields, state.tick)
            .map(|v| v.smelting)
    };
    let task = decode(&legacy).unwrap().unwrap();
    assert_eq!(task.product, Product::Iron);
    let mut explicit = legacy.clone();
    explicit["product"] = "iron".into();
    assert_eq!(
        serde_json::to_value(task).unwrap(),
        explicit,
        "conversion preserves every receipt; writers emit identity"
    );
    assert!(
        decode(&serde_json::Value::Null).is_err(),
        "a present whole-task null must not erase the task"
    );
    for product in [
        serde_json::Value::Null,
        "copper".into(),
        "collection".into(),
    ] {
        let mut invalid = legacy.clone();
        invalid["product"] = product;
        assert!(
            decode(&invalid).is_err(),
            "invalid persisted task {invalid}"
        );
        assert!(
            serde_json::from_value::<Task>(invalid).is_err(),
            "WAL task codec must also refuse"
        );
    }
}

#[path = "smelting_provisioning_disk_tests.rs"]
mod provisioning;
