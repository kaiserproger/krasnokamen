//! Admit repairs against their actual, immutable material bill. Only a new
//! gate can choose a wood variant. No planner-side payment or world writes.
use super::*;

pub(super) fn fortification_site(
    state: &TickState,
    record: &SettlementRecord,
    residents: usize,
    images: &[super::super::inventory::Image],
) -> Option<FundedSite> {
    if residents < FORTIFY_RESIDENTS {
        return None;
    }
    'candidate: for (kind, mut work) in layout::fortification(state, record) {
        let structure = loop {
            let held = executor::area_held(state, work.bounds);
            if held {
                if let Some((handle, repair)) =
                    executor::perimeter::offer(state, record.id, kind, &work)
                    && let Some(bill) = cell_bill(state, &repair.cells)
                    && let Some(joint) = joint_requirement(state, record.id)
                    && super::super::construction_crafting::can_fund(
                        state,
                        &with_joint(bill, &joint),
                        images,
                    )
                {
                    work = repair;
                    break handle;
                }
            } else if !executor::expedition_reserved(state, work.bounds, None)
                && let Some(bill) = cell_bill(state, &work.cells)
                && let Some((species, _)) = funded_variant(state, record.id, &bill, images)
                && apply_species(state, &mut work.cells, species).is_some()
            {
                break String::new();
            }
            // Never cross a held or unaffordable column to start a cheaper
            // stretch. A shorter prefix must keep its entire foundation.
            if !work.shorten_masonry(record.anchor, kind, held) {
                continue 'candidate;
            }
        };
        return Some(FundedSite {
            project: Project {
                settlement: record.id,
                blueprint: kind.to_owned(),
                level: 1,
                origin: work.bounds.min,
                rotation: 0,
                building: None,
                structure,
                ordered: false,
                builder: None,
                order_seq: None,
            },
            bounds: work.bounds,
            cells: work.cells,
        });
    }
    None
}

/// The caller consumes a freshly selected site without yielding the tick.
/// `true` means an unbuilt site was opened and can be withdrawn on a failed
/// hire. A resumed, paid site can never take that cancellation path.
pub(super) fn start(state: &mut TickState, site: FundedSite) -> bool {
    let project = site.project;
    if project.structure.is_empty() {
        return begin_cells(state, project, site.bounds, site.cells);
    }
    let id = project.settlement;
    if executor::recover(state, id, &project.structure) == Ok(true) {
        let record = state.settlements.get_mut(id).expect("surveyed settlement");
        access::push_project(record, project);
        record.revision = record.revision.saturating_add(1);
    }
    false
}
