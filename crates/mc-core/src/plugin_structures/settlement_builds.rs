//! Settlement sources for the canonical structure ledger and executor. This
//! adapter owns neither a placement cursor nor a second placement loop.
pub(crate) use super::portions::PortionKind;
use super::*;
use crate::settlements::{SettlementId, inventory};
use crate::tick::navigation::interactable_door;

#[path = "settlement_builds_perimeter.rs"]
pub(crate) mod perimeter;
#[path = "settlement_builds_carry.rs"]
pub(crate) mod released_carry;

pub(crate) fn owner(id: SettlementId) -> String {
    format!("@settlement:{}", id.0)
}

pub(crate) struct PlannedCell {
    pub at: [i32; 3],
    pub state: u32,
    pub resource: Option<String>,
    pub quantity: u32,
    pub portion: PortionKind,
}

pub(crate) fn prepare(
    state: &mut TickState,
    settlement: SettlementId,
    blueprint: String,
    bounds: ScriptWorldBounds,
    site: ScriptWorldBounds,
    mut cells: Vec<PlannedCell>,
) -> Result<String, Failure> {
    if state.settlements.get(settlement).is_none() || cells.is_empty() || cells.len() > 32768 {
        return Err(Failure::InvalidRequest);
    }
    let origin = crate::settlements::blueprints::get(&state.registry, &blueprint)
        .map(|blueprint| {
            let height = i32::from(
                blueprint
                    .footprint(crate::settlements::blueprints::Rotation::from_quarter_turns(0))[1],
            );
            [site.min[0], site.max[1] - height + 1, site.min[2]]
        })
        .unwrap_or(site.min);
    if expedition_reserved(state, bounds, Some((settlement, &blueprint, origin))) {
        return Err(Failure::Blocked);
    }
    let ledger = ledger(state)?;
    if ledger.structures().values().any(|record| {
        let same_settlement = record.settlement == Some(settlement);
        // An in-flight structure of this settlement holds its own site, not the
        // wide clear-stage window: a neighbour lot may be prepared beside it
        // (D8 parallel construction). Foreign and committed structures keep the
        // full reservation.
        let held = if same_settlement && record.snapshot.state != ScriptStructureState::Committed {
            site_reservation(state, record).ok()
        } else {
            reserved_bounds(record).ok()
        };
        let wanted = if same_settlement || record.snapshot.state == ScriptStructureState::Committed
        {
            site
        } else {
            bounds
        };
        record.snapshot.dimension == state.dimension.name()
            && record.snapshot.state != ScriptStructureState::Cancelled
            && !spent_free_work(record)
            && held.is_some_and(|existing| overlaps(existing, wanted))
            // Only a *committed* structure on the same lot may be rebuilt or
            // upgraded in place; an in-flight structure on that lot blocks a
            // second admission (D8).
            && !(record.settlement == Some(settlement)
                && record.snapshot.state == ScriptStructureState::Committed
                && same_site(state, record, origin)
                && record
                    .snapshot
                    .blueprint_id
                    .strip_prefix("krasnokamen-settlements:")
                    == Some(blueprint.as_str()))
    }) {
        return Err(Failure::Blocked);
    }
    let revision = next(ledger.revision)?;
    let id = format!("settlement-{}-{revision}", settlement.0);
    if cells
        .windows(2)
        .any(|pair| pair[0].portion > pair[1].portion)
    {
        return Err(Failure::InvalidRequest);
    }
    // Source fills lead all air cuts, including registered-tree clearing.
    let liquid_stage =
        crate::settlements::construction::preparation::liquid::stage_cells(state, &cells);
    let liquid_proof =
        crate::settlements::construction::preparation::liquid::proof(state, &cells, site.min[1]);
    let bounds = match &liquid_proof {
        Some(proof) => ScriptWorldBounds::new(
            [
                bounds.min[0] - 1,
                bounds.min[1].min(proof.lowest),
                bounds.min[2] - 1,
            ],
            [bounds.max[0] + 1, bounds.max[1], bounds.max[2] + 1],
        )
        .map_err(|_| Failure::InvalidRequest)?,
        None => bounds,
    };
    let image = fingerprint(state, bounds, true)?;
    if !liquid_stage.is_empty() {
        for index in liquid_stage {
            cells[index].portion = PortionKind::Liquid;
        }
        cells.sort_by_key(|cell| cell.portion);
    }
    if cells.iter().any(|cell| {
        (0..3).any(|axis| cell.at[axis] < bounds.min[axis] || cell.at[axis] > bounds.max[axis])
    }) {
        return Err(Failure::InvalidRequest);
    }
    let mut groups: Vec<(PortionKind, Vec<Cell>)> = Vec::with_capacity(7);
    for cell in cells {
        if groups.last().is_none_or(|(kind, _)| *kind != cell.portion) {
            groups.push((cell.portion, Vec::new()));
        }
        groups.last_mut().expect("portion group").1.push(Cell {
            at: cell.at,
            state: cell.state,
            resource: cell.resource,
            quantity: cell.quantity,
        });
    }
    let mut counts = BTreeMap::new();
    let mut stages = Vec::with_capacity(groups.len());
    let mut batches = Vec::with_capacity(groups.len());
    for (kind, cells) in groups {
        if cells.is_empty() {
            continue;
        }
        let mut stage_counts = BTreeMap::new();
        for cell in &cells {
            if let Some(resource) = &cell.resource {
                *stage_counts.entry(resource.clone()).or_insert(0) += u64::from(cell.quantity);
                *counts.entry(resource.clone()).or_insert(0) += u64::from(cell.quantity);
            }
        }
        stages.push(ScriptStructureStagePlan::new(
            kind.name().into(),
            cells.len() as u32,
            cells.len() as u64,
            materials(&stage_counts),
        ));
        batches.push(cells);
    }
    let portions = portions::certify(state, &batches)?;
    let plan = resource_plan(&stages);
    if !material_free(&stages) {
        plan.validate().map_err(|_| Failure::InvalidRequest)?;
    }
    let snapshot = ScriptStructureSnapshot::new(
        id.clone(),
        format!("krasnokamen-settlements:{blueprint}"),
        state.dimension.name().into(),
        ScriptStructureState::Prepared,
        revision,
        site.min,
        0,
        std::array::from_fn(|axis| site.max[axis] - site.min[axis] + 1),
        stages,
        0,
        0,
        inventories::resource_plan_hash(&plan),
        None,
        0,
        Vec::new(),
        materials(&counts),
        None,
        Vec::new(),
    );
    snapshot.validate().map_err(|_| Failure::InvalidRequest)?;
    drop(ledger);
    let mut ledger = ledger_mut(state)?;
    ledger.insert_structure(
        id.clone(),
        Structure {
            owner: owner(settlement),
            settlement: Some(settlement),
            liquid: liquid_proof,
            settlement_preparation: (bounds != site).then_some(bounds),
            snapshot,
            blueprint_hash: inventories::hash(&batches),
            image,
            portions,
            cut_credits: BTreeMap::new(),
            crafting_delta: BTreeMap::new(),
            admission: provenance::Admission::survey(state),
            cells: batches,
        },
    );
    ledger.revision = revision;
    save(state, ledger);
    Ok(id)
}

pub(crate) fn area_reserved(state: &TickState, bounds: ScriptWorldBounds) -> bool {
    ledger(state).map_or(true, |ledger| {
        ledger.structures().values().any(|record| {
            record.snapshot.dimension == state.dimension.name()
                && record.snapshot.state != ScriptStructureState::Cancelled
                && reserved_bounds(record).is_ok_and(|existing| overlaps(existing, bounds))
        })
    })
}

/// Finished road paving and meadow clearing: free surface work that leaves
/// nothing to protect. Lots and clearings keep honouring it through
/// [`area_reserved`]; the perimeter wall, whose line crosses paved roads and
/// cleared meadow, and the well do not.
fn spent_free_work(record: &Structure) -> bool {
    record.snapshot.state == ScriptStructureState::Committed
        && record
            .snapshot
            .blueprint_id
            .strip_prefix("krasnokamen-settlements:")
            .is_some_and(|name| {
                matches!(
                    name,
                    crate::settlements::layout::ROAD | crate::settlements::layout::MEADOW
                )
            })
}

/// [`area_reserved`] without the spent free work of [`spent_free_work`].
pub(crate) fn area_held(state: &TickState, bounds: ScriptWorldBounds) -> bool {
    ledger(state).map_or(true, |ledger| {
        ledger.structures().values().any(|record| {
            record.snapshot.dimension == state.dimension.name()
                && record.snapshot.state != ScriptStructureState::Cancelled
                && !spent_free_work(record)
                && reserved_bounds(record).is_ok_and(|existing| overlaps(existing, bounds))
        })
    })
}

pub(crate) fn cancel(state: &mut TickState, id: SettlementId) -> Result<(), Failure> {
    let ledger = ledger(state)?;
    if !ledger.structures().values().any(|record| {
        record.settlement == Some(id) && record.snapshot.state != ScriptStructureState::Cancelled
    }) {
        return Ok(());
    }
    drop(ledger);
    let mut ledger = ledger_mut(state)?;
    let revision = next(ledger.revision)?;
    for record in ledger.structures_mut_where(|record| record.settlement == Some(id)) {
        record.snapshot.state = ScriptStructureState::Cancelled;
        record.snapshot.revision = revision;
        record.snapshot.pause_reason = None;
        record.snapshot.reservation_ref = None;
    }
    ledger.revision = revision;
    save(state, ledger);
    Ok(())
}

/// Cancel one prepared structure of this settlement, leaving committed
/// structures and the materials already in stock or carry untouched.
pub(crate) fn cancel_structure(
    state: &mut TickState,
    settlement: SettlementId,
    handle: &str,
) -> Result<(), Failure> {
    let mut ledger = ledger_mut(state)?;
    structure(&ledger, &owner(settlement), handle)?;
    let revision = next(ledger.revision)?;
    let record = ledger.structure_mut(handle).ok_or(Failure::NotFound)?;
    record.snapshot.state = ScriptStructureState::Cancelled;
    record.snapshot.revision = revision;
    record.snapshot.pause_reason = None;
    record.snapshot.reservation_ref = None;
    ledger.revision = revision;
    save(state, ledger);
    Ok(())
}

pub(crate) fn status(
    state: &TickState,
    settlement: SettlementId,
    handle: &str,
) -> Result<ScriptStructureSnapshot, Failure> {
    let ledger = ledger(state)?;
    Ok(structure(&ledger, &owner(settlement), handle)?
        .snapshot
        .clone())
}

/// A missing or unreadable ledger is not evidence of completion. The
/// canonical cursor moves back to Running if a paid repair becomes due.
pub(crate) fn committed(state: &TickState, settlement: SettlementId, handle: &str) -> bool {
    ledger(state).is_ok_and(|ledger| {
        ledger.structures().get(handle).is_some_and(|record| {
            record.settlement == Some(settlement)
                && record.snapshot.state == ScriptStructureState::Committed
        })
    })
}

/// Read the live outstanding materials without cloning stages, placement
/// evidence, consumed stock or the other fields of a status snapshot.
pub(crate) fn with_remaining<T>(
    state: &TickState,
    settlement: SettlementId,
    handle: &str,
    read: impl FnOnce(&[ScriptStructureMaterial]) -> T,
) -> Result<T, Failure> {
    let ledger = ledger(state)?;
    let record = structure(&ledger, &owner(settlement), handle)?;
    Ok(read(&record.snapshot.remaining))
}

/// Material and excavation stock this exact site's released builder owes back.
pub(crate) fn return_items(
    state: &TickState,
    settlement: SettlementId,
    handle: &str,
) -> Result<Vec<u32>, Failure> {
    let ledger = ledger(state)?;
    let record = structure(&ledger, &owner(settlement), handle)?;
    let mut items: Vec<_> = record.cut_credits.keys().copied().collect();
    for material in record
        .snapshot
        .consumed
        .iter()
        .chain(&record.snapshot.remaining)
    {
        let name =
            mc_data::Identifier::parse(&material.resource).map_err(|_| Failure::InvalidRequest)?;
        items.push(
            state
                .registry
                .items
                .id_of(&name)
                .ok_or(Failure::InvalidRequest)?,
        );
    }
    Ok(items)
}

/// N3 alone pauses a grown certified sapling as `footprint_changed`. Before
/// any felling, its owner order may be cancelled and requeued in the same FIFO
/// slot. Otherwise recovery resumes with the pending per-cell evidence intact.
/// Completed fill/build damage is appended as a newly certified repair portion;
/// a solid foreign replacement of an already-processed cell is left alone.
/// Returns whether recovery resumed or cancelled the structure.
pub(crate) fn recover(
    state: &mut TickState,
    settlement: SettlementId,
    handle: &str,
) -> Result<bool, Failure> {
    let ledger = ledger(state)?;
    let record = structure(&ledger, &owner(settlement), handle)?;
    let paused = record.snapshot.state == ScriptStructureState::Paused
        && record.snapshot.pause_reason.as_deref() == Some("footprint_changed");
    let committed = record.snapshot.state == ScriptStructureState::Committed;
    if !paused && !committed {
        return Ok(false);
    }
    let retry = (paused
        && record.snapshot.consumed.is_empty()
        // Once any clear cell is worked the manifest itself authorizes the
        // remaining cells; cancelling here could never re-certify a partially
        // felled tree whose registration the cut already retired.
        && record.snapshot.completed_work_units == 0
        && record
            .snapshot
            .stages
            .get(record.snapshot.current_stage_index as usize)
            .is_some_and(|stage| PortionKind::is_preparation(&stage.stage))
        // Only a registered root that grew out of its certified sapling, and
        // only while the order keeps its queue slot, may cancel.
        && crate::settlements::construction::preparation::stale_tree_certification(
            state,
            settlement,
            handle,
            &record
                .cells
                .get(record.snapshot.current_stage_index as usize)
                .map(|cells| {
                    cells
                        .iter()
                        .skip(record.snapshot.completed_work_units as usize)
                        .map(|cell| cell.at)
                        .collect::<Vec<_>>()
                })
                .unwrap_or_default(),
            |block| {
                state
                    .registry
                    .blocks
                    .by_id(mc_world::BlockStateId(block))
                    .is_some_and(|definition| {
                        definition.block.id.path().ends_with("_sapling")
                    })
            },
        ))
    .then(|| {
        crate::settlements::construction::preparation::changed_project(state, settlement, handle)
    })
    .flatten();
    if let Some(project) = retry {
        drop(ledger);
        crate::settlements::construction::retry_preparation(state, settlement, &project)
            .map_err(|_| Failure::Blocked)?;
        return Ok(true);
    }
    let target = world(state, &record.snapshot.dimension)?;
    let repair = repair_cells(target, record)?;
    if committed && repair.is_empty() {
        return Ok(false);
    }
    if let Some(proof) = &record.liquid {
        crate::settlements::construction::preparation::liquid::revalidate(
            target,
            state.settlements.get(settlement),
            proof,
            record.snapshot.origin,
            record.snapshot.reserved_footprint,
        )?;
    }
    drop(ledger);
    let mut ledger = ledger_mut(state)?;
    let mut record = take_structure(&mut ledger, &owner(settlement), handle)?;
    // The repair stage is derived afresh, so repeated interference cannot
    // accumulate stages or charge again for cells already repaired.
    if let Some(index) = record
        .snapshot
        .stages
        .iter()
        .position(|stage| stage.stage == "repair")
    {
        record.snapshot.stages.truncate(index);
        record.cells.truncate(index);
        record.portions.truncate(index);
        if record.snapshot.current_stage_index as usize >= index {
            record.snapshot.current_stage_index = index as u32;
            record.snapshot.completed_work_units = 0;
        }
    }
    if !repair.is_empty() {
        let mut counts = BTreeMap::new();
        for cell in &repair {
            if let Some(resource) = &cell.resource {
                *counts.entry(resource.clone()).or_insert(0) += u64::from(cell.quantity);
            }
        }
        record.snapshot.stages.push(ScriptStructureStagePlan::new(
            "repair".into(),
            repair.len() as u32,
            repair.len() as u64,
            materials(&counts),
        ));
        record
            .portions
            .extend(portions::certify(state, std::slice::from_ref(&repair))?);
        record.cells.push(repair);
    }
    record.snapshot.resource_plan_hash =
        inventories::resource_plan_hash(&resource_plan(&record.snapshot.stages));
    record.snapshot.remaining = remaining(&record);
    record.snapshot.state = if record.snapshot.current_stage_index as usize == record.cells.len() {
        ScriptStructureState::Committed
    } else {
        ScriptStructureState::Running
    };
    record.snapshot.pause_reason = None;
    ledger.revision = next(ledger.revision)?;
    record.snapshot.revision = ledger.revision;
    ledger.insert_structure(handle.to_owned(), record);
    save(state, ledger);
    Ok(true)
}

/// Name of the final stage that re-places authored cells a foreign edit emptied.
const REPAIR: &str = "repair";

/// Admission of a paid wall uses the same last-write and emptiness rules
/// as recovery. The paid manifest is the only source of replacement costs.
fn repair_cells(target: &TickState, record: &Structure) -> Result<Vec<Cell>, Failure> {
    let mut repair = Vec::new();
    let mut seen = BTreeSet::new();
    for (index, stage) in record.snapshot.stages.iter().enumerate().rev() {
        if !matches!(stage.stage.as_str(), "liquid" | "fill" | "build") {
            continue;
        }
        let current = record.snapshot.current_stage_index as usize;
        let completed = if current > index {
            record.cells[index].len()
        } else if current == index {
            record.snapshot.completed_work_units as usize
        } else {
            0
        };
        for cell in record.cells[index].iter().take(completed).rev() {
            if !seen.insert(cell.at)
                || free_soil_work(target, cell)
                || harvestable_crop(target, cell)
            {
                continue;
            }
            let now = target
                .world
                .block_at(cell.at[0], cell.at[1], cell.at[2])
                .ok_or(Failure::Unloaded)?;
            let actual = target
                .registry
                .blocks
                .by_id(mc_world::BlockStateId(now))
                .ok_or(Failure::InvalidRequest)?;
            let expected = target
                .registry
                .blocks
                .by_id(mc_world::BlockStateId(cell.state))
                .ok_or(Failure::InvalidRequest)?;
            // Only an emptied cell is re-placed, as in `reopen_emptied`: a
            // solid foreign block in a placed cell keeps its place. Authored
            // farmland over natural soil is the exception (`farmland_over_soil`):
            // the build placed it over that same soil, so a floor back to
            // grass/dirt is emptied construction work, not a foreign block.
            if actual.block.raw_id != expected.block.raw_id
                && (crate::settlements::construction::clearable(target, now)
                    || farmland_over_soil(target, cell, now))
            {
                repair.push(cell.clone());
            }
        }
    }
    repair.reverse();
    if perimeter::kind(record) == Some(crate::settlements::layout::GATE) {
        // Old gates could store the door ahead of its other jamb.
        repair.sort_by_key(|cell| interactable_door(&target.registry, cell.state));
    }
    Ok(repair)
}

/// Only the paid levels of this exact site can retire an old crop bed.
fn site_chain<'a>(
    state: &TickState,
    ledger: &'a Ledger,
    settlement: SettlementId,
    record: &Structure,
) -> Vec<&'a Structure> {
    let Some(origin) = blueprint_origin(state, record) else {
        return Vec::new();
    };
    let Some(blueprint) = record
        .snapshot
        .blueprint_id
        .strip_prefix("krasnokamen-settlements:")
    else {
        return Vec::new();
    };
    committed_chain(state, ledger, settlement, blueprint, origin)
}

/// The cells the executed build chain wrote at this site, last write per position, inside the
/// record's own box. A level record stores only its diff, so an upgrade's own image is the fold of
/// every committed record (oldest first, a later level overriding an earlier one); a position whose
/// last write is air was removed and drops out. Only cells `validate` accepts are returned: the
/// chain also holds the previous level's fill below this site's floor and its detour or retired
/// cells, and such a stale cell inside the `repair` stage would make the ledger invalid at startup
/// (a slope foundation's protruding fill is worked by the L1 builder, `minecraft:dirt` and so not
/// free soil work; `plugin_structures::validate` requires every cell inside
/// `bounds_of_structure(record)`). The wire cell is borrowed from the held ledger: the caller clones
/// only the cells it queues.
fn inherited<'a>(
    state: &TickState,
    ledger: &'a Ledger,
    settlement: SettlementId,
    record: &Structure,
) -> BTreeMap<[i32; 3], &'a Cell> {
    let mut cells = BTreeMap::new();
    let Ok(box_bounds) = super::bounds_of_structure(record) else {
        return cells;
    };
    for record in site_chain(state, ledger, settlement, record) {
        for cell in record.cells.iter().flatten() {
            cells.insert(cell.at, cell);
        }
    }
    cells.retain(|at, cell| inside(&box_bounds, *at) && cell.state != state.registry.states.air);
    cells
}

/// The blueprint origin a committed record was planned on: `same_site` compares an origin against
/// exactly this derivation (`bounds.min.x`, `bounds.max.y - height + 1`, `bounds.min.z` of the
/// record's own site bounds), so the chain lookup must pass it rather than
/// `snapshot.origin` (the raw site minimum). A level-1 foundation on a slope keeps its fill below
/// the floor and an upgrade sites at the floor, so the two differ whenever the ground steps down.
fn blueprint_origin(state: &TickState, record: &Structure) -> Option<[i32; 3]> {
    let blueprint = record
        .snapshot
        .blueprint_id
        .strip_prefix("krasnokamen-settlements:")
        .and_then(|id| crate::settlements::blueprints::get(&state.registry, id))?;
    let size = blueprint.footprint(crate::settlements::blueprints::Rotation::from_quarter_turns(0));
    let bounds = super::bounds(record.snapshot.origin, record.snapshot.reserved_footprint).ok()?;
    Some([
        bounds.min[0],
        bounds.max[1] - i32::from(size[1]) + 1,
        bounds.min[2],
    ])
}

fn inside(bounds: &ScriptWorldBounds, at: [i32; 3]) -> bool {
    bounds.min[0] <= at[0]
        && at[0] <= bounds.max[0]
        && bounds.min[1] <= at[1]
        && at[1] <= bounds.max[1]
        && bounds.min[2] <= at[2]
        && at[2] <= bounds.max[2]
}

/// Whether a manifest cell is free soil work: no material was ever charged, so
/// the cell only rewrites the ground already there.
fn free_soil_work(state: &TickState, cell: &Cell) -> bool {
    cell.resource.is_none()
        && state
            .registry
            .blocks
            .by_id(mc_world::BlockStateId(cell.state))
            .is_some_and(|definition| matches!(definition.block.id.path(), "dirt" | "dirt_path"))
}

/// Whether a manifest cell holds a farm crop. An authored crop cell is
/// farm work after the build, never a repair debt: the native harvest
/// replants a mature crop atomically to age 0 in the same `set_block`
/// (same raw id, so it never reaches this derivation), and an emptied
/// crop over its farmland support must not reopen a `wheat_seeds`
/// repair stage. Seed-24 gate 20261124T195404: that reopen held the
/// settlement's only construction slot for 39 000 ticks (structure
/// `settlement-1-229`, watermark 215/225), so no House was admitted.
/// The farmland support below a crop is not covered by this skip; see
/// [`farmland_over_soil`].
fn harvestable_crop(state: &TickState, cell: &Cell) -> bool {
    state
        .registry
        .blocks
        .by_id(mc_world::BlockStateId(cell.state))
        .is_some_and(|definition| {
            matches!(
                definition.block.id.path(),
                "wheat" | "carrots" | "potatoes" | "beetroots"
            )
        })
}

/// Whether an authored farmland cell now holds natural soil: authored
/// farmland per the farming registry authority
/// (`state.registry.farming.is_farmland`, as `relayout::village_soil`
/// uses it) over the soil family `relayout::soil` owns. Such soil is
/// solid, so the `clearable` gate alone skipped it and completion
/// certified a farm whose floor had reverted to soil, masking the
/// pending floor repair. Every other solid stays foreign and keeps
/// its place. Farmland is free soil work (`resource` is `None`), so
/// this repair charges no material and cannot strand the builder.
fn farmland_over_soil(state: &TickState, cell: &Cell, now: u32) -> bool {
    state.registry.farming.is_farmland(cell.state)
        && crate::settlements::construction::relayout::soil(state, now)
}

/// A paid fence in an older upgrade replaced a crop but left its tilled
/// support in the preceding level. Read the plan, not a player's live cover.
fn retired_bed<'a>(
    state: &TickState,
    cell: &Cell,
    planned: impl FnOnce([i32; 3]) -> Option<&'a Cell>,
) -> bool {
    let [x, y, z] = cell.at;
    state.registry.farming.is_farmland(cell.state)
        && planned([x, y + 1, z])
            .and_then(|above| above.resource.as_deref())
            .is_some_and(|name| name.ends_with("_fence"))
}

/// Free soil work can only rewrite the ground already present, never create
/// ground or destroy a foreign block. Debit and publication share this mask.
pub(super) fn soil_work_noop(
    state: &TickState,
    ledger: &Ledger,
    record: &Structure,
    cell: &Cell,
    current: u32,
) -> bool {
    if cell.resource.is_some() {
        return false;
    }
    if state.registry.farming.is_farmland(cell.state)
        && record.snapshot.stages[record.snapshot.current_stage_index as usize].stage == REPAIR
    {
        // A saved repair may already name this soil. Retire only that work
        // unit; keep the cursor, all payments and every other bed intact.
        if !crate::settlements::construction::clearable(state, current)
            && !farmland_over_soil(state, cell, current)
        {
            return true;
        }
        return retired_bed(state, cell, |at| {
            // During advance the current record is taken out of the ledger.
            // Read its last write first, then just this column of earlier levels.
            fn last_write(level: &Structure, at: [i32; 3]) -> Option<&Cell> {
                level
                    .cells
                    .iter()
                    .flatten()
                    .rev()
                    .find(|entry| entry.at == at)
            }
            last_write(record, at).or_else(|| {
                let id = record.settlement?;
                if !inside(&super::bounds_of_structure(record).ok()?, at) {
                    return None;
                }
                site_chain(state, ledger, id, record)
                    .into_iter()
                    .rev()
                    .find_map(|level| last_write(level, at))
            })
        });
    }
    if crate::settlements::construction::preparation::liquid::fluid_block(state, current) {
        return false;
    }
    if cell.state == state.registry.states.dirt {
        return !crate::settlements::construction::relayout::village_soil(state, current);
    }
    Some(cell.state) == crate::settlements::layout::paved_state(state)
        && current != cell.state
        && !crate::settlements::construction::relayout::soil(state, current)
}

/// Completion check of a committed building structure: an authored
/// (non-air) cell that a foreign edit emptied (air or a replaceable plant where
/// the blueprint needs a block) is queued into the `repair` stage, which the
/// ordinary placement loop then re-places, paying the cell's material again;
/// the structure leaves `Committed` for `Running`. A solid foreign block in an
/// authored cell is not emptied and is never replaced, with one narrow
/// exception: authored farmland now holding natural soil
/// (`farmland_over_soil`) is queued like an emptied cell, because the
/// build placed that floor over the same soil. No other solid and no
/// authored crop cell is re-placed here.
/// The completion pass runs whenever a builder has no next cell while the
/// certificate refuses, which is every stall tick, so the scan borrows the
/// chain's cells and clones only the ones it queues. Returns whether cells were
/// queued (the building must not be certified yet).
pub(crate) fn reopen_emptied(
    state: &mut TickState,
    settlement: SettlementId,
    handle: &str,
) -> Result<bool, Failure> {
    let ledger = ledger(state)?;
    let record = structure(&ledger, &owner(settlement), handle)?;
    if record.snapshot.state != ScriptStructureState::Committed {
        return Ok(false);
    }
    let target = world(state, &record.snapshot.dimension)?;
    let identity = |block: u32| {
        target
            .registry
            .blocks
            .by_id(mc_world::BlockStateId(block))
            .map(|definition| definition.block.raw_id)
    };
    // The current manifest keeps its own order and prices. Inherited cells
    // fill the rest of the image within this site's box, last write wins.
    let image = inherited(state, &ledger, settlement, record);
    let mut seen = BTreeSet::new();
    let mut stale = Vec::new();
    for cell in record
        .cells
        .iter()
        .flatten()
        .rev()
        .chain(image.values().copied())
    {
        if !seen.insert(cell.at)
            || cell.state == target.registry.states.air
            || free_soil_work(target, cell)
            || harvestable_crop(target, cell)
        {
            continue;
        }
        let now = target
            .world
            .block_at(cell.at[0], cell.at[1], cell.at[2])
            .ok_or(Failure::Unloaded)?;
        if identity(now) != identity(cell.state)
            && (crate::settlements::construction::clearable(target, now)
                || farmland_over_soil(target, cell, now))
            && !retired_bed(target, cell, |at| image.get(&at).copied())
        {
            stale.push(cell.clone());
        }
    }
    if stale.is_empty() {
        return Ok(false);
    }
    drop(ledger);
    let mut ledger = ledger_mut(state)?;
    let mut record = take_structure(&mut ledger, &owner(settlement), handle)?;
    let certificate = portions::certify(state, std::slice::from_ref(&stale))?.remove(0);
    let mut counts = BTreeMap::new();
    for cell in &stale {
        if let Some(resource) = &cell.resource {
            *counts.entry(resource.clone()).or_insert(0) += u64::from(cell.quantity);
        }
    }
    let plan = ScriptStructureStagePlan::new(
        REPAIR.into(),
        stale.len() as u32,
        stale.len() as u64,
        materials(&counts),
    );
    // The repair stage is always the last: a second pass replaces its cells.
    let index = match record
        .snapshot
        .stages
        .iter()
        .position(|s| s.stage == REPAIR)
    {
        Some(index) => {
            record.snapshot.stages[index] = plan;
            record.cells[index] = stale;
            record.portions[index] = certificate;
            index
        }
        None => {
            record.snapshot.stages.push(plan);
            record.cells.push(stale);
            record.portions.push(certificate);
            record.snapshot.stages.len() - 1
        }
    };
    record.snapshot.current_stage_index = index as u32;
    record.snapshot.completed_work_units = 0;
    record.snapshot.state = ScriptStructureState::Running;
    record.snapshot.remaining = remaining(&record);
    record.snapshot.resource_plan_hash =
        inventories::resource_plan_hash(&resource_plan(&record.snapshot.stages));
    record.blueprint_hash = inventories::hash(&record.cells);
    ledger.revision = next(ledger.revision)?;
    record.snapshot.revision = ledger.revision;
    ledger.insert_structure(handle.to_owned(), record);
    save(state, ledger);
    Ok(true)
}

pub(crate) fn next_cell(
    state: &TickState,
    settlement: SettlementId,
    handle: &str,
) -> Result<Option<[i32; 3]>, Failure> {
    let ledger = ledger(state)?;
    let record = structure(&ledger, &owner(settlement), handle)?;
    Ok(record
        .cells
        .get(record.snapshot.current_stage_index as usize)
        .and_then(|cells| cells.get(record.snapshot.completed_work_units as usize))
        .map(|cell| cell.at))
}

/// The planned world state of the next cell, for naming a wait: the gate reads
/// the plan, not the block that is about to be replaced.
pub(crate) fn next_plan_state(
    state: &TickState,
    settlement: SettlementId,
    handle: &str,
) -> Result<Option<u32>, Failure> {
    let ledger = ledger(state)?;
    let record = structure(&ledger, &owner(settlement), handle)?;
    Ok(record
        .cells
        .get(record.snapshot.current_stage_index as usize)
        .and_then(|cells| cells.get(record.snapshot.completed_work_units as usize))
        .map(|cell| cell.state))
}

/// The cell outside the territory whose lapsed evidence or retained player
/// edit refuses this structure's next commit (PrepLifecycle §2.3), if any.
pub(crate) fn provenance_refusal(
    state: &TickState,
    settlement: SettlementId,
    handle: &str,
) -> Option<[i32; 3]> {
    let ledger = ledger(state).ok()?;
    let record = structure(&ledger, &owner(settlement), handle).ok()?;
    let index = record.snapshot.current_stage_index as usize;
    let offset = record.snapshot.completed_work_units as usize;
    let next = record.cells.get(index)?.get(offset..offset + 1)?;
    portions::lapsed_refusal(state, record)
        .ok()
        .flatten()
        .or_else(|| {
            provenance::refused_cell(
                state,
                settlement,
                record.admission,
                &record.cells,
                [index, offset],
                next,
            )
        })
}

/// Borrow the canonical stage rather than inferring clearing from a live tree:
/// leaves may decay before their already-planned removal cell is reached.
pub(crate) fn clearing(state: &TickState, settlement: SettlementId, handle: &str) -> bool {
    let Some(record) = state
        .plugins
        .get_domain(OWNER, &ledger::structure_key(handle))
    else {
        return false;
    };
    if record.get("settlement").and_then(serde_json::Value::as_u64) != Some(settlement.0) {
        return false;
    }
    let Some(snapshot) = record.get("snapshot") else {
        return false;
    };
    let Some(index) = snapshot
        .get("current_stage_index")
        .and_then(serde_json::Value::as_u64)
        .and_then(|index| usize::try_from(index).ok())
    else {
        return false;
    };
    snapshot
        .get("stages")
        .and_then(|stages| stages.get(index))
        .and_then(|stage| stage.get("stage"))
        .and_then(serde_json::Value::as_str)
        .is_some_and(PortionKind::is_preparation)
}

pub(crate) fn advance(
    state: &mut TickState,
    settlement: SettlementId,
    handle: &str,
    builder: uuid::Uuid,
) -> Result<bool, Failure> {
    if crate::settlements::economy::worker_reserved(state, Some(settlement), builder) {
        return Err(Failure::Busy);
    }
    let snapshot = status(state, settlement, handle)?;
    let stage = snapshot
        .stages
        .get(snapshot.current_stage_index as usize)
        .ok_or(Failure::Blocked)?;
    let terminal = snapshot.current_stage_index as usize + 1 == snapshot.stages.len()
        && snapshot.completed_work_units + 1 == stage.work_units;
    let (_, result) = execute_operation(
        state,
        &owner(settlement),
        &ScriptWorldStructureOperation::AdvanceStructure {
            operation_id: format!("settlement-build-{}", snapshot.revision),
            structure_id: handle.into(),
            stage: stage.stage.clone(),
            reservation_ref: builder.to_string(),
            expected_revision: snapshot.revision,
            work_units: 1,
        },
    )?;
    Ok(terminal && matches!(result, ScriptWorldStructureResult::Receipt { .. }))
}

pub(super) fn authorized(state: &TickState, record: &Structure) -> bool {
    record.settlement.is_some_and(|id| {
        record.owner == owner(id)
            && record.snapshot.dimension == state.dimension.name()
            && perimeter::safe_next(state, id, record)
            && state.settlements.get(id).is_some_and(|settlement| {
                crate::settlements::construction::project_for_structure(
                    settlement,
                    &record.snapshot.structure_id,
                )
                .is_some()
            })
    })
}

pub(crate) fn source_images(state: &TickState, id: SettlementId) -> Vec<inventory::Image> {
    let mut images: Vec<inventory::Image> = Vec::new();
    for position in crate::settlements::construction::sources(state, id)
        .into_iter()
        .take(64)
    {
        let endpoint = inventory::Endpoint::Container {
            dimension: state.dimension.name().into(),
            position,
        };
        let Ok(image) = inventory::load(state, &endpoint) else {
            continue;
        };
        // Fences contain physical identity, including both large-chest halves.
        if !images.iter().any(|before| before.fence == image.fence) {
            images.push(image);
        }
    }
    images
}

#[allow(clippy::too_many_arguments)]
pub(super) fn debit(
    state: &mut TickState,
    id: SettlementId,
    handle: &str,
    builder: &str,
    required: &BTreeMap<String, u64>,
    cells: &[super::Cell],
    expected: &[u32],
    // The stage being debited is the persisted `terrain` portion: ground-set
    // blocks are cleared and pay nothing (owner D27-4).
    uncredited: bool,
    retired_noop: &BTreeSet<[i32; 3]>,
    cut_credits: &mut BTreeMap<u32, u64>,
) -> Result<(), Failure> {
    if cells.len() != expected.len() {
        return Err(Failure::InvalidRequest);
    }
    let uuid = uuid::Uuid::parse_str(builder).map_err(|_| Failure::InvalidRequest)?;
    if crate::settlements::economy::worker_reserved(state, Some(id), uuid) {
        return Err(Failure::Busy);
    }
    let slot = state.entities.slot_of_uuid(uuid).ok_or(Failure::NotFound)?;
    if !state.entities.row(slot).villager.as_ref().is_some_and(|v| {
        v.settlement == Some(id) && v.data.profession == mc_villager::VillagerProfession::Builder
    }) {
        return Err(Failure::Forbidden);
    }
    // The handle names the project this step belongs to, and only the builder
    // bound to it may pay for its cells (S2). A step for another project's
    // handle is refused rather than run as an unowned advance, which would move
    // blocks without the clear-stage drop credit.
    let project = state
        .settlements
        .get(id)
        .and_then(|record| crate::settlements::construction::project_for_structure(record, handle))
        .filter(|project| project.builder.map(|(bound, _)| bound) == Some(uuid))
        .ok_or(Failure::Forbidden)?;
    // A solid cell may not be placed through another project's builder: that
    // body is not this site's to trap (D8 review SOL-4). The body is a box, not
    // a column: at 0.6 wide it straddles a cell edge and at 1.95 tall it owns
    // the cell above, so every non-air cell is tested against the whole box
    // (D8 review R3-3).
    let elsewhere: Vec<uuid::Uuid> = state
        .settlements
        .get(id)
        .map(|record| {
            crate::settlements::construction::projects(record)
                .filter(|other| other.structure != handle)
                .filter_map(|other| other.builder.map(|(bound, _)| bound))
                .collect()
        })
        .unwrap_or_default();
    for cell in cells
        .iter()
        .filter(|cell| cell.state != state.registry.states.air)
    {
        for resident in crate::settlements::construction::residents(state, id) {
            if !elsewhere.contains(&state.entities.row(resident).uuid) {
                continue;
            }
            let body = state.entities.body(resident);
            if body.height <= 0.0 || body.half_width <= 0.0 {
                continue;
            }
            let pos = state.entities.pos(resident);
            let lo = [pos[0] - body.half_width, pos[1], pos[2] - body.half_width];
            let hi = [
                pos[0] + body.half_width,
                pos[1] + body.height,
                pos[2] + body.half_width,
            ];
            let intersects = (0..3).all(|axis| {
                let min = f64::from(cell.at[axis]);
                lo[axis] < min + 1.0 && hi[axis] > min
            });
            if intersects {
                return Err(Failure::Blocked);
            }
        }
    }
    let lot = crate::settlements::forestry::lot_bounds(state, project);
    let mut drops = Vec::new();
    let mut loot = Vec::new();
    let mut clearance = crate::settlements::forestry::Clearance::verify();
    for (cell, expected) in cells.iter().zip(expected) {
        if retired_noop.contains(&cell.at) {
            continue;
        }
        let block = state
            .world
            .block_at(cell.at[0], cell.at[1], cell.at[2])
            .ok_or(Failure::Unloaded)?;
        // D10 source fills lead cuts; remaining lava must drain before a write.
        if let Some(wait) = crate::settlements::construction::preparation::liquid::write_wait(
            state, cell.at, cell.state,
        ) {
            if wait == "lava_draining" {
                crate::settlements::construction::preparation::liquid::wake(state, cell.at);
            }
            return Err(Failure::Blocked);
        }
        // Nothing is debited for a write the live world no longer allows: a cut
        // under the builder's own feet or under a falling block (it would drop
        // into the cleared cell or onto the builder), and a fill into lava the
        // admitted plan never held (a late flow the proof did not cover).
        if cell.state == state.registry.states.air
            && block != cell.state
            && crate::settlements::construction::preparation::terrain::cut_unsafe(
                state, slot, cell.at,
            )
        {
            return Err(Failure::Blocked);
        }
        if cell.state != state.registry.states.air
            && matches!(
                crate::settlements::construction::preparation::liquid::contained(state, block),
                Some((crate::fluids::Fluid::Lava, _))
            )
            && portions::identity(state, block)? != *expected
        {
            return Err(Failure::Blocked);
        }
        // Any actual cut into air, whichever branch credits it, never opens a
        // path for water or lava into the site.
        if cell.state == state.registry.states.air && block != cell.state {
            crate::settlements::construction::preparation::liquid::dry_cut(state, cell.at)?;
        }
        // Paving and field retirement reshape existing soil without mining it.
        if free_soil_work(state, cell) {
            continue;
        }
        // Owner D27-4: a village clear of the planner's own ground removes the
        // block and pays nothing for removing it, whatever the player left there
        // (dirt, grass_block, coarse_dirt). The marker is the persisted `terrain`
        // portion: a record without that stage behaves exactly as before, and a
        // binary that does not know the name refuses the record. A player's
        // non-terrain block still pays its own drop through the paths below.
        if uncredited && crate::settlements::construction::excavatable(state, block) {
            continue;
        }
        if let Some(credit) = portions::village_drops(state, id, cell, *expected)? {
            drops.extend(credit.into_iter().map(|stack| (stack, false)));
            continue;
        }
        if cell.state != state.registry.states.air {
            continue;
        }
        if crate::settlements::forestry::tree_or_sapling(state, block) {
            let tree_drops = if portions::inside(state, id, cell.at) {
                crate::settlements::forestry::roll(state, cell.at, block)?
            } else {
                crate::settlements::forestry::drops(state, cell.at, block, lot, &mut clearance)?
            };
            drops.extend(tree_drops.into_iter().map(|stack| (stack, false)));
        } else if crate::settlements::construction::excavatable(state, block) {
            // Bounded terrain cut: recheck the cell the survey certified
            // immediately before the debit and credit its own mining drop in
            // this same transaction (the fluid check ran above).
            if !portions::inside(state, id, cell.at) && state.block_log.player_touched(cell.at) {
                return Err(Failure::Blocked);
            }
            let path = state
                .registry
                .blocks
                .by_id(mc_world::BlockStateId(block))
                .map(|definition| definition.block.id.path())
                .ok_or(Failure::Blocked)?;
            let item =
                crate::villager::mining::item_id(state, crate::villager::mining::drop_name(path))
                    .ok_or(Failure::Blocked)?;
            let count = crate::villager::mining::drop_count(path);
            drops.push((mc_data::ItemStack::new(item, count), true));
        } else if portions::inside(state, id, cell.at)
            && !crate::settlements::construction::clearable(state, block)
            && !crate::settlements::construction::relayout::crop(state, block)
        {
            drops.extend(
                portions::conserved_drops(state, cell.at, block)?
                    .into_iter()
                    .map(|stack| (stack, false)),
            );
        } else {
            // A log-tag variant excluded from tree ownership must never
            // pass through the flora path with an empty drop list.
            if state.registry.tree_logs.get(block as usize) == Some(&true) {
                return Err(Failure::Blocked);
            }
            loot.extend(
                crate::settlements::forestry::plant_drops(state, cell.at, block)?
                    .into_iter()
                    .map(|stack| (cell.at, stack)),
            );
            loot.extend(
                crate::settlements::construction::relayout::crop_drops(state, cell.at, block)
                    .into_iter()
                    .map(|stack| (cell.at, stack)),
            );
        }
    }
    if required.is_empty() && drops.is_empty() && loot.is_empty() {
        return Ok(());
    }
    let before = inventory::load(state, &inventory::Endpoint::VillagerCarry { uuid })?;
    let mut after = before.slots.clone();
    for (resource, quantity) in required {
        let mut remaining = *quantity;
        for stack in &mut after {
            if stack.count > 0
                && state
                    .registry
                    .items
                    .name_of(stack.item_id)
                    .is_some_and(|name| name.as_str() == resource)
            {
                let count = remaining.min(stack.count as u64);
                remaining -= count;
                stack.count -= count as i32;
                if stack.count == 0 {
                    *stack = mc_data::ItemStack::EMPTY;
                }
            }
        }
        if remaining != 0 {
            return Err(Failure::InsufficientItems);
        }
    }
    let mut changes = Vec::new();
    let mut spilled = Vec::new();
    if !drops.is_empty() || !loot.is_empty() {
        let mut images = source_images(state, id);
        // A receiver must remain physical after this step, including both
        // halves of a paired chest. Fetching sources are intentionally unchanged.
        let modified = |at: [i32; 3]| {
            cells.iter().any(|cell| {
                cell.at == at
                    && state
                        .world
                        .block_at(at[0], at[1], at[2])
                        .is_none_or(|now| now != cell.state && !retired_noop.contains(&at))
            })
        };
        images.retain(|image| {
            let inventory::Endpoint::Container { position, .. } = &image.endpoint else {
                return false;
            };
            !modified(*position)
                && !mc_placement::chests::storage_partner(
                    &state.registry.blocks,
                    crate::boundary::BlockPos {
                        x: position[0],
                        y: position[1],
                        z: position[2],
                    },
                    &|at| state.world.block_at(at.x, at.y, at.z),
                )
                .is_some_and(|(_, at)| modified([at.x, at.y, at.z]))
        });
        let mut post: Vec<_> = images.iter().map(|image| image.slots.clone()).collect();
        for (mut stack, soil) in drops {
            let credit = cut_credits.entry(stack.item_id).or_default();
            *credit = credit
                .checked_add(u64::try_from(stack.count).map_err(|_| Failure::InvalidRequest)?)
                .ok_or(Failure::Capacity)?;
            // Keep normal bank credit unchanged. Overflow stays on the bound
            // builder, journaled in this transaction; later Fill can spend it.
            stack.count = crate::settlements::construction_crafting::add_stack_partial(
                state, &mut post, &stack,
            );
            if stack.count > 0
                && (!soil
                    || !crate::settlements::construction_crafting::add_stack(
                        state,
                        std::slice::from_mut(&mut after),
                        &stack,
                    ))
            {
                return Err(Failure::InsufficientItems);
            }
        }
        // Non-storage plant loot retains vanilla ground drops. A storehouse
        // bootstrap must receive all its cut credits in bank or carry instead.
        for (at, stack) in loot {
            let credit = cut_credits.entry(stack.item_id).or_default();
            *credit = credit
                .checked_add(u64::try_from(stack.count).map_err(|_| Failure::InvalidRequest)?)
                .ok_or(Failure::Capacity)?;
            let mut fitted = post.clone();
            if crate::settlements::construction_crafting::add_stack(state, &mut fitted, &stack) {
                post = fitted;
            } else if crate::settlements::blueprints::get(&state.registry, &project.blueprint)
                .is_some_and(|blueprint| {
                    blueprint.kind == crate::settlements::buildings::BuildingKind::Storage
                })
            {
                if !crate::settlements::construction_crafting::add_stack(
                    state,
                    std::slice::from_mut(&mut after),
                    &stack,
                ) {
                    return Err(Failure::InsufficientItems);
                }
            } else {
                spilled.push((at, stack));
            }
        }
        changes.extend(images.into_iter().zip(post).filter_map(|(before, after)| {
            (before.slots != after).then_some(inventory::Change { before, after })
        }));
    }
    if before.slots != after {
        changes.push(inventory::Change { before, after });
    }
    // Loot credit and material debit precede the infallible native block edit
    // in the same tick transaction. Full storage leaves the tree untouched.
    // A registered root retires through `forestry::retire_missing` at an empty
    // trunk column only: retiring it cell by cell would remove the identity
    // evidence its own unfinished crown still needs.
    inventory::commit(state, changes)?;
    for (at, stack) in spilled {
        crate::tick::spawn_item_entity(
            state,
            [
                f64::from(at[0]) + 0.5,
                f64::from(at[1]) + 0.5,
                f64::from(at[2]) + 0.5,
            ],
            stack,
        );
    }
    Ok(())
}

pub(crate) fn missing(
    state: &TickState,
    id: SettlementId,
    handle: &str,
) -> Result<BTreeMap<String, u64>, Failure> {
    let snapshot = status(state, id, handle)?;
    let mut required: BTreeMap<String, u64> = snapshot
        .remaining
        .iter()
        .map(|material| (material.resource.clone(), material.quantity))
        .collect();
    // Only the resident bound to this project carries its materials: another
    // project's load never pays for these cells (D8 review SOL-5).
    let bound = state
        .settlements
        .get(id)
        .and_then(|record| crate::settlements::construction::project_for_structure(record, handle))
        .and_then(|project| project.builder)
        .map(|(uuid, _)| uuid);
    if let Some(uuid) = bound
        && let Some(slot) = state.entities.slot_of_uuid(uuid)
        && let Some(v) = state.entities.row(slot).villager.as_ref()
        && v.settlement == Some(id)
    {
        for stack in v.inventory.iter().flatten().filter(|stack| stack.count > 0) {
            if let Some(name) = state.registry.items.name_of(stack.item_id)
                && let Some(count) = required.get_mut(name.as_str())
            {
                *count = count.saturating_sub(stack.count as u64);
            }
        }
    }
    required.retain(|_, count| *count > 0);
    missing_stock(state, id, &required)
}

pub(super) fn remaining(record: &Structure) -> Vec<ScriptStructureMaterial> {
    let mut counts = BTreeMap::new();
    let current = record.snapshot.current_stage_index as usize;
    for (index, cells) in record.cells.iter().enumerate().skip(current) {
        let offset = if index == current {
            record.snapshot.completed_work_units as usize
        } else {
            0
        };
        for cell in cells.iter().skip(offset) {
            if let Some(resource) = &cell.resource {
                *counts.entry(resource.clone()).or_insert(0) += u64::from(cell.quantity);
            }
        }
    }
    materials(&counts)
}

pub(crate) fn missing_stock(
    state: &TickState,
    id: SettlementId,
    required: &BTreeMap<String, u64>,
) -> Result<BTreeMap<String, u64>, Failure> {
    let items = required
        .iter()
        .map(|(name, count)| {
            let name = mc_data::Identifier::parse(name).map_err(|_| Failure::InvalidRequest)?;
            let item = state
                .registry
                .items
                .id_of(&name)
                .ok_or(Failure::InvalidRequest)?;
            Ok((item, u32::try_from(*count).map_err(|_| Failure::Capacity)?))
        })
        .collect::<Result<Vec<_>, Failure>>()?;
    let images = source_images(state, id);
    if crate::settlements::construction_crafting::can_fund(state, &items, &images) {
        return Ok(BTreeMap::new());
    }
    Ok(
        crate::settlements::construction_crafting::missing_base(state, &items, &images)
            .into_iter()
            .filter_map(|(item, count)| {
                state
                    .registry
                    .items
                    .name_of(item)
                    .map(|name| (name.to_string(), u64::from(count)))
            })
            .collect(),
    )
}

/// Foundation cells extend the bottom of the ledger box, never its top.
/// Recover the exact authored floor from that top and the future footprint;
/// do not treat arbitrary vertically overlapping buildings as the same site.
/// The site a structure reserves, without its wide clear-stage window.
fn site_reservation(state: &TickState, record: &Structure) -> Result<ScriptWorldBounds, Failure> {
    let site = bounds(record.snapshot.origin, record.snapshot.reserved_footprint)?;
    // An unfinished structure holds the whole detour it must lay before it
    // retires the old line: a parallel lot may not take that corridor (P2-5).
    let paved = crate::settlements::layout::paved_state(state);
    let mut extent: Option<([i32; 3], [i32; 3])> = None;
    for cell in record.cells.iter().flatten() {
        if Some(cell.state) != paved {
            continue;
        }
        let (mut min, mut max) = extent.unwrap_or((cell.at, cell.at));
        for axis in 0..3 {
            min[axis] = min[axis].min(cell.at[axis]);
            max[axis] = max[axis].max(cell.at[axis]);
        }
        extent = Some((min, max));
    }
    let Some((min, max)) = extent else {
        return Ok(site);
    };
    let min = std::array::from_fn(|axis| site.min[axis].min(min[axis]));
    let max = std::array::from_fn(|axis| site.max[axis].max(max[axis]));
    ScriptWorldBounds::new(min, max).map_err(|_| Failure::InvalidRequest)
}

/// The authored site box of one active project: the canonical reservation the
/// structure was prepared with (origin plus reserved footprint). It exists for
/// every project kind, including the infrastructure blueprints that are not in
/// the catalog and so have no blueprint footprint (D8 review S2-2).
pub(crate) fn site_bounds(
    state: &TickState,
    settlement: SettlementId,
    handle: &str,
) -> Option<ScriptWorldBounds> {
    let ledger = ledger(state).ok()?;
    let record = ledger.structures().get(handle)?;
    if record.settlement != Some(settlement) {
        return None;
    }
    site_reservation(state, record).ok()
}

/// The site reservations of every other active project of the settlement,
/// resolved once so a planner tests many bodies against them without walking
/// the ledger per body.
pub(crate) fn other_sites(
    state: &TickState,
    settlement: SettlementId,
    except: &str,
) -> Vec<ScriptWorldBounds> {
    crate::settlements::construction::projects_of(&state.settlements, settlement)
        .filter(|other| other.structure != except)
        .filter_map(|other| site_bounds(state, other.settlement, &other.structure))
        .collect()
}

/// Whether any cell of the project's current stage satisfies `matches`, the
/// builder's question of which reach rule the stage's cells were planned under.
/// Read from the live record on every ask: recovery may substitute another
/// same-size set at the same index, so a memo keyed by the stage's index and
/// length would keep a rule the replaced cells never had (D7/D45 review). The
/// scan is bounded by the stage length and stops at its first terrain cell.
pub(crate) fn stage_has_terrain(
    state: &TickState,
    settlement: SettlementId,
    handle: &str,
    matches: impl Fn([i32; 3]) -> bool,
) -> bool {
    let Ok(ledger) = ledger(state) else {
        return false;
    };
    let Ok(record) = structure(&ledger, &owner(settlement), handle) else {
        return false;
    };
    record
        .cells
        .get(record.snapshot.current_stage_index as usize)
        .is_some_and(|cells| cells.iter().any(|cell| matches(cell.at)))
}

/// Whether a body standing with its feet at `pos` (half width, height) would
/// reach another active project's authored site, in another dimension or under
/// another owner excluded by construction. The test is against the canonical
/// site reservation, not the clear/felling envelope, and not a blueprint
/// footprint: a road, lamp, meadow, perimeter or standalone furnace has no
/// catalog footprint and must protect its site all the same (D8 review S2-2).
pub(crate) fn body_in_other_site(
    state: &TickState,
    settlement: SettlementId,
    except: &str,
    pos: [f64; 3],
    half_width: f64,
    height: f64,
) -> bool {
    if half_width <= 0.0 || height <= 0.0 {
        return false;
    }
    let lo = [pos[0] - half_width, pos[1], pos[2] - half_width];
    let hi = [pos[0] + half_width, pos[1] + height, pos[2] + half_width];
    crate::settlements::construction::projects_of(&state.settlements, settlement)
        .filter(|other| other.structure != except)
        .filter_map(|other| site_bounds(state, other.settlement, &other.structure))
        .any(|site| {
            (0..3).all(|axis| {
                lo[axis] < f64::from(site.max[axis]) + 1.0 && hi[axis] > f64::from(site.min[axis])
            })
        })
}

fn same_site(state: &TickState, record: &Structure, origin: [i32; 3]) -> bool {
    let Some(blueprint) = record
        .snapshot
        .blueprint_id
        .strip_prefix("krasnokamen-settlements:")
        .and_then(|id| crate::settlements::blueprints::get(&state.registry, id))
    else {
        return false;
    };
    let size = blueprint.footprint(crate::settlements::blueprints::Rotation::from_quarter_turns(0));
    bounds(record.snapshot.origin, record.snapshot.reserved_footprint).is_ok_and(|bounds| {
        origin
            == [
                bounds.min[0],
                bounds.max[1] - i32::from(size[1]) + 1,
                bounds.min[2],
            ]
    })
}

/// Resolve a town's workstation reference without decoding the world's
/// structure ledger on every villager admission. The borrowed JSON is the
/// canonical record itself; the settlement handle grants no custody alone.
pub(crate) fn furnace_workstation(
    state: &TickState,
    id: SettlementId,
    handle: &str,
) -> Option<[i32; 3]> {
    let record = state
        .plugins
        .get_domain(OWNER, &ledger::structure_key(handle))?;
    if record.get("settlement")?.as_u64()? != id.0 {
        return None;
    }
    let snapshot = record.get("snapshot")?;
    if snapshot.get("dimension")?.as_str()? != state.dimension.name()
        || snapshot.get("blueprint_id")?.as_str()? != "krasnokamen-settlements:furnace"
        || ScriptStructureState::deserialize(snapshot.get("state")?).ok()?
            != ScriptStructureState::Committed
        || <[i32; 3]>::deserialize(snapshot.get("reserved_footprint")?).ok()? != [1, 1, 1]
    {
        return None;
    }
    <[i32; 3]>::deserialize(snapshot.get("origin")?).ok()
}

pub(crate) fn built_at(
    state: &TickState,
    id: SettlementId,
    blueprint: &str,
    origin: [i32; 3],
) -> bool {
    ledger(state).is_ok_and(|ledger| {
        ledger.structures().values().any(|record| {
            record.settlement == Some(id)
                && record
                    .snapshot
                    .blueprint_id
                    .strip_prefix("krasnokamen-settlements:")
                    == Some(blueprint)
                && same_site(state, record, origin)
                && record.snapshot.state == ScriptStructureState::Committed
        })
    })
}

/// Creation revision of a settlement structure handle, `settlement-{id}-{rev}`.
/// `snapshot.revision` moves on every change (a repair, a pause, a reopen) and a
/// founding transfer stamps one revision on every record it moves, so only the
/// handle orders two levels of one site. Records without the suffix fall back to
/// their last revision.
fn created_at(handle: &str, record: &Structure) -> u64 {
    handle
        .rsplit_once('-')
        .and_then(|(_, revision)| revision.parse().ok())
        .unwrap_or(record.snapshot.revision)
}

/// Every committed revision of `(settlement, blueprint, same site)`, oldest
/// first: a blueprint level stores only its diff against the level below, so
/// the executed evidence for an upgrade is the whole chain, not the newest
/// record alone. Records are read as they stand committed *now*: `recover` and
/// `reopen_emptied` rewrite them, and admission takes the current image.
fn committed_chain<'a>(
    state: &TickState,
    ledger: &'a Ledger,
    id: SettlementId,
    blueprint: &str,
    origin: [i32; 3],
) -> Vec<&'a Structure> {
    let mut chain: Vec<(u64, u64, &Structure)> = ledger
        .structures()
        .iter()
        .filter(|(_, record)| {
            record.settlement == Some(id)
                && record
                    .snapshot
                    .blueprint_id
                    .strip_prefix("krasnokamen-settlements:")
                    == Some(blueprint)
                && same_site(state, record, origin)
                && record.snapshot.state == ScriptStructureState::Committed
        })
        .map(|(handle, record)| (created_at(handle, record), record.snapshot.revision, record))
        .collect();
    chain.sort_by_key(|(created, revision, _)| (*created, *revision));
    chain.into_iter().map(|(_, _, record)| record).collect()
}

/// The previous build's own evidence, addressed by position: the last
/// committed state every record of the executed chain wrote there, folded
/// oldest first so a later level that did not touch a cell cannot hide what an
/// earlier level placed. A `Cancelled` record is not evidence.
pub(crate) fn previous_committed(
    state: &TickState,
    id: SettlementId,
    blueprint: &str,
    origin: [i32; 3],
) -> Result<BTreeMap<[i32; 3], u32>, Failure> {
    let ledger = ledger(state)?;
    Ok(committed_chain(state, &ledger, id, blueprint, origin)
        .into_iter()
        .flat_map(|record| record.cells.iter().flatten())
        .map(|cell| (cell.at, cell.state))
        .collect())
}

/// Upgrade tree cells follow the same fence as a new site: a player-touched or
/// persistent cell, unknown generator evidence, a protected root halo or a live
/// player with capture disabled refuses; the previous build's own authored
/// state is a beam, not forest; every other tree or sapling cell becomes
/// clear-stage work, so the executor cuts it with conserved drops. The caller
/// passes the evidence once per attempt, shared with the placement fence.
pub(crate) fn upgrade_trees_clear(
    state: &TickState,
    previous: &BTreeMap<[i32; 3], u32>,
    cells: &[PlannedCell],
    lot: Option<mc_script::ScriptWorldBounds>,
    clearance: &mut crate::settlements::forestry::Clearance,
) -> Result<Vec<PlannedCell>, Failure> {
    let mut cleared = Vec::new();
    for cell in cells {
        let block = state
            .world
            .physics_block_at(cell.at[0], cell.at[1], cell.at[2])
            .ok_or(Failure::Unloaded)?;
        if !crate::settlements::forestry::tree_or_sapling(state, block) {
            continue;
        }
        // Attribution and the disabled-history/live-player veto precede even
        // an exact match with a building's own previous authored beam, outside
        // the territory only: inside it everything built is the village's
        // property (owner D27.4).
        let property = clearance.village_property(state, cell.at);
        if !property && crate::settlements::forestry::vetoed(state, cell.at) {
            return Err(Failure::Forbidden);
        }
        if !property && crate::settlements::forestry::persistent(state, block) {
            return Err(Failure::Blocked);
        }
        if previous.get(&cell.at) == Some(&block) {
            // The building's own authored beam; the upgrade replaces it.
            continue;
        }
        if !clearance.clearable(state, cell.at, lot) {
            return Err(Failure::Blocked);
        }
        cleared.push(PlannedCell {
            portion: if state
                .settlements
                .records()
                .any(|record| record.planted_trees.contains(&cell.at))
                && state
                    .registry
                    .blocks
                    .by_id(mc_world::BlockStateId(block))
                    .is_some_and(|definition| definition.block.id.path().ends_with("_sapling"))
            {
                PortionKind::Saplings
            } else {
                PortionKind::Trees
            },
            at: cell.at,
            state: state.registry.states.air,
            resource: None,
            quantity: 0,
        });
    }
    Ok(cleared)
}

pub(crate) fn next_material(
    state: &TickState,
    id: SettlementId,
    handle: &str,
) -> Result<Option<(u32, u32)>, Failure> {
    let ledger = ledger(state)?;
    let record = structure(&ledger, &owner(id), handle)?;
    let Some(cell) = record
        .cells
        .get(record.snapshot.current_stage_index as usize)
        .and_then(|cells| cells.get(record.snapshot.completed_work_units as usize))
    else {
        return Ok(None);
    };
    let Some(name) = cell.resource.as_ref() else {
        return Ok(None);
    };
    let item = state
        .registry
        .items
        .id_of(&mc_data::Identifier::parse(name).map_err(|_| Failure::InvalidRequest)?)
        .ok_or(Failure::InvalidRequest)?;
    Ok(Some((item, cell.quantity)))
}

/// Materials for the next cells of the project, from the current stage on, in
/// first-need order, that carry cannot yet cover, packed into the carry's slot
/// capacity. The first uncovered cell is always planned; later cells, of this
/// or a later stage, join while every distinct item still fits in stacks of the
/// villager's real inventory. A window ending at the stage boundary cost a
/// round trip per stage: Spain seed 100 walked 110 blocks each way for a
/// house's two-dirt fill stage before fetching its walls.
fn haul_plan(
    state: &TickState,
    record: &Structure,
    carry: &[mc_data::ItemStack],
) -> Vec<(u32, u32)> {
    let rules = state.registry.item_rules();
    let stack_limit = |item: u32| rules.max_stack(&mc_data::ItemStack::new(item, 1)).max(1) as u32;
    let mut carried: BTreeMap<u32, u32> = BTreeMap::new();
    for stack in carry.iter().filter(|stack| stack.count > 0) {
        *carried.entry(stack.item_id).or_default() += stack.count as u32;
    }
    let slots = |totals: &BTreeMap<u32, u32>| -> usize {
        totals
            .iter()
            .map(|(item, total)| total.div_ceil(stack_limit(*item)) as usize)
            .sum()
    };
    // Per-item quantity the window needs beyond what is already carried.
    let mut totals = carried.clone();
    let mut need: BTreeMap<u32, u32> = BTreeMap::new();
    let mut order: Vec<u32> = Vec::new();
    let mut covered: BTreeMap<u32, u32> = carried;
    let current = record.snapshot.current_stage_index as usize;
    let window = record
        .cells
        .iter()
        .enumerate()
        .skip(current)
        .flat_map(|(index, cells)| {
            let done = if index == current {
                record.snapshot.completed_work_units as usize
            } else {
                0
            };
            cells.iter().skip(done)
        });
    for cell in window {
        let Some(name) = cell.resource.as_ref() else {
            continue;
        };
        let Some(item) = mc_data::Identifier::parse(name)
            .ok()
            .and_then(|id| state.registry.items.id_of(&id))
        else {
            break;
        };
        let quantity = cell.quantity;
        let have = covered.entry(item).or_default();
        let from_carry = (*have).min(quantity);
        let missing = quantity - from_carry;
        if missing > 0 {
            let mut trial = totals.clone();
            *trial.entry(item).or_default() += missing;
            if !order.is_empty() && slots(&trial) > carry.len() {
                break;
            }
            totals = trial;
            if !need.contains_key(&item) {
                order.push(item);
            }
            *need.entry(item).or_default() += missing;
        }
        *have -= from_carry;
    }
    order.into_iter().map(|item| (item, need[&item])).collect()
}

/// A transfer, not a debit: real items enter resident carry and are debited
/// only by the shared AdvanceStructure transaction alongside the block write.
/// One trip loads the next cells' materials across several item types, up to
/// the carry's slot capacity; `item` (the next cell's material) is mandatory.
pub(crate) fn fetch(
    state: &mut TickState,
    uuid: uuid::Uuid,
    handle: &str,
    pickup: Pickup,
    item: u32,
) -> Result<(), Failure> {
    let slot = state.entities.slot_of_uuid(uuid).ok_or(Failure::NotFound)?;
    let id = state
        .entities
        .row(slot)
        .villager
        .as_ref()
        .and_then(|v| v.settlement)
        .ok_or(Failure::Forbidden)?;
    if crate::settlements::economy::worker_reserved(state, Some(id), uuid) {
        return Err(Failure::Busy);
    }
    let carry = inventory::load(state, &inventory::Endpoint::VillagerCarry { uuid })?;
    let plan = haul_plan_for(state, id, uuid, handle, &carry.slots)?;
    let Some((_, wanted)) = plan.plan.iter().find(|(planned, _)| *planned == item) else {
        return Err(Failure::Blocked);
    };
    match pickup.source {
        // A debtor is debited by identity: the route's cell never chooses the
        // body that pays.
        PickupSource::Debtor(donor) => released_carry::take(state, id, uuid, donor, item, *wanted),
        PickupSource::Bank => {
            let haul = bank_haul(state, id, &plan, handle, &carry.slots, pickup.at, item)?;
            let changes: Vec<_> = haul
                .images
                .into_iter()
                .zip(haul.stock_after)
                .filter_map(|(before, after)| {
                    (before.slots != after).then_some(inventory::Change { before, after })
                })
                .chain(std::iter::once(inventory::Change {
                    before: carry,
                    after: haul.carry_after,
                }))
                .collect();
            let crafting = crafting_receipt(state, handle, haul.crafting_delta)?;
            inventory::commit(state, changes)?;
            if let Some(ledger) = crafting {
                save(state, ledger);
            }
            Ok(())
        }
    }
}

/// The bound builder's remaining bill and this trip's plan, before any stock is
/// touched. Shared by the real bank debit and the pre-route admissibility probe.
struct HaulPlan {
    plan: Vec<(u32, u32)>,
    bill: Vec<(u32, u32)>,
}

/// The bound builder's bill and plan against `carry`. The load is handed in,
/// never loaded back by uuid: the brain selects a builder's route while the
/// villager is detached from its entity row, so the canonical carry load
/// answers NotFound exactly where the route is needed.
fn haul_plan_for(
    state: &TickState,
    id: SettlementId,
    uuid: uuid::Uuid,
    handle: &str,
    carry: &[mc_data::ItemStack],
) -> Result<HaulPlan, Failure> {
    let ledger = ledger(state)?;
    // Only the builder bound to this project hauls for it, and only against
    // that project's remaining bill (S1b/S2: carry is per project).
    let project = state
        .settlements
        .get(id)
        .and_then(|record| crate::settlements::construction::project_for_structure(record, handle))
        .filter(|project| project.builder.map(|(bound, _)| bound) == Some(uuid))
        .ok_or(Failure::Forbidden)?;
    let record = structure(&ledger, &owner(id), &project.structure)?;
    // Fetch may craft stock or transfer another worker's load. Don't start
    // that transaction for a placement with nowhere to put the liquid.
    if let Some(cell) = record
        .cells
        .get(record.snapshot.current_stage_index as usize)
        .and_then(|stage| stage.get(record.snapshot.completed_work_units as usize))
    {
        placement::plan(
            state,
            &ledger,
            record,
            bounds_of_structure(record)?,
            std::slice::from_ref(cell),
        )?;
    }
    let mut bill = remaining(record)
        .into_iter()
        .map(|material| {
            let name = mc_data::Identifier::parse(&material.resource)
                .map_err(|_| Failure::InvalidRequest)?;
            let item = state
                .registry
                .items
                .id_of(&name)
                .ok_or(Failure::InvalidRequest)?;
            Ok((
                item,
                u32::try_from(material.quantity).map_err(|_| Failure::Capacity)?,
            ))
        })
        .collect::<Result<Vec<_>, Failure>>()?;
    for stack in carry.iter().filter(|stack| stack.count > 0) {
        if let Some((_, count)) = bill.iter_mut().find(|(item, _)| *item == stack.item_id) {
            *count = count.saturating_sub(stack.count as u32);
        }
    }
    let mut plan = haul_plan(state, record, carry);
    crate::settlements::construction::order_storage_haul(state, id, &project.blueprint, &mut plan);
    Ok(HaulPlan { plan, bill })
}

/// What one bank haul would move, computed without mutating anything. A route
/// picks the bank only when this succeeds for the real plan, not merely when a
/// one-unit craft probe does.
struct Haul {
    images: Vec<inventory::Image>,
    stock_after: Vec<Vec<mc_data::ItemStack>>,
    carry_after: Vec<mc_data::ItemStack>,
    crafting_delta: BTreeMap<u32, i64>,
}

struct BankCraft {
    trial: Vec<Vec<mc_data::ItemStack>>,
    reserved: BTreeMap<u32, i32>,
    inputs: Vec<u32>,
}

enum BankAttempt {
    Ready(BankCraft),
    WoodReserveShort,
    CannotCraft,
}

fn bank_craft_attempt(
    state: &TickState,
    id: SettlementId,
    planned: u32,
    amount: u32,
    remaining_bill: &[(u32, u32)],
    neighbours: &[(u32, u32)],
    stock_after: &[Vec<mc_data::ItemStack>],
) -> BankAttempt {
    let mut future = remaining_bill.to_vec();
    if let Some((_, count)) = future.iter_mut().find(|(id, _)| *id == planned) {
        *count = count.saturating_sub(amount);
    }
    for (item, count) in neighbours {
        match future.iter_mut().find(|(known, _)| known == item) {
            Some((_, sum)) => *sum = sum.saturating_add(*count),
            None => future.push((*item, *count)),
        }
    }
    released_carry::deduct(state, id, &mut future);
    let specific = crate::settlements::construction_crafting::wood_specific(state, planned);
    let reserved = if specific {
        Default::default()
    } else if let Ok(reserved) =
        crate::settlements::construction_crafting::reserve_wood(state, &future, stock_after)
    {
        reserved
    } else {
        // A future wood bill that is already unfundable must not refuse this
        // non-wood stock transfer. Reserve every physical wood stack so this
        // haul cannot craft away what remains.
        crate::settlements::construction_crafting::reserve_physical_wood(state, stock_after)
    };
    let mut trial = stock_after.to_vec();
    let inputs: Vec<u32> = match crate::settlements::construction_crafting::ensure_units(
        state,
        &mut trial,
        planned,
        amount as i32,
        &reserved,
    ) {
        Some(inputs) => inputs.collect(),
        None => return BankAttempt::CannotCraft,
    };
    let reserved = if specific {
        // A recipe batch can also supply future cells. Check the actual
        // post-haul stock instead of reserving another whole batch before
        // crafting the current cell.
        let mut after_haul = trial.clone();
        let mut remove = amount as i32;
        for stack in after_haul
            .iter_mut()
            .flatten()
            .filter(|stack| stack.item_id == planned && stack.count > 0)
        {
            let take = remove.min(stack.count);
            stack.count -= take;
            remove -= take;
            if stack.count == 0 {
                *stack = mc_data::ItemStack::EMPTY;
            }
            if remove == 0 {
                break;
            }
        }
        match crate::settlements::construction_crafting::reserve_wood(state, &future, &after_haul) {
            Ok(reserved) => reserved,
            Err(_) => return BankAttempt::WoodReserveShort,
        }
    } else {
        reserved
    };
    BankAttempt::Ready(BankCraft {
        trial,
        reserved,
        inputs,
    })
}

fn smallest_freeable_stack(
    stock: &[Vec<mc_data::ItemStack>],
    item: u32,
    limit: u32,
) -> Option<(usize, usize, u32)> {
    stock
        .iter()
        .enumerate()
        .flat_map(|(image, stacks)| {
            stacks
                .iter()
                .enumerate()
                .map(move |(slot, stack)| (image, slot, stack))
        })
        .filter(|(_, _, stack)| {
            stack.item_id == item
                && stack.count > 0
                && u32::try_from(stack.count).is_ok_and(|count| count <= limit)
        })
        .min_by_key(|&(image, slot, stack)| (stack.count, image, slot))
        .map(|(image, slot, stack)| (image, slot, stack.count as u32))
}

fn move_whole_stack_to_carry(
    state: &TickState,
    stock: &mut [Vec<mc_data::ItemStack>],
    carry: &mut [mc_data::ItemStack],
    image: usize,
    slot: usize,
) -> bool {
    let template = stock[image][slot].clone();
    let count = template.count;
    if count <= 0 {
        return false;
    }
    let maximum = state.registry.item_rules().max_stack(&template);
    if maximum <= 0 || count > maximum {
        return false;
    }
    let mut remaining = count;
    for stack in carry.iter_mut() {
        if remaining <= 0 {
            break;
        }
        if !stack.is_empty()
            && mc_data::inventory_semantics_26_1_2::can_stack(stack, &template)
            && stack.count < maximum
        {
            let take = (maximum - stack.count).min(remaining);
            if take > 0 {
                stack.count += take;
                remaining -= take;
            }
        }
    }
    for stack in carry.iter_mut() {
        if remaining <= 0 {
            break;
        }
        if stack.is_empty() {
            *stack = template.clone();
            stack.count = remaining;
            remaining = 0;
        }
    }
    if remaining > 0 {
        return false;
    }
    stock[image][slot] = mc_data::ItemStack::EMPTY;
    true
}

fn bank_haul(
    state: &TickState,
    id: SettlementId,
    plan: &HaulPlan,
    handle: &str,
    carry: &[mc_data::ItemStack],
    position: [i32; 3],
    item: u32,
) -> Result<Haul, Failure> {
    let images = source_images(state, id);
    if !images.iter().any(|image| {
        matches!(&image.endpoint,
        inventory::Endpoint::Container { position: point, .. } if *point == position)
    }) {
        return Err(Failure::Forbidden);
    }
    let mut stock_after: Vec<Vec<mc_data::ItemStack>> =
        images.iter().map(|image| image.slots.clone()).collect();
    let mut carry_after = carry.to_vec();
    let rules = state.registry.item_rules();
    // The rest of the settlement's active bills are not this haul's to spend
    // (D8 review SOL-3).
    let Some(neighbours) = crate::settlements::construction::other_active_bill(state, id, handle)
    else {
        // Another project's bill cannot be read, so its materials cannot be
        // reserved: refuse the haul instead of spending them (SOL-3b).
        return Err(Failure::Blocked);
    };
    let mut remaining_bill = plan.bill.clone();
    let mut crafting_delta = BTreeMap::<u32, i64>::new();
    let mut moved_ahead = BTreeMap::<u32, u32>::new();
    for (plan_index, (planned, planned_total)) in plan.plan.iter().copied().enumerate() {
        // Craft the whole haul; on a shortfall settle for what stock can give.
        let moved_before = moved_ahead.get(&planned).copied().unwrap_or(0);
        let mut amount = planned_total.saturating_sub(moved_before);
        let mut crafted = None;
        let mut room_freed = false;
        while amount > 0 {
            let mut attempt = match bank_craft_attempt(
                state,
                id,
                planned,
                amount,
                &remaining_bill,
                &neighbours,
                &stock_after,
            ) {
                BankAttempt::Ready(bank) => Some(bank),
                BankAttempt::WoodReserveShort | BankAttempt::CannotCraft => None,
            };
            let bank_full = stock_after.iter().flatten().all(|stack| !stack.is_empty());
            let mut retry = false;
            if attempt.is_none() && (bank_full || room_freed) {
                // A full bank cannot hold the crafted output. Free a slot by
                // hauling a later planned stack that is already stocked in
                // the bank, instead of refusing the craft. Keep freeing more room
                // while the current craft or the future wood proof is still
                // short after the first freed slot.
                'candidate: for prefer_non_wood in [true, false] {
                    for &(other, other_total) in plan.plan.iter().skip(plan_index + 1) {
                        if other == planned {
                            continue;
                        }
                        let is_wood =
                            crate::settlements::construction_crafting::wood_specific(state, other);
                        if prefer_non_wood == is_wood {
                            continue;
                        }
                        let moved_other = moved_ahead.get(&other).copied().unwrap_or(0);
                        let pending = other_total.saturating_sub(moved_other);
                        if pending == 0 {
                            continue;
                        }
                        let Some((image, slot, moved_count)) =
                            smallest_freeable_stack(&stock_after, other, pending)
                        else {
                            continue;
                        };
                        let mut candidate_stock = stock_after.clone();
                        let mut candidate_carry = carry_after.clone();
                        if !move_whole_stack_to_carry(
                            state,
                            &mut candidate_stock,
                            &mut candidate_carry,
                            image,
                            slot,
                        ) {
                            continue;
                        }
                        let mut candidate_bill = remaining_bill.clone();
                        if let Some((_, count)) =
                            candidate_bill.iter_mut().find(|(id, _)| *id == other)
                        {
                            *count = count.saturating_sub(moved_count);
                        }
                        match bank_craft_attempt(
                            state,
                            id,
                            planned,
                            amount,
                            &candidate_bill,
                            &neighbours,
                            &candidate_stock,
                        ) {
                            BankAttempt::Ready(bank) => {
                                stock_after = candidate_stock;
                                carry_after = candidate_carry;
                                remaining_bill = candidate_bill;
                                *moved_ahead.entry(other).or_default() += moved_count;
                                attempt = Some(bank);
                                break 'candidate;
                            }
                            BankAttempt::WoodReserveShort | BankAttempt::CannotCraft => {
                                // A multi-step recipe also needs room for its
                                // intermediate stack. Keep the freed stack so
                                // the next pass can free another planned slot;
                                // nothing is committed unless the haul succeeds.
                                stock_after = candidate_stock;
                                carry_after = candidate_carry;
                                remaining_bill = candidate_bill;
                                *moved_ahead.entry(other).or_default() += moved_count;
                                room_freed = true;
                                retry = true;
                                break 'candidate;
                            }
                        }
                    }
                }
            }
            if retry {
                continue;
            }
            if let Some(bank) = attempt {
                crafted = Some(bank);
                break;
            }
            amount /= 2;
        }
        let Some(BankCraft {
            trial,
            reserved,
            inputs,
        }) = crafted
        else {
            if planned == item {
                return Err(Failure::InsufficientItems);
            }
            continue;
        };
        // Account only the accepted canonical recipe plan, before any haul
        // transfer. A transfer error must not be excused as recipe consumption.
        for item in inputs {
            crafting_delta.entry(item).or_default();
        }
        for (before, after) in stock_after.iter().flatten().zip(trial.iter().flatten()) {
            if before == after {
                continue;
            }
            for (sign, stack) in [(-1, before), (1, after)] {
                if !stack.is_empty() {
                    *crafting_delta.entry(stack.item_id).or_default() +=
                        sign * i64::from(stack.count);
                }
            }
        }
        stock_after = trial;
        let mut available = stock_after
            .iter()
            .flatten()
            .filter(|stack| stack.item_id == planned && stack.count > 0)
            .map(|stack| stack.count)
            .sum::<i32>()
            .saturating_sub(reserved.get(&planned).copied().unwrap_or(0))
            .max(0);
        let mut moved = 0;
        for source in stock_after
            .iter_mut()
            .flatten()
            .filter(|stack| stack.item_id == planned && stack.count > 0)
        {
            let maximum = rules.max_stack(source);
            while moved < amount as i32 && source.count > 0 && available > 0 {
                let destination = carry_after
                    .iter()
                    .position(|stack| {
                        !stack.is_empty()
                            && mc_data::inventory_semantics_26_1_2::can_stack(stack, source)
                            && stack.count < maximum
                    })
                    .or_else(|| carry_after.iter().position(mc_data::ItemStack::is_empty));
                let Some(destination) = destination else {
                    break;
                };
                let destination = &mut carry_after[destination];
                if destination.is_empty() {
                    *destination = source.clone();
                    destination.count = 0;
                }
                let take = (amount as i32 - moved)
                    .min(source.count)
                    .min(maximum - destination.count)
                    .min(available);
                if take <= 0 {
                    break;
                }
                destination.count += take;
                source.count -= take;
                moved += take;
                available -= take;
            }
            if source.count == 0 {
                *source = mc_data::ItemStack::EMPTY;
            }
        }
        if moved == 0 && planned == item {
            return Err(Failure::Capacity);
        }
        if let Some((_, count)) = remaining_bill.iter_mut().find(|(id, _)| *id == planned) {
            *count = count.saturating_sub(moved as u32);
        }
    }
    Ok(Haul {
        images,
        stock_after,
        carry_after,
        crafting_delta,
    })
}

/// Preflight canonical recipe facts before publishing custody or its receipt.
/// Zero net counts retain the kinds of actual intermediate recipe inputs.
fn crafting_receipt(
    state: &mut TickState,
    handle: &str,
    delta: BTreeMap<u32, i64>,
) -> Result<Option<LedgerView>, Failure> {
    if delta.is_empty() {
        return Ok(None);
    }
    let mut ledger = ledger_mut(state)?;
    let revision = next(ledger.revision)?;
    let record = ledger.structure_mut(handle).ok_or(Failure::NotFound)?;
    for (item, count) in delta {
        let total = record.crafting_delta.entry(item).or_default();
        *total = total.checked_add(count).ok_or(Failure::Capacity)?;
    }
    record.snapshot.revision = revision;
    ledger.revision = revision;
    Ok(Some(ledger))
}

/// What one addressable carry return achieved (D8 review SOL-6/R3-1).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum CarryReturn {
    /// The load reached storage, or the body carried nothing.
    Delivered,
    /// Storage could not take it all yet: a later pass retries.
    Pending,
    /// The body cannot be addressed right now (dead, converting, gone). It
    /// never holds a binding, and its load is picked up by the planner pass
    /// once the body is addressable again.
    Unreachable,
}

/// Deposit at most `owed` of these items from one body into settlement storage
/// and return what is still owed. Everything the body carries beyond the owed
/// amounts stays with it, so a resident that later picks up its own food or a
/// new working load never hands that over (D8 review R4-1).
pub(crate) fn return_owed_carry(
    state: &mut TickState,
    id: SettlementId,
    uuid: uuid::Uuid,
    owed: &[(u32, u32)],
) -> Option<Vec<(u32, u32)>> {
    if crate::settlements::economy::worker_reserved(state, Some(id), uuid) {
        return Some(owed.to_vec());
    }
    let Ok(carry) = inventory::load(state, &inventory::Endpoint::VillagerCarry { uuid }) else {
        // Not addressable right now (infected, converting, gone): the debt
        // stays until the body is a villager again.
        return if state.entities.slot_of_uuid(uuid).is_some() {
            Some(owed.to_vec())
        } else {
            None
        };
    };
    let images = source_images(state, id);
    let mut post: Vec<Vec<mc_data::ItemStack>> =
        images.iter().map(|image| image.slots.clone()).collect();
    let mut after = carry.slots.clone();
    let mut residual: Vec<(u32, u32)> = Vec::new();
    for &(item, count) in owed {
        let mut left = count;
        for stack in after
            .iter_mut()
            .filter(|stack| !stack.is_empty() && stack.item_id == item)
        {
            if left == 0 {
                break;
            }
            let take = left.min(stack.count as u32);
            let mut trial = post.clone();
            let mut piece = mc_data::ItemStack::new(item, take as i32);
            if !crate::settlements::construction_crafting::add_stack(state, &mut trial, &piece) {
                break;
            }
            post = trial;
            stack.count -= take as i32;
            if stack.count == 0 {
                *stack = mc_data::ItemStack::EMPTY;
            }
            left -= take;
            piece.count = 0;
        }
        if left > 0 {
            residual.push((item, left));
        }
    }
    let mut changes: Vec<_> = images
        .into_iter()
        .zip(post)
        .filter_map(|(before, after)| {
            (before.slots != after).then_some(inventory::Change { before, after })
        })
        .collect();
    if changes.is_empty() {
        return Some(residual);
    }
    changes.push(inventory::Change {
        before: carry,
        after,
    });
    if inventory::commit(state, changes).is_err() {
        // A refused commit keeps the whole debt: nothing moved.
        return Some(owed.to_vec());
    }
    if residual.is_empty() {
        Some(Vec::new())
    } else {
        Some(residual)
    }
}

/// Return one builder's load to settlement storage. Release, rebind and
/// stalled-builder recovery address a single project's builder, never the
/// whole settlement.
pub(crate) fn return_carry_of(
    state: &mut TickState,
    id: SettlementId,
    uuid: uuid::Uuid,
) -> CarryReturn {
    if crate::settlements::economy::worker_reserved(state, Some(id), uuid) {
        return CarryReturn::Pending;
    }
    let Ok(carry) = inventory::load(state, &inventory::Endpoint::VillagerCarry { uuid }) else {
        // The row is not addressable as a live villager right now: its load
        // waits on the body for the planner pass (R4-1).
        return CarryReturn::Unreachable;
    };
    if carry.slots.iter().all(mc_data::ItemStack::is_empty) {
        return CarryReturn::Delivered;
    }
    let images = source_images(state, id);
    let mut post: Vec<Vec<mc_data::ItemStack>> =
        images.iter().map(|image| image.slots.clone()).collect();
    let mut after = carry.slots.clone();
    for stack in after.iter_mut().filter(|stack| !stack.is_empty()) {
        let mut trial = post.clone();
        if crate::settlements::construction_crafting::add_stack(state, &mut trial, stack) {
            post = trial;
            *stack = mc_data::ItemStack::EMPTY;
        }
    }
    let mut changes: Vec<_> = images
        .into_iter()
        .zip(post)
        .filter_map(|(before, after)| {
            (before.slots != after).then_some(inventory::Change { before, after })
        })
        .collect();
    let delivered = after.iter().all(mc_data::ItemStack::is_empty);
    if changes.is_empty() {
        return CarryReturn::Pending;
    }
    changes.push(inventory::Change {
        before: carry,
        after,
    });
    // A refused commit leaves the load on the body: report it as pending, not
    // as delivered (D8 review R3-2).
    if inventory::commit(state, changes).is_err() {
        return CarryReturn::Pending;
    }
    if delivered {
        CarryReturn::Delivered
    } else {
        CarryReturn::Pending
    }
}

/// Which custody pool a route debits. The cell is a destination, not an
/// identity: two debtors, or a bank and a resident, can share one cell.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum PickupSource {
    /// Pooled settlement storage at the route's cell.
    Bank,
    /// Exactly this released resident's owed construction carry.
    Debtor(uuid::Uuid),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Pickup {
    pub(crate) source: PickupSource,
    /// Cell to stand at: the bank container's or the debtor's floored cell.
    pub(crate) at: [i32; 3],
}

impl Pickup {
    pub(crate) fn bank(at: [i32; 3]) -> Self {
        Self {
            source: PickupSource::Bank,
            at,
        }
    }

    pub(crate) fn debtor(uuid: uuid::Uuid, at: [i32; 3]) -> Self {
        Self {
            source: PickupSource::Debtor(uuid),
            at,
        }
    }
}

/// Prefer bank stock or bank crafting only when this builder's real haul from
/// that bank is admissible; the one-unit craft probe ignores reservations and
/// the shared wood account. A full bank can also free a slot by hauling an
/// already-planned stack first, which only the real plan can see. `carry` is
/// the builder's load as handed to the planning path (the brain holds it
/// detached from the entity row).
pub(crate) fn bank_admissible(
    state: &TickState,
    id: SettlementId,
    uuid: uuid::Uuid,
    handle: &str,
    position: [i32; 3],
    item: u32,
    carry: &[mc_data::ItemStack],
) -> bool {
    let Ok(plan) = haul_plan_for(state, id, uuid, handle, carry) else {
        return false;
    };
    if !plan.plan.iter().any(|(planned, _)| *planned == item) {
        return false;
    }
    bank_haul(state, id, &plan, handle, carry, position, item).is_ok()
}

/// The route this bound builder should take for `item`: an admissible bank, or
/// else one addressable debtor carried by identity to the debit.
pub(crate) fn pickup_point(
    state: &TickState,
    id: SettlementId,
    uuid: uuid::Uuid,
    handle: &str,
    item: u32,
    origin: [f64; 3],
    carry: &[mc_data::ItemStack],
) -> Option<Pickup> {
    let images = source_images(state, id);
    let has_item = |image: &inventory::Image| {
        image
            .slots
            .iter()
            .any(|stack| stack.item_id == item && stack.count > 0)
    };
    let exact = images.iter().any(has_item);
    let probe = exact || crate::settlements::construction_crafting::can_craft(state, item, &images);
    // The one-unit craft probe cannot see that a full bank can first haul an
    // already-planned stack into carry and craft into the freed slot.
    let full = !images.is_empty()
        && images
            .iter()
            .flat_map(|image| &image.slots)
            .all(|stack| !stack.is_empty());
    let bank = images
        .iter()
        .filter(|image| !exact || has_item(image))
        .filter_map(|image| {
            let inventory::Endpoint::Container { position, .. } = &image.endpoint else {
                return None;
            };
            let distance = (origin[0] - f64::from(position[0])).powi(2)
                + (origin[2] - f64::from(position[2])).powi(2);
            Some((*position, distance))
        })
        .min_by(|(_, a), (_, b)| a.total_cmp(b))
        .map(|(point, _)| point);
    if let Some(position) = bank
        && (probe || full)
    {
        if bank_admissible(state, id, uuid, handle, position, item, carry) {
            return Some(Pickup::bank(position));
        }
        if probe {
            // An inadmissible bank still names a destination when no debtor can
            // pay: the fetch runs and records its own refusal, so a full carry
            // or a reserve shortfall stays a named stall reason instead of
            // "nowhere to go".
            if let Some((donor, at)) = released_carry::pickup_point(state, id, item, origin) {
                return Some(Pickup::debtor(donor, at));
            }
            return Some(Pickup::bank(position));
        }
    }
    released_carry::pickup_point(state, id, item, origin)
        .map(|(donor, at)| Pickup::debtor(donor, at))
}

/// Whether this route must be approached exactly: a debtor is transferred
/// body-to-body, so standing at the cell centre is not enough.
pub(crate) fn needs_approach(
    state: &TickState,
    id: SettlementId,
    slot: crate::entities::EntitySlot,
    pickup: &Pickup,
    item: u32,
) -> bool {
    match pickup.source {
        PickupSource::Bank => false,
        PickupSource::Debtor(donor) => !released_carry::in_reach(state, id, slot, donor, item),
    }
}

/// The pre-existing container reach (cell centre, body feet).
fn bank_reached(state: &TickState, slot: crate::entities::EntitySlot, at: [i32; 3]) -> bool {
    let p = state.entities.pos(slot);
    (p[0] - f64::from(at[0]) - 0.5).powi(2)
        + (p[1] - f64::from(at[1])).powi(2)
        + (p[2] - f64::from(at[2]) - 0.5).powi(2)
        <= 2.5_f64.powi(2)
}

/// Actual reach for the tick's transfer gate: the bank keeps its container
/// reach, a debtor uses the exact body-to-body fence.
pub(crate) fn pickup_reached(
    state: &TickState,
    id: SettlementId,
    slot: crate::entities::EntitySlot,
    pickup: &Pickup,
    item: u32,
) -> bool {
    match pickup.source {
        PickupSource::Bank => bank_reached(state, slot, pickup.at),
        PickupSource::Debtor(donor) => released_carry::in_reach(state, id, slot, donor, item),
    }
}
/// A durable outpost reserves its full future site before its first structure.
pub(crate) fn expedition_reserved(
    state: &TickState,
    bounds: ScriptWorldBounds,
    admission: Option<(SettlementId, &str, [i32; 3])>,
) -> bool {
    if crate::settlements::charter::reserved(state, bounds) {
        return true;
    }
    state.settlements.records().any(|town| {
        town.founding.as_ref().is_some_and(|site| {
            overlaps(site.bounds(), bounds)
                && !admission.is_some_and(|(id, name, origin)| {
                    town.id == id && site.sites().contains(&(name, origin))
                })
        })
    })
}

pub(crate) fn founding_claim_clear(
    state: &TickState,
    source: SettlementId,
    bounds: ScriptWorldBounds,
    sites: &[(&str, [i32; 3])],
) -> bool {
    let source_owner = owner(source);
    ledger(state).is_ok_and(|ledger| {
        ledger.structures().values().all(|record| {
            record.snapshot.dimension != state.dimension.name()
                || record.snapshot.state == ScriptStructureState::Cancelled
                || spent_free_work(record)
                || reserved_bounds(record).is_ok_and(|existing| !overlaps(existing, bounds))
                || (record.settlement == Some(source)
                    && record.owner == source_owner
                    && sites.iter().any(|(name, origin)| {
                        record
                            .snapshot
                            .blueprint_id
                            .strip_prefix("krasnokamen-settlements:")
                            == Some(*name)
                            && same_site(state, record, *origin)
                    }))
        })
    })
}

/// An unpublished ledger post-image, prepared before any civil record changes.
pub(crate) struct PreparedFoundingTransfer(LedgerView);

pub(crate) fn prepare_founding_transfer(
    state: &TickState,
    source: SettlementId,
    destination: SettlementId,
    sites: &[(&str, [i32; 3])],
) -> Result<PreparedFoundingTransfer, Failure> {
    if source == destination
        || state.settlements.get(destination).is_some()
        || sites.len() != 4
        || state.settlements.get(source).is_none()
    {
        return Err(Failure::InvalidRequest);
    }
    let mut ledger = ledger(state)?;
    let source_owner = owner(source);
    let matches = |record: &Structure| {
        record.settlement == Some(source)
            && record.owner == source_owner
            && record.snapshot.state == ScriptStructureState::Committed
            && sites.iter().any(|(name, origin)| {
                record
                    .snapshot
                    .blueprint_id
                    .strip_prefix("krasnokamen-settlements:")
                    == Some(*name)
                    && same_site(state, record, *origin)
            })
    };
    for (name, origin) in sites {
        if !ledger.structures().values().any(|record| {
            matches(record)
                && record.snapshot.state == ScriptStructureState::Committed
                && record
                    .snapshot
                    .blueprint_id
                    .strip_prefix("krasnokamen-settlements:")
                    == Some(*name)
                && same_site(state, record, *origin)
        }) {
            return Err(Failure::Blocked);
        }
    }
    for record in ledger
        .structures()
        .values()
        .filter(|record| matches(record))
    {
        if record.snapshot.dimension != state.dimension.name()
            || record.cells.iter().flatten().any(|cell| {
                cell.state != state.registry.states.air
                    && state
                        .world
                        .physics_block_at(cell.at[0], cell.at[1], cell.at[2])
                        .is_none_or(|actual| {
                            state
                                .registry
                                .blocks
                                .by_id(mc_world::BlockStateId(actual))
                                .map(|definition| &definition.block.id)
                                != state
                                    .registry
                                    .blocks
                                    .by_id(mc_world::BlockStateId(cell.state))
                                    .map(|definition| &definition.block.id)
                        })
            })
        {
            return Err(Failure::Blocked);
        }
    }
    let revision = next(ledger.revision)?;
    for record in ledger.structures_mut_where(|record| matches(record)) {
        // Stable opaque structure IDs remain the construction history; only
        // the one live owner/provenance changes.
        record.owner = owner(destination);
        record.settlement = Some(destination);
        record.snapshot.revision = revision;
    }
    ledger.revision = revision;
    Ok(PreparedFoundingTransfer(ledger))
}

pub(crate) fn commit_founding_transfer(state: &mut TickState, prepared: PreparedFoundingTransfer) {
    save(state, prepared.0);
}

#[cfg(test)]
#[path = "settlement_builds_preparation_tests.rs"]
mod preparation_tests;
