//! Terrain-work reach (owner D7/D45, 2026-11-19). Inside the settlement terrain
//! is no refusal reason: the builder levels, digs, fills or cuts as deep and as
//! high as it can actually reach. **One rule serves lot acceptance and the
//! builder executor:** a fill cell under the floor and a hillside cell above the
//! authored roof are worked from a *stand* outside the footprint, walked from
//! the door step, and a lot is accepted only when every such cell has one.
use std::collections::{HashMap, VecDeque};

use crate::boundary::BlockPos;
use crate::plugin_structures::settlement_builds as executor;
use crate::settlements::SettlementId;
use crate::tick::TickState;

/// Distance from a builder's feet to a terrain cell it fills or cuts. Placement
/// of authored cells keeps its own reach (`villager::building::REACH`); terrain
/// is worked from outside the footprint, so a deep shaft or a tall hillside needs
/// a longer arm than a wall does.
pub(crate) const TERRAIN_REACH: f64 = 64.0;
/// A stand's arrival tolerance and rounding, kept out of the acceptance reach.
const ARRIVAL: f64 = 1.0;
/// Columns around the footprint a builder may stand on.
const RING: i32 = 6;
/// A villager's body: half width and height.
pub(crate) const VILLAGER: (f64, f64) = (0.3, 1.95);

/// A cell of the lot's footprint columns below its floor row or above its roof:
/// the terrain work this module owns. Authored cells keep the perimeter rule.
pub(crate) fn terrain_cell(origin: [i32; 3], size: [u8; 3], at: [i32; 3]) -> bool {
    (0..3)
        .step_by(2)
        .all(|axis| (origin[axis]..origin[axis] + i32::from(size[axis])).contains(&at[axis]))
        && (at[1] < origin[1] || at[1] >= origin[1] + i32::from(size[1]))
}

/// Chebyshev distance from a column to the footprint (0 inside it).
fn distance(origin: [i32; 3], size: [u8; 3], x: i32, z: i32) -> i32 {
    let gap = |value: i32, min: i32, len: u8| {
        (min - value).max(value - (min + i32::from(len) - 1)).max(0)
    };
    gap(x, origin[0], size[0]).max(gap(z, origin[2], size[2]))
}

/// A dry, lava-safe feet cell the body can stand in.
fn standable(state: &TickState, at: [i32; 3], body: (f64, f64)) -> bool {
    let [x, y, z] = at;
    crate::settlements::allocator::standing(
        &state.world,
        &state.registry,
        BlockPos { x, y, z },
        body.0,
        body.1,
    )
    .is_some()
        && [y, y + 1].into_iter().all(|row| {
            state
                .world
                .physics_block_at(x, row, z)
                .is_some_and(|block| !super::liquid::has_fluid(state, block))
        })
        && super::liquid::stand_safe(state, at)
}

/// The stand reached from feet height `from` by one villager step (up one, down
/// three) into column `x`, `z`.
fn step(state: &TickState, x: i32, z: i32, from: i32, body: (f64, f64)) -> Option<i32> {
    [0, 1, -1, -2, -3]
        .into_iter()
        .map(|dy| from + dy)
        .find(|&y| standable(state, [x, y, z], body))
}

/// Every stand a builder can walk to from the door step: feet cells outside the
/// footprint (two or more columns away, so the body never straddles it), at most
/// `RING` columns out, outside every other project's site. `door` is the column
/// outside the lot's door; with none the walk starts from every column two away.
pub(crate) fn stands(
    state: &TickState,
    settlement: SettlementId,
    handle: &str,
    origin: [i32; 3],
    size: [u8; 3],
    door: Option<[i32; 2]>,
    body: (f64, f64),
) -> Vec<[i32; 3]> {
    let mut seen: HashMap<(i32, i32), i32> = HashMap::new();
    let mut queue = VecDeque::new();
    let seeds: Vec<(i32, i32)> = match door {
        Some([x, z]) => vec![(x, z)],
        None => (origin[0] - 2..origin[0] + i32::from(size[0]) + 2)
            .flat_map(|x| (origin[2] - 2..origin[2] + i32::from(size[2]) + 2).map(move |z| (x, z)))
            .filter(|&(x, z)| distance(origin, size, x, z) == 2)
            .collect(),
    };
    for (x, z) in seeds {
        // The street beside the door lies within a few blocks of the floor.
        let Some(y) = [1, 2, 3, 0, -1, -2, -3, -4]
            .into_iter()
            .map(|dy| origin[1] + dy)
            .find(|&y| standable(state, [x, y, z], body))
        else {
            continue;
        };
        if seen.insert((x, z), y).is_none() {
            queue.push_back((x, z));
        }
    }
    while let Some((x, z)) = queue.pop_front() {
        let y = seen[&(x, z)];
        for (nx, nz) in [(x + 1, z), (x - 1, z), (x, z + 1), (x, z - 1)] {
            let ring = distance(origin, size, nx, nz);
            if seen.contains_key(&(nx, nz)) || !(1..=RING).contains(&ring) {
                continue;
            }
            if let Some(ny) = step(state, nx, nz, y, body) {
                seen.insert((nx, nz), ny);
                queue.push_back((nx, nz));
            }
        }
    }
    let mut stands: Vec<[i32; 3]> = seen
        .into_iter()
        .filter(|&((x, z), _)| distance(origin, size, x, z) >= 2)
        .map(|((x, z), y)| [x, y, z])
        .filter(|at| {
            !executor::body_in_other_site(
                state,
                settlement,
                handle,
                [
                    f64::from(at[0]) + 0.5,
                    f64::from(at[1]),
                    f64::from(at[2]) + 0.5,
                ],
                body.0,
                body.1,
            )
        })
        .collect();
    stands.sort_unstable();
    stands
}

/// Whether a builder standing at `stand` can work `cell`, with the arrival slack
/// an acceptance keeps.
pub(crate) fn within_reach(stand: [i32; 3], cell: [i32; 3]) -> bool {
    distance_to(
        [
            f64::from(stand[0]) + 0.5,
            f64::from(stand[1]),
            f64::from(stand[2]) + 0.5,
        ],
        cell,
    ) <= TERRAIN_REACH - ARRIVAL
}

/// Distance from a body's feet to the centre of a cell.
pub(crate) fn distance_to(feet: [f64; 3], cell: [i32; 3]) -> f64 {
    ((feet[0] - f64::from(cell[0]) - 0.5).powi(2)
        + (feet[1] - f64::from(cell[1])).powi(2)
        + (feet[2] - f64::from(cell[2]) - 0.5).powi(2))
    .sqrt()
}

/// The first of these cells a lot's builder could not work from any stand, if
/// any. Both ends of a column's terrain work stand for the cells between them:
/// the reach is a ball, so what is within it at both ends is within it between.
pub(crate) fn unreachable(
    state: &TickState,
    settlement: SettlementId,
    origin: [i32; 3],
    size: [u8; 3],
    door: Option<[i32; 2]>,
    extremes: &[[i32; 3]],
) -> Option<[i32; 3]> {
    if extremes.is_empty() {
        return None;
    }
    let stands = stands(state, settlement, "", origin, size, door, VILLAGER);
    extremes
        .iter()
        .copied()
        .find(|&cell| !stands.iter().any(|&stand| within_reach(stand, cell)))
}
