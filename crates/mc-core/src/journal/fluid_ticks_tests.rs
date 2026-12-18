//! One WAL frame can contain several independently anchored changes. The
//! outer frame high is not the time any individual row was scheduled.
use super::{Delta, FluidTickImage, FluidTicksImage, ReplayGameClock};
use crate::journal::{
    JournalEntry, Replay, TEST_BLOCKS, advance_replay_clocks_with_clock,
    apply_batch_images_with_clock, validate_replay,
};
use crate::weather::GameClockImage;

fn row(sequence: u64, deadline: u64) -> FluidTickImage {
    FluidTickImage {
        pos: [1, 80, 1],
        fluid: mc_data::Identifier::parse("minecraft:water").unwrap(),
        deadline,
        priority: 0,
        sequence,
    }
}

fn base() -> Replay {
    Replay {
        tick: 20,
        checkpoint_tick: 20,
        fluid_ticks: FluidTicksImage {
            due: vec![row(0, 10), row(1, 11)],
            covered: vec![[0, 0], [1, 0]],
            next_sequence: 2,
        },
        ..Default::default()
    }
}

fn clock() -> ReplayGameClock {
    ReplayGameClock::new(
        20,
        Some(GameClockImage::Held {
            game_ticks: 8,
            held_since: Some(9),
        }),
    )
    .unwrap()
}

fn change(tick: u64, next_sequence: u64) -> Delta {
    Delta {
        tick,
        next_sequence,
        ..Default::default()
    }
}

fn fold(game: &mut ReplayGameClock, replay: Replay, lo: u64, hi: u64, changes: &[Delta]) -> Replay {
    let entries = changes
        .iter()
        .cloned()
        .map(|delta| JournalEntry::FluidTicks { delta })
        .collect();
    let frames = [(lo, hi, entries)];
    game.observe_batches(&frames, false).unwrap();
    let mut replay = apply_batch_images_with_clock(
        replay,
        &frames,
        game,
        &TEST_BLOCKS,
        crate::dimensions::Dimension::Overworld,
    );
    advance_replay_clocks_with_clock(&mut replay, game, hi - 8, false);
    replay
}

#[test]
fn distinct_held_anchors_survive_one_frame_or_repeated_recovery() {
    let mut urgent = row(2, 12);
    urgent.priority = -2;
    let mut flowing = row(3, 12);
    flowing.fluid = mc_data::Identifier::parse("minecraft:flowing_water").unwrap();
    // 25 replaces the old second deadline with the same logical identity,
    // but with a fresh sequence. 27 adds work already overdue at admission.
    let changes = [
        Delta {
            added: vec![urgent.clone(), flowing.clone()],
            ..change(22, 4)
        },
        Delta {
            removed: vec![1],
            added: vec![row(4, 16)],
            ..change(25, 5)
        },
        Delta {
            added: vec![row(5, 1)],
            ..change(27, 6)
        },
    ];
    let once = fold(&mut clock(), base(), 21, 29, &changes);
    validate_replay(&once).unwrap();
    urgent.deadline = 19;
    flowing.deadline = 19;
    assert_eq!(
        once.fluid_ticks,
        FluidTicksImage {
            due: vec![row(5, 3), urgent, row(0, 19), flowing, row(4, 20)],
            covered: vec![[0, 0], [1, 0]],
            next_sequence: 6,
        }
    );
    let mut game = clock();
    let split = fold(&mut game, base(), 21, 25, &changes[..2]);
    validate_replay(&split).unwrap();
    let split = fold(&mut game, split, 26, 26, &[]);
    let mut split = fold(&mut game, split, 27, 29, &changes[2..]);
    validate_replay(&split).unwrap();
    assert_eq!(split.fluid_ticks, once.fluid_ticks);
    advance_replay_clocks_with_clock(&mut split, &game, 21, false);
    validate_replay(&split).unwrap();
    assert_eq!(split.fluid_ticks, once.fluid_ticks);
}

#[test]
fn malformed_intermediate_changes_cannot_be_hidden_by_a_later_removal() {
    let remove = Delta {
        removed: vec![2],
        ..change(25, 3)
    };
    for (expected, changes) in [
        ("new boundary", vec![change(21, 3)]),
        ("new boundary", vec![change(30, 3)]),
        ("new boundary", vec![change(23, 3), change(23, 4)]),
        ("new boundary", vec![change(24, 3), change(23, 4)]),
        (
            "reused",
            vec![Delta {
                removed: vec![1],
                added: vec![row(1, 25)],
                ..change(22, 3)
            }],
        ),
        ("regressed", vec![change(22, 3), change(23, 2)]),
        ("absent sequence", vec![remove.clone()]),
        (
            "absent sequence",
            vec![Delta {
                removed: vec![0, 0],
                ..change(22, 2)
            }],
        ),
        (
            "conflicting coverage",
            vec![Delta {
                covered: vec![[1, 0]],
                retired: vec![[1, 0]],
                ..change(22, 2)
            }],
        ),
        (
            "invalid retirement",
            vec![Delta {
                retired: vec![[0, 0]],
                ..change(22, 2)
            }],
        ),
        (
            "invalid retirement",
            vec![Delta {
                retired: vec![[2, 0]],
                ..change(22, 2)
            }],
        ),
        (
            "duplicate or unordered",
            vec![Delta {
                retired: vec![[1, 0], [1, 0]],
                ..change(22, 2)
            }],
        ),
        (
            "duplicate tick identity",
            vec![
                Delta {
                    added: vec![row(2, 12)],
                    ..change(22, 3)
                },
                remove.clone(),
            ],
        ),
        (
            "overflows",
            vec![
                Delta {
                    added: vec![row(2, u64::MAX)],
                    ..change(22, 3)
                },
                remove,
            ],
        ),
    ] {
        let replay = fold(&mut clock(), base(), 22, 29, &changes);
        let reason = validate_replay(&replay).unwrap_err().to_string();
        assert!(
            reason.contains("fluid_ticks:") && reason.contains(expected),
            "{changes:?}: {reason}"
        );
    }
    let rewind = fold(&mut clock(), base(), 20, 21, &[change(20, 3)]);
    let reason = validate_replay(&rewind).unwrap_err().to_string();
    assert!(reason.contains("after 20"), "{reason}");
}

#[test]
fn retiring_an_empty_column_requires_a_projected_empty_checkpoint() {
    let retire = |key| Delta {
        retired: vec![key],
        ..change(22, 2)
    };
    let mut skipped = base();
    skipped.fluid_tail = super::Tail::from_checkpoint(&[[1, 0]].into());
    for (input, first, key) in [
        (skipped, change(21, 2), [1, 0]),
        (
            base(),
            Delta {
                covered: vec![[2, 0]],
                ..change(21, 2)
            },
            [2, 0],
        ),
        (
            base(),
            Delta {
                removed: vec![0, 1],
                ..change(21, 2)
            },
            [0, 0],
        ),
    ] {
        let result = fold(&mut clock(), input, 21, 22, &[first, retire(key)]);
        let reason = validate_replay(&result).unwrap_err().to_string();
        assert!(reason.contains("invalid retirement"), "{key:?}: {reason}");
    }
    let once = fold(&mut clock(), base(), 21, 22, &[retire([1, 0])]);
    validate_replay(&once).unwrap();
    assert_eq!(once.fluid_ticks.covered, [[0, 0]]);
}
