//! In-place transfers have exactly one owner: a wet block or a free cell.
use super::displacement::{Receiver, reserve};
use crate::boundary::BlockPos;
use crate::fluids::{Fluid, hydro};
use crate::intent::Intent;
use crate::tick::TickState;
use mc_data::block_facts::FluidKind;
use mc_domain::EntityId;
use mc_world::BlockStateId;

/// An open film is invisible on the wire. A submerged kelp segment can
/// retain less than a bucket, but that water is not an open film or pool.
fn stock(state: &TickState, pos: BlockPos, old: u32) -> Option<(Fluid, u16)> {
    if old == state.registry.states.air {
        return state
            .world
            .hydro
            .cells
            .get(pos)
            .filter(|cell| cell.belongs_to(&state.registry, old))
            .map(|cell| (cell.kind, cell.q));
    }
    let block = state.registry.blocks.by_id(BlockStateId(old))?;
    if !block.has_fluid() {
        return None;
    }
    match block.block.id.path() {
        "water" => hydro::free(state, pos, Fluid::Water).map(|q| (Fluid::Water, q)),
        "lava" => hydro::free(state, pos, Fluid::Lava).map(|q| (Fluid::Lava, q)),
        _ => hydro::carried_water(state, pos, old).map(|q| (Fluid::Water, q)),
    }
}

/// Replacing one half must not strand the other or absorb its water outside
/// the sponge radius. Use the same reciprocal identity as a direct break.
pub(crate) fn aquatic_partner(
    state: &TickState,
    pos: BlockPos,
    old: u32,
) -> Option<(BlockPos, u32)> {
    let blocks = &state.registry.blocks;
    let block = blocks.by_id(BlockStateId(old))?;
    if !matches!(block.block.id.path(), "tall_seagrass" | "small_dripleaf") {
        return None;
    }
    let (other, _) = mc_placement::other_half(blocks, pos, old)?;
    let id = state.world.block_at(other.x, other.y, other.z)?;
    mc_placement::paired(blocks, pos, old, other, id).then_some((other, id))
}

/// Pay first from the displaced cell. If the new block cannot contain it,
/// share only the available capacity of its six immediate neighbors. Reserve
/// all structural writes (including partners and shape changes) up front.
/// `cells` must be the complete, unique structural postimage. The caller
/// authorizes those edits; receivers are admitted here on the same snapshot.
fn placement_receivers(
    state: &TickState,
    actor: EntityId,
    cells: &[(BlockPos, u32)],
    dry_sponge: bool,
) -> Option<Vec<Receiver>> {
    let mut receivers: Vec<Receiver> = Vec::new();
    for &(pos, new) in cells {
        let old = state.world.block_at(pos.x, pos.y, pos.z)?;
        let block = state.registry.blocks.by_id(BlockStateId(new))?;
        let name = block.block.id.path();
        let contents = stock(state, pos, old);
        if contents.is_none() && state.world.hydro.cells.get(pos).is_some() {
            return None;
        }
        if old != state.registry.states.air
            && let Some((other, partner)) = aquatic_partner(state, pos, old)
            && !cells.iter().any(|&(at, _)| at == other)
        {
            if !hydro::active(state, other)
                || crate::spawn_protection::protected(state, actor, other)
            {
                return None;
            }
            receivers.push(Receiver {
                pos: other,
                kind: Fluid::Water,
                q: stock(state, other, partner).map_or(0, |(_, q)| q),
            });
        }
        if block.has_fluid() || name == "frosted_ice" || (dry_sponge && name == "wet_sponge") {
            if contents != Some((Fluid::Water, hydro::BUCKET)) || !hydro::active(state, pos) {
                return None;
            }
            continue;
        }
        if matches!(name, "wet_sponge" | "ice") && !hydro::active(state, pos) {
            return None;
        }
        if let Some((kind, q)) = contents {
            reserve(state, Some(actor), cells, pos, kind, q, &mut receivers)?;
        }
    }
    Some(receivers)
}

pub(super) fn plan_placement(
    state: &TickState,
    actor: EntityId,
    cells: &mut Vec<(BlockPos, u32)>,
    dry_sponge: bool,
) -> Option<()> {
    if dry_sponge {
        let (pos, block) = &mut cells[0];
        let old = state.world.block_at(pos.x, pos.y, pos.z)?;
        if stock(state, *pos, old) == Some((Fluid::Water, hydro::BUCKET)) {
            *block = crate::sponge::wet(state)?;
        }
    }
    let receivers = placement_receivers(state, actor, cells, dry_sponge)?;
    cells.extend(receivers.iter().map(|r| r.cell(state)));
    Some(())
}

/// ID preconditions alone cannot distinguish 1 q from 5,999 q of water.
/// Replan on serial stock and require the same complete set of hook edits.
pub(in crate::tick) fn admit_placement(
    state: &TickState,
    intent: &Intent,
) -> Option<Vec<Receiver>> {
    let writes = &intent.footprint.block_write;
    // Placement never produces raw liquid or air as a structural block.
    // The primary write is structural; only appended receivers can be free.
    let first = writes
        .iter()
        .position(|&(_, new)| {
            new == state.registry.states.air
                || state
                    .registry
                    .blocks
                    .by_id(BlockStateId(new))
                    .is_some_and(|block| matches!(block.block.id.path(), "water" | "lava"))
        })
        .unwrap_or(writes.len());
    let (cells, expected) = writes.split_at(first);
    let dry = intent
        .footprint
        .inv
        .first()
        .and_then(|claim| state.registry.items.name_of(claim.expect_item))
        .is_some_and(|id| id.as_str() == "minecraft:sponge");
    let receivers = placement_receivers(state, intent.actor, cells, dry)?;
    receivers
        .iter()
        .map(|r| r.cell(state))
        .eq(expected.iter().copied())
        .then_some(receivers)
}

pub(in crate::tick) fn settle(
    state: &mut TickState,
    actor: EntityId,
    start: usize,
    receivers: Vec<Receiver>,
) {
    if receivers.is_empty() {
        return;
    }
    crate::block_log::note_merge(state, actor, start);
    // The receiving edits are already in the approved footprint; keep even
    // same-ID edits as claims against a later action in this merge.
    let mut staged = std::mem::take(&mut state.merge_block_writes);
    let end = staged.len();
    for receiver in receivers {
        receiver.write(state, &mut staged);
        if let Some(&(at, id)) = staged.get(end) {
            // A placement batch can reuse its earlier receiver. Preserve
            // claim indices but never replay an old level over the new q.
            for (pos, old) in &mut staged[..start] {
                if *pos == at {
                    *old = id;
                }
            }
            staged.truncate(end);
        }
    }
    state.merge_block_writes = staged;
}

pub(super) fn can_release(state: &TickState, pos: BlockPos) -> bool {
    if state.world.hydro.cells.get(pos).is_some() {
        return crate::fluids::vessel_active(state, pos);
    }
    state
        .world
        .block_at(pos.x, pos.y, pos.z)
        .is_some_and(|old| stock(state, pos, old).is_none() || hydro::active(state, pos))
}

/// The footprint (including build hooks) must name the released level,
/// not a transient source. The serial block writer retains any fraction.
pub(super) fn break_state(state: &TickState, pos: BlockPos, old: u32) -> u32 {
    let blocks = &state.registry.blocks;
    if hydro::kelp(blocks, old)
        && let Some(cell) = state.world.hydro.cells.get(pos)
    {
        return if cell.belongs_to(&state.registry, old) {
            hydro::projection(state, Fluid::Water, cell.q)
        } else {
            old // can_release rejects this intent before loot or payment.
        };
    }
    mc_placement::break_state(
        blocks,
        old,
        state.registry.states.air,
        state.registry.states.water,
    )
}

/// Only an existing head becoming a body and bare water becoming its new
/// head can retain a short amount. Placement and other species stay indivisible.
pub(crate) fn plants_paid(state: &TickState, cells: &[(BlockPos, u32)]) -> bool {
    cells.iter().all(|&(pos, new)| {
        let Some(old) = state.world.block_at(pos.x, pos.y, pos.z) else {
            return false;
        };
        let before = stock(state, pos, old);
        let blocks = &state.registry.blocks;
        let Some(next) = blocks.by_id(BlockStateId(new)) else {
            return false;
        };
        if !next.has_fluid() {
            return before.is_none() && state.world.hydro.cells.get(pos).is_none();
        }
        let Some((Fluid::Water, q)) = before else {
            return false;
        };
        match next.block.id.path() {
            "kelp" => {
                q >= hydro::LAYER
                    && state.registry.states.water_levels.contains(&old)
                    && crate::fluids::vessel_active(state, pos)
            }
            "kelp_plant" => {
                crate::fluids::vessel_active(state, pos)
                    && blocks
                        .by_id(BlockStateId(old))
                        .is_some_and(|b| matches!(b.block.id.path(), "kelp"))
                    && mc_placement::supported(blocks, &state.registry.tags, pos, old, &|p| {
                        state.world.block_at(p.x, p.y, p.z)
                    })
            }
            _ => q == hydro::BUCKET && hydro::active(state, pos),
        }
    })
}

/// Called on the serial image after validating the entire read fence, not
/// while sampling. A second sample cannot reuse a donor or cauldron level.
pub(crate) fn admit_growth(state: &mut TickState, plan: &mut mc_plants::rules::Plan) -> bool {
    if !plants_paid(state, &plan.writes) {
        return false;
    }
    let Some((source, kind)) = plan.drip else {
        return true;
    };
    let (fluid, cost) = match kind {
        FluidKind::Water => (Fluid::Water, hydro::BOTTLE),
        FluidKind::Lava => (Fluid::Lava, hydro::BUCKET),
    };
    if !hydro::active(state, source) || !hydro::active(state, plan.writes[0].0) {
        return false;
    }
    let Some(left) = hydro::free(state, source, fluid).and_then(|q| q.checked_sub(cost)) else {
        return false;
    };
    hydro::write(state, source, fluid, left, &mut plan.writes);
    true
}

/// Block or item, never both. With no drop and no liquid postimage (e.g.
/// unsupported ice or a creative break), return the held stock as vapour.
pub(in crate::tick) fn admit_break(
    state: &mut TickState,
    pos: BlockPos,
    old: u32,
    writes: &[(BlockPos, u32)],
    drops: &[mc_data::ItemStack],
) -> bool {
    let Some(block) = state.registry.blocks.by_id(BlockStateId(old)) else {
        return false;
    };
    let name = block.block.id.path();
    if matches!(name, "water" | "lava") {
        return false;
    }
    if matches!(name, "kelp" | "kelp_plant") {
        return can_release(state, pos) && writes == [(pos, break_state(state, pos, old))];
    }
    if !matches!(name, "ice" | "frosted_ice" | "wet_sponge") {
        return (writes.len() == 1 && !block.has_fluid())
            || writes.iter().all(|&(cell, _)| can_release(state, cell));
    }
    if !hydro::active(state, pos) {
        return false;
    }
    let returned = drops
        .iter()
        .filter(|stack| state.registry.items.name_of(stack.item_id) == Some(&block.block.id))
        .map(|stack| stack.count)
        .sum::<i32>();
    let melted = writes
        .iter()
        .any(|&(at, new)| at == pos && new == state.registry.states.water);
    match (returned, melted) {
        (0, false) => state.world.hydro.evaporate(u64::from(hydro::BUCKET)),
        (1, false) | (0, true) => {}
        _ => return false,
    }
    true
}
