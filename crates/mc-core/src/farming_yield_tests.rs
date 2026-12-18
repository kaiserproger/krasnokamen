use super::*;
use crate::boundary::ChunkPos;
use crate::dimensions::Dimension;
use crate::journal::{JournalEntry, JournalWriter, Replay, replay_batches};
use std::collections::BTreeMap;

const CROP: BlockPos = BlockPos {
    x: 1,
    y: Y + 1,
    z: 1,
};
const COLUMN: ChunkPos = ChunkPos { x: 0, z: 0 };

fn plot(state: &mut TickState, crop: &str, age: &str) {
    state
        .gamerules
        .insert("random_tick_speed".into(), "0".into());
    plant(state, 1, Y, 1, "farmland", &[("moisture", "7")]);
    saturated(state, 1, 1);
    plant(state, 1, Y + 1, 1, crop, &[("age", age)]);
}

fn ground(state: &TickState) -> BTreeMap<String, i32> {
    let mut counts = BTreeMap::new();
    for (item, count) in dropped(state) {
        *counts.entry(item).or_default() += count;
    }
    counts
}

#[test]
fn paid_meals_add_one_produce_to_the_same_mature_roll_and_replant_is_plain() {
    for (crop, produce, ripe, seed) in [
        ("wheat", "wheat", "7", "wheat_seeds"),
        ("carrots", "carrot", "7", "carrot"),
        ("potatoes", "potato", "7", "potato"),
        ("beetroots", "beetroot", "3", "beetroot_seeds"),
    ] {
        let (mut fed, player) = setup();
        let (mut plain, control) = setup();
        assert_eq!(player, control);
        plot(&mut fed, crop, "0");
        plot(&mut plain, crop, ripe);
        give(&mut fed, player, "bone_meal", 16);
        let mature = at(&plain, 1, Y + 1, 1);
        for spent in 1..=16 {
            use_on(&mut fed, 1, Y + 1, 1, 1);
            run(&mut plain, 1);
            assert_eq!(held(&fed, player).count, 16 - spent, "{crop}");
            if at(&fed, 1, Y + 1, 1) == mature {
                break;
            }
        }
        assert_eq!(at(&fed, 1, Y + 1, 1), mature, "{crop}");
        let left = held(&fed, player).count;
        assert!(left <= 14, "must cover repeated applications");
        use_on(&mut fed, 1, Y + 1, 1, 1);
        assert_eq!(held(&fed, player).count, left, "ripe crop refuses meal");
        run(&mut plain, 1);
        give(&mut plain, control, "bone_meal", left);
        // Player loot uses the actor and tick as its random seed.
        assert_eq!(fed.tick, plain.tick);
        dig(&mut fed, 1, Y + 1, 1);
        dig(&mut plain, 1, Y + 1, 1);
        let mut expected = ground(&plain);
        *expected.get_mut(produce).expect("ordinary mature produce") += 1;
        assert_eq!(
            ground(&fed),
            expected,
            "{crop}: no extra seeds or secondary loot"
        );
        give(&mut fed, player, seed, 2);
        use_on(&mut fed, 1, Y, 1, 1);
        assert_eq!(held(&fed, player).count, 1);
        assert_eq!(at(&fed, 1, Y + 1, 1), block(&fed, crop, &[("age", "0")]));
        put(&mut fed, 1, Y + 1, 1, mature);
        dig(&mut fed, 1, Y + 1, 1);
        if matches!(crop, "wheat" | "beetroots") {
            assert_eq!(ground(&fed)[produce], 3, "second harvest is unfertilized");
        }
    }
}

#[test]
fn immature_break_replacement_and_unpaid_growth_never_credit_a_new_planting() {
    let (mut state, player) = setup();
    plot(&mut state, "wheat", "0");
    give(&mut state, player, "bone_meal", 2);
    use_on(&mut state, 1, Y + 1, 1, 1);
    assert_eq!(held(&state, player).count, 1);
    dig(&mut state, 1, Y + 1, 1);
    assert_eq!(dropped(&state), [("wheat_seeds".into(), 1)]);
    give(&mut state, player, "wheat_seeds", 1);
    use_on(&mut state, 1, Y, 1, 1);
    assert!(held(&state, player).is_empty());
    plant(&mut state, 1, Y + 1, 1, "wheat", &[("age", "7")]);
    dig(&mut state, 1, Y + 1, 1);
    assert_eq!(ground(&state)["wheat"], 1);

    plot(&mut state, "wheat", "5");
    give(&mut state, player, "bone_meal", 1);
    use_on(&mut state, 1, Y + 1, 1, 1);
    assert!(held(&state, player).is_empty());
    let ripe = at(&state, 1, Y + 1, 1);
    // Neither a different crop nor the original state restored before fold
    // may inherit the old plant's credit.
    let other = block(&state, "carrots", &[("age", "7")]);
    state.world.set_block(1, Y + 1, 1, other);
    state.world.set_block(1, Y + 1, 1, ripe);
    state.world.fold_overlay();
    dig(&mut state, 1, Y + 1, 1);
    assert_eq!(ground(&state)["wheat"], 2);

    plot(&mut state, "wheat", "5");
    give(&mut state, player, "bone_meal", 1);
    state.players.get_mut(&player).unwrap().game_mode = crate::commands::GameMode::Creative;
    use_on(&mut state, 1, Y + 1, 1, 1);
    assert_eq!(held(&state, player).count, 1);
    assert_eq!(at(&state, 1, Y + 1, 1), ripe);
    state.players.get_mut(&player).unwrap().game_mode = crate::commands::GameMode::Survival;
    dig(&mut state, 1, Y + 1, 1);
    assert_eq!(ground(&state)["wheat"], 3);
}

#[test]
fn registered_carrier_is_not_another_source_of_extra_produce() {
    let (mut state, player) = setup();
    plot(&mut state, "wheat", "5");
    crate::item_identity_tests::register(&mut state, &["bone_meal"]);
    let custom = crate::item_identity_tests::custom(&state, "bone_meal", 1);
    state.players.get_mut(&player).unwrap().inventory.slots[0] = custom;
    use_on(&mut state, 1, Y + 1, 1, 1);
    plant(&mut state, 1, Y + 1, 1, "wheat", &[("age", "7")]);
    dig(&mut state, 1, Y + 1, 1);
    assert_eq!(ground(&state)["wheat"], 1);
}

#[test]
fn farmer_needs_room_for_the_bonus_and_replants_without_it() {
    let (mut state, player) = setup();
    plot(&mut state, "carrots", "5");
    give(&mut state, player, "bone_meal", 1);
    use_on(&mut state, 1, Y + 1, 1, 1);
    assert!(held(&state, player).is_empty());
    let mature = block(&state, "carrots", &[("age", "7")]);
    assert_eq!(at(&state, 1, Y + 1, 1), mature);
    state.day_time = 3000;
    let ty = state
        .registry
        .entity_types
        .id_of(&mc_data::Identifier::parse("minecraft:villager").unwrap())
        .unwrap();
    let id = state.spawn_mob(ty, [2.5, 201.0, 1.5], 20.0);
    let slot = state.entities.slot_of(id).unwrap();
    let carrot = crate::villager::harvest::item_id(&state, "carrot").unwrap();
    let potato = crate::villager::harvest::item_id(&state, "potato").unwrap();
    // The allocator releases an untraded farmer with no workstation.
    let job = BlockPos { x: 3, ..CROP };
    plant(
        &mut state,
        job.x,
        job.y,
        job.z,
        "composter",
        &[("level", "0")],
    );
    let mut farmer = Box::<crate::villager::VillagerState>::default();
    farmer.data.profession = mc_villager::VillagerProfession::Farmer;
    farmer.job_site = Some(job);
    farmer
        .inventory
        .fill(Some(mc_data::ItemStack::new(potato, 64)));
    farmer.inventory[0] = Some(mc_data::ItemStack::new(carrot, 61));
    state.entities.row_mut(slot).villager = Some(farmer);
    let carrots = |state: &TickState| {
        state
            .entities
            .row(slot)
            .villager
            .as_ref()
            .unwrap()
            .inventory
            .iter()
            .flatten()
            .filter(|stack| stack.item_id == carrot)
            .map(|stack| stack.count)
            .sum::<i32>()
    };
    run(&mut state, 10);
    let worker = state.entities.row(slot).villager.as_ref().unwrap();
    assert!(
        worker.harvest_at > state.tick,
        "farmer must attempt harvest: {:?}, {:?}, {:?}",
        worker.data.profession,
        worker.activity,
        worker.job_site
    );
    assert_eq!(carrots(&state), 61);
    assert_eq!(at(&state, 1, Y + 1, 1), mature, "room for three, not four");
    state
        .entities
        .row_mut(slot)
        .villager
        .as_mut()
        .unwrap()
        .inventory[0] = None;
    let young = block(&state, "carrots", &[("age", "0")]);
    for expected in [4, 7] {
        put(&mut state, 1, Y + 1, 1, mature);
        for _ in 0..80 {
            run(&mut state, 1);
            if at(&state, 1, Y + 1, 1) == young {
                break;
            }
        }
        assert_eq!(
            at(&state, 1, Y + 1, 1),
            young,
            "expected {expected} carrots; position={:?}, worker={:?}",
            state.entities.pos(slot),
            state.entities.row(slot).villager
        );
        assert_eq!(carrots(&state), expected);
    }
}

fn reopen(config: &crate::CoreConfig) -> TickState {
    let mut state = crate::core::recover_dimension_state(config, Dimension::Overworld).unwrap();
    state
        .world
        .ensure_blocking(&[(COLUMN, 0)].into_iter().collect());
    state.tickets.insert("plot".into(), (COLUMN, 0));
    state.refresh_active_chunks(state.tick);
    state
        .gamerules
        .insert("random_tick_speed".into(), "0".into());
    state
}

fn checkpoint(state: &mut TickState, config: &crate::CoreConfig) {
    crate::redstone::containers::checkpoint(state);
    assert!(state.world.flush_dirty(&BTreeMap::new()).unwrap() > 0);
    let mut manifest = crate::native_checkpoint::tests::read_manifest(config).unwrap();
    manifest.world_spawn = Some([2, Y + 1, 1]);
    manifest.climate = Some(crate::weather::ClimateImage::capture(state));
    crate::native_checkpoint::tests::write_manifest(config, &manifest).unwrap();
}

#[test]
fn zero_growth_dispenser_payment_survives_wal_checkpoint_and_harvest_tombstone() {
    let dir = tempfile::tempdir().unwrap();
    let mut config = crate::CoreConfig::new(dir.path().to_path_buf(), 42);
    config.simulation_distance = 0;
    config.vanilla_data_dir =
        Some(std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../data/vanilla"));
    let mut state = reopen(&config);
    let dispenser = BlockPos { x: 0, ..CROP };
    let key = (dispenser.x, dispenser.y, dispenser.z);
    plot(&mut state, "beetroots", "2");
    let unripe = at(&state, 1, Y + 1, 1);
    plant(&mut state, 2, Y, 1, "stone", &[]);
    plant(
        &mut state,
        0,
        Y + 1,
        1,
        "dispenser",
        &[("facing", "east"), ("triggered", "false")],
    );
    crate::redstone::containers::register(&mut state, dispenser);
    let meal = crate::villager::harvest::item_id(&state, "bone_meal").unwrap();
    state.block_entities.get_mut(&key).unwrap().slots[0] = mc_data::ItemStack::new(meal, 2);
    checkpoint(&mut state, &config);
    drop(state);

    let mut state = reopen(&config);
    crate::redstone::containers::register(&mut state, dispenser);
    assert_eq!(state.block_entities[&key].slots[0].count, 2);
    // Scheduled dispense at tick 1, target (1,201,1): beetroot rolls 2 / 3 = 0.
    crate::redstone::schedule_cell(&mut state, dispenser, 0, 5);
    let (output, _, _) = run_tick(&mut state, &[]);
    assert_eq!(state.block_entities[&key].slots[0].count, 1);
    assert_eq!(at(&state, 1, Y + 1, 1), unripe);
    assert!(
        output
            .changes
            .blocks
            .iter()
            .all(|change| change.position != CROP)
    );
    let entries = crate::core::journal_entries_for_tick(&mut state, &output).unwrap();
    let mut writer = JournalWriter::open_test(dir.path(), 1).unwrap();
    writer.append(output.tick, output.tick, &entries).unwrap();
    writer.flush().unwrap();
    // Isolate the real crop-only record: a changed generator must not invent
    // a missing base even if no block write happens to cover this column.
    let credit = entries
        .into_iter()
        .filter(|e| matches!(e, JournalEntry::CropYield { .. }))
        .collect();
    let replay = replay_batches(Replay::default(), &[(output.tick, output.tick, credit)]);
    let adoption = crate::datapacks::worldgen::Adoption {
        changed: true,
        unproven_baseline_sources: Some(["file/changed".into()].into()),
        catalog: Arc::new(mc_chunk_loader::StructureCatalog::new(
            Default::default(),
            Default::default(),
        )),
    };
    let blank = tempfile::tempdir().unwrap();
    let empty = crate::native_checkpoint::tests::fixture_store(&crate::CoreConfig::new(
        blank.path().to_owned(),
        42,
    ))
    .unwrap();
    let error = adoption
        .validate_replay_baselines(
            &[(Dimension::Overworld, replay)].into(),
            &empty.checkpoint_reader().unwrap(),
            &state.registry,
        )
        .unwrap_err();
    assert!(
        error.to_string().contains("missing immutable baseline"),
        "{error}"
    );
    drop(state);

    let mut state = reopen(&config);
    crate::redstone::containers::register(&mut state, dispenser);
    assert_eq!(state.block_entities[&key].slots[0].count, 1);
    assert_eq!(at(&state, 1, Y + 1, 1), unripe);
    assert!(state.world.fertilized(CROP));
    checkpoint(&mut state, &config);
    assert!(
        state
            .world
            .evict_outside(&Default::default())
            .contains(&COLUMN)
    );
    // An edit waiting for admission must retire the old credit, even though
    // the setter saw no block. Drop this uncommitted branch before the restart.
    state
        .world
        .set_block(1, Y + 1, 1, state.registry.states.air);
    state
        .world
        .ensure_blocking(&[(COLUMN, 0)].into_iter().collect());
    state.world.fold_overlay();
    assert_eq!(at(&state, 1, Y + 1, 1), state.registry.states.air);
    assert!(!state.world.fertilized(CROP));
    drop(state);

    let mut state = reopen(&config);
    assert!(state.world.fertilized(CROP));
    let join = PlayerInput::Join {
        connection: ConnectionId(1),
        uuid: uuid::Uuid::from_u128(45),
        name: "reaper".into(),
        permission_level: 0,
    };
    let (output, _, _) = run_tick(&mut state, &[join]);
    let entries = crate::core::journal_entries_for_tick(&mut state, &output).unwrap();
    assert!(
        !entries
            .iter()
            .any(|e| matches!(e, JournalEntry::CropYield { .. })),
        "idle crops do not rewrite WAL"
    );
    writer.append(output.tick, output.tick, &entries).unwrap();
    plant(&mut state, 1, Y + 1, 1, "beetroots", &[("age", "3")]);
    crate::tick::mining_tests::ready_to_finish(&mut state, ConnectionId(1), CROP);
    let (output, _, _) = run_tick(
        &mut state,
        &[PlayerInput::Dig {
            connection: ConnectionId(1),
            position: CROP,
            action: DigAction::Finish,
            face: 0,
            sequence: 1,
        }],
    );
    assert_eq!(ground(&state)["beetroot"], 2);
    let entries = crate::core::journal_entries_for_tick(&mut state, &output).unwrap();
    writer.append(output.tick, output.tick, &entries).unwrap();
    writer.flush().unwrap();
    drop(writer);
    drop(state);
    let state = reopen(&config);
    assert_eq!(at(&state, 1, Y + 1, 1), state.registry.states.air);
    assert!(!state.world.fertilized(CROP));
    assert_eq!(
        ground(&state)["beetroot"],
        2,
        "one physical harvest after replay"
    );
}
