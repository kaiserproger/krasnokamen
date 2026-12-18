//! The construction module's narrow surface (owner D9.3, D8).
//!
//! Nothing outside `settlements/construction*.rs` may name `projects` or
//! `orders` on the record: the code-health ratchet counts those accesses
//! (`crates/xtask/src/code_health/core_ast.rs`, counter
//! `ConstructionFieldAccess`) and its ceiling is zero. Callers use the
//! functions below instead, which is also how the store changed shape from one
//! project and one order to vectors without touching them.
use super::{OwnerOrder, Project, blueprints, executor, funded_variant, selected_bill};
use crate::settlements::buildings::BuildingId;
use crate::settlements::{Registry, SettlementId, SettlementRecord};
use crate::tick::TickState;
use mc_villager::VillagerProfession;

/// Every active project, in admission order.
pub(crate) fn projects(record: &SettlementRecord) -> impl Iterator<Item = &Project> {
    record.projects.iter()
}

/// Every active project, mutably.
pub(crate) fn projects_mut(record: &mut SettlementRecord) -> impl Iterator<Item = &mut Project> {
    record.projects.iter_mut()
}

/// [`projects`] for a settlement id.
pub(crate) fn projects_of(
    settlements: &Registry,
    id: SettlementId,
) -> impl Iterator<Item = &Project> {
    settlements.get(id).into_iter().flat_map(projects)
}

/// The project whose canonical structure ledger entry is `handle`.
pub(crate) fn project_for_structure<'a>(
    record: &'a SettlementRecord,
    handle: &str,
) -> Option<&'a Project> {
    projects(record).find(|project| project.structure == handle)
}

/// Admit `project` into the settlement's active set.
pub(crate) fn push_project(record: &mut SettlementRecord, project: Project) {
    record.projects.push(project);
}

/// Bind `builder` to the project that owns `handle`. Returns whether the
/// binding changed, so the caller can bump the revision without holding a
/// borrow across the mutation.
pub(crate) fn bind_builder(
    record: &mut SettlementRecord,
    handle: &str,
    builder: Option<(uuid::Uuid, Option<VillagerProfession>)>,
) -> bool {
    let Some(current) = record
        .projects
        .iter()
        .find(|project| project.structure == handle)
    else {
        return false;
    };
    if current.builder == builder {
        return false;
    }
    // One resident holds one project: a duplicate binding refuses to open the
    // world after the next checkpoint (D8).
    if let Some((uuid, _)) = builder
        && record.projects.iter().any(|other| {
            other.structure != handle && other.builder.is_some_and(|(bound, _)| bound == uuid)
        })
    {
        return false;
    }
    let Some(project) = record
        .projects
        .iter_mut()
        .find(|project| project.structure == handle)
    else {
        return false;
    };
    project.builder = builder;
    true
}

/// Clear the binding of `builder` on whichever project holds it.
pub(crate) fn unbind_builder(record: &mut SettlementRecord, builder: uuid::Uuid) -> bool {
    let Some(project) = record
        .projects
        .iter_mut()
        .find(|project| project.builder.is_some_and(|(bound, _)| bound == builder))
    else {
        return false;
    };
    project.builder = None;
    true
}

/// Remove and return the project that owns `handle`.
pub(crate) fn take_project(record: &mut SettlementRecord, handle: &str) -> Option<Project> {
    let index = record
        .projects
        .iter()
        .position(|project| project.structure == handle)?;
    Some(record.projects.remove(index))
}

/// Retire a committed project and publish its settlement revision.
pub(super) fn retire_completed_project(record: &mut SettlementRecord, handle: &str) {
    take_project(record, handle);
    record.revision = record.revision.saturating_add(1);
}

/// Drop every active project. Only a settlement teardown uses this.
/// The project this villager builds: the binding is the only authority (D8).
/// An unbound resident builds nothing, so it can never stand at another
/// project's worksite or pay for its cells.
pub(crate) fn project_of_builder(
    record: &SettlementRecord,
    builder: uuid::Uuid,
) -> Option<&Project> {
    projects(record).find(|project| project.builder.is_some_and(|(bound, _)| bound == builder))
}

/// Every pending owner request, in the order it was submitted.
pub(crate) fn orders(record: &SettlementRecord) -> impl Iterator<Item = &OwnerOrder> {
    record.orders.iter()
}

/// Physical item deficits for an unfunded queued order. A bill fundable through
/// recipes or a stocked variant has no shortage to present.
pub(crate) fn pending_missing(
    state: &TickState,
    id: SettlementId,
    index: usize,
) -> Vec<(String, u32)> {
    let Some(order) = state
        .settlements
        .get(id)
        .and_then(|record| orders(record).nth(index))
    else {
        return Vec::new();
    };
    let Some(level) = blueprints::get(&state.registry, &order.blueprint)
        .and_then(|blueprint| blueprint.level(order.level))
    else {
        return Vec::new();
    };
    let images = executor::source_images(state, id);
    if funded_variant(state, id, &level.materials, &images).is_some() {
        return Vec::new();
    }
    let Some(bill) = selected_bill(state, id, &level.materials, &images) else {
        return Vec::new();
    };
    super::super::construction_crafting::missing_base(state, &bill, &images)
        .into_iter()
        .filter_map(|(item, count)| {
            state
                .registry
                .items
                .name_of(item)
                .map(|name| (name.to_string(), count))
        })
        .collect()
}

/// The request the planner may start on its next free slot: the queue head.
pub(crate) fn head_order(record: &SettlementRecord) -> Option<&OwnerOrder> {
    orders(record).next()
}

/// Append an owner request, stamping its submission sequence. The queue stays
/// sorted by that sequence, so restoring a request after others were removed
/// keeps FIFO against the requests submitted around it.
#[cfg(test)]
pub(crate) fn push_order(record: &mut SettlementRecord, mut order: OwnerOrder) {
    order.seq = record.order_seq.saturating_add(1);
    record.order_seq = order.seq;
    record.orders.push(order);
}

/// Insert a request at its submission position (by [`OwnerOrder::seq`]).
pub(crate) fn insert_order_by_seq(record: &mut SettlementRecord, order: OwnerOrder) {
    let index = record
        .orders
        .iter()
        .position(|queued| queued.seq > order.seq)
        .unwrap_or(record.orders.len());
    record.orders.insert(index, order);
}

/// Remove and return the request at `index`.
pub(crate) fn take_order(record: &mut SettlementRecord, index: usize) -> Option<OwnerOrder> {
    if index < record.orders.len() {
        Some(record.orders.remove(index))
    } else {
        None
    }
}

/// Remove and return the queue head.
pub(crate) fn take_head_order(record: &mut SettlementRecord) -> Option<OwnerOrder> {
    if record.orders.is_empty() {
        None
    } else {
        Some(record.orders.remove(0))
    }
}

/// Insert an owner request at `index` (clamped to the queue length), used to
/// restore a request at the position it held before a failed start.
pub(crate) fn insert_order(record: &mut SettlementRecord, index: usize, order: OwnerOrder) {
    let index = index.min(record.orders.len());
    record.orders.insert(index, order);
}

/// Drop every pending request.
/// True when the settlement has neither active work nor a pending request.
pub(crate) fn idle(record: &SettlementRecord) -> bool {
    projects(record).next().is_none() && orders(record).next().is_none()
}

/// True while a project upgrades exactly this building.
pub(crate) fn upgrading(
    settlements: &Registry,
    settlement: SettlementId,
    building: BuildingId,
) -> bool {
    projects_of(settlements, settlement).any(|project| project.building == Some(building))
}

/// True when this villager is the bound builder of any settlement's project.
pub(crate) fn bound_builder(settlements: &Registry, builder: uuid::Uuid) -> bool {
    settlements.records().any(|record| {
        projects(record).any(|project| project.builder.is_some_and(|(bound, _)| bound == builder))
    })
}

/// The active project the next free resident builds: an owner's order before
/// autonomous work, otherwise the first project with no bound builder. A paid
/// order otherwise waited behind every autonomous site opened before it
/// (Spain seed 100: the church never got one of the three builders).
/// A committed manifest waits for a certificate, not a worker. If a paid
/// repair reopens the ledger, it competes for a builder again immediately.
pub(crate) fn unbound_project(state: &TickState, id: SettlementId) -> Option<&Project> {
    projects_of(&state.settlements, id)
        .filter(|project| {
            project.builder.is_none() && !executor::committed(state, id, &project.structure)
        })
        .min_by_key(|project| !project.ordered)
}

/// Heap held by the construction fields, for `SettlementRecord::heap_estimate`.
pub(crate) fn record_heap_bytes(record: &SettlementRecord) -> usize {
    record.projects.capacity() * std::mem::size_of::<Project>()
        + projects(record)
            .map(|project| project.blueprint.capacity() + project.structure.capacity())
            .sum::<usize>()
        + record.orders.capacity() * std::mem::size_of::<OwnerOrder>()
        + orders(record)
            .map(|order| order.blueprint.capacity())
            .sum::<usize>()
}
