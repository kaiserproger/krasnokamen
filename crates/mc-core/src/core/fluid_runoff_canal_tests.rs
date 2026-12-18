use super::*;

const fn cell(y: i32, z: i32) -> BlockPos {
    BlockPos { x: -10, y, z }
}

fn floor(z: i32) -> i32 {
    match z {
        ..=-899 => 142,
        -898..=-896 => 141,
        _ => 140,
    }
}

fn cells() -> impl Iterator<Item = BlockPos> {
    (-900..=-889).flat_map(|z| (floor(z)..=142).map(move |y| cell(y, z)))
}

// Open from the start, with a roof above the headroom to isolate finite stock.
// The middle shelf crosses the -897/-896 chunk boundary.
fn stepped(initial: &[(BlockPos, u16)]) -> TickState {
    let mut state = flat();
    for z in [-57, -56] {
        ticket(&mut state, -1, z);
    }
    admit(&mut state);
    let stone = state.registry.states.stone;
    for z in -901..=-888 {
        for x in -11..=-9 {
            let top = if x == -10 && (-900..=-889).contains(&z) {
                floor(z) - 1
            } else {
                142
            };
            for y in 139..=top {
                state.world.set_block(x, y, z, stone);
            }
        }
        state.world.set_block(-10, 144, z, stone);
    }
    state.world.fold_overlay();
    assert_eq!(mass(&state, cells()), 0);
    let mut writes = Vec::new();
    for &(pos, q) in initial {
        hydro::write(&mut state, pos, Fluid::Water, q, &mut writes);
    }
    crate::fluids::schedule(&mut state, &writes);
    state
}

const BACK: (BlockPos, u16) = (cell(142, -900), 24_168);
const EDGE: (BlockPos, u16) = (cell(142, -899), 24_167);

fn reaches_both(initial: [(BlockPos, u16); 2]) {
    let mut state = stepped(&initial);
    let targets = [cell(140, -890), cell(140, -889)];
    let mut first = [None; 2];
    for _ in 0..200 {
        let (out, _, _) = run_tick(&mut state, &[]);
        assert_eq!(mass(&state, cells()), 48_335, "tick {}", state.tick);
        for (i, pos) in targets.into_iter().enumerate() {
            if first[i].is_none() && water(&state, pos) >= LAYER {
                let id = get(&state, pos);
                assert!(
                    out.changes
                        .blocks
                        .iter()
                        .any(|b| b.position == pos && b.state == id),
                    "missing visible front at {pos:?} on tick {}",
                    state.tick
                );
                first[i] = Some(state.tick);
            }
        }
    }
    assert!(
        matches!(first, [Some(a), Some(b)] if a < b),
        "expected the lower continuation before its end, got {first:?}"
    );
    settled(&state, (-895..=-889).map(|z| cell(140, z)), 48_335);
}

#[test]
fn upper_pair_crosses_both_drops_and_publishes_the_lower_front() {
    reaches_both([BACK, EDGE]);
}

#[test]
fn reversing_initial_writes_still_delivers_to_the_lower_end() {
    reaches_both([EDGE, BACK]);
}

#[test]
fn lower_bed_extends_only_when_the_next_layer_is_paid() {
    for (q, reach) in [
        (19_013, 3),
        (35_999, 5),
        (36_000, 6),
        (41_999, 6),
        (42_000, 7),
    ] {
        let mut state = stepped(&[(cell(140, -895), q)]);
        for _ in 0..200 {
            run_tick(&mut state, &[]);
            assert_eq!(mass(&state, cells()), u32::from(q), "tick {}", state.tick);
            for i in reach..7 {
                assert_eq!(
                    water(&state, cell(140, -895 + i)),
                    0,
                    "unpaid front for {q} q"
                );
            }
        }
        for i in 0..reach {
            assert!(
                water(&state, cell(140, -895 + i)) >= LAYER,
                "dry gap at offset {i} for {q} q"
            );
        }
    }
}
