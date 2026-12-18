//! MEET ends in a gathering area, not at a shared body position. Only an
//! actual overlap can start a short walk to another spot in that area.

use super::*;

const RADIUS: u32 = 6;

fn inside(cell: BlockPos, bell: BlockPos) -> bool {
    cell.x
        .abs_diff(bell.x)
        .saturating_add(cell.y.abs_diff(bell.y))
        .saturating_add(cell.z.abs_diff(bell.z))
        <= RADIUS
}

fn eligible(state: &TickState, slot: EntitySlot, v: &VillagerState, bell: BlockPos) -> bool {
    v.activity == Activity::Meet
        && v.age >= 0
        && v.meeting_point == Some(bell)
        && v.navigation_target.is_none_or(|target| target == bell)
        && v.meeting_point_dimension == state.dimension.name()
        && state.tick >= v.panic_until
        && !v.sleeping
        && v.seat.is_none()
        && !v.wandering
        && v.conversion_time.is_none()
        && state.entities.body(slot).alive
        && !state.entities.row(slot).controls.no_ai
        && state.entities.ground(slot)
        && state
            .villager_pois
            .merchants
            .binary_search(&state.entities.body(slot).id)
            .is_err()
        && crate::mounts::vehicle(state, state.entities.body(slot).id).is_none()
}

// Check the actual box as well as the supported centre: a resident can
// straddle the edge of a ford or stand on the lip of the next lower cell.
fn mobile(state: &TickState, slot: EntitySlot, v: &VillagerState, bell: BlockPos) -> bool {
    eligible(state, slot, v, bell)
        && !wet(state, slot)
        && dry(state, slot, at(state.entities.pos(slot)))
}

fn reservation(v: &VillagerState, bell: BlockPos, tick: u64) -> Option<BlockPos> {
    if v.route_owner == RouteOwner::Meeting
        && v.navigation_target == Some(bell)
        && tick < v.navigation_repath_at
    {
        v.navigation_path.first().copied()
    } else {
        None
    }
}

fn overlaps(state: &TickState, slot: EntitySlot, pos: [f64; 3], other: EntitySlot) -> bool {
    let b = state.entities.body(other);
    if slot == other
        || !b.alive
        || !matches!(b.kind, EntityKind::Mob { .. } | EntityKind::Player { .. })
    {
        return false;
    }
    let a = state.entities.body(slot);
    let p = state.entities.pos(other);
    let width = a.half_width + b.half_width;
    (pos[0] - p[0]).abs() < width
        && (pos[2] - p[2]).abs() < width
        && pos[1] < p[1] + b.height
        && p[1] < pos[1] + a.height
}

fn must_yield(state: &TickState, slot: EntitySlot, bell: BlockPos) -> bool {
    let pos = state.entities.pos(slot);
    let range = state.entities.body(slot).half_width + state.entities.max_half_width();
    // A resident already at rest keeps its place even when the newcomer has
    // a smaller ID. Simultaneous arrivals and coincident idle bodies tie by ID,
    // never by dense slot or visitor order. We only steer our own body.
    let priority = |s| (state.entities.vel(s) != [0.0; 3], state.entities.body(s).id);
    bodies_near(state, pos, range, false).any(|other| {
        overlaps(state, slot, pos, other)
            && state
                .entities
                .row(other)
                .villager
                .as_deref()
                .is_none_or(|v| {
                    (reservation(v, bell, state.tick).is_none() && priority(other) < priority(slot))
                        || !mobile(state, other, v, bell)
                })
    })
}

// Only level, active, dry cells. `standing` alone also permits a shallow ford.
fn dry(state: &TickState, slot: EntitySlot, cell: BlockPos) -> bool {
    let b = state.entities.body(slot);
    state
        .world
        .is_active(cell.x.div_euclid(16), cell.z.div_euclid(16))
        && standing(&state.world, &state.registry, cell, b.half_width, b.height).is_some_and(|p| {
            p[1] == state.entities.pos(slot)[1]
                && navigation::clear_body(&state.world, &state.registry, p, b.half_width, b.height)
        })
}

// Centred neighbours can both be clear while a thin shape (a trapdoor,
// for example) blocks their shared edge. Never plan to open it or jump it.
fn clear_edge(state: &TickState, slot: EntitySlot, from: [f64; 3], to: BlockPos) -> bool {
    let b = state.entities.body(slot);
    let end = centre(to);
    let mid = [
        (from[0] + end[0]) * 0.5,
        state.entities.pos(slot)[1],
        (from[2] + end[2]) * 0.5,
    ];
    navigation::clear_body(&state.world, &state.registry, mid, b.half_width, b.height)
}

#[derive(PartialEq)]
enum Spot {
    Free,
    // Arriving villagers can walk past one another, but cannot stop here.
    Taken,
    Blocked,
}

fn spot(state: &TickState, slot: EntitySlot, bell: BlockPos, cell: BlockPos) -> Spot {
    if !dry(state, slot, cell) {
        return Spot::Blocked;
    }
    let mut pos = centre(cell);
    pos[1] = state.entities.pos(slot)[1];
    let mut result = Spot::Free;
    // A reservation may belong to someone still on the opposite side of the
    // bell. Inspect just the indexed plaza, including bodies across its rim.
    let range = f64::from(RADIUS)
        + 0.5
        + state.entities.body(slot).half_width
        + state.entities.max_half_width();
    for other in bodies_near(state, centre(bell), range, false) {
        if slot == other {
            continue;
        }
        let v = state.entities.row(other).villager.as_deref();
        let goal = v.and_then(|v| reservation(v, bell, state.tick));
        let occupied = overlaps(state, slot, pos, other);
        // Probe footing and trade eligibility only for an actual contact
        // or a claim on this cell, not every walker in the plaza.
        if !occupied && goal != Some(cell) {
            continue;
        }
        if !v.is_some_and(|v| mobile(state, other, v, bell)) {
            if occupied {
                return Spot::Blocked;
            }
        } else if goal.is_none() || goal == Some(cell) {
            result = Spot::Taken;
        }
    }
    result
}

/// Only expand *occupied* places. The first free cardinal neighbour in
/// breadth-first order is the nearest stand, with fixed coordinate tie breaks.
/// Even a completely full level has only 1 + 2r(r+1) cells. No heap search,
/// chunk load, or second allowance; each expansion spends a normal brain node.
fn choose(state: &mut TickState, slot: EntitySlot, v: &mut VillagerState, bell: BlockPos) {
    const CELLS: usize = (1 + 2 * RADIUS * (RADIUS + 1)) as usize;
    let pos = state.entities.pos(slot);
    let start = at(pos);
    let mut queue = [(start, 0usize); CELLS];
    let mut seen = [0u16; 2 * RADIUS as usize + 1];
    let mut visit = |cell: BlockPos| {
        let row = &mut seen[(cell.x - bell.x + RADIUS as i32) as usize];
        let bit = 1 << (cell.z - bell.z + RADIUS as i32);
        let new = *row & bit == 0;
        *row |= bit;
        new
    };
    visit(start);
    let mut len = 1;
    let mut index = 0;
    while index < len
        && state
            .tick_budget
            .try_charge(state.dimension, Consumer::Brain, Kind::PathNode, 1)
    {
        let (here, _) = queue[index];
        for (dx, dz) in [(-1, 0), (0, -1), (0, 1), (1, 0)] {
            let cell = BlockPos {
                x: here.x + dx,
                z: here.z + dz,
                ..here
            };
            if !inside(cell, bell) || !clear_edge(state, slot, centre(here), cell) || !visit(cell) {
                continue;
            }
            match spot(state, slot, bell, cell) {
                Spot::Blocked => continue,
                Spot::Taken => {
                    queue[len] = (cell, index);
                    len += 1;
                }
                Spot::Free => {
                    v.navigation_path.push(cell);
                    while index != 0 {
                        let (via, parent) = queue[index];
                        v.navigation_path.push(via);
                        index = parent;
                    }
                    // Align off-axis starts before turning into a narrow lane.
                    let first = *v.navigation_path.last().unwrap();
                    if (first.x == start.x && pos[0] != centre(start)[0])
                        || (first.z == start.z && pos[2] != centre(start)[2])
                    {
                        v.navigation_path.push(start);
                    }
                    return;
                }
            }
        }
        index += 1;
    }
}

/// No round-robin searches in motion-only ticks. Recheck the actual destination
/// and the next leg live: an unloaded neighbour outside the walk is irrelevant.
pub(super) fn can_follow(state: &TickState, slot: EntitySlot, v: &VillagerState) -> bool {
    let (Some(bell), Some(&goal)) = (v.navigation_target, v.navigation_path.first()) else {
        return false;
    };
    let pos = state.entities.pos(slot);
    let next = v.navigation_path.iter().rev().copied().find(|&cell| {
        let end = centre(cell);
        (pos[0] - end[0]).powi(2) + (pos[2] - end[2]).powi(2) >= 1e-12
    });
    mobile(state, slot, v, bell)
        && inside(at(pos), bell)
        && inside(goal, bell)
        && spot(state, slot, bell, goal) == Spot::Free
        && next.is_none_or(|cell| {
            manhattan_step(at(pos), cell)
                && clear_edge(state, slot, pos, cell)
                && (cell == goal || spot(state, slot, bell, cell) != Spot::Blocked)
        })
}

fn manhattan_step(here: BlockPos, next: BlockPos) -> bool {
    here.y == next.y
        && here
            .x
            .abs_diff(next.x)
            .saturating_add(here.z.abs_diff(next.z))
            <= 1
}

pub(super) fn stop(v: &mut VillagerState) {
    v.navigation_path.clear();
    v.navigation_target = None;
    v.navigation_chunks.clear();
    v.navigation_search_failed = false;
    v.route_owner = RouteOwner::Directed;
}

/// The bell remains the POI. Only the existing transient route holds the
/// chosen place (its first, i.e. final, waypoint) or a failed-choice deadline.
pub(super) fn arrived(
    state: &mut TickState,
    slot: EntitySlot,
    v: &mut VillagerState,
    target: Option<BlockPos>,
    scheduled: Activity,
) -> bool {
    if scheduled != Activity::Meet && v.route_owner != RouteOwner::Meeting {
        return false;
    }
    let committed = v.route_owner == RouteOwner::Meeting
        && scheduled == Activity::Meet
        && target == v.navigation_target
        && state.tick < v.navigation_repath_at;
    if committed && can_follow(state, slot, v) {
        return true;
    }
    let meeting = v.meeting_point.filter(|&bell| {
        if scheduled != Activity::Meet
            || target != Some(bell)
            || v.meeting_point_dimension != state.dimension.name()
        {
            return false;
        }
        let here = at(state.entities.pos(slot));
        let b = state.entities.body(slot);
        inside(here, bell)
            && !wet(state, slot)
            && standing(&state.world, &state.registry, here, b.half_width, b.height).is_some()
    });
    let Some(bell) = meeting else {
        if v.route_owner == RouteOwner::Meeting {
            stop(v);
        }
        return false;
    };
    if committed && v.navigation_path.is_empty() {
        return true;
    }
    stop(v);
    // Arrival already proved !wet. Only sample dry footing on contact.
    if eligible(state, slot, v, bell)
        && must_yield(state, slot, bell)
        && dry(state, slot, at(state.entities.pos(slot)))
    {
        v.navigation_target = Some(bell);
        choose(state, slot, v, bell);
        if !v.navigation_path.is_empty() {
            // Capture physical revisions once, without door capability.
            // A missing halo prevents reuse but not live, safe local steps.
            capture_route(state, v, state.entities.pos(slot), false);
        }
        v.route_owner = RouteOwner::Meeting;
        // A sealed plaza waits for the ordinary repath deadline. A successful
        // walk has time for each one-block leg even across the whole plaza.
        v.navigation_repath_at = state.tick + 40 + 7 * v.navigation_path.len() as u64;
    }
    true
}
