//! Instant side/top contacts and scheduled downward contact share one recipe.
//! Both debits are known before either is committed. A changed face is
//! re-read from the transaction, never trusted from a neighbour notification.
use super::{BlockPos, BucketChange, Fluid, PoolUse, TickState, hydro, opening, set};

pub(super) fn pay(
    state: &mut TickState,
    lava: BlockPos,
    water: BlockPos,
    writes: &mut Vec<(BlockPos, u32)>,
) -> bool {
    let Some(hot) = hydro::free(state, lava, Fluid::Lava).filter(|q| *q > 0) else {
        return false;
    };
    let Some(wet) = hydro::free(state, water, Fluid::Water).filter(|q| *q >= hydro::LAYER) else {
        return false;
    };
    let face = opening(state, lava, water);
    if face.capacity(wet) < wet.min(hydro::QUENCH) || face.capacity(hot) < hot.min(hydro::QUENCH) {
        return false;
    }
    let Some(cooling) =
        BucketChange::pool(state, water, Fluid::Water, hydro::QUENCH, PoolUse::Contact)
    else {
        return false;
    };
    let Some(magma) = BucketChange::pool(state, lava, Fluid::Lava, hydro::BUCKET, PoolUse::Contact)
    else {
        return false;
    };
    let falling = lava.y > water.y;
    let states = state.registry.states;
    let product = if falling {
        states.stone
    } else if hot == hydro::BUCKET {
        states.obsidian
    } else {
        states.cobblestone
    };
    // Publish each endpoint exactly once. A transient air block here would
    // retire an exposed rain receiver and invalidate inventory/plant state.
    for (plan, skip) in [(magma, Some(lava)), (cooling, falling.then_some(water))] {
        let (kind, cells) = plan.pool.expect("a paid contact has a pool");
        for cell in cells {
            if Some(cell.pos) != skip && cell.before != cell.after {
                hydro::write(state, cell.pos, kind, cell.after, writes);
            }
        }
    }
    set(state, writes, if falling { water } else { lava }, product);
    // The lower cell is now stone. Excess coolant is displaced into the
    // vacated cell immediately above, not discarded behind the solid.
    let displaced = if falling {
        wet.saturating_sub(hydro::QUENCH)
    } else {
        0
    };
    if falling {
        hydro::write(state, lava, Fluid::Water, displaced, writes);
    }
    let paid = u64::from(hydro::QUENCH);
    state.world.hydro.evaporate(paid);
    state.world.hydro.record(
        state.tick,
        hydro::FlowStats {
            water_moved_q: u64::from(displaced),
            quenched_q: paid,
            ..Default::default()
        },
    );
    true
}
