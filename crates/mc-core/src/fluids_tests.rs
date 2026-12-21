//! Water/lava flow and buckets on a stone platform in open sky.

use std::sync::Arc;

use crate::boundary::{BlockPos, PlayerChange, PlayerInput};
use crate::fluids::{Fluid, hydro};
use crate::registry::CoreRegistry;
use crate::tick::{TickState, run_tick};
use crate::world::ChunkWorld;
use mc_domain::{ConnectionId, EntityId, Hand};

/// Platform height: far above the flat fixture floor.
const Y: i32 = 200;

fn test_state() -> TickState {
    // Wash regression assertions use the real vanilla torch/crop loot tables,
    // which are not included in the small embedded survival loot subset.
    let registry = Arc::new(crate::tick_tests::full_registry());
    let world = crate::horde_bench::flat_world(&registry);
    TickState::new(registry, world, 2, 512)
}

/// Join a player and build a 21x21 stone platform at [`Y`] under its
/// column; returns the player and the platform centre.
fn setup() -> (TickState, EntityId, BlockPos) {
    let mut state = test_state();
    let _ = run_tick(
        &mut state,
        &[PlayerInput::Join {
            connection: ConnectionId(1),
            uuid: uuid::Uuid::new_v4(),
            name: "fluids".to_owned(),
            permission_level: 0,
        }],
    );
    let want = state.desired_chunks();
    state.world.ensure_blocking(&want);
    state.refresh_active_chunks(state.tick);
    let player = state
        .connections
        .entity_of(ConnectionId(1))
        .expect("joined");
    let slot = state.entities.slot_of(player).expect("slot");
    let at = state.entities.pos(slot);
    let centre = BlockPos {
        x: at[0].floor() as i32,
        y: Y + 1,
        z: at[2].floor() as i32,
    };
    let stone = state.registry.states.stone;
    for dx in -10..=10 {
        for dz in -10..=10 {
            state
                .world
                .set_block(centre.x + dx, Y, centre.z + dz, stone);
        }
    }
    state.world.fold_overlay();
    (state, player, centre)
}

fn place(state: &mut TickState, pos: BlockPos, block: u32) {
    state.world.set_block(pos.x, pos.y, pos.z, block);
    state.world.fold_overlay();
    crate::fluids::schedule(state, &[(pos, block)]);
}

fn run(state: &mut TickState, ticks: usize) {
    for _ in 0..ticks {
        let _ = run_tick(state, &[]);
    }
}

fn at(state: &TickState, pos: BlockPos, dx: i32) -> u32 {
    state
        .world
        .block_at(pos.x + dx, pos.y, pos.z)
        .expect("resident")
}

fn cell(pos: BlockPos, [x, y, z]: [i32; 3]) -> BlockPos {
    BlockPos {
        x: pos.x + x,
        y: pos.y + y,
        z: pos.z + z,
    }
}

fn walls(state: &mut TickState, pos: BlockPos, offsets: impl IntoIterator<Item = [i32; 3]>) {
    let stone = state.registry.states.stone;
    for offset in offsets {
        let p = cell(pos, offset);
        state.world.set_block(p.x, p.y, p.z, stone);
    }
    state.world.fold_overlay();
}

fn stock<const N: usize>(state: &TickState, kind: Fluid, cells: [BlockPos; N]) -> [u16; N] {
    cells.map(|p| hydro::free(state, p, kind).unwrap_or(0))
}

fn total(stock: &[u16]) -> u32 {
    stock.iter().copied().map(u32::from).sum()
}

#[test]
fn wake_cache_matches_sequential_wakes_and_journal() {
    fn fixture() -> TickState {
        let mut state = test_state();
        let columns: Vec<_> = [-33, -32, -1, 0, 31, 32, 63, 64]
            .into_iter()
            .flat_map(|x| [-1, 0].map(move |z| crate::boundary::ChunkPos { x, z }))
            .collect();
        state
            .world
            .ensure_blocking(&columns.iter().map(|&p| (p, 0)).collect());
        state
            .world
            .set_active_chunks(columns.into_iter().collect(), state.tick);
        for (i, x) in [-512, 0, 512, 1024].into_iter().enumerate() {
            let pos = BlockPos { x, y: Y, z: 1 };
            let block = match i {
                0 => state.registry.states.water,
                1 => state.registry.states.water_levels[1],
                2 => state.registry.states.lava_levels[0],
                _ => state.registry.states.lava_levels[2],
            };
            state.world.set_block(pos.x, pos.y, pos.z, block);
            let adjacent = cell(pos, [0, 1, 0]);
            state.world.set_block(
                adjacent.x,
                adjacent.y,
                adjacent.z,
                state.registry.states.water,
            );
        }
        let film = BlockPos { x: -1, y: Y, z: 1 };
        state
            .world
            .set_block(film.x, film.y, film.z, state.registry.states.air);
        state.world.hydro.cells.put(
            film,
            Some(hydro::Remainder {
                kind: Fluid::Water,
                q: 1,
            }),
        );
        let water = mc_data::Identifier::parse("minecraft:water").unwrap();
        let already = BlockPos {
            x: 0,
            y: Y + 1,
            z: 1,
        };
        state.fluid_ticks.schedule(already, &water, 2, -2);
        state.fluid_ticks.schedule(already, &water, 17, 3);
        state
    }

    fn sequential(state: &mut TickState, writes: &[(BlockPos, u32)], quiet: &[BlockPos]) {
        let mut quiet: rustc_hash::FxHashSet<_> = quiet.iter().copied().collect();
        for (pos, _) in writes {
            if !quiet.remove(pos) {
                crate::fluids::schedule_around(state, *pos);
            }
        }
    }

    fn compare(candidate: &mut TickState, reference: &mut TickState) {
        assert_eq!(candidate.fluid_ticks.image(), reference.fluid_ticks.image());
        let mut actual = Vec::new();
        let mut expected = Vec::new();
        candidate.fluid_ticks.journal(&mut actual, 100, 3).unwrap();
        reference
            .fluid_ticks
            .journal(&mut expected, 100, 3)
            .unwrap();
        match (actual.as_slice(), expected.as_slice()) {
            (
                [crate::journal::JournalEntry::FluidTicks { delta: a }],
                [crate::journal::JournalEntry::FluidTicks { delta: b }],
            ) => assert_eq!(a, b),
            ([], []) => {}
            _ => panic!("different fluid journal entries"),
        }
    }

    let mut candidate = fixture();
    let mut reference = fixture();
    let centres = [-512, 0, 512, 1024].map(|x| BlockPos { x, y: Y, z: 1 });
    let film = BlockPos { x: -1, y: Y, z: 1 };
    let mut writes = Vec::new();
    for _ in 0..3 {
        for pos in centres {
            writes.push((pos, 0));
            writes.push((cell(pos, [0, 1, 0]), 0));
        }
    }
    // The first occurrence is quiet; the later occurrence is a real wake.
    writes.insert(0, (film, 0));
    writes.push((film, 0));
    crate::fluids::schedule_quiet_weather(&mut candidate, &writes, &[film]);
    sequential(&mut reference, &writes, &[film]);
    compare(&mut candidate, &mut reference);
    let image = candidate.fluid_ticks.image();
    assert!(
        image.due.iter().any(|row| {
            row.pos == [film.x, film.y, film.z] && row.fluid.path() == "flowing_water"
        })
    );
    for pos in centres {
        assert!(image.due.iter().any(|row| row.pos == [pos.x, pos.y, pos.z]));
    }

    // The same position can acquire a different identity and a later deadline.
    for state in [&mut candidate, &mut reference] {
        let pos = centres[0];
        state
            .world
            .set_block(pos.x, pos.y, pos.z, state.registry.states.water_levels[1]);
        state.tick += 1;
    }
    crate::fluids::schedule_quiet_weather(&mut candidate, &writes, &[]);
    sequential(&mut reference, &writes, &[]);
    compare(&mut candidate, &mut reference);
    let image = candidate.fluid_ticks.image();
    assert!(image.due.iter().any(|row| {
        row.pos == [centres[0].x, Y, centres[0].z]
            && row.fluid.path() == "flowing_water"
            && row.deadline == 6
    }));
}

#[test]
fn overlapping_wakes_preserve_quiet_occurrences_order_and_later_deadlines() {
    let mut state = test_state();
    let right = BlockPos { x: 0, y: Y, z: 3 };
    let left = cell(right, [-1, 0, 0]);
    let above = cell(right, [0, 1, 0]);
    let far = cell(right, [512, 0, 0]);
    let quiet = cell(right, [8, 0, 0]);
    let late = cell(right, [12, 0, 0]);
    let columns: Vec<_> = [-1, 0, 32]
        .into_iter()
        .map(|x| crate::boundary::ChunkPos { x, z: 0 })
        .collect();
    state
        .world
        .ensure_blocking(&columns.iter().map(|&p| (p, 0)).collect());
    state
        .world
        .set_active_chunks(columns.into_iter().collect(), state.tick);
    let source = state.registry.states.water;
    let flow = state.registry.states.water_levels[1];
    for pos in [right, left, above, far, quiet, late] {
        state.world.set_block(pos.x, pos.y, pos.z, source);
    }
    // The side neighbour at negative X overlaps the first wake. The distant
    // column must not be mistaken for it. A quiet occurrence is not a visit.
    let writes = [right, quiet, late, far, left, right, late].map(|p| (p, source));
    crate::fluids::schedule_quiet_weather(&mut state, &writes, &[quiet, late]);
    state.world.set_block(right.x, right.y, right.z, flow);
    crate::fluids::schedule_quiet_weather(&mut state, &[(right, flow), (right, flow)], &[]);
    state.tick += 1;
    crate::fluids::schedule_quiet_weather(&mut state, &[(quiet, source)], &[quiet]);
    crate::fluids::schedule_quiet_weather(&mut state, &[(right, flow)], &[]);
    let mut q = crate::fluids::FluidTicks::from_image(state.fluid_ticks.image(), None);
    let first = q.drain(5, &state.world, 32, 0);
    assert!(
        first
            .iter()
            .map(|r| r.pos)
            .eq([right, above, left, far, late, right].map(|p| [p.x, p.y, p.z]))
    );
    assert!(first.iter().take(5).all(|row| !row.flowing));
    assert!(first[5].flowing);
    let second = q.drain(6, &state.world, 32, 0);
    assert!(
        second
            .iter()
            .map(|r| (r.pos, r.sequence))
            .eq([right, above, left]
                .into_iter()
                .enumerate()
                .map(|(i, p)| ([p.x, p.y, p.z], 6 + i as u64)))
    );
    assert_eq!(q.pending_count(), 0);
}

#[test]
fn water_spreads_seven_blocks_and_recedes_without_its_source() {
    let (mut state, _, centre) = setup();
    let s = state.registry.states;
    walls(
        &mut state,
        centre,
        (0..=8)
            .flat_map(|x| [[x, 0, -1], [x, 0, 1]])
            .chain([[-1, 0, 0], [9, 0, 0]]),
    );
    let channel: [_; 9] = std::array::from_fn(|x| cell(centre, [x as i32, 0, 0]));
    place(&mut state, centre, s.water);
    assert_eq!(stock(&state, Fluid::Water, [centre]), [48_000]);
    run(&mut state, 60);
    let spread = stock(&state, Fluid::Water, channel);
    eprintln!("one bucket after spread, q from x=0: {spread:?}");
    assert_eq!(&spread[..8], &[6_000; 8]);
    assert_eq!(spread[8], 0);
    for (i, p) in channel.into_iter().enumerate() {
        let expected = if i < 8 { s.water_levels[7] } else { s.air };
        assert_eq!(at(&state, p, 0), expected, "channel geometry at +{i}");
    }

    place(&mut state, centre, s.air);
    assert_eq!(stock(&state, Fluid::Water, [centre]), [0]);
    run(&mut state, 60);
    let receded = stock(&state, Fluid::Water, channel);
    eprintln!("channel after deleting x=0, q from x=0: {receded:?}");
    assert_eq!(total(&receded), 48_000 - u32::from(spread[0]));
    let visible = channel.map(|p| at(&state, p, 0));
    assert_eq!(
        visible
            .iter()
            .filter(|&&id| id == s.water_levels[7])
            .count(),
        7
    );
    assert_eq!(visible.iter().filter(|&&id| id == s.air).count(), 2);
}

#[test]
fn water_splits_along_both_shortest_routes_to_one_diagonal_drop() {
    let (mut state, _, pos) = setup();
    let s = state.registry.states;
    let drop = BlockPos {
        x: pos.x + 2,
        y: pos.y - 1,
        z: pos.z + 3,
    };
    place(&mut state, drop, s.air);
    place(&mut state, pos, s.water);
    run(&mut state, 5);

    let front = [[0, 0, 0], [1, 0, 0], [0, 0, 1], [-1, 0, 0], [0, 0, -1]].map(|p| cell(pos, p));
    let q = stock(&state, Fluid::Water, front);
    eprintln!("diagonal drop, q at inlet/+x/+z/-x/-z: {q:?}");
    assert_eq!(q, [16_000, 16_000, 16_000, 0, 0]);
    assert_eq!(
        front.map(|p| at(&state, p, 0)),
        [
            s.water_levels[6],
            s.water_levels[6],
            s.water_levels[6],
            s.air,
            s.air,
        ]
    );
    assert_eq!(at(&state, drop, 0), s.air, "no second hop in the same step");
}

#[test]
fn water_steers_toward_a_drop_even_if_the_first_cell_is_already_full() {
    let (mut state, _, pos) = setup();
    let s = state.registry.states;
    let side = BlockPos {
        x: pos.x + 1,
        ..pos
    };
    let drop = BlockPos {
        y: pos.y - 1,
        ..side
    };
    place(&mut state, drop, s.air);
    place(&mut state, pos, s.water);
    place(&mut state, side, s.water_levels[1]);
    run(&mut state, 5);

    let cells = [pos, side, drop, cell(pos, [-1, 0, 0]), cell(pos, [0, 0, 1])];
    let q = stock(&state, Fluid::Water, cells);
    eprintln!("occupied lip, q at inlet/lip/drop/-x/+z: {q:?}");
    assert_eq!(q, [48_000, 0, 42_000, 0, 0]);
    assert_eq!(
        cells.map(|p| at(&state, p, 0)),
        [s.water, s.air, s.water_levels[1], s.air, s.air]
    );
}

#[test]
fn overworld_lava_steers_to_a_drop_three_steps_away_but_not_four() {
    let (mut state, _, pos) = setup();
    let s = state.registry.states;
    for (source, hole) in [(-5, -8), (5, 9)] {
        let drop = BlockPos {
            x: pos.x + hole,
            y: pos.y - 1,
            ..pos
        };
        let inlet = BlockPos {
            x: pos.x + source,
            ..pos
        };
        place(&mut state, drop, s.air);
        place(&mut state, inlet, s.lava_levels[0]);
    }
    run(&mut state, 30);
    let front = |x| {
        [
            [x, 0, 0],
            [x - 1, 0, 0],
            [x + 1, 0, 0],
            [x, 0, -1],
            [x, 0, 1],
        ]
        .map(|p| cell(pos, p))
    };
    let near = front(-5);
    let far = front(5);
    let q = [near, far].map(|p| stock(&state, Fluid::Lava, p));
    eprintln!("lava at inlet/-x/+x/-z/+z, three vs four steps: {q:?}");
    assert_eq!(q, [[24_000, 24_000, 0, 0, 0], [9_600; 5]]);
    assert_eq!(
        near.map(|p| at(&state, p, 0)),
        [s.lava_levels[4], s.lava_levels[4], s.air, s.air, s.air]
    );
    assert_eq!(far.map(|p| at(&state, p, 0)), [s.lava_levels[7]; 5]);
}

#[test]
fn two_water_sources_fill_the_cell_between_them() {
    let (mut state, _, centre) = setup();
    let s = state.registry.states;
    walls(
        &mut state,
        centre,
        (-1..=1)
            .flat_map(|x| [[x, 0, -1], [x, 0, 1]])
            .chain([[-2, 0, 0], [2, 0, 0]]),
    );
    let cells = [-1, 0, 1].map(|x| cell(centre, [x, 0, 0]));
    for inlet in [cells[0], cells[2]] {
        place(&mut state, inlet, s.water);
    }
    assert_eq!(stock(&state, Fluid::Water, cells), [48_000, 0, 48_000]);
    run(&mut state, 20);
    let q = stock(&state, Fluid::Water, cells);
    eprintln!("two inlets, q left/middle/right: {q:?}");
    assert_eq!(q, [32_000; 3], "both inlets pay for the middle");
    assert_eq!(cells.map(|p| at(&state, p, 0)), [s.water_levels[3]; 3]);
}

#[test]
fn lava_source_next_to_water_turns_to_obsidian_and_flowing_lava_to_cobblestone() {
    for flowing in [false, true] {
        let (mut state, _, centre) = setup();
        let s = state.registry.states;
        walls(
            &mut state,
            centre,
            (0..=2)
                .flat_map(|x| [[x, 0, -1], [x, 0, 1]])
                .chain([[-1, 0, 0], [3, 0, 0]]),
        );
        let cells = [centre, cell(centre, [1, 0, 0]), cell(centre, [2, 0, 0])];
        if flowing {
            place(&mut state, cells[2], s.stone);
        }
        place(&mut state, centre, s.lava_levels[0]);
        if flowing {
            run(&mut state, 35);
            let magma = stock(&state, Fluid::Lava, cells);
            eprintln!("magma before coolant, q at donor/front/coolant: {magma:?}");
            assert_eq!(magma, [24_000, 24_000, 0]);
            assert_eq!(at(&state, centre, 1), s.lava_levels[4], "lava flowed");
        }
        place(&mut state, cells[2], s.water);
        run(&mut state, if flowing { 70 } else { 40 });

        let magma = stock(&state, Fluid::Lava, cells);
        let coolant = stock(&state, Fluid::Water, cells);
        let quenched = state.world.hydro.totals.quenched_q;
        eprintln!("flowing={flowing}: magma={magma:?}, coolant={coolant:?}, quenched={quenched}");
        assert_eq!(magma, [0; 3]);
        assert_eq!(total(&coolant), 36_000);
        assert_eq!(quenched, 12_000);
        if flowing {
            assert_eq!(
                cells.map(|p| at(&state, p, 0)),
                [s.air, s.cobblestone, s.water_levels[2]]
            );
            assert_eq!(coolant, [0, 0, 36_000]);
        } else {
            assert_eq!(
                cells.map(|p| at(&state, p, 0)),
                [s.obsidian, s.water_levels[5], s.water_levels[5]]
            );
            assert_eq!(coolant, [0, 18_000, 18_000]);
        }
    }

    // An exact recipe pays out; a film or insufficient connected magma
    // cannot pay either side of the transaction.
    for (lava_level, coolant, magma_left, water_left, paid) in [
        (0, 12_000, 0, 0, 12_000),
        (0, 5_999, 48_000, 5_999, 0),
        (2, 12_000, 36_000, 12_000, 0),
    ] {
        let (mut state, _, lava) = setup();
        let s = state.registry.states;
        let water = cell(lava, [1, 0, 0]);
        if coolant < 6_000 {
            hydro::write(&mut state, water, Fluid::Water, coolant, &mut Vec::new());
        } else {
            place(&mut state, water, s.water_levels[6]);
        }
        state.write_block(lava, s.lava_levels[lava_level]);
        let (frame, _, _) = run_tick(&mut state, &[]);
        let cold = stock(&state, Fluid::Water, [water]);
        let hot = stock(&state, Fluid::Lava, [lava]);
        eprintln!(
            "contact lava_level={lava_level}, coolant_in={coolant}: magma={hot:?}, coolant={cold:?}, paid={}",
            state.world.hydro.totals.quenched_q
        );
        assert_eq!(hot, [magma_left]);
        assert_eq!(cold, [water_left]);
        assert_eq!(state.world.hydro.totals.quenched_q, paid);
        let product = if paid > 0 {
            s.obsidian
        } else {
            s.lava_levels[lava_level]
        };
        assert_eq!(at(&state, lava, 0), product);
        let visible = if water_left < 6_000 {
            s.air
        } else {
            s.water_levels[6]
        };
        assert_eq!(at(&state, water, 0), visible);
        if paid > 0 {
            assert_eq!(
                frame
                    .changes
                    .blocks
                    .iter()
                    .rfind(|c| c.position == water)
                    .map(|c| c.state),
                Some(s.air)
            );
        }
    }
}

struct Donor {
    before: usize,
    after: usize,
    remaining: u16,
}

// Both write orders for complete sources and for connected, partial magma.
const EDGE_CONTACT_CASES: [(bool, usize, Option<Donor>); 4] = [
    (true, 0, None),
    (false, 0, None),
    (
        true,
        2,
        Some(Donor {
            before: 2,
            after: 4,
            remaining: 24_000,
        }),
    ),
    (
        false,
        8,
        Some(Donor {
            before: 0,
            after: 7,
            remaining: 6_000,
        }),
    ),
];

#[test]
fn lava_contact_settles_in_the_write_tick_across_a_chunk_edge() {
    let (mut state, _, centre) = setup();
    let states = state.registry.states;
    let x = centre.x.div_euclid(16) * 16;
    for (i, ((lava_first, level, debit), expected)) in EDGE_CONTACT_CASES
        .into_iter()
        .zip([
            states.obsidian,
            states.obsidian,
            states.cobblestone,
            states.cobblestone,
        ])
        .enumerate()
    {
        let lava = BlockPos {
            x: x - 1,
            y: centre.y,
            z: centre.z + i as i32 * 3,
        };
        let water = BlockPos { x, ..lava };
        let soil = BlockPos {
            y: lava.y - 1,
            ..lava
        };
        let post = BlockPos {
            x: lava.x - 1,
            ..lava
        };
        let farmland = block(&state, "farmland", &[("moisture", "7")]);
        let gate_neighbor = state
            .registry
            .blocks
            .block(&mc_data::Identifier::parse("minecraft:oak_fence").unwrap())
            .unwrap()
            .default
            .0;
        place(&mut state, soil, farmland);
        place(&mut state, post, gate_neighbor);
        let donor = cell(lava, [0, 0, 1]);
        if let Some(debit) = &debit {
            place(&mut state, donor, states.lava_levels[debit.before]);
        }
        let mut pair = [
            (lava, states.lava_levels[level]),
            (water, states.water_levels[0]),
        ];
        if !lava_first {
            pair.swap(0, 1);
        }
        let [(old, block), (pos, added)] = pair;
        place(&mut state, old, block);
        let quenched_before = state.world.hydro.totals.quenched_q;
        state.write_block(pos, added);
        let (frame, _, _) = run_tick(&mut state, &[]);
        let magma = stock(&state, Fluid::Lava, [lava, donor]);
        let coolant = stock(&state, Fluid::Water, [water]);
        let paid = state.world.hydro.totals.quenched_q - quenched_before;
        eprintln!(
            "chunk edge lava_first={lava_first}, level={level}: magma={magma:?}, coolant={coolant:?}, paid={paid}"
        );
        assert_eq!(magma, [0, debit.as_ref().map_or(0, |d| d.remaining)]);
        assert_eq!(coolant, [36_000]);
        assert_eq!(paid, 12_000);
        let postimages = [
            Some((lava, expected)),
            Some((water, states.water_levels[2])),
            debit.map(|d| (donor, states.lava_levels[d.after])),
        ];
        for (p, expected) in postimages.into_iter().flatten() {
            assert_eq!(at(&state, p, 0), expected);
            assert_eq!(
                frame
                    .changes
                    .blocks
                    .iter()
                    .rfind(|change| change.position == p)
                    .map(|c| c.state),
                Some(expected),
                "last write at {p:?}: lava first={lava_first}, level={level}"
            );
        }
        assert_eq!(at(&state, soil, 0), states.dirt);
        let connected = state
            .registry
            .blocks
            .by_id(mc_world::BlockStateId(at(&state, post, 0)))
            .unwrap();
        assert!(
            connected
                .properties
                .iter()
                .any(|(key, value)| key == "east" && value == "true")
        );
    }
}

#[test]
fn lava_contact_uses_the_last_write_not_intermediate_liquids() {
    let (mut state, _, centre) = setup();
    let s = state.registry.states;
    let x = centre.x.div_euclid(16) * 16;
    let lava = BlockPos { x: x - 1, ..centre };
    let water = BlockPos { x, ..centre };
    place(&mut state, lava, s.lava_levels[0]);
    state.write_block(water, s.water_levels[0]);
    state.write_block(water, s.air);
    let (output, _, _) = run_tick(&mut state, &[]);
    assert_eq!(at(&state, lava, 0), s.lava_levels[0]);
    assert_eq!(at(&state, water, 0), s.air);
    assert_eq!(stock(&state, Fluid::Lava, [lava]), [48_000]);
    assert_eq!(stock(&state, Fluid::Water, [water]), [0]);
    assert_eq!(state.world.hydro.totals.quenched_q, 0);
    assert_eq!(
        output
            .changes
            .blocks
            .iter()
            .rfind(|change| change.position == water)
            .map(|change| change.state),
        Some(s.air)
    );
}

#[test]
fn downward_lava_contact_makes_stone_only_when_lava_spreads() {
    let (mut state, _, lava) = setup();
    let s = state.registry.states;
    let water = BlockPos { y: Y, ..lava };
    walls(
        &mut state,
        water,
        [[0, -1, 0], [1, 0, 0], [-1, 0, 0], [0, 0, 1], [0, 0, -1]],
    );
    state.write_block(water, s.water_levels[0]);
    state.write_block(lava, s.lava_levels[0]);
    let cells = [lava, water];

    // Other water deadlines have time to run. The coolant must still be
    // entirely present at the lower face on the frame before lava is due.
    for ticks in [1, 29] {
        run(&mut state, ticks);
        let cold = stock(&state, Fluid::Water, cells);
        let hot = stock(&state, Fluid::Lava, cells);
        eprintln!(
            "before falling contact, tick {}: magma={hot:?}, coolant={cold:?}",
            state.tick
        );
        assert_eq!(cells.map(|p| at(&state, p, 0)), [s.lava_levels[0], s.water]);
        assert_eq!(hot, [48_000, 0]);
        assert_eq!(cold, [0, 48_000]);
        assert_eq!(state.world.hydro.totals.quenched_q, 0);
    }
    let (frame, _, _) = run_tick(&mut state, &[]);
    let cold = stock(&state, Fluid::Water, cells);
    let hot = stock(&state, Fluid::Lava, cells);
    let quenched = state.world.hydro.totals.quenched_q;
    eprintln!("after falling contact: magma={hot:?}, coolant={cold:?}, quenched={quenched}");
    assert_eq!(hot, [0, 0]);
    assert_eq!(cold, [36_000, 0]);
    let neighbors =
        [[0, 1, 0], [1, 0, 0], [-1, 0, 0], [0, 0, 1], [0, 0, -1]].map(|d| cell(lava, d));
    assert_eq!(stock(&state, Fluid::Water, neighbors), [0; 5]);
    assert_eq!(quenched, 12_000);
    for (pos, expected) in [(water, s.stone), (lava, s.water_levels[2])] {
        assert_eq!(at(&state, pos, 0), expected);
        assert_eq!(
            frame
                .changes
                .blocks
                .iter()
                .rfind(|c| c.position == pos)
                .map(|c| c.state),
            Some(expected)
        );
    }
}

#[tokio::test]
async fn lava_contact_reaches_both_tick_receivers_and_the_saved_chunks() {
    use crate::boundary::{Chunk, ChunkPos, TickOutput};
    use crate::command_console::ConsoleCommand;
    use crate::dimensions::Dimension;
    use std::time::Duration;

    let directory = tempfile::tempdir().unwrap();
    let mut config = crate::CoreConfig::new(directory.path().to_path_buf(), 42);
    config.view_distance = 2;
    config.simulation_distance = 2;
    config.checkpoint_every_ticks = u64::MAX;
    let core = crate::Core::open(config.clone()).unwrap();
    let timeout = Duration::from_secs(10);
    let console = async |text: String| {
        let (command, done) = ConsoleCommand::new(text);
        assert!(core.submit(PlayerInput::ConsoleCommand(command)));
        tokio::time::timeout(timeout, done).await.unwrap().unwrap()
    };
    console("tick freeze".into()).await;
    let [spawn_x, _, z] = core.world_spawn();
    let x = spawn_x.div_euclid(16) * 16;
    let y = 300;
    let chunk_of = |x: i32| ChunkPos {
        x: x.div_euclid(16),
        z: z.div_euclid(16),
    };
    let chunk_block = |chunk: &Chunk, pos: BlockPos| {
        chunk
            .get_block(
                pos.x.rem_euclid(16) as u8,
                pos.y,
                pos.z.rem_euclid(16) as u8,
            )
            .map(|id| id.0)
    };
    let snapshot_block = |output: &TickOutput, pos: BlockPos| {
        let entry = output
            .snapshot
            .chunks
            .iter()
            .find(|entry| entry.pos == chunk_of(pos.x))?;
        chunk_block(&entry.chunk, pos)
    };
    let mut ready = core.subscribe();
    let players = [uuid::Uuid::from_u128(1), uuid::Uuid::from_u128(2)];
    for (i, uuid) in players.into_iter().enumerate() {
        assert!(core.submit(PlayerInput::Join {
            connection: ConnectionId(i as u64 + 1),
            uuid,
            name: format!("lava_observer_{i}"),
            permission_level: 0,
        }));
    }
    tokio::time::timeout(timeout, async {
        loop {
            let frame = ready.recv().await.unwrap();
            core.try_drain_outbox();
            if players
                .iter()
                .all(|uuid| frame.snapshot.entities.iter().any(|row| row.uuid == *uuid))
                && [chunk_of(x - 1), chunk_of(x)]
                    .iter()
                    .all(|pos| frame.snapshot.chunks.iter().any(|entry| entry.pos == *pos))
            {
                break;
            }
        }
    })
    .await
    .expect("both players and chunks must be present");
    drop(ready);

    let registry = core.registry();
    let s = registry.states;
    let mut recipients = [core.subscribe(), core.subscribe()];
    let mut saved = Vec::new();
    let mut last_contact = 0;
    for (i, ((lava_first, level, debit), solid)) in EDGE_CONTACT_CASES
        .into_iter()
        .zip([s.obsidian, s.obsidian, s.cobblestone, s.cobblestone])
        .enumerate()
    {
        // Use separate heights so all cases stay within the same two chunks.
        let lava = BlockPos {
            x: x - 1,
            y: y - i as i32 * 3,
            z,
        };
        let water = BlockPos { x, ..lava };
        let donor = cell(lava, [-1, 0, 0]);
        let postimages = [
            Some((lava, solid)),
            Some((water, s.water_levels[2])),
            debit.as_ref().map(|d| (donor, s.lava_levels[d.after])),
        ];
        if let Some(d) = &debit {
            console(format!(
                "setblock {} {} {} lava[level={}]",
                donor.x, donor.y, donor.z, d.before
            ))
            .await;
        }
        let mut pair = [
            (lava, format!("lava[level={level}]"), s.lava_levels[level]),
            (water, "water".to_owned(), s.water_levels[0]),
        ];
        if !lava_first {
            pair.swap(0, 1);
        }
        for (contact, (pos, name, initial)) in pair.into_iter().enumerate() {
            let tick = console(format!("setblock {} {} {} {name}", pos.x, pos.y, pos.z)).await;
            for (recipient, receiver) in recipients.iter_mut().enumerate() {
                let frame = tokio::time::timeout(timeout, async {
                    loop {
                        let frame = receiver.recv().await.unwrap();
                        if frame.tick >= tick {
                            break frame;
                        }
                    }
                })
                .await
                .unwrap();
                assert_eq!(frame.tick, tick);
                let first = [Some((pos, initial))];
                let expected = if contact == 0 {
                    &first[..]
                } else {
                    &postimages
                };
                for &(p, id) in expected.iter().flatten() {
                    assert_eq!(
                        frame
                            .changes
                            .blocks
                            .iter()
                            .rfind(|change| change.position == p)
                            .map(|change| change.state),
                        Some(id),
                        "recipient {recipient}, lava first={lava_first}, level={level}, contact={contact}, {p:?}"
                    );
                    assert_eq!(snapshot_block(&frame, p), Some(id));
                }
                if contact == 1 {
                    let q = |p| {
                        snapshot_block(&frame, p)
                            .and_then(|id| crate::fluids::fluid_at(&s, id))
                            .map_or(0, |(_, level)| hydro::nominal(level))
                    };
                    let coolant = q(water);
                    let magma = q(donor);
                    eprintln!(
                        "wire recipient {recipient}, lava_first={lava_first}, level={level}: coolant={coolant}q, donor={magma}q"
                    );
                }
            }
            last_contact = tick;
        }
        saved.extend(postimages.into_iter().flatten());
    }

    // Same forced checkpoint used by the edge's save-all, read before shutdown.
    assert!(core.checkpoint());
    let store = crate::native_checkpoint::tests::fixture_store(&config).unwrap();
    let reader = store.checkpoint_reader().unwrap();
    assert!(reader.read_checkpoint_metadata().unwrap().tick >= last_contact);
    for chunk_x in [x - 1, x] {
        let chunk = reader
            .read_chunk(
                crate::native_checkpoint::dimension_id(Dimension::Overworld),
                chunk_of(chunk_x),
                &registry.blocks,
                &registry.items,
                &registry.chest_loot,
            )
            .unwrap()
            .unwrap();
        for &(pos, expected) in saved
            .iter()
            .filter(|(pos, _)| chunk_of(pos.x) == chunk_of(chunk_x))
        {
            assert_eq!(chunk_block(&chunk, pos), Some(expected), "{pos:?}");
        }
    }
    core.shutdown();
}

#[test]
fn bucket_picks_up_a_source_and_pours_it_back() {
    let (mut state, player, centre) = setup();
    let states = state.registry.states;
    let item = |name: &str| {
        state
            .registry
            .items
            .id_of(&mc_data::Identifier::parse(name).expect("id"))
            .expect("item")
    };
    let (bucket, water_bucket) = (item("minecraft:bucket"), item("minecraft:water_bucket"));
    // A one-block pool sunk into the platform under the player.
    let pool = BlockPos { y: Y, ..centre };
    state.world.set_block(pool.x, Y - 1, pool.z, states.stone);
    state
        .world
        .set_block(pool.x, Y, pool.z, states.water_levels[0]);
    state.world.fold_overlay();
    let slot = state.entities.slot_of(player).expect("slot");
    state.entities.set_pos(
        slot,
        [
            f64::from(centre.x) + 0.5,
            f64::from(Y + 1),
            f64::from(centre.z) + 0.5,
        ],
    );
    state
        .players
        .get_mut(&player)
        .expect("player")
        .inventory
        .slots[0] = mc_data::ItemStack::new(bucket, 1);
    let use_down = |sequence| PlayerInput::UseItem {
        connection: ConnectionId(1),
        hand: Hand::Main,
        yaw: 0.0,
        pitch: 90.0,
        sequence,
    };
    let assert_ack = |outbox: Vec<(ConnectionId, Vec<PlayerChange>)>, expected| {
        let sequences: Vec<_> = outbox
            .into_iter()
            .filter(|(connection, _)| *connection == ConnectionId(1))
            .flat_map(|(_, changes)| changes)
            .filter_map(|change| match change {
                PlayerChange::BlockActionsAcked { sequence, .. } => Some(sequence),
                _ => None,
            })
            .collect();
        assert_eq!(sequences, vec![expected]);
    };
    let (_, outbox, _) = run_tick(&mut state, &[use_down(1)]);
    assert_ack(outbox, 1);
    assert_eq!(state.world.block_at(pool.x, Y, pool.z), Some(states.air));
    assert_eq!(stock(&state, Fluid::Water, [pool]), [0]);
    assert_eq!(
        state.players[&player].inventory.slots[0],
        mc_data::ItemStack::new(water_bucket, 1)
    );
    let (_, outbox, _) = run_tick(&mut state, &[use_down(2)]);
    assert_ack(outbox, 2);
    assert_eq!(
        state.world.block_at(pool.x, Y, pool.z),
        Some(states.water_levels[0])
    );
    assert_eq!(stock(&state, Fluid::Water, [pool]), [48_000]);
    assert_eq!(
        state.players[&player].inventory.slots[0],
        mc_data::ItemStack::new(bucket, 1)
    );
    // Looking into open sky refuses the empty bucket, but still acknowledges
    // the prediction sequence so the client can retire it.
    let (_, outbox, _) = run_tick(
        &mut state,
        &[PlayerInput::UseItem {
            connection: ConnectionId(1),
            hand: Hand::Main,
            yaw: 0.0,
            pitch: -90.0,
            sequence: 3,
        }],
    );
    assert_ack(outbox, 3);
    assert_eq!(
        state.players[&player].inventory.slots[0],
        mc_data::ItemStack::new(bucket, 1)
    );
}

fn block(state: &TickState, name: &str, props: &[(&str, &str)]) -> u32 {
    let id = mc_data::Identifier::parse(format!("minecraft:{name}")).expect("block id");
    let props = props
        .iter()
        .map(|(key, value)| ((*key).to_owned(), (*value).to_owned()))
        .collect::<Vec<_>>();
    state
        .registry
        .blocks
        .by_name_and_props(&id, &props)
        .expect("block state")
        .0
}

#[test]
fn flowing_water_washes_torches_and_crops_and_drops_their_loot() {
    for (name, props, loot) in [
        ("torch", &[][..], "torch"),
        ("wheat", &[("age", "0")][..], "wheat_seeds"),
    ] {
        let (mut state, _, centre) = setup();
        let washed = block(&state, name, props);
        let s = state.registry.states;
        let source = s.water;
        let target = cell(centre, [1, 0, 0]);
        walls(
            &mut state,
            centre,
            [
                [-1, 0, 0],
                [0, 0, -1],
                [0, 0, 1],
                [2, 0, 0],
                [1, 0, -1],
                [1, 0, 1],
            ],
        );
        if name == "wheat" {
            let soil = block(&state, "farmland", &[("moisture", "7")]);
            place(&mut state, cell(target, [0, -1, 0]), soil);
        }
        place(&mut state, target, washed);
        place(&mut state, centre, source);
        let mut writes = Vec::new();
        let mut spawned = Vec::new();
        state.tick += 5;
        crate::fluids::run(&mut state, &mut writes, &mut spawned);
        assert_eq!(
            [centre, target].map(|p| at(&state, p, 0)),
            [s.water_levels[4]; 2]
        );
        assert_eq!(stock(&state, Fluid::Water, [centre, target]), [24_000; 2]);
        let drops: Vec<_> = spawned
            .iter()
            .map(|entity| {
                let slot = state.entities.slot_of(*entity).expect("spawned item");
                let stack = state.entities.row(slot).item.as_ref().expect("loot stack");
                (
                    state
                        .registry
                        .items
                        .name_of(stack.item_id)
                        .expect("item")
                        .path(),
                    stack.count,
                )
            })
            .collect();
        assert_eq!(drops, vec![(loot, 1)], "{name} loot");
    }
}

#[test]
fn flowing_water_preserves_stone_doors_and_waterloggable_blocks() {
    let (mut state, _, centre) = setup();
    for (name, props) in [
        ("stone", &[][..]),
        (
            "oak_door",
            &[
                ("facing", "north"),
                ("half", "lower"),
                ("hinge", "left"),
                ("open", "true"),
                ("powered", "false"),
            ][..],
        ),
        (
            "ladder",
            &[("facing", "north"), ("waterlogged", "false")][..],
        ),
    ] {
        let target = BlockPos {
            x: centre.x + 1,
            ..centre
        };
        let protected = block(&state, name, props);
        let source = state.registry.states.water_levels[0];
        place(&mut state, target, protected);
        place(&mut state, centre, source);
        let mut writes = Vec::new();
        let mut spawned = Vec::new();
        state.tick += 5;
        crate::fluids::run(&mut state, &mut writes, &mut spawned);
        assert_eq!(at(&state, centre, 1), protected, "{name} is not washed");
        assert!(spawned.is_empty(), "{name} has no loot drop");
    }
}

/// KELP-ITEMS-SPAWN-ON-OCEAN-FLOOR: kelp and seagrass already hold a water
/// source, so flow beside or above them neither replaces them nor drops loot.
#[test]
fn flowing_water_keeps_kelp_and_seagrass_without_loot() {
    for (name, props) in [
        ("kelp", &[("age", "0")][..]),
        ("kelp_plant", &[][..]),
        ("seagrass", &[][..]),
        ("tall_seagrass", &[("half", "lower")][..]),
    ] {
        let (mut state, _, centre) = setup();
        let plant = block(&state, name, props);
        let source = state.registry.states.water_levels[0];
        let target = cell(centre, [1, 0, 0]);
        let above = cell(target, [0, 1, 0]);
        walls(
            &mut state,
            centre,
            [
                [-1, 0, 0],
                [0, 0, -1],
                [0, 0, 1],
                [0, 1, 0],
                [2, 1, 0],
                [1, 1, -1],
                [1, 1, 1],
            ],
        );
        place(&mut state, target, plant);
        place(&mut state, centre, source);
        place(&mut state, above, source);
        let mut writes = Vec::new();
        let mut spawned = Vec::new();
        state.tick += 5;
        crate::fluids::run(&mut state, &mut writes, &mut spawned);
        assert_eq!(at(&state, target, 0), plant, "{name} is not washed");
        assert_eq!(stock(&state, Fluid::Water, [centre, above]), [48_000; 2]);
        assert!(spawned.is_empty(), "{name} drops nothing");
    }
}

/// The ocean-floor repro through the tick loop: a kelp column grows in still
/// water, and its growth writes schedule every source around it. The column
/// stands and no item entity appears.
#[test]
fn kelp_growing_in_still_water_drops_no_items() {
    let (mut state, _, centre) = setup();
    let states = state.registry.states;
    // A 3x3 pool four deep, walled in stone, away from the player.
    let pool = BlockPos {
        x: centre.x + 5,
        y: centre.y,
        z: centre.z + 5,
    };
    for dx in -2..=2_i32 {
        for dz in -2..=2_i32 {
            for dy in 0..4 {
                let wall = dx.abs() == 2 || dz.abs() == 2;
                state.world.set_block(
                    pool.x + dx,
                    pool.y + dy,
                    pool.z + dz,
                    if wall {
                        states.stone
                    } else {
                        states.water_levels[0]
                    },
                );
            }
        }
    }
    state.world.fold_overlay();
    let body = block(&state, "kelp_plant", &[]);
    // Age 25 never grows again, so random ticks cannot move the tip.
    let tip = block(&state, "kelp", &[("age", "25")]);
    let column = |dy| BlockPos {
        y: pool.y + dy,
        ..pool
    };
    // The two writes of one growth step.
    place(&mut state, column(0), body);
    place(&mut state, column(1), tip);
    run(&mut state, 40);
    let block_at = |pos: BlockPos| state.world.block_at(pos.x, pos.y, pos.z);
    assert_eq!(block_at(column(0)), Some(body), "kelp body stands");
    assert_eq!(block_at(column(1)), Some(tip), "kelp tip stands");
    let items = state
        .entities
        .slots()
        .filter(|slot| state.entities.row(*slot).item.is_some())
        .count();
    assert_eq!(items, 0, "no item entity appears");
}

#[test]
fn two_water_sources_do_not_form_a_source_on_a_noncolliding_block() {
    let (mut state, _, centre) = setup();
    let s = state.registry.states;
    let water = s.water_levels;
    let torch = block(&state, "torch", &[]);
    let below = cell(centre, [0, -1, 0]);
    walls(
        &mut state,
        centre,
        (-1..=1)
            .flat_map(|x| [[x, 0, -1], [x, 0, 1]])
            .chain([[-2, 0, 0], [2, 0, 0], [0, -2, 0]]),
    );
    place(&mut state, below, torch);
    // Keep the middle queued first, now to prove it falls through the
    // noncolliding support instead of materialising a third source.
    place(&mut state, centre, water[1]);
    place(
        &mut state,
        BlockPos {
            x: centre.x - 1,
            ..centre
        },
        water[0],
    );
    place(
        &mut state,
        BlockPos {
            x: centre.x + 1,
            ..centre
        },
        water[0],
    );
    state.tick += 5;
    let mut writes = Vec::new();
    let mut spawned = Vec::new();
    crate::fluids::run(&mut state, &mut writes, &mut spawned);
    let cells = [
        cell(centre, [-1, 0, 0]),
        centre,
        cell(centre, [1, 0, 0]),
        below,
    ];
    let q = stock(&state, Fluid::Water, cells);
    eprintln!("noncolliding support, q at left/middle/right/below: {q:?}");
    assert_eq!(q, [48_000, 0, 48_000, 42_000]);
    assert_eq!(
        cells.map(|p| at(&state, p, 0)),
        [water[0], s.air, water[0], water[1]]
    );
    let [drop] = spawned.as_slice() else {
        panic!("expected exactly the washed torch, got {spawned:?}");
    };
    let slot = state.entities.slot_of(*drop).expect("spawned torch");
    let stack = state.entities.row(slot).item.as_ref().expect("loot stack");
    assert_eq!(
        state.registry.items.name_of(stack.item_id).unwrap().path(),
        "torch"
    );
    assert_eq!(stack.count, 1);
}

#[test]
fn full_bucket_uses_torch_hit_face_and_washes_it_via_support() {
    let (mut state, actor, centre) = setup();
    let torch = block(&state, "torch", &[]);
    place(&mut state, centre, torch);
    let eye = [
        f64::from(centre.x) + 0.5,
        f64::from(centre.y) + 0.5,
        f64::from(centre.z) - 1.5,
    ];
    let wall = BlockPos {
        z: centre.z + 1,
        ..centre
    };
    let stone = state.registry.states.stone;
    place(&mut state, wall, stone);
    let water = Some(crate::fluids::Fluid::Water);
    // At x=.2 the outline misses the torch. The wall's north face points
    // back into its cell, so the bucket washes the torch away.
    let grazing = [eye[0] - 0.3, eye[1], eye[2]];
    assert_eq!(
        crate::fluids::bucket_target(&state, grazing, 0.0, 0.0, water),
        Some((centre, state.registry.states.water_levels[0]))
    );
    // A direct hit on the torch itself uses its north face instead.
    let near = BlockPos {
        z: centre.z - 1,
        ..centre
    };
    let s = state.registry.states;
    assert_eq!(
        crate::fluids::bucket_target(&state, eye, 0.0, 0.0, water),
        Some((near, s.water))
    );
    let slot = state.entities.slot_of(actor).unwrap();
    let empty = crate::crafter::tests::stack(&state, "bucket", 1);
    for (sequence, x, pitch, hit, target) in [
        (1, eye[0], 32.0, centre, near),
        (3, grazing[0], 20.0, wall, centre),
    ] {
        state.entities.set_pos(slot, [x, centre.y as f64, eye[2]]);
        hold(&mut state, actor, "water_bucket", 1);
        let (out, _, _) = run_tick(
            &mut state,
            &[
                PlayerInput::UseItemOn {
                    connection: ConnectionId(1),
                    hand: Hand::Main,
                    position: hit,
                    face: 2,
                    cursor: [0.5; 3],
                    sequence,
                },
                PlayerInput::UseItem {
                    connection: ConnectionId(1),
                    hand: Hand::Main,
                    yaw: 0.0,
                    pitch,
                    sequence: sequence + 1,
                },
            ],
        );
        assert_eq!(out.changes.blocks.len(), 1);
        assert_eq!(at(&state, target, 0), s.water);
        assert_eq!(stock(&state, Fluid::Water, [target]), [48_000]);
        assert_eq!(held_item(&state, actor), empty);
        if hit == centre {
            assert_eq!(at(&state, centre, 0), torch);
            assert!(out.changes.entities_spawned.is_empty());
            place(&mut state, near, s.air);
        } else {
            let drops = &out.changes.entities_spawned;
            assert_eq!(drops.len(), 1);
            let entity = state.entities.slot_of(drops[0]).unwrap();
            let drop = state.entities.row(entity).item.as_ref().unwrap();
            assert_eq!(
                state.registry.items.name_of(drop.item_id).unwrap().path(),
                "torch"
            );
            assert_eq!(drop.count, 1);
            assert_eq!(at(&state, wall, 0), stone);
        }
    }
}

#[path = "bottles_tests.rs"]
mod bottles;
#[path = "bubble_columns_tests.rs"]
mod bubble_columns;
#[path = "bucket_click_tests.rs"]
mod bucket_click;
#[path = "fluid_parity_tests.rs"]
mod parity;
#[path = "fluid_plants_tests.rs"]
mod plants;
#[path = "pov_ray_tests.rs"]
mod pov_ray;

fn use_block(state: &mut TickState, pos: BlockPos, face: u8, sequence: i32) {
    let _ = run_tick(
        state,
        &[PlayerInput::UseItemOn {
            connection: ConnectionId(1),
            hand: Hand::Main,
            position: pos,
            face,
            cursor: [0.5, 0.5, 0.5],
            sequence,
        }],
    );
}

fn hold(state: &mut TickState, player: EntityId, item: &str, count: i32) {
    let id = mc_data::Identifier::parse(format!("minecraft:{item}"))
        .ok()
        .and_then(|name| state.registry.items.id_of(&name))
        .expect("item");
    state
        .players
        .get_mut(&player)
        .expect("player")
        .inventory
        .slots[0] = mc_data::ItemStack::new(id, count);
}

fn held_item(state: &TickState, player: EntityId) -> mc_data::ItemStack {
    state.players[&player].inventory.slots[0].clone()
}

#[test]
fn empty_bucket_collects_full_powder_snow_cauldron_and_refills_it() {
    let (mut state, player, centre) = setup();
    let snow_cauldron = block(&state, "powder_snow_cauldron", &[("level", "3")]);
    let cauldron = block(&state, "cauldron", &[]);
    let at = BlockPos { y: Y + 1, ..centre };
    place(&mut state, at, snow_cauldron);
    let slot = state.entities.slot_of(player).expect("slot");
    state.entities.set_pos(
        slot,
        [
            f64::from(at.x) + 0.5,
            f64::from(at.y) + 1.0,
            f64::from(at.z) + 0.5,
        ],
    );
    hold(&mut state, player, "bucket", 1);
    use_block(&mut state, at, 1, 1);
    assert_eq!(state.world.block_at(at.x, at.y, at.z), Some(cauldron));
    assert_eq!(
        held_item(&state, player).item_id,
        state
            .registry
            .items
            .id_of(&mc_data::Identifier::parse("minecraft:powder_snow_bucket").unwrap())
            .unwrap()
    );
    // Pour it back into the empty cauldron.
    use_block(&mut state, at, 1, 2);
    assert_eq!(state.world.block_at(at.x, at.y, at.z), Some(snow_cauldron));
    assert_eq!(
        held_item(&state, player).item_id,
        state
            .registry
            .items
            .id_of(&mc_data::Identifier::parse("minecraft:bucket").unwrap())
            .unwrap()
    );
    // Partial snow refuses collection.
    let partial = block(&state, "powder_snow_cauldron", &[("level", "1")]);
    place(&mut state, at, partial);
    hold(&mut state, player, "bucket", 1);
    use_block(&mut state, at, 1, 3);
    assert_eq!(state.world.block_at(at.x, at.y, at.z), Some(partial));
}
