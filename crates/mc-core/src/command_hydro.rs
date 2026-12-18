//! `/hydro [pos]`: one tick-owned reading, not a request to admit or settle a column.
use super::{BlockPos, BlockStateId, CommandError, TickState, message};
use crate::fluids::{self, Fluid, hydro};
use serde::Serialize;

#[derive(Serialize)]
struct Snapshot<'a> {
    version: &'static str,
    /// Native store identity across restarts; absent in memory-only worlds.
    epoch: Option<uuid::Uuid>,
    /// Pair with the observer's run start when comparing process-local totals.
    process_id: u32,
    dimension: &'static str,
    tick: u64,
    clock: u64,
    cloud_q: u64,
    vapour_q: u64,
    owed_q: u64,
    rain_prefix: u64,
    cursor: u64,
    rate: u16,
    fraction: u16,
    clear_steps: u64,
    registered: usize,
    flow_tick: u64,
    flow_admitted: u64,
    flow_completed: u64,
    flow_deferred: u64,
    flow_queued: usize,
    water_moved_q: u64,
    lava_moved_q: u64,
    quenched_q: u64,
    total_flow_admitted: u64,
    total_flow_completed: u64,
    total_flow_deferred: u64,
    total_water_moved_q: u64,
    total_lava_moved_q: u64,
    total_quenched_q: u64,
    #[serde(flatten)]
    address: Option<Address<'a>>,
}

#[derive(Serialize)]
struct Address<'a> {
    x: i32,
    y: i32,
    z: i32,
    resident: bool,
    active: bool,
    ordinal: Option<u64>,
    anchor: Option<u64>,
    column_owed_q: Option<u64>,
    runoff_q: Option<u64>,
    runoff_y: Option<i32>,
    /// Already paid to this exact address, independent of cell residency.
    held_q: u64,
    #[serde(flatten)]
    cell: Cell<'a>,
}

/// `None` for a nonresident cell is distinct from a measured dry cell. The
/// column above remains inspectable independently of its block residency.
#[derive(Default, Serialize)]
struct Cell<'a> {
    state: Option<u32>,
    block: Option<&'a str>,
    level: Option<u8>,
    carrier: Option<&'static str>,
    water_q: Option<u16>,
    lava_q: Option<u16>,
    soil_q: Option<u16>,
}

pub(super) fn snapshot(state: &TickState, pos: Option<BlockPos>) -> Result<String, CommandError> {
    let h = &state.world.hydro;
    let a = h.atmosphere;
    let s = h.stats;
    let totals = h.totals;
    // The maturity queue is keyed by due step, not by cell or chunk.
    let vapour_q = h
        .vapour
        .rows
        .values()
        .copied()
        .try_fold(0_u64, u64::checked_add)
        .ok_or_else(|| message("Cannot read hydro: vapour volume overflow"))?;
    let epoch = state
        .world
        .chunk_source()
        .native
        .as_ref()
        .map(|store| uuid::Uuid::from_bytes(store.store_uuid()));
    serde_json::to_string(&Snapshot {
        version: "R4",
        epoch,
        process_id: std::process::id(),
        dimension: state.dimension.name(),
        tick: state.tick,
        clock: a.step,
        cloud_q: a.cloud_q,
        vapour_q,
        owed_q: a.owed_q,
        rain_prefix: a.rain_prefix,
        cursor: a.cursor,
        rate: a.rate,
        fraction: a.fraction,
        clear_steps: a.clear_steps,
        registered: h.catchments.rows.len() * 256,
        flow_tick: s.flow_tick,
        flow_admitted: s.flow_admitted,
        flow_completed: s.flow_completed,
        flow_deferred: s.flow_deferred,
        flow_queued: state.fluid_ticks.pending_count(),
        water_moved_q: s.water_moved_q,
        lava_moved_q: s.lava_moved_q,
        quenched_q: s.quenched_q,
        total_flow_admitted: totals.flow_admitted,
        total_flow_completed: totals.flow_completed,
        total_flow_deferred: totals.flow_deferred,
        total_water_moved_q: totals.water_moved_q,
        total_lava_moved_q: totals.lava_moved_q,
        total_quenched_q: totals.quenched_q,
        address: pos.map(|pos| address(state, pos)).transpose()?,
    })
    .map_err(|error| message(format!("Cannot encode hydro: {error}")))
}

fn address(state: &TickState, pos: BlockPos) -> Result<Address<'_>, CommandError> {
    let BlockPos { x, y, z } = pos;
    let world = &state.world;
    let (cx, cz) = (x.div_euclid(16), z.div_euclid(16));
    if let Some(error) = world.load_error(mc_world::ChunkPos { x: cx, z: cz }) {
        return Err(message(format!(
            "Cannot read hydro at {x} {y} {z}: {error}"
        )));
    }
    let resident = world.has_chunk(cx, cz);
    let h = &world.hydro;
    let column = h.columns.get([x, z]);
    let (ordinal, anchor, column_owed_q) = match crate::weather::rain::debt(h, [x, z]) {
        Some(d) => (Some(d.ordinal), Some(d.anchor), Some(d.q)),
        None => (None, None, None),
    };
    Ok(Address {
        x,
        y,
        z,
        resident,
        active: hydro::active(state, pos),
        ordinal,
        anchor,
        column_owed_q,
        runoff_q: column
            .map(|c| c.runoff_q)
            .or_else(|| (resident || ordinal.is_some()).then_some(0)),
        runoff_y: column.map(|c| c.y),
        held_q: h.held.get(pos).unwrap_or(0),
        cell: if resident {
            cell(state, pos)?
        } else {
            Cell::default()
        },
    })
}

fn cell(state: &TickState, pos: BlockPos) -> Result<Cell<'_>, CommandError> {
    let BlockPos { x, y, z } = pos;
    let id = state
        .world
        .block_at(x, y, z)
        .ok_or_else(|| message(format!("Cannot read resident block at {x} {y} {z}")))?;
    let entry = state
        .registry
        .blocks
        .by_id(BlockStateId(id))
        .ok_or_else(|| message(format!("Unknown block state {id} at {x} {y} {z}")))?;
    let block = &entry.block.id;
    let fluid = fluids::fluid_at(&state.registry.states, id);
    let mut level = fluid.map(|(_, level)| level);
    // The visible state may still be air. Only `free` resolves exact open
    // stock; never count a solid carrier a second time as a liquid block.
    let free_kind = if id == state.registry.states.air {
        state.world.hydro.cells.get(pos).map(|cell| cell.kind)
    } else {
        fluid.map(|(kind, _)| kind)
    };
    let (carrier, water, lava) = if let Some(kind) = free_kind {
        let q = hydro::free(state, pos, kind)
            .ok_or_else(|| message(format!("Cannot read free liquid at {x} {y} {z}")))?;
        match kind {
            Fluid::Water => ("free", q, 0),
            Fluid::Lava => ("free", 0, q),
        }
    } else {
        match block.path() {
            "water_cauldron" => {
                let n = entry
                    .properties
                    .iter()
                    .find(|(key, _)| key == "level")
                    .and_then(|(_, value)| value.parse::<u8>().ok())
                    .ok_or_else(|| message(format!("Invalid cauldron level at {x} {y} {z}")))?;
                level = Some(n);
                ("cauldron", u16::from(n) * hydro::BOTTLE, 0)
            }
            "lava_cauldron" => ("cauldron", 0, hydro::BUCKET),
            "cauldron" => ("cauldron", 0, 0),
            "ice" | "frosted_ice" => ("ice", hydro::BUCKET, 0),
            "wet_sponge" => ("sponge", hydro::BUCKET, 0),
            "bubble_column" => ("bubble_column", hydro::BUCKET, 0),
            _ if entry.has_fluid() => {
                let carrier = if fluids::contained(state, id).is_some() {
                    "waterlogged"
                } else {
                    "plant"
                };
                let q = hydro::carried_water(state, pos, id)
                    .ok_or_else(|| message(format!("Invalid carrier at {x} {y} {z}")))?;
                (carrier, q, 0)
            }
            _ => ("none", 0, 0),
        }
    };
    Ok(Cell {
        state: Some(id),
        block: Some(block.as_str()),
        level,
        carrier: Some(carrier),
        water_q: Some(water),
        lava_q: Some(lava),
        soil_q: Some(state.world.hydro.soil.get(pos).unwrap_or(0)),
    })
}

#[cfg(test)]
#[path = "command_hydro_tests.rs"]
mod tests;
