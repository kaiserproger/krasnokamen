//! Builder supply for construction (owner D8): which resident may take a
//! project, the binding pass, and the planner's check that one more
//! autonomous project would get a builder at all.
use super::*;
use crate::entities::EntitySlot;

/// Residents tried per pass; the rest wait for the next planning pass.
const BUILDER_CANDIDATES: usize = 8;
/// How long a failed route to storage stands for the planner's gate, which
/// searches no route itself: one minute of game time.
const STORAGE_ROUTE_MEMORY: u64 = 1_200;

/// The same route-progress predicate as the motion replan, restricted to the
/// current project's work or supply destination: a shorter committed path or a
/// closer current waypoint is forward progress even before the body can advance
/// the structure's work counter.
pub(super) fn route_progress(state: &TickState, slot: EntitySlot, project: &Project) -> bool {
    let Some(v) = state.entities.row(slot).villager.as_ref() else {
        return false;
    };
    if !crate::villager::building::project_route(state, slot, project, v) {
        return false;
    }
    let Some(next) = v.navigation_path.last().copied() else {
        return false;
    };
    !crate::settlements::allocator::route_changed(state, v)
        && (v.navigation_path.len() < v.navigation_progress_len
            || (v.navigation_progress_next == Some(next)
                && crate::settlements::allocator::distance(
                    state.entities.pos(slot),
                    crate::settlements::allocator::centre(next),
                ) < v.navigation_progress_dist_sq))
}

/// A threshold deferral consumed only by the deferred project's own ordinary
/// building admission, then observed by a later watchdog sample.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum RecoveryAdmission {
    Pending(uuid::Uuid),
    Complete,
}

/// A ready builder gets its own ordinary placement or fetch admission before
/// recovery. Other projects' turns and intermediate watchdog samples do not
/// consume the barrier; a completed admission without progress releases next.
pub(super) fn defer_for_admission(
    state: &mut TickState,
    id: SettlementId,
    project: &Project,
) -> bool {
    let key = (id, project.structure.clone());
    let admission = state
        .settlements
        .builder_watch
        .get(&key)
        .expect("watch entered above")
        .recovery_admission;
    let incumbent = incumbent_slot(state, id, project);
    let next = executor::next_cell(state, id, &project.structure)
        .ok()
        .flatten();
    let ready = incumbent.zip(next).and_then(|(slot, next)| {
        crate::villager::building::ready_for_admission(state, slot, project, next)
            .then(|| state.entities.row(slot).uuid)
    });
    match admission {
        Some(RecoveryAdmission::Pending(uuid)) if ready == Some(uuid) => return true,
        Some(RecoveryAdmission::Pending(_)) => {
            // A lost, rebound or newly ineligible builder cannot inherit the
            // old incumbent's admission barrier and suppress recovery forever.
            state
                .settlements
                .builder_watch
                .get_mut(&key)
                .expect("watch entered above")
                .recovery_admission = None;
        }
        Some(RecoveryAdmission::Complete) => {
            state
                .settlements
                .builder_watch
                .get_mut(&key)
                .expect("watch entered above")
                .recovery_admission = None;
            return false;
        }
        None => {}
    }
    let Some(uuid) = ready else {
        return false;
    };
    state
        .settlements
        .builder_watch
        .get_mut(&key)
        .expect("watch entered above")
        .recovery_admission = Some(RecoveryAdmission::Pending(uuid));
    true
}

impl BuilderWatch {
    /// Called immediately before the selected project's real fetch or
    /// placement transaction. Recovery and other non-work returns never call it.
    pub(crate) fn note_admission(&mut self) {
        if matches!(self.recovery_admission, Some(RecoveryAdmission::Pending(_))) {
            self.recovery_admission = Some(RecoveryAdmission::Complete);
        }
    }

    /// A successful fetch is real construction progress even before a cell is
    /// placed: the next route starts with a fresh stall window.
    pub(crate) fn note_fetch_progress(&mut self) {
        self.idle = 0;
        self.recovery_admission = None;
    }
}

pub(crate) fn note_admission(state: &mut TickState, id: SettlementId, handle: &str) {
    if let Some(watch) = state
        .settlements
        .builder_watch
        .get_mut(&(id, handle.to_owned()))
    {
        watch.note_admission();
    }
}

pub(crate) fn note_fetch_progress(state: &mut TickState, id: SettlementId, handle: &str) {
    if let Some(watch) = state
        .settlements
        .builder_watch
        .get_mut(&(id, handle.to_owned()))
    {
        watch.note_fetch_progress();
    }
}

/// `reaches_storage`, remembered per resident: a failure stands for
/// `STORAGE_ROUTE_MEMORY` ticks, a success clears it.
pub(super) fn probe_storage(
    state: &mut TickState,
    id: SettlementId,
    slot: EntitySlot,
    cache: &mut crate::settlements::allocator::PoiCache,
    path: &mut Vec<crate::boundary::BlockPos>,
) -> bool {
    let reached = reaches_storage(state, id, slot, cache, path);
    let (uuid, tick) = (state.entities.row(slot).uuid, state.tick);
    let memory = &mut state.settlements.storage_unreached;
    memory.retain(|_, until| *until > tick);
    if reached {
        memory.remove(&uuid);
    } else {
        memory.insert(uuid, tick.saturating_add(STORAGE_ROUTE_MEMORY));
    }
    reached
}

/// The resident's last route to storage failed and still stands.
fn storage_unreached(state: &TickState, slot: EntitySlot) -> bool {
    state
        .settlements
        .storage_unreached
        .get(&state.entities.row(slot).uuid)
        .is_some_and(|&until| state.tick < until)
}

/// An unbound native Builder of this settlement, before the storage probe.
fn free_native_builder(state: &TickState, id: SettlementId, slot: EntitySlot) -> bool {
    let row = state.entities.row(slot);
    state.entities.body(slot).alive
        && !access::bound_builder(&state.settlements, row.uuid)
        && !carry_debtor(state, id, row.uuid)
        && row.villager.as_ref().is_some_and(|v| {
            v.settlement == Some(id)
                && v.data.profession == Profession::Builder
                && v.conversion_time.is_none()
        })
}

/// The gatherer construction may not take a staffed worker from: the joint
/// bill's missing material, or, for autonomous work, the planner's own
/// gatherer demand while that gatherer is staffed.
fn protected_gatherer(state: &TickState, id: SettlementId, ordered: bool) -> Option<Profession> {
    let record = state.settlements.get(id)?;
    let images = executor::source_images(state, id);
    let bill = joint_active_bill(state, id)?;
    crate::settlements::construction_crafting::needed_gatherer(state, &bill, &images).or_else(
        || {
            if ordered {
                return None;
            }
            gatherer_demand(state, record, &images)
                .filter(|profession| has_staffed_gatherer(state, id, *profession))
        },
    )
}

/// The recruitment rule: the priority (lower first) of a resident that
/// construction may hire now, or `None`. Extraction workers are lent only to a
/// single project (`may_borrow`); a staffed `protected` gatherer keeps its job.
fn recruit_priority(
    state: &TickState,
    id: SettlementId,
    slot: EntitySlot,
    may_borrow: bool,
    protected: Option<Profession>,
) -> Option<u32> {
    let uuid = state.entities.row(slot).uuid;
    if !resident_simulated(state, slot)
        || crate::settlements::economy::worker_reserved(state, Some(id), uuid)
        || carry_debtor(state, id, uuid)
    {
        return None;
    }
    let body = state.entities.body(slot);
    let v = state.entities.row(slot).villager.as_ref()?;
    if protected.is_some_and(|needed| {
        v.job_site.is_some_and(|job| {
            buildings::job_profession(&state.settlements, Some(id), job) == Some(needed)
        })
    }) {
        return None;
    }
    if !body.alive
        || v.settlement != Some(id)
        || v.age < 0
        || v.conversion_time.is_some()
        || v.data.profession == Profession::Builder
        || access::bound_builder(&state.settlements, uuid)
        || (!may_borrow
            && matches!(
                v.data.profession,
                Profession::Miner | Profession::Lumberjack
            ))
    {
        return None;
    }
    let traded = crate::settlements::allocator::traded(v);
    match v.data.profession {
        Profession::None => Some(0),
        Profession::Mason if !traded => Some(1),
        profession
            if !traded
                && !matches!(
                    profession,
                    Profession::Farmer
                        | Profession::Miner
                        | Profession::Lumberjack
                        | Profession::Shepherd
                        | Profession::Soldier
                        | Profession::Nitwit
                ) =>
        {
            Some(2)
        }
        Profession::Miner | Profession::Lumberjack
            if !traded && Some(v.data.profession) != protected =>
        {
            Some(3)
        }
        _ => None,
    }
}

/// Whether one more autonomous project would get a builder now: a free native
/// Builder, or a resident the recruitment rule hires at the project count the
/// new project makes, unless its last route to storage failed (the probe
/// itself stays with `assign_builder`). Spain seed 100: a fourth house opened
/// for three builders, none of the other residents (farmers, a nitwit, kept
/// extraction workers) could take it, and it stood unbound for 30k ticks
/// while it held the planner.
pub(super) fn builder_free(state: &TickState, id: SettlementId) -> bool {
    available_builders(state, id).next().is_some()
}

/// Current physical room guaranteed whichever eligible builder takes the site.
/// A future fetch, fill, return or newly recruited resident supplies no room.
pub(super) fn receiving_slots(state: &TickState, id: SettlementId) -> Option<usize> {
    available_builders(state, id)
        .map(|slot| {
            state
                .entities
                .row(slot)
                .villager
                .as_ref()
                .unwrap()
                .inventory
                .iter()
                .filter(|stack| stack.as_ref().is_none_or(mc_data::ItemStack::is_empty))
                .count()
        })
        .min()
}

/// Whether a level upgrade could be staffed without borrowing an extraction
/// worker: the same candidates as `available_builders` with `may_borrow` off,
/// which is the rule `assign_builder` applies to an upgrade
/// (`construction_builders.rs` may_borrow). The admission gate must ask this
/// before opening an upgrade, or a one-worker village opens one that stays
/// unbound (`tried == 0`) and `plan_pass`'s unbound gate then blocks every
/// later project for good.
pub(super) fn upgrade_staffable(state: &TickState, id: SettlementId) -> bool {
    let protected = protected_gatherer(state, id, false);
    available_builders_with(state, id, false, protected)
        .next()
        .is_some()
}

fn available_builders(
    state: &TickState,
    id: SettlementId,
) -> impl Iterator<Item = EntitySlot> + '_ {
    let may_borrow = access::projects_of(&state.settlements, id).next().is_none();
    let protected = protected_gatherer(state, id, false);
    available_builders_with(state, id, may_borrow, protected)
}

fn available_builders_with(
    state: &TickState,
    id: SettlementId,
    may_borrow: bool,
    protected: Option<Profession>,
) -> impl Iterator<Item = EntitySlot> + '_ {
    residents(state, id).filter(move |&slot| {
        !storage_unreached(state, slot)
            && (free_native_builder(state, id, slot)
                || recruit_priority(state, id, slot, may_borrow, protected).is_some())
    })
}

/// Bind an already-working native Builder to the first unbound project.
fn bind_first_unbound(state: &mut TickState, id: SettlementId, slot: EntitySlot) {
    let Some(target) = unbound_project(&state.settlements, id) else {
        return;
    };
    let binding = Some((state.entities.row(slot).uuid, None));
    if let Some(record) = state.settlements.get_mut(id)
        && access::bind_builder(record, &target, binding)
    {
        record.revision = record.revision.saturating_add(1);
    }
}

/// Bind a resident to the first unbound project. True when residents were
/// tried and every one's route to storage failed; a resident whose failure
/// still stands is not tried again until it lapses, as for the gate.
pub(super) fn assign_builder(state: &mut TickState, id: SettlementId) -> bool {
    drain_carry_duties(state, id);
    release_stalled_builder(state, id);
    if release_trapped_builder(state, id) {
        return false;
    }
    rebind_lost_builders(state, id);
    let Some(target) = unbound_project(&state.settlements, id) else {
        return false;
    };
    let project = state
        .settlements
        .get(id)
        .and_then(|record| access::project_for_structure(record, &target));
    // The wake reason belongs to the project being bound, not to whichever
    // project happens to be first (D8 review R3-8).
    let ordered = project.is_some_and(|project| project.ordered);
    // Extraction workers are lent to construction one at a time and only while
    // the settlement holds a single new building; from two projects on,
    // gathering keeps its workers and parallel sites recruit ordinary
    // residents (D8). A level upgrade is never staffed that way: the only
    // lumberjack may not build the lumber camp whose planks he would have
    // produced, or the site waits for materials nobody else can make (the
    // adopted village: `lumber_camp:2` bound at 0% for 20,000 ticks, no
    // Storage ever, and the unbound `mason:2` behind it refused every
    // admission).
    let may_borrow = project.is_none_or(|project| project.building.is_none())
        && access::projects_of(&state.settlements, id).count() == 1;
    let protected = protected_gatherer(state, id, ordered);
    // A native Builder already on the settlement takes the first unbound
    // project directly, with no recruitment and no profession change; it must
    // still reach storage, or a walled builder would hold the project. A
    // resident the stall watcher just released from this project is chosen
    // after every candidate that was not released from it, whichever group it
    // comes from: otherwise a shunned Builder beats a fresh retrain and the
    // stall repeats for its own uuid. Inside each of those two groups the
    // native Builder still comes before a retrain, and its usual priority
    // order stands. The shun list is read once, on the simulation clock.
    let game = state.tick_control.game_ticks(state.tick);
    let shun_list = state
        .settlements
        .builder_watch
        .get(&(id, target.clone()))
        .map(|watch| watch.shunned.clone())
        .unwrap_or_default();
    let released = |uuid: uuid::Uuid| {
        shun_list
            .iter()
            .any(|&(known, until)| known == uuid && game < until)
    };
    // (shunned, group, priority): group 0 is a native Builder, 1 a retrain.
    let mut candidates: Vec<(u32, u32, u32, EntitySlot)> = Vec::new();
    for slot in residents(state, id) {
        if !free_native_builder(state, id, slot) || storage_unreached(state, slot) {
            continue;
        }
        let uuid = state.entities.row(slot).uuid;
        candidates.push((u32::from(released(uuid)), 0, 0, slot));
    }
    for slot in residents(state, id) {
        if storage_unreached(state, slot) {
            continue;
        }
        let Some(priority) = recruit_priority(state, id, slot, may_borrow, protected) else {
            continue;
        };
        let uuid = state.entities.row(slot).uuid;
        candidates.push((u32::from(released(uuid)), 1, priority, slot));
    }
    // Stable: equal keys keep the resident order.
    candidates.sort_by_key(|&(shunned, group, priority, _)| (shunned, group, priority));
    let mut cache = crate::settlements::allocator::PoiCache::default();
    let mut path = Vec::new();
    let mut tried = 0;
    let mut retrains = 0;
    let mut chosen = None;
    for (_, group, _, slot) in candidates {
        if group == 1 {
            if retrains == BUILDER_CANDIDATES {
                continue;
            }
            retrains += 1;
        }
        tried += 1;
        if probe_storage(state, id, slot, &mut cache, &mut path) {
            chosen = Some(slot);
            break;
        }
    }
    let Some(slot) = chosen else {
        return tried > 0;
    };
    let profession = state
        .entities
        .row(slot)
        .villager
        .as_ref()
        .unwrap()
        .data
        .profession;
    if profession == Profession::Builder {
        bind_first_unbound(state, id, slot);
        return false;
    }
    // Ordinary recruits keep the authored builder career. Only extraction
    // workers are loaned to construction and restored on completion.
    let borrowed = match profession {
        Profession::Miner | Profession::Lumberjack => Some(profession),
        _ => None,
    };
    let binding = Some((state.entities.row(slot).uuid, borrowed));
    if let Some(record) = state.settlements.get_mut(id)
        && access::bind_builder(record, &target, binding)
    {
        record.revision = record.revision.saturating_add(1);
    }
    let v = state
        .entities
        .row_mut(slot)
        .villager
        .as_mut()
        .expect("builder candidate");
    v.data.profession = Profession::Builder;
    v.offers.clear();
    v.job_site = None;
    v.navigation_target = None;
    v.navigation_path.clear();
    v.navigation_chunks.clear();
    v.navigation_repath_at = 0;
    crate::villager::sync_appearance(state, slot);
    false
}
