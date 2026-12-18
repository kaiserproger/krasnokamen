use super::*;
use crate::fluids::{Fluid, hydro};

const CELL: BlockPos = BlockPos {
    x: 2,
    y: Y + 1,
    z: 0,
};

fn fixture() -> (TickState, EntityId) {
    let (mut state, player) = setup();
    state.refresh_active_chunks(state.tick);
    (state, player)
}

fn set(state: &mut TickState, pos: BlockPos, id: u32) {
    put(state, pos.x, pos.y, pos.z, id);
}

fn get(state: &TickState, pos: BlockPos) -> u32 {
    at(state, pos.x, pos.y, pos.z)
}

fn fill(state: &mut TickState, pos: BlockPos, fluid: Fluid, q: u16) {
    hydro::write(state, pos, fluid, q, &mut Vec::new());
    state.world.fold_overlay();
}

fn walls(state: &mut TickState, pos: BlockPos) {
    let stone = state.registry.states.stone;
    for (dx, dz) in [(1, 0), (-1, 0), (0, 1), (0, -1)] {
        set(
            state,
            BlockPos {
                x: pos.x + dx,
                z: pos.z + dz,
                ..pos
            },
            stone,
        );
    }
}

fn vapour(state: &TickState) -> u64 {
    state.world.hydro.vapour.rows.values().sum()
}

#[test]
fn sponge_refuses_short_stock_then_absorbs_residue_once_and_drips_no_duplicate() {
    let (mut state, _) = fixture();
    let dry = block(&state, "sponge", &[]);
    let wet = block(&state, "wet_sponge", &[]);
    let edge = BlockPos { x: 3, ..CELL };
    let tail = BlockPos { x: 4, ..CELL };
    set(&mut state, CELL, dry);
    fill(&mut state, edge, Fluid::Water, 47_999);
    let mut writes = vec![(CELL, dry)];
    crate::sponge::after_blocks(&mut state, &mut writes, &mut Vec::new());
    assert_eq!(get(&state, CELL), dry);
    assert_eq!(hydro::free(&state, edge, Fluid::Water), Some(47_999));
    assert_eq!(vapour(&state), 0);
    fill(&mut state, tail, Fluid::Water, 4_732);
    crate::sponge::after_blocks(&mut state, &mut writes, &mut Vec::new());
    assert_eq!(get(&state, CELL), wet);
    assert_eq!(hydro::free(&state, edge, Fluid::Water), Some(0));
    assert_eq!(hydro::free(&state, tail, Fluid::Water), Some(0));
    assert_eq!(vapour(&state), 4_731);
    state.dimension = crate::dimensions::Dimension::Nether;
    crate::sponge::after_blocks(&mut state, &mut writes, &mut Vec::new());
    crate::sponge::after_blocks(&mut state, &mut writes, &mut Vec::new());
    assert_eq!(get(&state, CELL), dry);
    assert_eq!(vapour(&state), 52_731);
}

#[test]
fn sponge_cannot_drain_a_resident_cold_neighbor_across_the_chunk_seam() {
    use crate::boundary::ChunkPos;
    let (mut state, _) = fixture();
    let origin = BlockPos { x: 0, ..CELL };
    let water = BlockPos { x: -1, ..CELL };
    let dry = block(&state, "sponge", &[]);
    set(&mut state, origin, dry);
    fill(&mut state, water, Fluid::Water, 48_000);
    let home = ChunkPos { x: 0, z: 0 };
    let adjacent = ChunkPos { x: -1, z: 0 };
    state
        .world
        .set_active_chunks([home].into_iter().collect(), state.tick);
    let mut writes = vec![(origin, dry)];
    crate::sponge::after_blocks(&mut state, &mut writes, &mut Vec::new());
    assert_eq!(get(&state, origin), dry);
    assert_eq!(hydro::free(&state, water, Fluid::Water), Some(48_000));
    state
        .world
        .set_active_chunks([home, adjacent].into_iter().collect(), state.tick);
    crate::sponge::after_blocks(&mut state, &mut writes, &mut Vec::new());
    assert_eq!(get(&state, origin), block(&state, "wet_sponge", &[]));
    assert_eq!(hydro::free(&state, water, Fluid::Water), Some(0));
    assert_eq!(vapour(&state), 0);
}

#[test]
fn sponge_preserves_dry_slab_and_pays_one_bucket_per_plant_and_bubble() {
    let (mut state, _) = fixture();
    let dry = block(&state, "sponge", &[]);
    let slab = block(
        &state,
        "oak_slab",
        &[("type", "bottom"), ("waterlogged", "true")],
    );
    let bubble = block(&state, "bubble_column", &[("drag", "false")]);
    let kelp = block(&state, "kelp", &[("age", "0")]);
    set(&mut state, CELL, dry);
    put(&mut state, 3, CELL.y, 0, slab);
    put(&mut state, 4, CELL.y, 0, bubble);
    put(&mut state, 5, CELL.y, 0, kelp);
    crate::sponge::after_blocks(&mut state, &mut vec![(CELL, dry)], &mut Vec::new());
    assert_eq!(get(&state, CELL), block(&state, "wet_sponge", &[]));
    assert_eq!(
        at(&state, 3, CELL.y, 0),
        crate::fluids::waterlogged(&state, slab, false).unwrap()
    );
    assert_eq!(at(&state, 4, CELL.y, 0), state.registry.states.air);
    assert_eq!(at(&state, 5, CELL.y, 0), state.registry.states.air);
    assert_eq!(dropped(&state), [("kelp".into(), 1)]);
    assert_eq!(vapour(&state), 96_000);
}

#[test]
fn sponge_releases_the_unreachable_half_of_tall_seagrass_without_draining_it() {
    let (mut state, _) = fixture();
    let dry = block(&state, "sponge", &[]);
    let lower = block(&state, "tall_seagrass", &[("half", "lower")]);
    let upper = block(&state, "tall_seagrass", &[("half", "upper")]);
    set(&mut state, CELL, dry);
    for dy in 1..6 {
        fill(
            &mut state,
            BlockPos {
                y: CELL.y + dy,
                ..CELL
            },
            Fluid::Water,
            48_000,
        );
    }
    let bottom = BlockPos {
        y: CELL.y + 6,
        ..CELL
    };
    let top = BlockPos {
        y: CELL.y + 7,
        ..CELL
    };
    set(&mut state, bottom, lower);
    set(&mut state, top, upper);
    crate::sponge::after_blocks(&mut state, &mut vec![(CELL, dry)], &mut Vec::new());
    assert_eq!(get(&state, CELL), block(&state, "wet_sponge", &[]));
    assert_eq!(hydro::free(&state, bottom, Fluid::Water), Some(0));
    assert_eq!(hydro::free(&state, top, Fluid::Water), Some(48_000));
    assert_eq!(vapour(&state), 5 * 48_000);
}

#[test]
fn sponge_item_replaces_a_source_and_survives_a_second_placement() {
    let (mut state, player) = fixture();
    walls(&mut state, CELL);
    let wet = block(&state, "wet_sponge", &[]);
    fill(&mut state, CELL, Fluid::Water, 48_000);
    give(&mut state, player, "sponge", 1);
    use_on(&mut state, CELL.x, Y, 0, 1);
    assert_eq!(get(&state, CELL), wet);
    assert!(held(&state, player).is_empty());
    dig(&mut state, CELL.x, CELL.y, 0);
    assert_eq!(get(&state, CELL), state.registry.states.air);
    assert_eq!(dropped(&state), [("wet_sponge".into(), 1)]);
    assert_eq!(vapour(&state), 0);
    near(&mut state, player, CELL.x, Y, 0);
    run(&mut state, 15);
    assert!(dropped(&state).is_empty());
    let item = held(&state, player);
    assert_eq!(
        state.registry.items.name_of(item.item_id).unwrap().path(),
        "wet_sponge"
    );
    assert_eq!(item.count, 1);
    near(&mut state, player, 0, Y, 0);
    use_on(&mut state, CELL.x, Y, 0, 1);
    assert_eq!(get(&state, CELL), wet);
    assert!(held(&state, player).is_empty());
    assert_eq!(vapour(&state), 0);
}

#[test]
fn placement_refuses_a_sealed_fraction_then_moves_it_into_real_capacity() {
    let (mut state, player) = fixture();
    let outlet = BlockPos {
        y: CELL.y + 1,
        ..CELL
    };
    walls(&mut state, CELL);
    walls(&mut state, outlet);
    fill(&mut state, CELL, Fluid::Water, 4_567);
    fill(&mut state, outlet, Fluid::Water, 43_434);
    give(&mut state, player, "stone", 1);
    use_on(&mut state, CELL.x, Y, 0, 1);
    assert_eq!(held(&state, player).count, 1);
    assert_eq!(hydro::free(&state, CELL, Fluid::Water), Some(4_567));
    assert_eq!(hydro::free(&state, outlet, Fluid::Water), Some(43_434));
    fill(&mut state, outlet, Fluid::Water, 32_000);
    use_on(&mut state, CELL.x, Y, 0, 1);
    assert!(held(&state, player).is_empty());
    assert_eq!(get(&state, CELL), state.registry.states.stone);
    assert_eq!(hydro::free(&state, CELL, Fluid::Water), None);
    assert_eq!(hydro::free(&state, outlet, Fluid::Water), Some(36_567));
    assert_eq!(vapour(&state), 0);
}

#[test]
fn same_id_stale_capacity_refuses_before_debit_and_log_keeps_both_preimages() {
    let (mut state, player) = fixture();
    state.block_log = crate::block_log::BlockLog::new(crate::config::BlockLogSettings::default());
    let outlet = BlockPos {
        y: CELL.y + 1,
        ..CELL
    };
    walls(&mut state, CELL);
    walls(&mut state, outlet);
    give(&mut state, player, "stone", 1);
    fill(&mut state, CELL, Fluid::Water, 4_567);
    fill(&mut state, outlet, Fluid::Water, 43_433);
    let input = PlayerInput::UseItemOn {
        connection: ConnectionId(1),
        hand: Hand::Main,
        position: BlockPos { y: Y, ..CELL },
        face: 1,
        cursor: [0.5, 1.0, 0.5],
        sequence: 1,
    };
    let plan = crate::tick::plan_client_build(&state, player, &input).expect("exact fit");
    let original = get(&state, outlet);
    fill(&mut state, outlet, Fluid::Water, 43_434);
    assert_eq!(get(&state, outlet), original);
    assert!(state.footprint_valid(&plan.footprint));
    assert_eq!(state.merge(&mut vec![plan]), 0);
    assert_eq!(held(&state, player).count, 1);
    assert_eq!(hydro::free(&state, CELL, Fluid::Water), Some(4_567));
    assert_eq!(hydro::free(&state, outlet, Fluid::Water), Some(43_434));
    assert!(
        !state
            .block_log
            .player_touched([outlet.x, outlet.y, outlet.z])
    );

    fill(&mut state, outlet, Fluid::Water, 32_000);
    let before = get(&state, outlet);
    let (output, _, _) = run_tick(&mut state, &[input]);
    let entries = crate::core::journal_entries_for_tick(&mut state, &output).unwrap();
    let records = entries
        .iter()
        .find_map(|entry| match entry {
            crate::journal::JournalEntry::BlockLog { value } => Some(&value.records),
            _ => None,
        })
        .expect("journaled changes");
    assert_eq!(records.len(), 2);
    for (cell, previous) in [(CELL, state.registry.states.air), (outlet, before)] {
        assert!(records.iter().any(|r| {
            r.pos == [cell.x, cell.y, cell.z]
                && r.tick == Some(output.tick)
                && matches!(r.change, crate::block_log::Change::Block { before, after, .. }
                    if before == previous && after == get(&state, cell))
        }));
    }
    assert_eq!(get(&state, CELL), state.registry.states.stone);
    assert!(held(&state, player).is_empty());
    assert_eq!(hydro::free(&state, outlet, Fluid::Water), Some(36_567));
}

#[test]
fn survey_bounds_skip_nearer_outside_water_and_preserve_unavailable_capacity() {
    use crate::tick::displacement::{apply_displacement, displacement_with};
    let (mut state, _) = fixture();
    let north = BlockPos { z: -1, ..CELL };
    let south = BlockPos { z: 1, ..CELL };
    fill(&mut state, CELL, Fluid::Water, 8_001);
    fill(&mut state, north, Fluid::Water, 1);
    fill(&mut state, south, Fluid::Water, 40_000);
    let stone = state.registry.states.stone;
    let cells = [(CELL, stone)];
    assert!(displacement_with(&state, None, &cells, |pos| pos == south).is_none());
    assert_eq!(hydro::free(&state, CELL, Fluid::Water), Some(8_001));
    fill(&mut state, south, Fluid::Water, 39_999);
    let plan = displacement_with(&state, None, &cells, |pos| pos == south).unwrap();
    let mut writes = Vec::new();
    apply_displacement(&mut state, plan, &mut writes);
    set(&mut state, CELL, stone);
    assert_eq!(writes, [(south, state.registry.states.water)]);
    assert_eq!(hydro::free(&state, north, Fluid::Water), Some(1));
    assert_eq!(hydro::free(&state, south, Fluid::Water), Some(48_000));
}

#[test]
fn two_player_placements_in_one_tick_preserve_the_shared_fraction_after_commit() {
    let (mut state, player) = fixture();
    let left = BlockPos { x: 1, ..CELL };
    let right = BlockPos { x: 3, ..CELL };
    let stone = state.registry.states.stone;
    for pos in [left, right] {
        walls(&mut state, pos);
        set(
            &mut state,
            BlockPos {
                y: pos.y + 1,
                ..pos
            },
            stone,
        );
    }
    fill(&mut state, left, Fluid::Water, 12_001);
    fill(&mut state, right, Fluid::Water, 13_444);
    fill(&mut state, CELL, Fluid::Water, 6_500);
    give(&mut state, player, "stone", 2);
    let inputs = [left, right].map(|at| PlayerInput::UseItemOn {
        connection: ConnectionId(1),
        hand: Hand::Main,
        position: BlockPos { y: Y, ..at },
        face: 1,
        cursor: [0.5, 1.0, 0.5],
        sequence: at.x,
    });
    let _ = run_tick(&mut state, &inputs);
    assert_eq!(get(&state, left), stone);
    assert_eq!(get(&state, right), stone);
    assert!(held(&state, player).is_empty());
    assert_eq!(hydro::free(&state, CELL, Fluid::Water), Some(31_945));
}

#[test]
fn two_displacements_in_one_block_phase_survive_neighbor_replay_with_exact_q() {
    use crate::tick::displacement::{apply_displacement, displacement_with};
    let (mut state, _) = fixture();
    let stone = state.registry.states.stone;
    let mut writes = Vec::new();
    for (x, q) in [(1, 12_001), (3, 13_444)] {
        let source = BlockPos { x, ..CELL };
        fill(&mut state, source, Fluid::Water, q);
        let cells = [(source, stone)];
        let plan = displacement_with(&state, None, &cells, |pos| pos == CELL).unwrap();
        apply_displacement(&mut state, plan, &mut writes);
        set(&mut state, source, stone);
        writes.extend(cells);
    }
    assert_eq!(hydro::free(&state, CELL, Fluid::Water), Some(25_445));
    crate::tick::blocks::settle_neighbors(&mut state, &mut writes, &mut Vec::new());
    assert_eq!(hydro::free(&state, CELL, Fluid::Water), Some(25_445));
    assert_eq!(writes.iter().filter(|(pos, _)| *pos == CELL).count(), 1);
}

#[test]
fn two_structural_cells_share_one_receiver_without_double_booking_or_self_fill() {
    use crate::tick::displacement::{apply_displacement, displacement};
    let (mut state, _) = fixture();
    let left = BlockPos {
        x: CELL.x - 1,
        ..CELL
    };
    let right = BlockPos {
        x: CELL.x + 1,
        ..CELL
    };
    let stone = state.registry.states.stone;
    for pos in [left, right] {
        walls(&mut state, pos);
        set(
            &mut state,
            BlockPos {
                y: pos.y + 1,
                ..pos
            },
            stone,
        );
    }
    fill(&mut state, left, Fluid::Water, 24_001);
    fill(&mut state, right, Fluid::Water, 23_998);
    fill(&mut state, CELL, Fluid::Water, 2);
    let cells = [(left, stone), (right, stone)];
    assert!(displacement(&state, None, &cells).is_none());
    assert_eq!(hydro::free(&state, CELL, Fluid::Water), Some(2));
    assert_eq!(hydro::free(&state, left, Fluid::Water), Some(24_001));
    assert_eq!(hydro::free(&state, right, Fluid::Water), Some(23_998));
    fill(&mut state, CELL, Fluid::Water, 1);
    let sealed = [(left, stone), (right, stone), (CELL, stone)];
    assert!(displacement(&state, None, &sealed).is_none());
    let plan = displacement(&state, None, &cells).expect("one q of space restored");
    let mut writes = Vec::new();
    apply_displacement(&mut state, plan, &mut writes);
    for (pos, id) in cells {
        set(&mut state, pos, id);
    }
    assert_eq!(writes, [(CELL, state.registry.states.water)]);
    assert_eq!(hydro::free(&state, CELL, Fluid::Water), Some(48_000));
    assert_eq!(hydro::free(&state, left, Fluid::Water), None);
    assert_eq!(hydro::free(&state, right, Fluid::Water), None);
}

#[test]
fn partial_water_does_not_turn_a_slab_wet_and_displaces_without_rounding() {
    let (mut state, player) = fixture();
    walls(&mut state, CELL);
    let outlet = BlockPos {
        y: CELL.y + 1,
        ..CELL
    };
    walls(&mut state, outlet);
    fill(&mut state, CELL, Fluid::Water, 47_999);
    give(&mut state, player, "oak_slab", 1);
    use_on(&mut state, CELL.x, Y, 0, 1);
    assert!(held(&state, player).is_empty());
    assert_eq!(
        get(&state, CELL),
        block(
            &state,
            "oak_slab",
            &[("type", "bottom"), ("waterlogged", "false")]
        )
    );
    assert_eq!(hydro::free(&state, CELL, Fluid::Water), None);
    assert_eq!(hydro::free(&state, outlet, Fluid::Water), Some(47_999));
}

#[test]
fn waterlogged_slab_break_and_doubling_release_exactly_one_bucket() {
    let (mut state, player) = fixture();
    walls(&mut state, CELL);
    let outlet = BlockPos {
        y: CELL.y + 1,
        ..CELL
    };
    walls(&mut state, outlet);
    let wet = block(
        &state,
        "oak_slab",
        &[("type", "bottom"), ("waterlogged", "true")],
    );
    let double = block(
        &state,
        "oak_slab",
        &[("type", "double"), ("waterlogged", "false")],
    );
    fill(&mut state, CELL, Fluid::Water, 48_000);
    give(&mut state, player, "oak_slab", 3);
    use_on(&mut state, CELL.x, Y, 0, 1);
    assert_eq!(get(&state, CELL), wet);
    assert_eq!(hydro::free(&state, CELL, Fluid::Water), None);
    dig(&mut state, CELL.x, CELL.y, 0);
    assert_eq!(hydro::free(&state, CELL, Fluid::Water), Some(48_000));
    assert_eq!(dropped(&state), [("oak_slab".into(), 1)]);
    use_on(&mut state, CELL.x, Y, 0, 1);
    assert_eq!(get(&state, CELL), wet);
    use_on(&mut state, CELL.x, CELL.y, 0, 1);
    assert_eq!(get(&state, CELL), double);
    assert!(held(&state, player).is_empty());
    assert_eq!(hydro::free(&state, outlet, Fluid::Water), Some(48_000));
    assert_eq!(vapour(&state), 0);
}

#[test]
fn each_half_of_waterloggable_dripleaf_requires_its_own_source() {
    for wet_y in [CELL.y, CELL.y + 1] {
        let (mut state, player) = fixture();
        let upper = BlockPos {
            y: CELL.y + 1,
            ..CELL
        };
        let clay = block(&state, "clay", &[]);
        put(&mut state, CELL.x, Y, 0, clay);
        walls(&mut state, CELL);
        walls(&mut state, upper);
        fill(
            &mut state,
            BlockPos { y: wet_y, ..CELL },
            Fluid::Water,
            48_000,
        );
        give(&mut state, player, "small_dripleaf", 1);
        use_on(&mut state, CELL.x, Y, 0, 1);
        assert!(held(&state, player).is_empty());
        for (pos, part) in [(CELL, "lower"), (upper, "upper")] {
            let state_id = get(&state, pos);
            let block = state.registry.blocks.by_id(BlockStateId(state_id)).unwrap();
            assert_eq!(block.block.id.path(), "small_dripleaf");
            assert!(
                block
                    .properties
                    .iter()
                    .any(|(key, value)| key == "half" && value == part)
            );
            assert_eq!(block.has_fluid(), pos.y == wet_y);
        }
        dig(&mut state, CELL.x, CELL.y, 0);
        for pos in [CELL, upper] {
            let q = if pos.y == wet_y { 48_000 } else { 0 };
            assert_eq!(hydro::free(&state, pos, Fluid::Water), Some(q));
        }
    }
}

#[test]
fn bubble_column_pays_for_a_wet_slab_then_break_returns_its_source() {
    let (mut state, player) = fixture();
    walls(&mut state, CELL);
    let bubble = block(&state, "bubble_column", &[("drag", "false")]);
    let slab = block(
        &state,
        "oak_slab",
        &[("type", "bottom"), ("waterlogged", "true")],
    );
    set(&mut state, CELL, bubble);
    give(&mut state, player, "oak_slab", 1);
    use_on(&mut state, CELL.x, Y, 0, 1);
    assert_eq!(get(&state, CELL), slab);
    assert!(held(&state, player).is_empty());
    dig(&mut state, CELL.x, CELL.y, 0);
    assert_eq!(hydro::free(&state, CELL, Fluid::Water), Some(48_000));
    assert_eq!(
        hydro::free(
            &state,
            BlockPos {
                y: CELL.y + 1,
                ..CELL
            },
            Fluid::Water
        ),
        Some(0)
    );
}

#[test]
fn kelp_placement_requires_full_water_and_support_pop_releases_each_segment() {
    let (mut state, player) = fixture();
    walls(&mut state, CELL);
    give(&mut state, player, "kelp", 1);
    use_on(&mut state, CELL.x, Y, 0, 1);
    assert_eq!(held(&state, player).count, 1);
    fill(&mut state, CELL, Fluid::Water, 47_999);
    use_on(&mut state, CELL.x, Y, 0, 1);
    assert_eq!(held(&state, player).count, 1);
    assert_eq!(hydro::free(&state, CELL, Fluid::Water), Some(47_999));
    fill(&mut state, CELL, Fluid::Water, 48_000);
    use_on(&mut state, CELL.x, Y, 0, 1);
    assert!(held(&state, player).is_empty());
    assert_eq!(hydro::free(&state, CELL, Fluid::Water), None);
    let head = BlockPos {
        y: CELL.y + 1,
        ..CELL
    };
    walls(&mut state, head);
    fill(&mut state, head, Fluid::Water, 48_000);
    give(&mut state, player, "bone_meal", 1);
    use_on(&mut state, CELL.x, CELL.y, 0, 1);
    assert!(held(&state, player).is_empty());
    assert_eq!(get(&state, CELL), block(&state, "kelp_plant", &[]));
    let floor = BlockPos { y: Y, ..CELL };
    let air = state.registry.states.air;
    set(&mut state, floor, air);
    crate::tick::pop_unsupported(&mut state, &mut vec![(floor, air)], &mut Vec::new());
    assert_eq!(hydro::free(&state, CELL, Fluid::Water), Some(48_000));
    assert_eq!(hydro::free(&state, head, Fluid::Water), Some(48_000));
    assert_eq!(dropped(&state), [("kelp".into(), 1), ("kelp".into(), 1)]);
}

const HEAD: BlockPos = BlockPos { y: Y + 2, ..CELL };

fn kelp_meal(state: &TickState, player: EntityId) -> crate::intent::Intent {
    crate::farming::plan_use_intent(
        state,
        player,
        Hand::Main,
        CELL,
        mc_placement::Face::Up,
        &held(state, player),
    )
    .expect("one water block over a supported head")
}

#[test]
fn kelp_stale_meal_retains_current_fraction_or_refuses_if_the_cell_dried() {
    let (mut state, player) = fixture();
    let tip = block(&state, "kelp", &[("age", "0")]);
    set(&mut state, CELL, tip);
    give(&mut state, player, "bone_meal", 1);
    fill(&mut state, HEAD, Fluid::Water, 6_001);
    let stale = kelp_meal(&state, player);
    fill(&mut state, HEAD, Fluid::Water, 5_999);
    assert_eq!(state.merge(&mut vec![stale]), 0);
    assert_eq!(held(&state, player).count, 1);
    assert_eq!(get(&state, CELL), tip);
    assert_eq!(hydro::free(&state, HEAD, Fluid::Water), Some(5_999));

    fill(&mut state, HEAD, Fluid::Water, 6_001);
    let live = kelp_meal(&state, player);
    fill(&mut state, HEAD, Fluid::Water, 11_999);
    assert!(state.footprint_valid(&live.footprint));
    assert_eq!(state.merge(&mut vec![live]), 1);
    assert!(held(&state, player).is_empty());
    // Merge reserves the edits; the block phase publishes the new head.
    run_tick(&mut state, &[]);
    assert_eq!(get(&state, HEAD), block(&state, "kelp", &[("age", "1")]));
    assert_eq!(hydro::free(&state, HEAD, Fluid::Water), None);
    assert_eq!(state.world.hydro.cells.get(HEAD).unwrap().q, 11_999);
}

fn grow_kelp(q: u16) -> (TickState, EntityId) {
    let (mut state, player) = fixture();
    state
        .gamerules
        .insert("random_tick_speed".into(), "0".into());
    let tip = block(&state, "kelp", &[("age", "0")]);
    set(&mut state, CELL, tip);
    fill(&mut state, HEAD, Fluid::Water, q);
    give(&mut state, player, "bone_meal", 2);
    use_on(&mut state, CELL.x, CELL.y, CELL.z, 1);
    assert_eq!(get(&state, HEAD), block(&state, "kelp", &[("age", "1")]));
    assert_eq!(held(&state, player).count, 1);
    assert_eq!(hydro::free(&state, HEAD, Fluid::Water), None);
    assert_eq!(state.world.hydro.cells.get(HEAD).unwrap().q, q);
    (state, player)
}

#[test]
fn kelp_short_body_and_tip_keep_separate_stock_through_direct_break_and_repeat() {
    let (mut state, player) = grow_kelp(6_001);
    let top = BlockPos { y: Y + 3, ..CELL };
    fill(&mut state, top, Fluid::Water, 47_999);
    use_on(&mut state, CELL.x, CELL.y, CELL.z, 1);
    assert!(held(&state, player).is_empty());
    assert_eq!(get(&state, HEAD), block(&state, "kelp_plant", &[]));
    assert_eq!(get(&state, top), block(&state, "kelp", &[("age", "2")]));
    assert_eq!(hydro::free(&state, HEAD, Fluid::Water), None);
    assert_eq!(hydro::free(&state, top, Fluid::Water), None);
    dig(&mut state, HEAD.x, HEAD.y, HEAD.z);
    assert_eq!(hydro::free(&state, HEAD, Fluid::Water), Some(6_001));
    assert_eq!(hydro::free(&state, top, Fluid::Water), Some(47_999));
    assert_eq!(get(&state, HEAD), state.registry.states.water_levels[7]);
    assert_eq!(get(&state, top), state.registry.states.water_levels[1]);
    let mut again = vec![(HEAD, get(&state, HEAD))];
    crate::tick::pop_unsupported(&mut state, &mut again, &mut Vec::new());
    assert_eq!(dropped(&state), [("kelp".into(), 1), ("kelp".into(), 1)]);
    assert_eq!(vapour(&state), 0);
}

#[test]
fn kelp_short_stock_is_closed_to_pools_buckets_contact_and_irrigation() {
    let (mut state, _) = grow_kelp(47_999);
    let side = BlockPos { x: 1, ..HEAD };
    let bank = BlockPos { x: 3, ..HEAD };
    let dirt = state.registry.states.dirt;
    set(&mut state, BlockPos { x: 5, y: Y, z: 2 }, dirt);
    fill(&mut state, side, Fluid::Water, 6_000);
    assert!(crate::fluids::BucketChange::draw(&state, side, hydro::BUCKET).is_none());
    assert!(crate::fluids::BucketChange::draw(&state, HEAD, hydro::BOTTLE).is_none());
    assert!(crate::fluids::bucket_previous(&state, HEAD, Fluid::Water).is_none());
    assert!(crate::fluids::bucket_previous(&state, HEAD, Fluid::Lava).is_none());
    let lava = state.registry.states.lava_levels[0];
    set(&mut state, side, lava);
    let mut writes = Vec::new();
    assert!(!crate::fluids::harden_lava(
        &mut state,
        side,
        lava,
        &mut writes
    ));
    assert_eq!(get(&state, side), lava);
    let bed = block(&state, "farmland", &[("moisture", "0")]);
    set(&mut state, bank, bed);
    state
        .gamerules
        .insert("random_tick_speed".into(), "30000".into());
    for _ in 0..2 {
        state.tick += 1;
        crate::farming::run(&mut state, &mut writes, &mut Vec::new());
    }
    assert_eq!(get(&state, bank), dirt, "the bare field stayed dry");
    assert_eq!(state.world.hydro.soil.get(bank), None);
    assert_eq!(get(&state, HEAD), block(&state, "kelp", &[("age", "1")]));
    assert_eq!(state.world.hydro.cells.get(HEAD).unwrap().q, 47_999);
    assert_eq!(vapour(&state), 0);
}

#[test]
fn kelp_sponge_pays_once_and_only_evaporates_the_short_segment() {
    let (mut state, _) = grow_kelp(6_001);
    let dry = block(&state, "sponge", &[]);
    let at = BlockPos { x: 3, ..HEAD };
    set(&mut state, at, dry);
    let mut writes = vec![(at, dry)];
    for _ in 0..2 {
        crate::sponge::after_blocks(&mut state, &mut writes, &mut Vec::new());
        assert_eq!(get(&state, at), block(&state, "wet_sponge", &[]));
        assert_eq!(hydro::free(&state, HEAD, Fluid::Water), Some(0));
        assert_eq!(hydro::free(&state, CELL, Fluid::Water), Some(0));
        assert_eq!(vapour(&state), 6_001);
        assert_eq!(dropped(&state), [("kelp".into(), 1), ("kelp".into(), 1)]);
    }
}

#[test]
fn kelp_meal_refuses_film_occupants_gaps_cold_or_protected_water_without_spending() {
    let (mut state, player) = fixture();
    state
        .gamerules
        .insert("random_tick_speed".into(), "0".into());
    let tip = block(&state, "kelp", &[("age", "0")]);
    set(&mut state, CELL, tip);
    give(&mut state, player, "bone_meal", 1);
    fill(&mut state, HEAD, Fluid::Water, 5_999);
    use_on(&mut state, CELL.x, CELL.y, CELL.z, 1);
    assert_eq!(held(&state, player).count, 1);
    assert_eq!(hydro::free(&state, HEAD, Fluid::Water), Some(5_999));
    for occupied in [
        block(&state, "seagrass", &[]),
        block(
            &state,
            "oak_slab",
            &[("type", "bottom"), ("waterlogged", "true")],
        ),
        state.registry.states.lava_levels[1],
    ] {
        set(&mut state, HEAD, occupied);
        use_on(&mut state, CELL.x, CELL.y, CELL.z, 1);
        assert_eq!(held(&state, player).count, 1);
        assert_eq!(get(&state, CELL), tip);
        assert_eq!(get(&state, HEAD), occupied);
    }
    let body = block(&state, "kelp_plant", &[]);
    let stone = state.registry.states.stone;
    set(&mut state, CELL, body);
    set(&mut state, HEAD, stone);
    set(&mut state, BlockPos { y: Y + 3, ..CELL }, tip);
    fill(
        &mut state,
        BlockPos { y: Y + 4, ..CELL },
        Fluid::Water,
        6_000,
    );
    use_on(&mut state, CELL.x, CELL.y, CELL.z, 1);
    assert_eq!(held(&state, player).count, 1, "no disconnected head");
    set(&mut state, CELL, tip);
    fill(&mut state, HEAD, Fluid::Water, 6_000);
    let plan = kelp_meal(&state, player);
    state
        .world
        .set_active_chunks(Default::default(), state.tick);
    assert!(crate::farming::meal_plan(&state, CELL, 0).is_none());
    assert_eq!(state.merge(&mut vec![plan]), 0);
    assert_eq!(held(&state, player).count, 1);
    assert_eq!(hydro::free(&state, HEAD, Fluid::Water), Some(6_000));
    state.world.set_active_chunks(
        [crate::boundary::ChunkPos { x: 0, z: 0 }]
            .into_iter()
            .collect(),
        state.tick,
    );
    assert!(crate::farming::meal_plan(&state, CELL, 0).is_some());
    state.plugins.set_domain(
        "towns",
        "player-zones",
        serde_json::json!({"claim": {
            "dimension": "minecraft:overworld",
            "minimum": [HEAD.x, HEAD.y, HEAD.z],
            "maximum": [HEAD.x, HEAD.y, HEAD.z],
            "allowed_actors": [uuid::Uuid::nil().to_string()],
            "public_use": true
        }}),
    );
    crate::plugin_player::restore(&mut state).unwrap();
    assert!(crate::farming::meal_plan(&state, CELL, 0).is_none());
    use_on(&mut state, CELL.x, CELL.y, CELL.z, 1);
    assert_eq!(held(&state, player).count, 1);
    assert_eq!(get(&state, CELL), tip);
    assert_eq!(hydro::free(&state, HEAD, Fluid::Water), Some(6_000));
}

#[test]
fn kelp_whole_layer_without_its_resident_owner_never_funds_a_transfer() {
    let (mut state, player) = fixture();
    let tip = block(&state, "kelp", &[("age", "0")]);
    set(&mut state, CELL, tip);
    give(&mut state, player, "bone_meal", 1);
    for wrong in [
        state.registry.states.air,
        state.registry.states.stone,
        state.registry.states.water_levels[7],
        block(&state, "seagrass", &[]),
    ] {
        set(&mut state, HEAD, wrong);
        state.world.hydro.cells.put(
            HEAD,
            Some(hydro::Remainder {
                kind: Fluid::Water,
                q: 6_000,
            }),
        );
        assert!(crate::farming::meal_plan(&state, CELL, 0).is_none());
        assert!(!hydro::active(&state, HEAD));
        assert_eq!(hydro::free(&state, HEAD, Fluid::Water), None);
        assert_eq!(hydro::carried_water(&state, HEAD, wrong), None);
        assert!(crate::fluids::bucket_previous(&state, HEAD, Fluid::Water).is_none());
        if wrong == state.registry.states.air {
            crate::fluids::schedule_around(&mut state, HEAD);
            assert!(
                !state
                    .fluid_ticks
                    .image()
                    .due
                    .iter()
                    .any(|entry| entry.pos == [HEAD.x, HEAD.y, HEAD.z]),
                "an unowned layer is not a film"
            );
        }
    }
    let air = state.registry.states.air;
    set(&mut state, HEAD, air);
    fill(&mut state, HEAD, Fluid::Water, 6_000);
    let plan = kelp_meal(&state, player);
    state.world.hydro.cells.put(
        HEAD,
        Some(hydro::Remainder {
            kind: Fluid::Water,
            q: 6_000,
        }),
    );
    assert!(state.footprint_valid(&plan.footprint));
    assert_eq!(state.merge(&mut vec![plan]), 0);
    assert_eq!(held(&state, player).count, 1);
    assert_eq!(get(&state, CELL), tip);
}

#[test]
fn seagrass_takes_a_second_full_cell_and_break_releases_both_halves() {
    let (mut state, player) = fixture();
    walls(&mut state, CELL);
    let above = BlockPos {
        y: CELL.y + 1,
        ..CELL
    };
    walls(&mut state, above);
    let grass = block(&state, "seagrass", &[]);
    set(&mut state, CELL, grass);
    fill(&mut state, above, Fluid::Water, 47_999);
    give(&mut state, player, "bone_meal", 1);
    use_on(&mut state, CELL.x, CELL.y, 0, 1);
    assert_eq!(held(&state, player).count, 1);
    assert_eq!(get(&state, CELL), grass);
    assert_eq!(hydro::free(&state, above, Fluid::Water), Some(47_999));
    fill(&mut state, above, Fluid::Water, 48_000);
    use_on(&mut state, CELL.x, CELL.y, 0, 1);
    assert!(held(&state, player).is_empty());
    assert_eq!(
        get(&state, CELL),
        block(&state, "tall_seagrass", &[("half", "lower")])
    );
    assert_eq!(
        get(&state, above),
        block(&state, "tall_seagrass", &[("half", "upper")])
    );
    dig(&mut state, above.x, above.y, above.z);
    assert_eq!(hydro::free(&state, CELL, Fluid::Water), Some(48_000));
    assert_eq!(hydro::free(&state, above, Fluid::Water), Some(48_000));
}

fn dripstone(state: &mut TickState) -> BlockPos {
    state
        .gamerules
        .insert("random_tick_speed".into(), FAST.into());
    let tip = block(
        state,
        "pointed_dripstone",
        &[
            ("thickness", "tip"),
            ("vertical_direction", "down"),
            ("waterlogged", "false"),
        ],
    );
    let empty = block(state, "cauldron", &[]);
    let stone = state.registry.states.stone;
    let donor = BlockPos { y: Y + 5, ..CELL };
    walls(state, donor);
    put(state, CELL.x, Y + 4, 0, stone);
    put(state, CELL.x, Y + 3, 0, tip);
    set(state, CELL, empty);
    donor
}

fn draws(state: &mut TickState, count: usize) {
    for _ in 0..count {
        state.tick += 1;
        crate::farming::run(state, &mut Vec::new(), &mut Vec::new());
    }
}

#[test]
fn dripstone_cannot_take_a_fraction_of_a_waterlogged_block() {
    let (mut state, _) = fixture();
    let donor = dripstone(&mut state);
    let empty = get(&state, CELL);
    let wet = block(
        &state,
        "oak_slab",
        &[("type", "bottom"), ("waterlogged", "true")],
    );
    set(&mut state, donor, wet);
    draws(&mut state, 64);
    assert_eq!(get(&state, CELL), empty);
    assert_eq!(get(&state, donor), wet);
    fill(&mut state, donor, Fluid::Water, 16_000);
    draws(&mut state, 64);
    assert_eq!(
        get(&state, CELL),
        block(&state, "water_cauldron", &[("level", "1")])
    );
    assert_eq!(hydro::free(&state, donor, Fluid::Water), Some(0));
}

#[test]
fn dripstone_transfers_three_bottles_and_refuses_short_or_full_endpoints() {
    let (mut state, _) = fixture();
    let donor = dripstone(&mut state);
    let empty = get(&state, CELL);
    fill(&mut state, donor, Fluid::Water, 15_999);
    draws(&mut state, 64);
    assert_eq!(get(&state, CELL), empty);
    assert_eq!(hydro::free(&state, donor, Fluid::Water), Some(15_999));
    fill(&mut state, donor, Fluid::Water, 48_000);
    for (level, left) in [("1", 32_000), ("2", 16_000), ("3", 0)] {
        let next = block(&state, "water_cauldron", &[("level", level)]);
        for _ in 0..128 {
            draws(&mut state, 1);
            if get(&state, CELL) == next {
                break;
            }
        }
        assert_eq!(get(&state, CELL), next);
        assert_eq!(hydro::free(&state, donor, Fluid::Water), Some(left));
    }
    fill(&mut state, donor, Fluid::Water, 48_000);
    draws(&mut state, 64);
    assert_eq!(
        get(&state, CELL),
        block(&state, "water_cauldron", &[("level", "3")])
    );
    assert_eq!(hydro::free(&state, donor, Fluid::Water), Some(48_000));
}

#[test]
fn lava_dripstone_cannot_split_a_bucket_or_mix_with_water() {
    let (mut state, _) = fixture();
    let donor = dripstone(&mut state);
    let empty = get(&state, CELL);
    fill(&mut state, donor, Fluid::Lava, 47_999);
    draws(&mut state, 64);
    assert_eq!(get(&state, CELL), empty);
    assert_eq!(hydro::free(&state, donor, Fluid::Lava), Some(47_999));
    fill(&mut state, donor, Fluid::Lava, 48_000);
    let water = block(&state, "water_cauldron", &[("level", "1")]);
    set(&mut state, CELL, water);
    draws(&mut state, 64);
    assert_eq!(get(&state, CELL), water);
    assert_eq!(hydro::free(&state, donor, Fluid::Lava), Some(48_000));
    set(&mut state, CELL, empty);
    draws(&mut state, 128);
    assert_eq!(get(&state, CELL), block(&state, "lava_cauldron", &[]));
    assert_eq!(hydro::free(&state, donor, Fluid::Lava), Some(0));
}

#[test]
fn frosted_ice_melts_once_into_water_or_delayed_vapour() {
    for hot in [false, true] {
        let (mut state, _) = fixture();
        if hot {
            state.dimension = crate::dimensions::Dimension::Nether;
        }
        let ice = block(&state, "frosted_ice", &[("age", "3")]);
        set(&mut state, CELL, ice);
        let mut writes = Vec::new();
        crate::enchantment_locations::scheduled(&mut state, CELL, &mut writes);
        crate::enchantment_locations::scheduled(&mut state, CELL, &mut writes);
        assert_eq!(
            hydro::free(&state, CELL, Fluid::Water),
            Some(if hot { 0 } else { 48_000 })
        );
        assert_eq!(vapour(&state), if hot { 48_000 } else { 0 });
        assert_eq!(writes, [(CELL, get(&state, CELL))]);
    }
}
