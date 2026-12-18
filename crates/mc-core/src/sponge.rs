//! Placement/neighbor-driven sponge absorption (26.1.2 SpongeBlock).
use crate::boundary::BlockPos;
use crate::fluids::{Fluid, hydro};
use crate::tick::TickState;
use mc_data::Identifier;
use mc_domain::EntityId;
use mc_world::BlockStateId;
use std::sync::LazyLock;

const STEPS: [[i32; 3]; 6] = [
    [0, -1, 0],
    [0, 1, 0],
    [0, 0, -1],
    [0, 0, 1],
    [-1, 0, 0],
    [1, 0, 0],
];
fn offset(pos: BlockPos, step: [i32; 3]) -> BlockPos {
    BlockPos {
        x: pos.x + step[0],
        y: pos.y + step[1],
        z: pos.z + step[2],
    }
}

pub(crate) fn wet(state: &TickState) -> Option<u32> {
    static WET: LazyLock<Identifier> =
        LazyLock::new(|| Identifier::parse("minecraft:wet_sponge").unwrap());
    state
        .registry
        .blocks
        .block(&WET)
        .map(|block| block.default.0)
}

pub(crate) fn after_blocks(
    state: &mut TickState,
    writes: &mut Vec<(BlockPos, u32)>,
    spawned: &mut Vec<EntityId>,
) {
    if writes.is_empty() {
        return;
    }
    static DRY: LazyLock<Identifier> =
        LazyLock::new(|| Identifier::parse("minecraft:sponge").unwrap());
    let Some(dry) = state.registry.blocks.block(&DRY).map(|b| b.default.0) else {
        return;
    };
    let Some(wet) = wet(state) else {
        return;
    };
    let start = writes.len();
    // Include appended removals: another dry sponge touching the drained pool
    // gets its ordinary neighbor notification, without scanning loaded chunks.
    let mut index = 0;
    while index < writes.len() {
        let pos = writes[index].0;
        index += 1;
        if state.dimension.water_evaporates()
            && state.world.block_at(pos.x, pos.y, pos.z) == Some(wet)
            && hydro::active(state, pos)
        {
            state.world.set_block(pos.x, pos.y, pos.z, dry);
            state.world.hydro.evaporate(u64::from(hydro::BUCKET));
            writes.push((pos, dry));
        }
        for step in [[0, 0, 0]].into_iter().chain(STEPS) {
            let cell = offset(pos, step);
            if state.world.block_at(cell.x, cell.y, cell.z) == Some(dry)
                && hydro::active(state, cell)
                && absorb(state, cell, writes, spawned)
            {
                state.world.set_block(cell.x, cell.y, cell.z, wet);
                writes.push((cell, wet));
            }
        }
    }
    crate::tick::blocks::finish_writes(writes, start);
}

/// Replacement, stock and whether the occupant needs loot admission.
fn drain(state: &TickState, pos: BlockPos) -> Option<(u32, u16, Option<u32>)> {
    let air = state.registry.states.air;
    if let Some(q) = hydro::free(state, pos, Fluid::Water) {
        return (q != 0).then_some((air, q, None));
    }
    let id = state.world.block_at(pos.x, pos.y, pos.z)?;
    let block = state.registry.blocks.by_id(BlockStateId(id))?;
    if crate::fluids::is_bubble_column(block) {
        return Some((air, hydro::BUCKET, None));
    }
    if let Some(dry) = crate::fluids::waterlogged(state, id, false) {
        return Some((dry, hydro::BUCKET, None));
    }
    if !matches!(
        block.block.id.path(),
        "kelp" | "kelp_plant" | "seagrass" | "tall_seagrass"
    ) {
        return None;
    }
    Some((air, hydro::carried_water(state, pos, id)?, Some(id)))
}

fn absorb(
    state: &mut TickState,
    origin: BlockPos,
    writes: &mut Vec<(BlockPos, u32)>,
    spawned: &mut Vec<EntityId>,
) -> bool {
    // Plan without draining. Vanilla counts the origin in its 65 accepted
    // nodes; one cell reached along two paths must not pay twice.
    let mut queue = [(origin, 0_u8, 0); 65];
    let mut read = 0;
    let mut end = 1;
    let mut total = 0_u64;
    let mut loot = Vec::new();
    let mut partners = Vec::new();
    while read < end && end < queue.len() {
        let (pos, depth, _) = queue[read];
        read += 1;
        if depth == 6 {
            continue;
        }
        for step in STEPS {
            if end == queue.len() {
                break;
            }
            let next = offset(pos, step);
            if queue[..end].iter().any(|&(cell, ..)| cell == next) || !hydro::active(state, next) {
                continue;
            }
            let Some((replacement, q, plant)) = drain(state, next) else {
                continue;
            };
            if let Some(id) = plant
                && let Some((other, _)) = crate::tick::carriers::aquatic_partner(state, next, id)
            {
                if !hydro::active(state, other) {
                    continue;
                }
                partners.push(other);
            }
            if let Some(id) = plant
                && crate::command_rules::boolean(state, crate::command_rules::BoolRule::BLOCK_DROPS)
            {
                let drops = crate::block_drop_context::roll(
                    state,
                    next,
                    id,
                    &mc_data::ItemStack::EMPTY,
                    state.tick ^ ((next.x as u64) << 40) ^ ((next.z as u64) << 16) ^ next.y as u64,
                    false,
                );
                let Some(drops) = crate::block_drop_context::admit(state, next, drops) else {
                    return false;
                };
                if !drops.is_empty() {
                    loot.push((next, drops));
                }
            }
            total += u64::from(q);
            queue[end] = (next, depth + 1, replacement);
            end += 1;
        }
    }
    let Some(excess) = total.checked_sub(u64::from(hydro::BUCKET)) else {
        return false;
    };
    for &(pos, _, replacement) in &queue[1..end] {
        if replacement == state.registry.states.air {
            hydro::write(state, pos, Fluid::Water, 0, writes);
        } else {
            state.world.set_block(pos.x, pos.y, pos.z, replacement);
            writes.push((pos, replacement));
        }
    }
    // A paired seagrass half past the radius or capacity breaks normally;
    // its water stays in that cell and does not contribute to this sponge.
    for pos in partners {
        if !queue[1..end].iter().any(|&(cell, ..)| cell == pos) {
            hydro::write(state, pos, Fluid::Water, hydro::BUCKET, writes);
        }
    }
    for (pos, drops) in loot {
        state.spawn_block_loot(pos, drops, pos.x as u64 ^ pos.z as u64, spawned);
    }
    state.world.hydro.evaporate(excess);
    true
}
