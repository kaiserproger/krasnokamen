//! Resolve a column to ONE exposed receiver. A partial cauldron payment is
//! retained at its lip; only whole bottle units change the block and can be
//! withdrawn. Runoff never grants a second soil or vessel credit.
use super::{Debt, Writes, retire};
use crate::boundary::BlockPos;
use crate::farming::irrigation::{CAPACITY, rooted, soil};
use crate::fluids::{Fluid, hydro};
use crate::tick::TickState;
use crate::world::ChunkWorld;
use mc_data::block_facts::{SturdyFace, has_full_sturdy_face};
use mc_world::{BlockState, BlockStateId};

fn block(world: &ChunkWorld, pos: BlockPos) -> Option<&BlockState> {
    let id = world.block_at(pos.x, pos.y, pos.z)?;
    world.registry().by_id(BlockStateId(id))
}

fn crop(name: &str) -> bool {
    matches!(
        name,
        "wheat"
            | "carrots"
            | "potatoes"
            | "beetroots"
            | "torchflower_crop"
            | "pumpkin_stem"
            | "attached_pumpkin_stem"
            | "melon_stem"
            | "attached_melon_stem"
            | "pitcher_crop"
    )
}

fn bed(world: &ChunkWorld, pos: BlockPos, top: &BlockState) -> Option<BlockPos> {
    let name = top.block.id.path();
    if name == "farmland" {
        return Some(pos);
    }
    let mut ground = BlockPos {
        y: pos.y - 1,
        ..pos
    };
    if name == "pitcher_crop"
        && top
            .properties
            .iter()
            .any(|(k, v)| k == "half" && v == "upper")
    {
        if block(world, ground)?.block.id.path() != name {
            return None;
        }
        ground.y -= 1;
    }
    if crop(name) {
        return (block(world, ground)?.block.id.path() == "farmland").then_some(ground);
    }
    (rooted(top) && soil(block(world, ground)?.block.id.path())).then_some(ground)
}

fn sturdy(world: &ChunkWorld, pos: BlockPos, face: SturdyFace) -> bool {
    block(world, pos)
        .is_some_and(|b| has_full_sturdy_face(b.id.0, &b.block.id, &b.properties, face))
}

/// A dry, walled recess collects a film even before its first visible layer.
/// An unobserved side of a chunk is not a wall.
fn cup(world: &ChunkWorld, pos: BlockPos) -> Option<BlockPos> {
    let cell = BlockPos {
        y: pos.y + 1,
        ..pos
    };
    if block(world, cell)?.block.id.path() != "air" {
        return None;
    }
    [
        (-1, 0, SturdyFace::East),
        (1, 0, SturdyFace::West),
        (0, -1, SturdyFace::South),
        (0, 1, SturdyFace::North),
    ]
    .into_iter()
    .all(|(dx, dz, face)| {
        let side = BlockPos {
            x: pos.x + dx,
            z: pos.z + dz,
            ..cell
        };
        sturdy(world, side, face)
    })
    .then_some(cell)
    .filter(|_| sturdy(world, pos, SturdyFace::Up))
}

pub(super) fn direct(world: &ChunkWorld, pos: BlockPos) -> bool {
    let Some(top) = block(world, pos) else {
        return false;
    };
    match top.block.id.path() {
        "water" => top.properties.iter().any(|(k, v)| k == "level" && v != "0"),
        "air" => world
            .hydro
            .cells
            .get(pos)
            .is_some_and(|c| c.kind == Fluid::Water),
        "cauldron" | "water_cauldron" => true,
        _ => bed(world, pos, top).is_some() || cup(world, pos).is_some(),
    }
}

enum Transfer {
    Water(BlockPos, u16),
    Soil(BlockPos, u16),
    Cauldron(BlockPos, u32),
}

impl Transfer {
    fn apply(self, state: &mut TickState, writes: &mut Writes) {
        match self {
            Self::Water(pos, q) => hydro::write(state, pos, Fluid::Water, q, writes),
            Self::Soil(pos, q) => state.world.hydro.soil.put(pos, Some(q)),
            Self::Cauldron(pos, id) => crate::portals::write(state, writes, pos, id),
        }
    }
}

fn collect(state: &TickState, pos: BlockPos, q: u64) -> Option<(Transfer, u64)> {
    let top = block(&state.world, pos)?;
    let name = top.block.id.path();
    if let Some(ground) = bed(&state.world, pos, top) {
        if !hydro::active(state, ground) {
            return None;
        }
        let old = state.world.hydro.soil.get(ground).unwrap_or(0);
        let amount = q.min(u64::from(CAPACITY.saturating_sub(old)));
        return (amount != 0).then_some((Transfer::Soil(ground, old + amount as u16), amount));
    }
    let cell = match name {
        "water" => pos,
        "air" if state.world.hydro.cells.get(pos).is_some() => pos,
        _ => cup(&state.world, pos)?,
    };
    if !hydro::active(state, cell) {
        return None;
    }
    let old = hydro::free(state, cell, Fluid::Water)?;
    let amount = q.min(u64::from(hydro::BUCKET - old));
    (amount != 0).then_some((Transfer::Water(cell, old + amount as u16), amount))
}

pub(super) fn close(
    state: &mut TickState,
    key: [i32; 2],
    top: Option<BlockPos>,
    due: Debt,
    writes: &mut Writes,
) {
    let column = state.world.hydro.columns.get(key).unwrap_or_default();
    let Some(pos) = top.filter(|&p| super::super::rains_at(state, p) && hydro::active(state, p))
    else {
        retire(&mut state.world, key, column, due, true);
        return;
    };
    settle(state, pos, column, Some(due), writes);
}

fn pot_level(state: &TickState, pos: BlockPos) -> Option<u64> {
    let top = block(&state.world, pos)?;
    match top.block.id.path() {
        "cauldron" => Some(0),
        "water_cauldron" => top
            .properties
            .iter()
            .find(|(k, _)| k == "level")?
            .1
            .parse()
            .ok(),
        _ => None,
    }
}

fn settle(
    state: &mut TickState,
    pos: BlockPos,
    mut column: hydro::Column,
    due: Option<Debt>,
    writes: &mut Writes,
) {
    let key = [pos.x, pos.z];
    let old = state.world.hydro.held.get(pos).unwrap_or(0);
    let q = old
        .checked_add(due.as_ref().map_or(0, |d| d.q))
        .expect("addressed rain overflow");
    let (transfer, pending) = if let Some(level) = pot_level(state, pos) {
        let bottle = u64::from(hydro::BOTTLE);
        let levels = (q / bottle).min(3 - level);
        let transfer = (levels != 0).then(|| {
            let id = crate::portals::state_id(
                state,
                "minecraft:water_cauldron",
                &[("level", &(level + levels).to_string())],
            );
            Transfer::Cauldron(pos, id)
        });
        let rest = q - levels * bottle;
        let pending = if level + levels == 3 {
            super::retain(&mut column, pos.y, rest);
            None
        } else {
            (rest != 0).then_some(rest)
        };
        (transfer, pending)
    } else {
        let transfer = collect(state, pos, q);
        let rest = q - transfer.as_ref().map_or(0, |(_, accepted)| *accepted);
        super::retain(&mut column, pos.y, rest);
        (transfer.map(|(action, _)| action), None)
    };
    if old != 0 || pending.is_some() {
        super::hold(&mut state.world, pos, pending);
    }
    if let Some(due) = due {
        retire(&mut state.world, key, column, due, false);
    } else {
        super::store(&mut state.world, key, column);
    }
    if let Some(transfer) = transfer {
        transfer.apply(state, writes);
    }
}

/// A roof can be edited while the old surface is resident but dormant.
/// Resolve its retained payment at that address, never at the new sky line.
pub(super) fn restore(state: &mut TickState, pos: BlockPos, writes: &mut Writes) {
    if hydro::active(state, pos) && state.world.hydro.held.get(pos).is_some() {
        let column = state
            .world
            .hydro
            .columns
            .get([pos.x, pos.z])
            .expect("addressed rain payment");
        settle(state, pos, column, None, writes);
    }
}

/// A lip discharges to a lower open water surface, never through a wall or
/// into an unseen neighbour. The rest remains available for clear-sky loss.
fn outlet(state: &TickState, lip: BlockPos, q: u64) -> Option<(Transfer, u64)> {
    // Only a full, exposed water face can discharge over its lip. A solid
    // dam or the top of a roof is not a pipe to the pond behind the wall.
    let air = Some(state.registry.states.air);
    if hydro::free(state, lip, Fluid::Water) != Some(hydro::BUCKET)
        || state.world.block_at(lip.x, lip.y + 1, lip.z) != air
    {
        return None;
    }
    for (dx, dz) in [(1, 0), (-1, 0), (0, 1), (0, -1)] {
        let pos = BlockPos {
            x: lip.x + dx,
            z: lip.z + dz,
            ..lip
        };
        if state.world.block_at(pos.x, pos.y + 1, pos.z) != air || !hydro::active(state, pos) {
            continue;
        }
        if let Some(old) = hydro::free(state, pos, Fluid::Water)
            && old > 0
            && old < hydro::BUCKET
        {
            let amount = q.min(u64::from((hydro::BUCKET - old).min(hydro::LAYER)));
            return Some((Transfer::Water(pos, old + amount as u16), amount));
        }
    }
    None
}

pub(super) fn service(
    state: &mut TickState,
    [x, z]: [i32; 2],
    top: Option<BlockPos>,
    clear: bool,
    writes: &mut Writes,
    quiet: &mut Vec<BlockPos>,
    evaporated: &mut Vec<(BlockPos, u16, bool)>,
) {
    let mut budget = if clear { 3 } else { 0 };
    if let Some(mut column) = state
        .world
        .hydro
        .columns
        .get([x, z])
        .filter(|c| c.runoff_q != 0)
    {
        let lip = BlockPos { x, y: column.y, z };
        if hydro::active(state, lip) && top.is_none_or(|p| p.y <= lip.y) {
            let transfer = outlet(state, lip, column.runoff_q);
            column.runoff_q -= transfer.as_ref().map_or(0, |(_, q)| *q);
            let loss = budget.min(column.runoff_q);
            column.runoff_q -= loss;
            budget -= loss;
            super::store(&mut state.world, [x, z], column);
            state.world.hydro.evaporate(loss);
            if let Some((transfer, _)) = transfer {
                transfer.apply(state, writes);
            }
        }
    }
    if budget == 0 {
        return;
    }
    let Some(pos) = top else { return };
    if let Some(q) = state.world.hydro.held.get(pos)
        && hydro::active(state, pos)
    {
        let loss = q.min(budget);
        super::hold(&mut state.world, pos, (loss < q).then_some(q - loss));
        state.world.hydro.evaporate(loss);
        budget -= loss;
        if budget == 0 {
            return;
        }
    }
    if let Some(q) = hydro::free(state, pos, Fluid::Water)
        && q != 0
        && hydro::active(state, pos)
    {
        let loss = q.min(budget as u16);
        let changed = hydro::weather_loss(state, pos, Fluid::Water, q - loss, writes);
        if changed {
            quiet.push(pos);
        }
        evaporated.push((pos, loss, changed));
        state.world.hydro.evaporate(u64::from(loss));
    }
}
