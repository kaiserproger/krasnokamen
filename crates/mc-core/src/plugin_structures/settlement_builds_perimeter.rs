//! Read-only admission against one paid wall manifest. Recovery owns the
//! repair stage, work cursor and receipts. This is not a same-site exemption.
use super::*;
use crate::settlements::{construction, layout};
use crate::tick::navigation::interactable_door;

pub(super) fn kind(record: &Structure) -> Option<&str> {
    record
        .snapshot
        .blueprint_id
        .strip_prefix("krasnokamen-settlements:")
        .filter(|name| matches!(*name, layout::PERIMETER | layout::GATE | layout::LAMP))
}

fn site_block(state: &TickState, id: SettlementId, at @ [x, y, z]: [i32; 3]) -> Option<u32> {
    if !state.settlements.get(id)?.contains(at)
        || state.block_entities.contains_key(&(x, y, z))
        || state.settlements.records().any(|town| {
            !town.buildings.is_empty()
                && town.contains(at)
                && town.buildings.values().any(|b| inside(&b.bounds, at))
        })
    {
        return None;
    }
    state.world.block_at(x, y, z)
}

fn vacant(state: &TickState, id: SettlementId, at: [i32; 3]) -> bool {
    site_block(state, id, at).is_some_and(|block| layout::vacant(state, block))
}

/// A survey grants a cut of surface cover, not demolition rights. New
/// masonry and repairs both need empty space at the actual debit.
pub(super) fn safe_next(state: &TickState, id: SettlementId, record: &Structure) -> bool {
    if kind(record).is_none() {
        return true;
    }
    let snap = &record.snapshot;
    let index = snap.current_stage_index as usize;
    let Some(cell) = record
        .cells
        .get(index)
        .and_then(|cells| cells.get(snap.completed_work_units as usize))
    else {
        return false;
    };
    if !bounds(snap.origin, snap.reserved_footprint).is_ok_and(|site| inside(&site, cell.at)) {
        return false;
    }
    if snap.stages[index].stage == PortionKind::Cut.name() {
        site_block(state, id, cell.at).is_some_and(|block| construction::clearable(state, block))
    } else {
        vacant(state, id, cell.at)
    }
}

/// Use both manifest cells as a witness before treating a lone panel as an
/// interrupted gate. A player door at the same position proves no such thing.
pub(crate) fn original_pair(
    state: &TickState,
    id: SettlementId,
    [x, y, z]: [i32; 3],
) -> Option<[u32; 2]> {
    let ledger = ledger(state).ok()?;
    let owner = owner(id);
    ledger.structures().values().find_map(|record| {
        let snap = &record.snapshot;
        if record.settlement != Some(id)
            || record.owner != owner
            || snap.dimension != state.dimension.name()
            || snap.state != ScriptStructureState::Committed
            || snap.consumed.is_empty()
            || kind(record) != Some(layout::GATE)
        {
            return None;
        }
        let site = reserved_bounds(record).ok()?;
        let stage = snap
            .stages
            .iter()
            .position(|s| s.stage == PortionKind::Build.name())?;
        let half = |at| {
            let cell = record.cells.get(stage)?.iter().find(|cell| cell.at == at)?;
            (inside(&site, at) && interactable_door(&state.registry, cell.state))
                .then_some(cell.state)
        };
        Some([half([x, y, z])?, half([x, y + 1, z])?])
    })
}

/// The new survey must independently want every missing block at its exact
/// position, with the same role. The saved manifest, not today's stock,
/// determines the species and resource of each door half.
pub(crate) fn offer(
    state: &TickState,
    id: SettlementId,
    blueprint: &str,
    work: &layout::Work,
) -> Option<(String, layout::Work)> {
    if !matches!(blueprint, layout::PERIMETER | layout::GATE | layout::LAMP) {
        return None;
    }
    let first = work.cells.first()?.at;
    let ledger = ledger(state).ok()?;
    let owner = owner(id);
    let town = state.settlements.get(id)?;
    let mut held = ledger.structures().values().filter(|record| {
        record.snapshot.dimension == state.dimension.name()
            && record.snapshot.state != ScriptStructureState::Cancelled
            && !spent_free_work(record)
            && reserved_bounds(record).is_ok_and(|site| inside(&site, first))
    });
    let record = held.next()?;
    let snap = &record.snapshot;
    if held.next().is_some()
        || record.settlement != Some(id)
        || record.owner != owner
        || kind(record) != Some(blueprint)
        || snap.state != ScriptStructureState::Committed
        || snap.consumed.is_empty()
        || snap.reservation_ref.is_some()
        || construction::project_for_structure(town, &snap.structure_id).is_some()
    {
        return None;
    }
    let site = bounds(snap.origin, snap.reserved_footprint).ok()?;
    if expedition_reserved(state, site, None)
        || ledger.structures().values().any(|other| {
            other.snapshot.structure_id != snap.structure_id
                && other.snapshot.dimension == snap.dimension
                && other.snapshot.state != ScriptStructureState::Cancelled
                && !spent_free_work(other)
                && reserved_bounds(other).is_ok_and(|box_| overlaps(box_, site))
        })
    {
        return None;
    }
    let debt = repair_cells(state, record).ok()?;
    if blueprint != layout::LAMP && !debt.iter().any(|cell| cell.at == first) {
        return None;
    }
    let mut cells = Vec::with_capacity(debt.len());
    for cell in debt {
        if !inside(&site, cell.at) || !vacant(state, id, cell.at) {
            return None;
        }
        let wanted = work
            .cells
            .iter()
            .find(|c| c.at == cell.at && c.portion == PortionKind::Build)?;
        if cell.state != wanted.state {
            if blueprint == layout::LAMP {
                let path = |block| {
                    state
                        .registry
                        .blocks
                        .by_id(mc_world::BlockStateId(block))
                        .map(|block| block.block.id.path())
                };
                let (saved, wanted) = (path(cell.state)?, path(wanted.state)?);
                if saved != wanted && !(saved.ends_with("_fence") && wanted.ends_with("_fence")) {
                    return None;
                }
            } else {
                let doors = |block| interactable_door(&state.registry, block);
                if !doors(cell.state) || !doors(wanted.state) {
                    return None;
                }
                let props = |block| state.registry.blocks.by_id(mc_world::BlockStateId(block));
                if props(cell.state)?.properties != props(wanted.state)?.properties {
                    return None;
                }
            }
        }
        cells.push(PlannedCell {
            at: cell.at,
            state: cell.state,
            resource: cell.resource,
            quantity: cell.quantity,
            portion: PortionKind::Repair,
        });
    }
    Some((
        snap.structure_id.clone(),
        layout::Work {
            cells,
            bounds: site,
        },
    ))
}
