//! Local repairs of a street's walking line. The live Network remains the
//! authority for access: a forecast never makes a lot, door or gate reachable.
use super::*;
use crate::tick::navigation;
use construction::preparation::{liquid, terrain};
use construction::relayout::{self, Tread};

const LEVEL: [i32; 2] = [0, 0];
const FACING: [&str; 4] = ["north", "east", "south", "west"];

/// The outermost *standing* cell of the building, and the direction out.
/// An inset entrance (e.g. the Farm) has an authored walk of its own.
#[derive(Clone, Copy)]
struct Exit {
    floor: [i32; 3],
    out: [i32; 2],
}

fn offset([x, y, z]: [i32; 3], [dx, dz]: [i32; 2], n: i32) -> [i32; 3] {
    [x + n * dx, y, z + n * dz]
}

fn door_at(state: &TickState, [x, y, z]: [i32; 3]) -> bool {
    [(1, "lower"), (2, "upper")].into_iter().all(|(dy, half)| {
        state
            .world
            .physics_block_at(x, y + dy, z)
            .is_some_and(|id| {
                navigation::interactable_door(&state.registry, id)
                    && state
                        .registry
                        .blocks
                        .by_id(mc_world::BlockStateId(id))
                        .is_some_and(|block| {
                            block
                                .properties
                                .iter()
                                .any(|(key, value)| key == "half" && value == half)
                        })
            })
    })
}

fn passage(state: &TickState, [x, y, z]: [i32; 3]) -> bool {
    (y..=y + 2).all(|row| {
        state
            .world
            .physics_block_at(x, row, z)
            .is_some_and(|block| !liquid::has_fluid(state, block))
    }) && terrain::standing(state, [x, y + 1, z]).is_some()
}

fn through(state: &TickState, from: [i32; 3], to: [i32; 3]) -> bool {
    from[1].abs_diff(to[1]) <= 1 && passage(state, to) && perimeter::step(state, from, to)
}

/// None means no recorded or physical door (a certified open work area).
/// Some(None) means a real entrance is obstructed; never fall back to a wall.
fn exit(network: &Network<'_>, building: &Building) -> Option<Option<Exit>> {
    let state = network.state;
    let (mut floor, out, lot) = if let Some((blueprint, origin, rotation)) =
        construction::placement(state, network.record.id, building)
    {
        let turn = Rotation::from_quarter_turns(rotation);
        let level = blueprint.level(building.level)?.rotated(turn);
        let mut floor = level.world(origin, level.entrance);
        floor[1] -= 1;
        if !door_at(state, floor)
            && level.blocks.iter().any(|(at, block)| {
                *at == level.entrance && navigation::interactable_door(&state.registry, block.0)
            })
        {
            return Some(None);
        }
        (
            floor,
            COMPASS[(front(blueprint)? + usize::from(rotation)) % 4],
            // The certified hull can end at the door. The street graph
            // starts beyond the whole rotated lot, including its porch.
            Some(terrain::Lot {
                origin,
                size: blueprint.footprint(turn),
            }),
        )
    } else {
        let bounds = building.bounds;
        // A player certificate does not store a facing. Only an actual door
        // on its outside wall can supply one, never a POI behind that wall.
        COMPASS.into_iter().find_map(|out| {
            let axis = usize::from(out[0] == 0) * 2;
            let across = 2 - axis;
            let face = if out[axis / 2] < 0 {
                bounds.min
            } else {
                bounds.max
            };
            (bounds.min[across]..=bounds.max[across]).find_map(|v| {
                let mut p = face;
                p[across] = v;
                (bounds.min[1] - 1..=bounds.max[1].min(bounds.min[1] + 3)).find_map(|y| {
                    p[1] = y;
                    door_at(state, p).then_some((p, out, None))
                })
            })
        })?
    };
    if !passage(state, floor) || !through(state, floor, offset(floor, out, -1)) {
        return Some(None);
    }
    loop {
        let next = offset(floor, out, 1);
        if !lot.is_some_and(|lot| lot.column(next[0], next[2])) {
            return Some(Some(Exit { floor, out }));
        }
        if !through(state, floor, next) {
            return Some(None);
        }
        floor = next;
    }
}

pub(super) fn door_access(network: &Network<'_>, building: &Building) -> Option<Option<usize>> {
    let Some(door) = exit(network, building)? else {
        return Some(None);
    };
    let [x, _, z] = offset(door.floor, door.out, 1);
    let Some(&landing) = network.index.get(&(x, z)) else {
        return Some(None);
    };
    if !through(network.state, door.floor, network.cells[landing]) {
        return Some(None);
    }
    if let Some(i) = network.street_index(x, z) {
        return Some(Some(i));
    }
    // Prefer the front across the verge. When it is obstructed, the landing
    // may still have a real, reached shoulder leading around the obstruction.
    let [fx, _, fz] = offset(door.floor, door.out, 2);
    if let Some(i) = network.street_index(fx, fz)
        && through(network.state, network.cells[landing], network.cells[i])
    {
        return Some(Some(i));
    }
    let mut i = landing;
    while network.parents[i] != SEED {
        let parent = network.parents[i];
        if !through(network.state, network.cells[i], network.cells[parent]) {
            return Some(None);
        }
        i = parent;
        let [x, _, z] = network.cells[i];
        if let Some(street) = network.street_index(x, z) {
            return Some(Some(street));
        }
    }
    Some(None)
}

/// Preserve the ordering of plaza seeds, but not the assumption that every
/// ledge within four columns is already connected to the bell. The anchor
/// is a survey reference, not a step: pick one dry start in the sampled
/// elevation band, then require actual connections from that start.
pub(super) fn plaza(network: &mut Network<'_>) {
    let [ax, ay, az] = network.record.anchor;
    let Some(first) = network
        .cells
        .iter()
        .enumerate()
        .take(9)
        .filter(|&(_, &[x, y, z])| {
            x.abs_diff(ax).max(z.abs_diff(az)) <= 1 && passage(network.state, [x, y, z])
        })
        .min_by_key(|&(_, &[x, y, z])| (y.abs_diff(ay - 1), x.abs_diff(ax) + z.abs_diff(az)))
        .map(|(i, _)| i)
    else {
        network.cells.clear();
        network.parents.clear();
        network.index.clear();
        return;
    };
    const SIZE: usize = ((2 * PLAZA + 1) * (2 * PLAZA + 1)) as usize;
    let mut joined = [false; SIZE];
    let mut queue = [first; SIZE];
    joined[first] = true;
    let (mut head, mut tail) = (0, 1);
    while head < tail {
        let from = network.cells[queue[head]];
        head += 1;
        for dir in COMPASS {
            let [x, _, z] = offset(from, dir, 1);
            if let Some(&i) = network.index.get(&(x, z))
                && !joined[i]
            {
                let to = network.cells[i];
                if from[1] == to[1] || through(network.state, from, to) {
                    joined[i] = true;
                    queue[tail] = i;
                    tail += 1;
                }
            }
        }
    }
    if tail != network.cells.len() {
        let mut index = 0;
        network.cells.retain(|_| {
            index += 1;
            joined[index - 1]
        });
        network.parents.truncate(tail);
        network.index.clear();
        for (i, &[x, _, z]) in network.cells.iter().enumerate() {
            network.index.insert((x, z), i);
        }
    }
}

/// Do not raise a shoulder across an existing door or its reached landing
/// to widen a different flight. A blocked landing itself may still be fixed.
fn serves_exit(network: &Network<'_>, x: i32, z: i32, y: i32) -> bool {
    if !network.index.contains_key(&(x, z)) {
        return false;
    }
    COMPASS.into_iter().any(|dir| {
        for n in 1..=2 {
            let at = offset([x, y, z], dir, n);
            if built_over(network.record, at[0], at[2]) {
                return (y - 1..=y + 1).any(|floor| {
                    let door = [at[0], floor, at[2]];
                    let [vx, _, vz] = offset(door, dir, -1);
                    door_at(network.state, door)
                        && network.index.get(&(vx, vz)).is_some_and(|&i| {
                            let landing = network.cells[i];
                            landing[1] == floor && through(network.state, door, landing)
                        })
                });
            }
        }
        false
    })
}

/// Permission for this column, not an enclosing box that includes empty space.
/// Keep recorded player surfaces intact. Inside the town a nearby player
/// alone is not evidence of an edit when history capture is off.
fn writable(state: &TickState, record: &SettlementRecord, [x, y, z]: [i32; 3]) -> bool {
    record.contains([x, y, z])
        && !state.block_log.player_touched([x, y, z])
        && !state.block_entities.contains_key(&(x, y, z))
        && !record.planted_trees.contains(&[x, y, z])
        && !record.planted_trees.contains(&[x, y + 1, z])
        && !protected(record, [x, y, z])
}

fn protected(town: &SettlementRecord, [x, y, z]: [i32; 3]) -> bool {
    town.buildings.values().any(|building| {
        let b = building.bounds;
        (b.min[0]..=b.max[0]).contains(&x)
            && (b.min[2]..=b.max[2]).contains(&z)
            && (!building.natural_zone || (b.min[1]..=b.max[1]).contains(&y))
    })
}

pub(super) fn surface_allowed(state: &TickState, record: &SettlementRecord, at: [i32; 3]) -> bool {
    writable(state, record, at)
        && !on_ring(record.anchor, at[0], at[2])
        && !state
            .settlements
            .records()
            .any(|town| town.id != record.id && protected(town, at))
}

fn stairs(state: &TickState, up: [i32; 2]) -> Option<u32> {
    let name = mc_data::Identifier::parse("minecraft:cobblestone_stairs").ok()?;
    let default = state.registry.blocks.block(&name)?.default;
    let mut properties = state.registry.blocks.by_id(default)?.properties.clone();
    let face = FACING[COMPASS.iter().position(|&dir| dir == up)?];
    properties.iter_mut().find(|(key, _)| key == "facing")?.1 = face.to_owned();
    state
        .registry
        .blocks
        .by_name_and_props(&name, &properties)
        .map(|id| id.0)
}

#[derive(Clone, Copy)]
struct Ground {
    y: i32,
    block: u32,
    up: [i32; 2],
}

fn ground(network: &mut Network<'_>, x: i32, z: i32, hint: i32) -> Option<Ground> {
    let state = network.state;
    let column = network.column(x, z, Some(hint));
    let column = if column == Column::Blocked && hint.abs_diff(network.record.anchor[1]) >= 5 {
        sample_area(
            state,
            network.record,
            x,
            z,
            false,
            Some(hint - 3..=hint + 3),
            None,
        )
    } else {
        column
    };
    let Column::Ground { y, .. } = column else {
        return None;
    };
    let block = state.world.physics_block_at(x, y, z)?;
    let up = match block_path(state, block)? {
        "cobblestone_stairs" => {
            let properties = &state
                .registry
                .blocks
                .by_id(mc_world::BlockStateId(block))?
                .properties;
            let (_, facing) = properties.iter().find(|(key, _)| key == "facing")?;
            let up = COMPASS[FACING.iter().position(|&name| name == facing.as_str())?];
            (stairs(state, up) == Some(block)).then_some(up)?
        }
        "dirt_path" | "cobblestone" => LEVEL,
        _ if construction::excavatable(state, block) => LEVEL,
        _ => return None,
    };
    Some(Ground { y, block, up })
}

/// One survey per changed column/level in this planning pass. Ascending
/// treads are laid on the LOW side of a ledge, or replace natural soil on a
/// one-block hillside step; masonry is never carved out.
fn alteration(
    network: &Network<'_>,
    ground: Ground,
    [x, level, z]: [i32; 3],
    up: [i32; 2],
) -> bool {
    let (state, record) = (network.state, network.record);
    let y = ground.y;
    if ground.up != LEVEL
        || ground.block == state.registry.states.cobblestone
        || !surface_allowed(state, record, [x, y, z])
        || serves_exit(network, x, z, y)
    {
        return false;
    }
    let Ok(area) = ScriptWorldBounds::new([x, y.min(level), z], [x, y.max(level) + 2, z]) else {
        return false;
    };
    if executor::area_held(state, area) || executor::expedition_reserved(state, area, None) {
        return false;
    }
    if !(y + 1..=level.max(y) + 2).all(|row| {
        let at = [x, row, z];
        state
            .world
            .physics_block_at(x, row, z)
            .is_some_and(|block| {
                vacant(state, block)
                    || (construction::clearable(state, block)
                        && surface_allowed(state, record, at)
                        && liquid::dry_cut(state, at).is_ok())
            })
    }) {
        return false;
    }
    if level == y {
        return up != LEVEL
            && (relayout::soil(state, ground.block)
                || block_path(state, ground.block) == Some("dirt_path"));
    }
    if level < y {
        return level == y - 1
            && relayout::soil(state, ground.block)
            && surface_allowed(state, record, [x, level, z])
            && state
                .world
                .physics_block_at(x, level, z)
                .is_some_and(|b| construction::excavatable(state, b))
            && liquid::dry_cut(state, [x, y, z]).is_ok();
    }
    relayout::raised_clear(state, record, (x, z), y, level)
        && (y + 1..=level).all(|row| surface_allowed(state, record, [x, row, z]))
}

struct Survey<'a, 'b> {
    network: &'a mut Network<'b>,
    changes: HashMap<[i32; 3], bool>,
}

impl Survey<'_, '_> {
    fn cost(&mut self, step: Tread, previous: Tread) -> Option<u32> {
        let [x, y, z] = step.at;
        let anchor = self.network.record.anchor;
        let lane = signed(x, anchor[0]).abs().min(signed(z, anchor[2]).abs());
        if lane > 2 || on_ring(anchor, x, z) || !level_inside(self.network.record, x, z) {
            return None;
        }
        let base = ground(self.network, x, z, previous.at[1])?;
        let state = self.network.state;
        let dy = y - base.y;
        if dy == 0 {
            if base.up != step.up {
                let forward = [x - previous.at[0], z - previous.at[2]];
                if step.up == LEVEL
                    || base.up != LEVEL
                    || step.up != forward
                    || !*self
                        .changes
                        .entry(step.at)
                        .or_insert_with(|| alteration(self.network, base, step.at, step.up))
                {
                    return None;
                }
            }
        } else if !(-1..=relayout::DETOUR_RAISE).contains(&dy)
            || (dy < 0 && step.up != LEVEL)
            || !*self
                .changes
                .entry(step.at)
                .or_insert_with(|| alteration(self.network, base, step.at, step.up))
        {
            return None;
        }
        // Check both swept columns on a rise, including the router's jump apex.
        // At an unmodified landing the door lintel only needs two clear rows.
        let rise = previous.at[1] != y;
        let high = previous.at[1].max(y) + if rise { 3 } else { 2 };
        for [cx, floor, cz] in [previous.at, step.at] {
            let bottom = if cx == x && cz == z {
                base.y
            } else if self.changes.contains_key(&previous.at) {
                ground(self.network, cx, cz, floor)?.y
            } else {
                floor
            };
            if !(bottom + 1..=high).all(|cy| {
                state
                    .world
                    .physics_block_at(cx, cy, cz)
                    .is_some_and(|block| construction::clearable(state, block))
            }) {
                return None;
            }
        }
        Some((lane * lane) as u32 + dy.unsigned_abs() * 3 + u32::from(rise))
    }
}

/// Gate ownership ends at the inside landing. The wall project owns both
/// the threshold and the outside support. Never raise or cut a finished sill.
fn gate(network: &mut Network<'_>, out: [i32; 2], proposed: bool) -> Option<([i32; 3], bool)> {
    let anchor = network.record.anchor;
    let [x, _, z] = offset(anchor, out, RING - 1);
    let hint = network
        .index
        .get(&(x, z))
        .map_or(anchor[1], |&i| network.cells[i][1]);
    let inside = ground(network, x, z, hint)?.y;
    let [sx, _, sz] = offset(anchor, out, RING);
    if let Some(y) = (inside - 2..=inside + 2).find(|&y| door_at(network.state, [sx, y, sz])) {
        return (inside - y <= 1 && passage(network.state, [sx, y, sz]))
            .then_some(([x, y, z], true));
    }
    if !proposed {
        return None;
    }
    let sill = ground(network, sx, sz, inside)?.y;
    let outside = ground(network, sx + out[0], sz + out[1], sill)?.y;
    let level = inside.max(sill).max(outside);
    (level - inside.min(sill).min(outside) <= relayout::DETOUR_RAISE)
        .then_some(([x, level, z], false))
}

/// Doorless certificates still front the nearest road. The unreached side
/// needs a geometric target as well: today's cut-off street is tomorrow's work.
fn destination(network: &mut Network<'_>, building: &Building) -> Option<[i32; 3]> {
    if let Some(door) = exit(network, building) {
        let door = door?;
        return Some(offset(door.floor, door.out, 1));
    }
    if let Some(i) = network.open_access(building) {
        return Some(network.cells[i]);
    }
    let [ax, ay, az] = network.record.anchor;
    let bounds = building.bounds;
    let mut closest = None;
    for [dx, dz] in COMPASS {
        let face = |i: usize, dir: i32, middle: i32| match dir {
            -1 => bounds.min[i],
            1 => bounds.max[i],
            _ => middle.clamp(bounds.min[i], bounds.max[i]),
        };
        for n in 2..=4 {
            let x = face(0, dx, ax) + dx * n;
            let z = face(2, dz, az) + dz * n;
            if cell(network.record.anchor, x, z) == Cell::Road
                && let Some(base) = ground(network, x, z, ay)
            {
                let candidate = (x.abs_diff(ax) + z.abs_diff(az), [x, base.y, z]);
                closest = Some(closest.map_or(candidate, |old| candidate.min(old)));
                break;
            }
        }
    }
    closest.map(|(_, at)| at)
}

fn append(
    state: &TickState,
    step: Tread,
    base: Ground,
    cells: &mut Vec<PlannedCell>,
) -> Option<()> {
    let [x, y, z] = step.at;
    for row in (base.y + 1..=y.max(base.y) + 2).rev() {
        if !vacant(state, state.world.physics_block_at(x, row, z)?) {
            cells.push(cleared([x, row, z], state.registry.states.air));
        }
    }
    if y < base.y {
        let mut cut = cleared([x, base.y, z], state.registry.states.air);
        cut.portion = executor::PortionKind::Terrain;
        cells.push(cut);
        if step.up != LEVEL {
            let block = stairs(state, step.up)?;
            let mut support = paid(state, [x, y, z], block)?;
            support.portion = executor::PortionKind::Fill;
            cells.push(support);
        }
    } else {
        for row in base.y + 1..=y {
            let block = if row == y && step.up != LEVEL {
                stairs(state, step.up)?
            } else {
                state.registry.states.cobblestone
            };
            let mut support = paid(state, [x, row, z], block)?;
            support.portion = executor::PortionKind::Fill;
            cells.push(support);
        }
        if y == base.y && step.up != LEVEL {
            let mut cut = cleared([x, y, z], state.registry.states.air);
            cut.portion = executor::PortionKind::Terrain;
            cells.push(cut);
            let block = stairs(state, step.up)?;
            let mut support = paid(state, [x, y, z], block)?;
            support.portion = executor::PortionKind::Fill;
            cells.push(support);
        }
    }
    Some(())
}

/// Only open the first continuous repair a builder can work from the live
/// side. Retain the existing road width where both shoulders share its profile.
fn first_run(network: &mut Network<'_>, path: &[Tread]) -> Option<Work> {
    let mut cells = Vec::new();
    let mut stand = None;
    let sites = executor::other_sites(network.state, network.record.id, "");
    for pair in path.windows(2) {
        let [px, py, pz] = pair[0].at;
        let step = pair[1];
        let [x, y, z] = step.at;
        let base = ground(network, x, z, y)?;
        let changed = y != base.y || (y == base.y && step.up != LEVEL && base.up != step.up);
        if !changed {
            if !cells.is_empty() {
                break;
            }
            continue;
        }
        if stand.is_none() {
            let i = *network.index.get(&(px, pz))?;
            if network.cells[i][1] != py {
                return None;
            }
            stand = Some(terrain::work_stand(
                network.state,
                &sites,
                [px, py + 1, pz],
            )?);
        }
        let root = stand.as_ref()?;
        if !terrain::works(root, step.at) || !terrain::works(root, [x, base.y, z]) {
            break;
        }
        append(network.state, step, base, &mut cells)?;
        let anchor = network.record.anchor;
        let across = [pz - z, x - px];
        if signed(x, anchor[0]).abs().max(signed(z, anchor[2]).abs()) <= 2 {
            continue;
        }
        let lanes = if across[0] != 0 {
            let lane = signed(x, anchor[0]);
            (lane.abs() <= 1).then_some((x - lane, true))
        } else {
            let lane = signed(z, anchor[2]);
            (lane.abs() <= 1).then_some((z - lane, false))
        };
        let Some((center, lanes_x)) = lanes else {
            continue;
        };
        for lane in -1..=1 {
            let [sx, _, sz] = if lanes_x {
                [center + lane, y, z]
            } else {
                [x, y, center + lane]
            };
            if (sx, sz) == (x, z) {
                continue;
            }
            let flank = Tread {
                at: [sx, y, sz],
                up: step.up,
            };
            if terrain::works(root, flank.at)
                && !path.iter().any(|p| p.at[0] == sx && p.at[2] == sz)
                && let Some(other) = ground(network, sx, sz, y)
            {
                let flank_changed =
                    y != other.y || (y == other.y && flank.up != LEVEL && other.up != flank.up);
                if flank_changed && alteration(network, other, flank.at, flank.up) {
                    append(network.state, flank, other, &mut cells)?;
                }
            }
        }
    }
    cells.sort_by_key(|cell| cell.portion);
    if cells.is_empty() {
        // A bypass on the dry shoulder is street work too. Pave it before
        // the adjoining stretches; never pave across the obstructed column.
        for step in path {
            let [x, _, z] = step.at;
            if cell(network.record.anchor, x, z) == Cell::Verge
                && network.index.contains_key(&(x, z))
                && let Some(work) = network.road_work(&Tile {
                    min: [x, z],
                    max: [x, z],
                    axis: 0,
                    lamp: [x, z],
                })
            {
                return Some(work);
            }
        }
    }
    work_of(cells)
}

impl Network<'_> {
    /// The actual level crossing shared by paving and lighting. A door on
    /// another level may still need a paid landing before it serves traffic.
    pub(super) fn gate_access(&self, out: [i32; 2]) -> Option<usize> {
        let [x, _, z] = offset(self.record.anchor, out, RING - 1);
        let &i = self.index.get(&(x, z))?;
        let landing = self.cells[i];
        let sill = offset(landing, out, 1);
        (door_at(self.state, sill) && through(self.state, landing, sill)).then_some(i)
    }

    fn repair(&mut self, target: [i32; 3]) -> Option<Work> {
        let [ax, _, az] = self.record.anchor;
        // The street walk has already connected these columns to the plaza.
        let start = COMPASS
            .into_iter()
            .filter_map(|[dx, dz]| self.index.get(&(ax + dx, az + dz)).map(|&i| self.cells[i]))
            .min_by_key(|at| {
                let dx = at[0].abs_diff(target[0]);
                let dz = at[2].abs_diff(target[2]);
                (dx + dz, dx.max(dz))
            })?;
        if !passage(self.state, start) {
            return None;
        }
        // On an already level spine there is neither a profile nor a dry
        // bypass to find. Reuse the live walk without a search or a manifest.
        let [tx, ty, tz] = target;
        let line = |a: i32, b: i32| a.min(b)..=a.max(b);
        let flat = |x: i32, z: i32| {
            self.index.get(&(x, z)).is_some_and(|&i| {
                self.cells[i][1] == ty
                    && ((x, z) == (tx, tz)
                        || matches!(cell(self.record.anchor, x, z), Cell::Road | Cell::Plaza))
            })
        };
        let dx = signed(tx, ax);
        let dz = signed(tz, az);
        let straight = if dx.abs() <= dz.abs() {
            let cx = tx - dx;
            line(ax, cx).all(|x| x == ax || flat(x, az))
                && line(az, tz).all(|z| (cx == ax && z == az) || flat(cx, z))
                && line(cx, tx).all(|x| flat(x, tz))
        } else {
            let cz = tz - dz;
            line(az, cz).all(|z| z == az || flat(ax, z))
                && line(ax, tx).all(|x| (cz == az && x == ax) || flat(x, cz))
                && line(cz, tz).all(|z| flat(tx, z))
        };
        if straight {
            return if cell(self.record.anchor, tx, tz) == Cell::Verge {
                self.road_work(&Tile {
                    min: [tx, tz],
                    max: [tx, tz],
                    axis: 0,
                    lamp: [tx, tz],
                })
            } else {
                None
            };
        }
        let mut survey = Survey {
            network: self,
            changes: HashMap::new(),
        };
        let path = relayout::terrace(start, target, |step, previous| survey.cost(step, previous))?;
        first_run(self, &path)
    }

    /// Run only on a street admission, never as part of the site's lot loop,
    /// the builder tick, or the planting forecast. Inspect one goal at a time.
    pub(in crate::settlements) fn graded_work(
        &mut self,
        gates: bool,
        mut admit: impl FnMut(&Work) -> bool,
    ) -> Option<Work> {
        let record = self.record;
        // A partially built flight is not evidence for grading another
        // approach around it. Independent flat stretches may still proceed.
        if construction::projects(record).any(|p| p.blueprint == ROAD) {
            return None;
        }
        let mut seen = HashSet::new();
        for building in record.buildings.values().filter(|b| !b.natural_zone) {
            if let Some(target) = destination(self, building)
                && seen.insert(target)
                && let Some(work) = self.repair(target)
                && admit(&work)
            {
                return Some(work);
            }
        }
        if record.radius < RING as u32 {
            return None;
        }
        for out in COMPASS {
            let Some((target, standing)) = gate(self, out, gates) else {
                continue;
            };
            if let Some(work) = self.repair(target)
                && admit(&work)
            {
                return Some(work);
            }
            if !standing
                || self
                    .gate_access(out)
                    .is_none_or(|i| self.cells[i] != target)
            {
                continue;
            }
            let near = offset(record.anchor, out, 2);
            let width = [out[1].abs(), out[0].abs()];
            let ribbon = Tile {
                min: [
                    near[0].min(target[0]) - width[0],
                    near[2].min(target[2]) - width[1],
                ],
                max: [
                    near[0].max(target[0]) + width[0],
                    near[2].max(target[2]) + width[1],
                ],
                axis: out[1].unsigned_abs() as u8,
                lamp: [target[0], target[2]],
            };
            if let Some(work) = self.road_work(&ribbon)
                && admit(&work)
            {
                return Some(work);
            }
        }
        None
    }
}

/// An ordinary shovel stroke is allowed at the worker's feet. Grading never
/// is, even after a restart: read the live portion and planned block, not the
/// project's size, rotation or current cursor position.
pub(crate) enum Action {
    Surface,
    Grade,
    Blocked,
}

pub(crate) fn action(state: &TickState, project: &Project, at: [i32; 3]) -> Action {
    let Some(record) = state.settlements.get(project.settlement) else {
        return Action::Blocked;
    };
    let Ok(Some(planned)) = executor::next_plan_state(state, record.id, &project.structure) else {
        return Action::Blocked;
    };
    let [x, y, z] = at;
    let Some(now) = state.world.physics_block_at(x, y, z) else {
        return Action::Blocked;
    };
    let masonry = planned == state.registry.states.cobblestone
        || block_path(state, planned) == Some("cobblestone_stairs");
    let cut = planned == state.registry.states.air;
    let path = block_path(state, planned) == Some("dirt_path");
    if !(masonry || cut || path) {
        return Action::Surface;
    }
    if !writable(state, record, at) {
        return Action::Blocked;
    }
    if path && now != planned && !relayout::soil(state, now) {
        return Action::Blocked;
    }
    if masonry {
        let supported = state
            .world
            .physics_block_at(x, y - 1, z)
            .is_some_and(|block| {
                construction::excavatable(state, block)
                    || block == state.registry.states.cobblestone
                    || block_path(state, block) == Some("dirt_path")
            });
        if !supported || !writable(state, record, [x, y - 1, z]) || !vacant(state, now) {
            return Action::Blocked;
        }
        return Action::Grade;
    }
    if cut && !construction::clearable(state, now) {
        if !(relayout::soil(state, now) || block_path(state, now) == Some("dirt_path"))
            || !writable(state, record, [x, y - 1, z])
            || !state
                .world
                .physics_block_at(x, y - 1, z)
                .is_some_and(|b| construction::excavatable(state, b))
            || !executor::status(state, record.id, &project.structure).is_ok_and(|s| {
                s.stages
                    .get(s.current_stage_index as usize)
                    .is_some_and(|stage| stage.stage == executor::PortionKind::Terrain.name())
            })
        {
            return Action::Blocked;
        }
        return Action::Grade;
    }
    Action::Surface
}

/// A committed goal is already on the navigator's route. Reuse it if its
/// stand is still dry, supported, outside neighbouring sites and in reach.
pub(crate) fn keeps_stand(
    state: &TickState,
    project: &Project,
    next: [i32; 3],
    cell: [i32; 3],
) -> bool {
    if cell[0] == next[0] && cell[2] == next[2] {
        return false;
    }
    let sites = executor::other_sites(state, project.settlement, &project.structure);
    terrain::work_stand(state, &sites, cell).is_some_and(|s| terrain::works(&s, next))
}

/// Only the small neighbourhood of the next cell is sampled. The brain
/// chooses among these using its real route query, not a new settlement walk.
pub(crate) fn stands(state: &TickState, project: &Project, next: [i32; 3]) -> Vec<terrain::Stand> {
    let Some(record) = state.settlements.get(project.settlement) else {
        return Vec::new();
    };
    let sites = executor::other_sites(state, project.settlement, &project.structure);
    let mut stands = Vec::new();
    for dx in -3..=3 {
        for dz in -3..=3 {
            if dx == 0 && dz == 0 {
                continue;
            }
            let [x, y, z] = offset(next, [dx, dz], 1);
            if let Column::Ground { y: ground, .. } =
                sample_area(state, record, x, z, false, Some(y - 4..=y + 4), None)
                && let Some(stand) = terrain::work_stand(state, &sites, [x, ground + 1, z])
                && terrain::works(&stand, next)
            {
                stands.push(stand);
            }
        }
    }
    stands
}

pub(crate) fn works_here(
    state: &TickState,
    project: &Project,
    next: [i32; 3],
    point: [f64; 3],
) -> bool {
    let here = navigation::at(point);
    let cell = [here.x, here.y, here.z];
    let sites = executor::other_sites(state, project.settlement, &project.structure);
    terrain::work_stand(state, &sites, cell).is_some_and(|stand| {
        (point[1] - stand.point[1]).abs() < 0.1
            && state
                .world
                .physics_block_at(here.x, here.y - 1, here.z)
                .is_some_and(|b| !liquid::has_fluid(state, b))
            && terrain::works(&terrain::Stand { cell, point }, next)
    })
}
