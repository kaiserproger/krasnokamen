//! Survey from the inside street. Keep the grade of both faces of a joint;
//! the front uses physical, not proposed, masonry to cross that joint.
use super::*;
use construction::preparation::terrain;

#[path = "layout_perimeter_front.rs"]
mod front;

const WALL_HEIGHT: i32 = 3;
const GATE_HEIGHT: i32 = 4;

/// The landing and short outward bends use the same interior stands as the
/// original wall. Neither the worker nor its route stands on the new support.
fn foot([ax, _, az]: [i32; 3], [x, z]: [i32; 2]) -> [i32; 2] {
    [x.clamp(ax - RING, ax + RING), z.clamp(az - RING, az + RING)]
}

fn approaches(anchor: [i32; 3], at: [i32; 2]) -> [[i32; 2]; 4] {
    let [x, z] = foot(anchor, at);
    [1, 2, 3, 4].map(|step| inward(anchor, x, z, step))
}

/// The two shoulders beside an ordinary wall column. An outward detour around
/// an occupied building may find both covered, so it can use the whole street
/// section inside the ring instead.
fn approach_count(anchor: [i32; 3], at: [i32; 2], wide: bool) -> usize {
    if wide && at != foot(anchor, at) { 4 } else { 2 }
}

fn reached(
    network: &Network<'_>,
    sites: &[ScriptWorldBounds],
    [x, z]: [i32; 2],
) -> Option<terrain::Stand> {
    let y = network.cells[*network.index.get(&(x, z))?][1];
    terrain::work_stand(network.state, sites, [x, y + 1, z])
}

/// A street step must also admit the jump back out with a fresh load.
pub(super) fn step(state: &TickState, from: [i32; 3], to: [i32; 3]) -> bool {
    let feet = |[x, y, z]: [i32; 3]| terrain::standing(state, [x, y + 1, z]);
    let (Some(a), Some(b)) = (feet(from), feet(to)) else {
        return false;
    };
    let edge = |a, b| {
        crate::tick::navigation::walk_edge(
            &state.world,
            &state.registry,
            a,
            b,
            terrain::BODY.0,
            terrain::BODY.1,
            true,
        )
    };
    edge(a, b) && edge(b, a)
}

/// Do not repeat the street walk for each block of an ordinary wall. A ledge
/// separating the two possible stands is ambiguous: only the reached side is
/// a target. The cell, not the bell, centres the local search on a hillside.
pub(super) fn stand(
    state: &TickState,
    record: &SettlementRecord,
    project: &Project,
    next: [i32; 3],
) -> Option<[i32; 3]> {
    let sites = executor::other_sites(state, record.id, &project.structure);
    let at = [next[0], next[2]];
    let columns = approaches(record.anchor, at);
    let count = approach_count(record.anchor, at, project.blueprint == PERIMETER);
    let mut candidates = columns[..count].iter().copied().filter_map(|[x, z]| {
        let reach = terrain::REACH as i32;
        let band = next[1] - reach - 1..=next[1] + reach - 1;
        let Column::Ground { y, .. } = sample_area(state, record, x, z, false, Some(band), None)
        else {
            return None;
        };
        let stand = terrain::work_stand(state, &sites, [x, y + 1, z])?;
        terrain::works(&stand, next).then_some(stand.cell)
    });
    let first = candidates.next()?;
    let Some(other) = candidates.next() else {
        return Some(first);
    };
    if first[1] == other[1]
        || (first[1].abs_diff(other[1]) == 1
            && step(
                state,
                [first[0], first[1] - 1, first[2]],
                [other[0], other[1] - 1, other[2]],
            ))
    {
        return Some(first);
    }
    let network = Network::build(state, record, Walk::Interior, None);
    columns[..count].iter().copied().find_map(|column| {
        let stand = reached(&network, &sites, column)?;
        terrain::works(&stand, next).then_some(stand.cell)
    })
}

#[derive(Clone, Copy)]
struct Grade {
    ground: i32,
    level: i32,
    stand: terrain::Stand,
    exit: Option<Exit>,
}

#[derive(Clone, Copy)]
struct Exit {
    sill: i32,
    outside: [i32; 3],
}

fn footing(state: &TickState, block: u32) -> bool {
    construction::excavatable(state, block)
        || block == state.registry.states.cobblestone
        || block_path(state, block) == Some("dirt_path")
}

/// A one-cell shelf over a cliff is not an exit. Require two dry outside
/// stands, level passage under the lintel, and a step back from the second
/// stand. Only fill a shallow dip in the first one; never cut a bank. The
/// interior street supplies the level at which a gate becomes admissible.
fn gate_exit(
    network: &Network<'_>,
    sites: &[ScriptWorldBounds],
    [x, z]: [i32; 2],
    ground: i32,
    stand: terrain::Stand,
) -> Option<Exit> {
    let (state, record) = (network.state, network.record);
    let [ix, sill, iz] = [stand.cell[0], stand.cell[1] - 1, stand.cell[2]];
    if [ix, iz] != inward(record.anchor, x, z, 1)
        || !(0..=2).contains(&(sill - ground))
        || !footing(state, state.world.physics_block_at(ix, sill, iz)?)
    {
        return None;
    }
    let landing = |step, hint| {
        let [u, v] = inward(record.anchor, x, z, step);
        let Column::Ground { y, .. } = sample_near(state, record, u, v, false, Some(hint)) else {
            return None;
        };
        if !footing(state, state.world.physics_block_at(u, y, v)?) {
            return None;
        }
        terrain::work_stand(state, sites, [u, y + 1, v])?;
        Some([u, y, v])
    };
    let outside @ [ox, low, oz] = landing(-1, sill)?;
    let beyond @ [bx, far, bz] = landing(-2, sill)?;
    if !(0..=2).contains(&(sill - low)) || far.abs_diff(sill) > 1 {
        return None;
    }
    if low == sill {
        if !step(state, outside, beyond) {
            return None;
        }
    } else if building_buffer(record, [ox, oz], [ox, oz])
        || !record.contains(outside)
        || !record.contains([ox, sill, oz])
        || !terrain::works(&stand, [ox, low + 1, oz])
        || record.buildings.values().any(|b| {
            b.natural_zone
                && (b.bounds.min[0]..=b.bounds.max[0]).contains(&ox)
                && (b.bounds.min[2]..=b.bounds.max[2]).contains(&oz)
                && b.bounds.min[1] <= sill
                && low < b.bounds.max[1]
        })
    {
        return None;
    }
    // For a raised landing the future support isn't in the world yet. Check
    // the whole swept space above both steps, including jump clearance.
    let head = sill.max(far) + if sill == far { 2 } else { 3 };
    for [u, y0, v] in [outside, [bx, far, bz]] {
        for y in y0 + 1..=head {
            if state.block_entities.contains_key(&(u, y, v))
                || !construction::clearable(state, state.world.physics_block_at(u, y, v)?)
            {
                return None;
            }
        }
    }
    Some(Exit { sill, outside })
}

/// Follow continuous natural ground up from the road, or find support below
/// it. Never promote a roof, a post, a flower, or an old strip of masonry to
/// terrain. Existing wall blocks are matched against the finished profile.
fn grade(
    network: &Network<'_>,
    sites: &[ScriptWorldBounds],
    span: Span,
    [x, z]: [i32; 2],
) -> Option<Grade> {
    let (state, record) = (network.state, network.record);
    let anchor = record.anchor;
    if building_buffer(record, [x, z], [x, z]) {
        return None;
    }
    let doorway = x == anchor[0] || z == anchor[2];
    let columns = approaches(anchor, [x, z]);
    let count = approach_count(anchor, [x, z], true);
    let stand = columns[..count]
        .iter()
        .copied()
        .find_map(|column| reached(network, sites, column))?;
    let road = stand.cell[1] - 1;
    let block = |y| state.world.physics_block_at(x, y, z);
    let substrate = |id| {
        construction::excavatable(state, id)
            || (span.kind == GATE && block_path(state, id) == Some("dirt_path"))
    };
    let mut ground = road;
    if substrate(block(ground)?) {
        while substrate(block(ground + 1)?) {
            ground += 1;
            if !terrain::works(&stand, [x, ground + WALL_HEIGHT, z]) {
                return None;
            }
        }
    } else {
        while !substrate(block(ground)?) {
            if !terrain::works(&stand, [x, ground, z]) {
                return None;
            }
            ground -= 1;
        }
    }
    let mut level = ground.max(road);
    let exit = if doorway {
        Some(gate_exit(network, sites, [x, z], ground, stand)?)
    } else {
        // An outside bank is a second take-off surface, including at a
        // corner. Do not count a previous return wall as a new bank.
        for [dx, dz] in COMPASS {
            if (x - anchor[0]) * dx + (z - anchor[2]) * dz < RING {
                continue;
            }
            let bank = |y| state.world.physics_block_at(x + dx, y, z + dz);
            let mut high = road;
            while bank(high + 1).is_some_and(|block| construction::excavatable(state, block)) {
                high += 1;
                if !terrain::works(&stand, [x, high + WALL_HEIGHT, z]) {
                    return None;
                }
            }
            level = level.max(high);
        }
        None
    };
    Some(Grade {
        ground,
        level,
        stand,
        exit,
    })
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Phase {
    Missing,
    Standing,
    Joined,
}

#[derive(Clone, Copy)]
struct Profile {
    ground: i32,
    top: i32,
    exit: Option<Exit>,
    phase: Phase,
}

fn facing_out(anchor: [i32; 3], [x, z]: [i32; 2]) -> &'static str {
    if x == anchor[0] {
        if z < anchor[2] { "north" } else { "south" }
    } else if x < anchor[0] {
        "west"
    } else {
        "east"
    }
}

/// Open and closed pairs both belong to the gate. A lone half needs an
/// exact paid witness; transverse or unrelated panels are not a crossing.
fn door_present(
    state: &TickState,
    record: &SettlementRecord,
    [x, z]: [i32; 2],
    sill: i32,
) -> Option<bool> {
    let lower = state.world.physics_block_at(x, sill + 1, z)?;
    let upper = state.world.physics_block_at(x, sill + 2, z)?;
    let missing = [lower, upper].map(|id| construction::clearable(state, id));
    if missing == [true, true] {
        return Some(false);
    }
    let present = missing == [false, false];
    let [lower, upper] = if present {
        [lower, upper]
    } else {
        let saved = executor::perimeter::original_pair(state, record.id, [x, sill + 1, z])?;
        if (!missing[0] && lower != saved[0]) || (!missing[1] && upper != saved[1]) {
            return None;
        }
        saved
    };
    if !crate::tick::navigation::interactable_door(&state.registry, lower) {
        return None;
    }
    let blocks = &state.registry.blocks;
    let a = blocks.by_id(mc_world::BlockStateId(lower))?;
    let b = blocks.by_id(mc_world::BlockStateId(upper))?;
    let facing = facing_out(record.anchor, [x, z]);
    (a.block.raw_id == b.block.raw_id
        && a.properties
            .iter()
            .any(|(k, v)| k == "facing" && v == facing)
        && a.properties.iter().zip(&b.properties).all(|(lo, hi)| {
            if lo.0 == "half" {
                lo.1 == "lower" && hi.1 == "upper"
            } else {
                lo == hi
            }
        }))
    .then_some(present)
}

fn neighbours([x, z]: [i32; 2]) -> [[i32; 2]; 4] {
    COMPASS.map(|[dx, dz]| [x + dx, z + dz])
}

/// Each joint overlaps by the full wall height on the high side. Check the
/// complete stack before emitting even its first cut or charging a block.
fn profile(
    state: &TickState,
    record: &SettlementRecord,
    grades: &HashMap<[i32; 2], Grade>,
    span: Span,
    [x, z]: [i32; 2],
) -> Option<Profile> {
    let grade = grades.get(&[x, z])?;
    let height = if span.kind == GATE {
        GATE_HEIGHT
    } else {
        WALL_HEIGHT
    };
    let mut top = grade.level + height;
    for neighbour in neighbours([x, z]) {
        if let Some(other) = grades.get(&neighbour) {
            top = top.max(other.level + WALL_HEIGHT);
        }
    }
    let ground = grade.ground;
    if !record.contains([x, ground, z])
        || !record.contains([x, top, z])
        || !terrain::works(&grade.stand, [x, ground + 1, z])
        || !terrain::works(&grade.stand, [x, top, z])
        || state.block_entities.contains_key(&(x, ground, z))
        || record.buildings.values().any(|building| {
            building.natural_zone
                && (building.bounds.min[0]..=building.bounds.max[0]).contains(&x)
                && (building.bounds.min[2]..=building.bounds.max[2]).contains(&z)
                && building.bounds.min[1] <= top
                && ground <= building.bounds.max[1]
        })
    {
        return None;
    }
    let mut phase = Phase::Standing;
    if let Some(exit) = grade.exit {
        let present = door_present(state, record, [x, z], exit.sill)?;
        if !present || exit.outside[1] != exit.sill {
            phase = Phase::Missing;
        }
    }
    for y in ground + 1..=top {
        if state.block_entities.contains_key(&(x, y, z)) {
            return None;
        }
        if grade
            .exit
            .is_some_and(|e| (e.sill + 1..=e.sill + 2).contains(&y))
        {
            continue;
        }
        let block = state.world.physics_block_at(x, y, z)?;
        if construction::clearable(state, block) {
            phase = Phase::Missing;
        } else if block != state.registry.states.cobblestone {
            return None;
        }
    }
    Some(Profile {
        ground,
        top,
        exit: grade.exit,
        phase,
    })
}

/// Only append the surveyed debt. Build order within the executor's Build
/// portion is stable: approach and sill, both jambs and lintel before door.
fn append(
    state: &TickState,
    [x, z]: [i32; 2],
    column: Profile,
    cells: &mut Vec<PlannedCell>,
) -> Option<()> {
    let mut stone = |at @ [u, y, v]: [i32; 3]| {
        let have = state.world.physics_block_at(u, y, v)?;
        if construction::clearable(state, have) {
            if !vacant(state, have) {
                cells.push(cleared(at, state.registry.states.air));
            }
            cells.push(paid(state, at, state.registry.states.cobblestone)?);
        }
        Some(())
    };
    if let Some(Exit {
        sill,
        outside: [u, low, v],
    }) = column.exit
    {
        for y in low + 1..=sill {
            stone([u, y, v])?;
        }
    }
    for y in column.ground + 1..=column.top {
        if !column
            .exit
            .is_some_and(|e| (e.sill + 1..=e.sill + 2).contains(&y))
        {
            stone([x, y, z])?;
        }
    }
    Some(())
}

fn append_door(
    state: &TickState,
    anchor: [i32; 3],
    [x, z]: [i32; 2],
    exit: Exit,
    cells: &mut Vec<PlannedCell>,
) -> Option<()> {
    let facing = facing_out(anchor, [x, z]);
    for upper in [false, true] {
        let y = exit.sill + 1 + i32::from(upper);
        let have = state.world.physics_block_at(x, y, z)?;
        if !construction::clearable(state, have) {
            continue;
        }
        let at = [x, y, z];
        if !vacant(state, have) {
            cells.push(cleared(at, state.registry.states.air));
        }
        let block = door(state, facing, upper)?;
        cells.push(if upper {
            free(at, block)
        } else {
            paid(state, at, block)?
        });
    }
    Some(())
}

impl Work {
    /// Keep the joined end and whole stacks only. Never split the initial
    /// abutment. Recompute the reservation from the surviving cells too.
    pub(in crate::settlements) fn shorten_masonry(
        &mut self,
        anchor: [i32; 3],
        kind: &str,
        held: bool,
    ) -> bool {
        let Some(last) = self.cells.last() else {
            return false;
        };
        let [x, _, z] = last.at;
        match kind {
            PERIMETER if (x - anchor[0]).abs().min((z - anchor[2]).abs()) > GATE_HALF => {}
            // Two missing flanks can straddle an independently reserved
            // old doorway. Split only lateral repairs, never a new gate.
            GATE if held
                && self
                    .cells
                    .iter()
                    .all(|c| c.at[0] != anchor[0] && c.at[2] != anchor[2]) => {}
            _ => return false,
        }
        let Some(end) = self
            .cells
            .iter()
            .rposition(|c| [c.at[0], c.at[2]] != [x, z])
        else {
            return false;
        };
        self.cells.truncate(end + 1);
        let Some(prefix) = work_of(std::mem::take(&mut self.cells)) else {
            return false;
        };
        *self = prefix;
        true
    }
}

pub(super) fn work<'a>(
    state: &'a TickState,
    record: &'a SettlementRecord,
) -> impl Iterator<Item = (&'static str, Work)> + 'a {
    front::Survey::new(state, record).work(state, record.anchor)
}
