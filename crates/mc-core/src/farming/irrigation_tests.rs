use super::*;
use crate::boundary::ChunkPos;
use crate::fluids::{Fluid, hydro};

const BED: BlockPos = BlockPos { x: 1, y: Y, z: 0 };
const WELL: BlockPos = BlockPos { x: 2, ..BED };
const CROP: BlockPos = BlockPos { y: Y + 1, ..BED };

fn speed(state: &mut TickState, rate: &str) {
    state
        .gamerules
        .insert("random_tick_speed".into(), rate.into());
}

fn platform() -> (TickState, EntityId) {
    let (mut state, player) = setup();
    speed(&mut state, "0");
    let dirt = state.registry.states.dirt;
    put(&mut state, 5, Y, 2, dirt);
    (state, player)
}

fn well(state: &mut TickState, at: BlockPos, q: u16) {
    let stone = state.registry.states.stone;
    let air = state.registry.states.air;
    state.world.set_block(at.x, at.y - 1, at.z, stone);
    state.world.set_block(at.x, at.y, at.z, air);
    hydro::write(state, at, Fluid::Water, q, &mut Vec::new());
    state.world.fold_overlay();
}

fn sow() -> (TickState, EntityId) {
    let (mut state, player) = platform();
    give(&mut state, player, "wooden_hoe", 1);
    use_on(&mut state, BED.x, Y, BED.z, 1);
    assert_eq!(held(&state, player).damage, Some(1));
    give(&mut state, player, "wheat_seeds", 1);
    use_on(&mut state, BED.x, Y, BED.z, 1);
    assert!(held(&state, player).is_empty());
    assert_eq!(
        at(&state, 1, Y + 1, 0),
        block(&state, "wheat", &[("age", "0")])
    );
    (state, player)
}

fn vapour(state: &TickState) -> u64 {
    state.world.hydro.vapour.rows.values().sum()
}

fn balance(state: &TickState, from: BlockPos) -> (u16, u64, u64) {
    (
        hydro::free(state, from, Fluid::Water).unwrap(),
        state
            .world
            .hydro
            .soil
            .rows
            .values()
            .map(|&q| u64::from(q))
            .sum(),
        vapour(state),
    )
}

#[test]
fn survival_seed_to_harvest_and_broken_bed_returns_all_720q() {
    let (mut state, player) = sow();
    well(&mut state, WELL, 720);
    let start = balance(&state, WELL);
    assert_eq!(start, (720, 0, 0));
    speed(&mut state, "30000");
    run(&mut state, 1);
    let watered = balance(&state, WELL);
    assert_eq!(watered, (0, 576, 144));
    assert_eq!(state.world.hydro.soil.get(BED), Some(576));
    assert_eq!(
        at(&state, 1, Y, 0),
        block(&state, "farmland", &[("moisture", "7")])
    );
    let mature = block(&state, "wheat", &[("age", "7")]);
    speed(&mut state, FAST);
    for _ in 0..160 {
        run(&mut state, 1);
        if at(&state, 1, Y + 1, 0) == mature {
            break;
        }
    }
    assert_eq!(at(&state, 1, Y + 1, 0), mature);
    let grown = balance(&state, WELL);
    assert_eq!(grown, (0, 296, 424));
    assert_eq!(
        at(&state, 1, Y, 0),
        block(&state, "farmland", &[("moisture", "4")])
    );
    speed(&mut state, "0");
    dig(&mut state, 1, Y + 1, 0);
    assert!(dropped(&state).contains(&("wheat".to_owned(), 1)));
    assert_eq!(balance(&state, WELL), (0, 296, 424));
    give(&mut state, player, "wheat_seeds", 1);
    use_on(&mut state, BED.x, Y, BED.z, 1);
    assert!(held(&state, player).is_empty());
    assert_eq!(balance(&state, WELL), (0, 296, 424));
    dig(&mut state, BED.x, Y, BED.z);
    assert_eq!(at(&state, BED.x, Y, BED.z), state.registry.states.air);
    let broken = balance(&state, WELL);
    assert_eq!(broken, (0, 0, 720));
    assert_eq!(state.world.hydro.soil.get(BED), None);
    println!("wheat: q (source, soil, vapour) {start:?} -> {watered:?} -> {grown:?} -> {broken:?}");
}

#[test]
fn drought_stops_even_display_wet_wheat_and_insufficient_meal_preserves_inventory() {
    let (mut state, player) = sow();
    let young = at(&state, CROP.x, CROP.y, CROP.z);
    plant(&mut state, 1, Y, 0, "farmland", &[("moisture", "7")]);
    speed(&mut state, "30000");
    run(&mut state, 3);
    assert_eq!(
        at(&state, 1, Y, 0),
        block(&state, "farmland", &[("moisture", "0")])
    );
    well(&mut state, WELL, 49);
    run(&mut state, 4);
    assert_eq!(balance(&state, WELL), (0, 39, 10));
    give(&mut state, player, "bone_meal", 1);
    use_on(&mut state, CROP.x, CROP.y, CROP.z, 1);
    assert_eq!(held(&state, player).count, 1);
    assert_eq!(at(&state, 1, Y + 1, 0), young);
    assert_eq!(balance(&state, WELL), (0, 39, 10));
    well(&mut state, WELL, 2);
    run(&mut state, 8);
    assert_eq!(
        at(&state, 1, Y + 1, 0),
        block(&state, "wheat", &[("age", "1")])
    );
    assert_eq!(balance(&state, WELL), (0, 0, 51));
}

#[test]
fn cold_seam_wall_and_diagonal_corner_refuse_draw_until_connected() {
    let (mut state, _) = sow();
    let near = ChunkPos { x: 0, z: 0 };
    let far = ChunkPos { x: -1, z: 0 };
    let from = BlockPos { x: -1, ..BED };
    well(&mut state, from, 48_000);
    let resident = state.world.resident_count();
    speed(&mut state, "30000");
    let sample = |state: &mut TickState| {
        crate::farming::run(state, &mut Vec::new(), &mut Vec::new());
        state.world.fold_overlay();
    };
    state
        .world
        .set_active_chunks([far].into_iter().collect(), state.tick);
    sample(&mut state);
    assert_eq!(balance(&state, from), (48_000, 0, 0));
    state
        .world
        .set_active_chunks([near].into_iter().collect(), state.tick);
    sample(&mut state);
    assert_eq!(balance(&state, from), (48_000, 0, 0));
    assert_eq!(state.world.resident_count(), resident);
    state
        .world
        .set_active_chunks([near, far].into_iter().collect(), state.tick);
    let stone = state.registry.states.stone;
    let dirt = state.registry.states.dirt;
    put(&mut state, 0, Y, 0, stone);
    sample(&mut state);
    assert_eq!(balance(&state, from), (48_000, 0, 0));
    let corner = BlockPos { x: 0, z: 1, ..BED };
    well(&mut state, corner, 720);
    sample(&mut state);
    assert_eq!(balance(&state, corner), (720, 0, 0));
    put(&mut state, 0, Y, 0, dirt);
    sample(&mut state);
    assert_eq!(balance(&state, corner), (0, 576, 144));
    assert_eq!(hydro::free(&state, from, Fluid::Water), Some(48_000));
}

#[test]
fn one_bucket_cannot_saturate_eighty_beds_even_on_repeated_same_tick_draws() {
    let (mut state, _) = platform();
    let from = BlockPos { x: 0, ..BED };
    let dry = block(&state, "farmland", &[("moisture", "0")]);
    let young = block(&state, "wheat", &[("age", "0")]);
    for x in -4..=4 {
        for z in -4..=4 {
            if (x, z) != (0, 0) {
                state.world.set_block(x, Y, z, dry);
                state.world.set_block(x, Y + 1, z, young);
            }
        }
    }
    well(&mut state, from, 48_000);
    state.refresh_active_chunks(state.tick);
    speed(&mut state, "30000");
    let mut writes = Vec::new();
    let start = std::time::Instant::now();
    crate::farming::run(&mut state, &mut writes, &mut Vec::new());
    let elapsed = start.elapsed();
    assert_eq!(balance(&state, from), (0, 38_400, 9_600));
    let soil = &state.world.hydro.soil.rows;
    assert_eq!(soil.values().filter(|&&q| q == 576).count(), 66);
    assert_eq!(soil.values().filter(|&&q| q == 384).count(), 1);
    assert_eq!(soil.len(), 67);
    assert_eq!(at(&state, 0, Y, 0), state.registry.states.air);
    println!(
        "9x9 80 beds, 1 farming::run at speed 30000: {elapsed:?}, {} writes, 66 full, 1 partial, 13 dry; q={:?}",
        writes.len(),
        balance(&state, from)
    );
}

#[test]
fn stream_bank_greens_once_and_a_dry_sapling_waits_for_both_paid_stages() {
    let (mut state, player) = platform();
    let grass = state.registry.states.grass_block;
    let stone = state.registry.states.stone;
    put(&mut state, 4, Y, 4, grass);
    put(&mut state, 3, Y, 5, stone);
    put(&mut state, 5, Y, 5, stone);
    let bank = BlockPos { x: 4, y: Y, z: 6 };
    well(&mut state, bank, 30);
    // The first tick on this platform samples the bank and its dry neighbours.
    speed(&mut state, FAST);
    run(&mut state, 1);
    assert_eq!(at(&state, 4, Y, 5), grass);
    assert_eq!(at(&state, 4, Y, 3), state.registry.states.dirt);
    let green = balance(&state, bank);
    assert_eq!(green, (0, 0, 30));
    give(&mut state, player, "oak_sapling", 1);
    use_on(&mut state, BED.x, Y, BED.z, 1);
    assert!(held(&state, player).is_empty());
    run(&mut state, 20);
    assert_eq!(
        at(&state, 1, Y + 1, 0),
        block(&state, "oak_sapling", &[("stage", "0")])
    );
    well(&mut state, WELL, 599);
    run(&mut state, 40);
    assert_eq!(
        at(&state, 1, Y + 1, 0),
        block(&state, "oak_sapling", &[("stage", "1")])
    );
    let stage = balance(&state, WELL);
    assert_eq!(stage, (299, 0, 330));
    hydro::write(&mut state, WELL, Fluid::Water, 300, &mut Vec::new());
    run(&mut state, 40);
    let log = block(&state, "oak_log", &[("axis", "y")]);
    assert_eq!(at(&state, 1, Y + 1, 0), log);
    assert_eq!(at(&state, 1, Y + 4, 0), log);
    let grown = balance(&state, WELL);
    assert_eq!(grown, (0, 0, 630));
    println!("grass {green:?}, oak +599q {stage:?}, +1q {grown:?} (source, soil, vapour)");
}

#[test]
fn a_sealed_wet_field_waits_for_light_and_does_not_charge_again() {
    let (mut state, player) = sow();
    near(&mut state, player, 6, Y, 0);
    well(&mut state, WELL, 720);
    let stone = state.registry.states.stone;
    for x in BED.x - 2..=BED.x + 2 {
        for z in -2i32..=2 {
            state.world.set_block(x, Y + 3, z, stone);
            if (x - BED.x).abs() == 2 || z.abs() == 2 {
                state.world.set_block(x, Y + 1, z, stone);
                state.world.set_block(x, Y + 2, z, stone);
            }
        }
    }
    state.world.fold_overlay();
    assert!(state.raw_brightness(CROP.x, CROP.y, CROP.z) < 9);
    speed(&mut state, "30000");
    run(&mut state, 4);
    assert_eq!(
        at(&state, 1, Y + 1, 0),
        block(&state, "wheat", &[("age", "0")])
    );
    assert_eq!(balance(&state, WELL), (0, 576, 144));
    let air = state.registry.states.air;
    put(&mut state, BED.x, Y + 3, BED.z, air);
    assert!(state.raw_brightness(CROP.x, CROP.y, CROP.z) >= 9);
    run(&mut state, 4);
    let grown = at(&state, 1, Y + 1, 0);
    let (age, _) = crate::farming::age_of(&state.registry.blocks, grown).unwrap();
    assert!(age > 0);
    let used = 40 * u64::from(age);
    assert_eq!(balance(&state, WELL), (0, 576 - used, 144 + used));
}

#[test]
fn equivalent_or_refused_writes_keep_soil_water() {
    let (mut state, _) = sow();
    well(&mut state, WELL, 720);
    speed(&mut state, "30000");
    run(&mut state, 1);
    let wet = at(&state, BED.x, Y, BED.z);
    assert_eq!(balance(&state, WELL), (0, 576, 144));
    put(&mut state, BED.x, Y, BED.z, wet);
    assert_eq!(balance(&state, WELL), (0, 576, 144));
    state
        .world
        .reject_resident(ChunkPos { x: 0, z: 0 }, "unavailable bed".into());
    assert!(state.world.write_refused(BED.x, BED.z));
    state
        .world
        .set_block(BED.x, Y, BED.z, state.registry.states.air);
    assert_eq!(state.world.hydro.soil.get(BED), Some(576));
    assert_eq!(vapour(&state), 144);
}
