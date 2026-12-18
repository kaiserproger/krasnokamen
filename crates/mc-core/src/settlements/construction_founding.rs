//! Native outposts: ordinary paid construction first, atomic civil handover last.
//! Only the chosen site and household persist; stage is derived from the ledger.
use super::*;

static BREAD: std::sync::LazyLock<mc_data::Identifier> =
    std::sync::LazyLock::new(|| mc_data::Identifier::parse("minecraft:bread").unwrap());

const FOUNDING_POPULATION: usize = 24;
const CHILD_RADIUS: u32 = 32;
/// Half-chunk spacing keeps neighbouring outpost footprints overlapping while
/// each planning pass still surveys only one candidate.
const SITE_STEP: i32 = 8;
const CLAIM_SIZE: [i32; 3] = [25, 11, 31];

#[path = "construction_founding_access.rs"]
pub(in crate::settlements) mod outpost_access;
const SITES: [(&str, [i32; 3]); 4] = [
    ("spanish_house", [0, 0, 0]),
    ("spanish_house", [0, 0, 10]),
    ("spanish_house", [0, 0, 20]),
    ("spanish_plaza", [14, 0, 5]),
];

impl FoundingExpedition {
    pub(crate) fn bounds(&self) -> ScriptWorldBounds {
        ScriptWorldBounds::new(
            self.destination,
            std::array::from_fn(|axis| self.destination[axis] + CLAIM_SIZE[axis] - 1),
        )
        .expect("validated founding coordinates")
    }

    pub(crate) fn contains(&self, at: [i32; 3]) -> bool {
        let bounds = self.bounds();
        (0..3).all(|axis| (bounds.min[axis]..=bounds.max[axis]).contains(&at[axis]))
    }

    pub(crate) fn sites(&self) -> [(&'static str, [i32; 3]); 4] {
        SITES.map(|(name, offset)| {
            (
                name,
                std::array::from_fn(|axis| self.destination[axis] + offset[axis]),
            )
        })
    }

    pub(in crate::settlements) fn overlaps_charter(&self, anchor: [i32; 3], radius: u32) -> bool {
        sphere_overlaps(anchor, radius, self.bounds())
            || crate::settlements::charter::squared(anchor, self.anchor())
                <= i128::from(radius + CHILD_RADIUS).pow(2)
    }

    fn anchor(&self) -> [i32; 3] {
        [
            self.destination[0] + 17,
            self.destination[1] + 3,
            self.destination[2] + 8,
        ]
    }
}

pub(in crate::settlements) fn validate_record(
    record: &SettlementRecord,
) -> Result<(), &'static str> {
    let Some(expedition) = &record.founding else {
        return Ok(());
    };
    if record.owner.is_none()
        || !record.households.contains_key(&expedition.household)
        || expedition.household.len() > 128
        || expedition
            .destination
            .iter()
            .any(|value| !(-29_999_900..=29_999_900).contains(value))
        || !(mc_world::MIN_Y..mc_world::MAX_Y - 10).contains(&expedition.destination[1])
    {
        return Err("invalid founding expedition household, owner or destination");
    }
    Ok(())
}

fn overlaps(a: ScriptWorldBounds, b: ScriptWorldBounds) -> bool {
    (0..3).all(|axis| a.min[axis] <= b.max[axis] && b.min[axis] <= a.max[axis])
}

pub(in crate::settlements) fn sphere_overlaps(
    anchor: [i32; 3],
    radius: u32,
    bounds: ScriptWorldBounds,
) -> bool {
    (0..3)
        .map(|axis| {
            let nearest = anchor[axis].clamp(bounds.min[axis], bounds.max[axis]);
            (i128::from(nearest) - i128::from(anchor[axis])).pow(2)
        })
        .sum::<i128>()
        <= i128::from(radius).pow(2)
}

fn expedition_overlaps(a: &FoundingExpedition, b: &FoundingExpedition) -> bool {
    // Reserve against the civil radius that handover will publish, not just
    // today's disjoint construction rectangles. Both directions must survive
    // either expedition completing first.
    sphere_overlaps(a.anchor(), CHILD_RADIUS, b.bounds())
        || sphere_overlaps(b.anchor(), CHILD_RADIUS, a.bounds())
}

/// Recovery uses exactly the same full site claims as admission. No chunk load.
pub(in crate::settlements) fn validate_claims(state: &TickState) -> Result<(), &'static str> {
    for record in state.settlements.records() {
        validate_record(record)?;
    }
    for parent in state.settlements.records() {
        let Some(expedition) = &parent.founding else {
            continue;
        };
        let bounds = expedition.bounds();
        if state.settlements.records().any(|other| {
            other.id != parent.id
                && (sphere_overlaps(other.anchor, other.radius, bounds)
                    || other
                        .buildings
                        .values()
                        .any(|building| overlaps(building.bounds, bounds))
                    || other
                        .founding
                        .as_ref()
                        .is_some_and(|other| expedition_overlaps(other, expedition)))
        }) || !executor::founding_claim_clear(state, parent.id, bounds, &expedition.sites())
        {
            return Err("founding site overlaps a settlement, expedition or structure claim");
        }
    }
    Ok(())
}

/// Shared founding/migration exclusion, independent of household size or food.
pub(crate) fn member_unreserved(
    state: &TickState,
    parent: SettlementId,
    entity: mc_domain::EntityId,
) -> bool {
    let Some(slot) = state.entities.slot_of(entity) else {
        return false;
    };
    let row = state.entities.row(slot);
    row.villager.as_ref().is_some_and(|v| {
        v.soldier.is_none()
            && v.conversion_time.is_none()
            && !super::super::economy::worker_reserved(state, Some(parent), row.uuid)
    })
}

/// True when a living member of `household` sits outside this world. The tick's
/// composition counts every world; a direct call with sibling worlds present
/// (tests, recovery diagnostics) falls back to those worlds themselves.
fn household_elsewhere(state: &TickState, household: &str, local: usize) -> bool {
    match state.dimension_globals.household_composition.get(household) {
        Some(&(alive, _)) => alive != local,
        None => state.other_dimensions.values().any(|world| {
            world.entities.slots().any(|slot| {
                world.entities.body(slot).alive
                    && world
                        .entities
                        .row(slot)
                        .villager
                        .as_ref()
                        .is_some_and(|v| v.household.as_deref() == Some(household))
            })
        }),
    }
}

fn household_ready(state: &TickState, parent: SettlementId, household: &str, food: bool) -> bool {
    let members = super::super::households::members(state, parent, household);
    if !(2..=3).contains(&members.len())
        || members
            .iter()
            .filter(|entity| {
                let slot = state
                    .entities
                    .slot_of(**entity)
                    .expect("living household member");
                state.entities.row(slot).villager.as_ref().unwrap().age >= 0
            })
            .count()
            < 2
    {
        return false;
    }
    // A family with a member in another world is not a whole family: taking the
    // local adults would leave the rest of the household behind.
    if household_elsewhere(state, household, members.len()) {
        return false;
    }
    let bread = if food {
        state.registry.items.id_of(&BREAD)
    } else {
        None
    };
    members.into_iter().all(|entity| {
        let slot = state
            .entities
            .slot_of(entity)
            .expect("living household member");
        let row = state.entities.row(slot);
        let v = row.villager.as_ref().unwrap();
        // An outbound walker is already committed to migration: a whole
        // household must not found while any member walks (split filters
        // candidates the same way). Do not fold this into the shared
        // `member_unreserved`: migration's own walk re-check must allow them.
        member_unreserved(state, parent, entity)
            && !v.wandering
            && super::super::migration::target(state, row.uuid).is_none()
            && (!food || v.data.profession != Profession::Builder)
            && (!food
                || v.age < 0
                || v.food_level >= 12
                || v.inventory
                    .iter()
                    .flatten()
                    .filter(|stack| Some(stack.item_id) == bread)
                    .map(|stack| stack.count.max(0))
                    .sum::<i32>()
                    >= 3)
    })
}

/// Transit members have no living body. Outbound walkers are still bodies but
/// already committed to migration, so they cannot found another household.
fn split_members(state: &TickState, parent: SettlementId) -> Option<[mc_domain::EntityId; 2]> {
    let record = state.settlements.get(parent)?;
    let mut chosen = None;
    let mut largest = 2;
    for key in record.households.keys() {
        let size = state.settlements.household_size(key);
        if size <= largest {
            continue;
        }
        let members = super::super::households::members(state, parent, key);
        // The composition already counts every world; a direct call with the
        // sibling worlds in hand (tests) reads them itself.
        let adults = match state.dimension_globals.household_composition.get(key) {
            Some(&(_, adults)) => adults,
            None => std::iter::once(state)
                .chain(state.other_dimensions.values().map(|world| &**world))
                .map(|world| {
                    world
                        .entities
                        .slots()
                        .filter(|&slot| {
                            world.entities.body(slot).alive
                                && world.entities.row(slot).villager.as_ref().is_some_and(|v| {
                                    v.settlement == Some(parent)
                                        && v.household.as_deref() == Some(key)
                                        && v.age >= 0
                                })
                        })
                        .count()
                })
                .sum::<usize>(),
        };
        if adults < 3 {
            continue;
        }
        let mut lowest = [None, None];
        for entity in members.into_iter().filter(|&entity| {
            let slot = state
                .entities
                .slot_of(entity)
                .expect("living household member");
            let row = state.entities.row(slot);
            let v = row.villager.as_ref().unwrap();
            v.age >= 0
                && !v.wandering
                && v.data.profession != Profession::Builder
                && member_unreserved(state, parent, entity)
                && super::super::migration::target(state, row.uuid).is_none()
        }) {
            if lowest[0].is_none_or(|first| entity < first) {
                lowest[1] = lowest[0];
                lowest[0] = Some(entity);
            } else if lowest[1].is_none_or(|second| entity < second) {
                lowest[1] = Some(entity);
            }
        }
        if let [Some(first), Some(second)] = lowest {
            chosen = Some([first, second]);
            largest = size;
        }
    }
    chosen
}

/// Lateral position of one ring candidate, in `SITE_STEP` units. Near offsets
/// come first (0, +1, -1, ...) and every face walks the half-open side
/// `[-span, span)`, so the corners are sampled once per sweep and never twice.
fn lateral_offset(index: u32, per_face: u32) -> i32 {
    debug_assert!(index < per_face);
    let span = i32::try_from(per_face / 2).expect("bounded ring");
    if index + 1 == per_face {
        return -span;
    }
    if index % 2 == 1 {
        i32::try_from(index.div_ceil(2)).expect("bounded ring")
    } else {
        -i32::try_from(index / 2).expect("bounded ring")
    }
}

pub(super) fn site_reserved(
    state: &TickState,
    parent: SettlementId,
    origin: [i32; 3],
    size: [u8; 3],
) -> bool {
    let bounds = ScriptWorldBounds::new(
        origin,
        std::array::from_fn(|axis| origin[axis] + i32::from(size[axis]) - 1),
    )
    .expect("bounded authored footprint");
    state.settlements.records().any(|town| {
        town.founding.as_ref().is_some_and(|expedition| {
            overlaps(expedition.bounds(), bounds)
                && !(town.id == parent
                    && expedition.sites().into_iter().any(|(name, at)| {
                        at == origin
                            && blueprints::get(&state.registry, name)
                                .is_some_and(|blueprint| blueprint.footprint(Rotation(0)) == size)
                    }))
        })
    })
}

pub(super) fn next_blueprint(state: &TickState, record: &SettlementRecord) -> Option<&'static str> {
    record
        .founding
        .as_ref()?
        .sites()
        .into_iter()
        .find(|(name, origin)| !executor::built_at(state, record.id, name, *origin))
        .map(|(name, _)| name)
}

fn admit(state: &mut TickState, parent: SettlementId) {
    let record = state.settlements.get(parent).expect("planning settlement");
    if record.owner.is_none()
        || state.settlements.member_count(parent) < FOUNDING_POPULATION
        || !spanish_faction(state, record)
    {
        return;
    }
    if record.households.is_empty() {
        return;
    }
    let cursor = state
        .settlements
        .founding_cursor
        .get(&parent)
        .copied()
        .unwrap_or(0);
    // A complete eligible household always wins, regardless of survey cursor.
    let whole = record
        .households
        .keys()
        .find(|key| household_ready(state, parent, key, true));
    let split = whole
        .is_none()
        .then(|| split_members(state, parent))
        .flatten();
    let household = if let Some(whole) = whole {
        whole.clone()
    } else if let Some(members) = split {
        // Detach twice, form once and admit once below. Refuse exhaustion before
        // any mutation; all household operations then become infallible.
        if record.revision > u64::MAX - 4 {
            return;
        }
        let Some(sequence) = record.household_sequence.checked_add(1) else {
            return;
        };
        let bread = state.registry.items.id_of(&BREAD);
        if members.iter().any(|&entity| {
            let v = state
                .entities
                .row(state.entities.slot_of(entity).unwrap())
                .villager
                .as_ref()
                .unwrap();
            v.food_level < 12
                && v.inventory
                    .iter()
                    .flatten()
                    .filter(|stack| Some(stack.item_id) == bread)
                    .map(|stack| stack.count.max(0))
                    .sum::<i32>()
                    < 3
        }) {
            return;
        }
        format!("{}-{sequence}", parent.0)
    } else {
        return;
    };
    let anchor = record.anchor;
    let distance = i32::try_from(record.radius).expect("bounded radius") + 40;
    // The four compass points can all be steep even when a neighbouring loaded
    // lot is legal, so sweep the whole square ring. Each face walks its
    // half-open side, which keeps the four corners unique within one sweep.
    let per_face = 2 * u32::try_from(distance / SITE_STEP).expect("bounded radius");
    let [dx, dz] = [[1, 0], [0, 1], [-1, 0], [0, -1]][(cursor % 4) as usize];
    let lateral = (cursor / 4) % per_face;
    let offset = lateral_offset(lateral, per_face) * SITE_STEP;
    let x = anchor[0].checked_add(dx * distance - dz * offset);
    let z = anchor[2].checked_add(dz * distance + dx * offset);
    let candidate = x.zip(z).and_then(|(x, z)| {
        surface_y(state, anchor[1], x, z).map(|y| FoundingExpedition {
            destination: [x, y, z],
            household,
        })
    });
    // Only the survey position moves on a refusal; the civil record, household
    // composition and stock stay untouched.
    state
        .settlements
        .set_founding_cursor(parent, cursor.wrapping_add(1));
    let Some(expedition) = candidate else { return };
    if expedition
        .destination
        .iter()
        .any(|value| !(-29_999_900..=29_999_900).contains(value))
        || !(mc_world::MIN_Y..mc_world::MAX_Y - 10).contains(&expedition.destination[1])
    {
        return;
    }
    let bounds = expedition.bounds();
    if state.settlements.charters.conflicts(&expedition) {
        return;
    }
    if state.settlements.records().any(|town| {
        sphere_overlaps(town.anchor, town.radius, bounds)
            || town
                .founding
                .as_ref()
                .is_some_and(|other| expedition_overlaps(other, &expedition))
    }) || !executor::founding_claim_clear(state, parent, bounds, &expedition.sites())
    {
        return;
    }
    let record = state.settlements.get(parent).unwrap();
    let mut survey = site_refusals::Survey::default();
    if !expedition.sites().into_iter().all(|(name, origin)| {
        let blueprint = blueprints::get(&state.registry, name).expect("authored outpost");
        site_free_claim(
            state,
            record,
            origin,
            blueprint.footprint(Rotation(0)),
            Some(&expedition),
            &mut survey,
        ) && preparation::founding_cells(
            state,
            &Project {
                settlement: parent,
                blueprint: name.into(),
                level: 1,
                origin,
                rotation: 0,
                building: None,
                structure: String::new(),
                ordered: false,
                builder: None,
                order_seq: None,
            },
            "oak",
            &mut survey.clearance,
            &expedition,
        )
        .is_ok()
    }) {
        return;
    }
    if let Some(members) = split {
        for entity in members {
            super::super::households::detach(state, entity);
        }
        let formed = super::super::households::form(
            state,
            parent,
            &members,
            super::super::households::HouseholdOrigin::Split,
        )
        .expect("prevalidated founding split");
        assert_eq!(formed, expedition.household);
        #[cfg(test)]
        tests::split_tests::observe_split(state);
    }
    let record = state.settlements.get(parent).unwrap();
    let members = super::super::households::members(state, parent, &expedition.household);
    let adults = members
        .iter()
        .filter(|entity| {
            let slot = state
                .entities
                .slot_of(**entity)
                .expect("living household member");
            state.entities.row(slot).villager.as_ref().unwrap().age >= 0
        })
        .count();
    tracing::info!(target: "settlement_audit", parent = parent.0, household = %expedition.household,
        origin = %record.households[&expedition.household].origin.as_str(), members = members.len(),
        adults, destination = ?expedition.destination, tick = state.tick, "settlement_founding_admitted");
    let record = state.settlements.get_mut(parent).unwrap();
    record.founding = Some(expedition);
    record.revision = record.revision.saturating_add(1);
}

/// True when `project` is the construction of exactly this expedition site.
fn is_site(project: &Project, name: &str, origin: [i32; 3]) -> bool {
    project.blueprint == name
        && project.origin == origin
        && project.rotation == 0
        && project.level == 1
}

pub(super) fn owns_project(record: &SettlementRecord, project: &Project) -> bool {
    record.founding.as_ref().is_some_and(|expedition| {
        expedition
            .sites()
            .into_iter()
            .any(|(name, origin)| is_site(project, name, origin))
    })
}

/// True while a villager of the expedition household builds any project.
fn member_bound(state: &TickState, parent: SettlementId, household: &str) -> bool {
    super::super::households::members(state, parent, household)
        .into_iter()
        .filter_map(|entity| state.entities.slot_of(entity))
        .any(|slot| bound_builder(&state.settlements, state.entities.row(slot).uuid))
}

/// True while a villager of the expedition household still owes storage its
/// carried materials; the debt belongs to the parent and its body must not leave.
fn member_owes_carry(state: &TickState, parent: SettlementId, household: &str) -> bool {
    super::super::households::members(state, parent, household)
        .into_iter()
        .filter_map(|entity| state.entities.slot_of(entity))
        .any(|slot| carry_debtor(state, parent, state.entities.row(slot).uuid))
}

/// Cancels every project the expedition owns, each through `cancel_project`.
pub(in crate::settlements) fn cancel(state: &mut TickState, parent: SettlementId) {
    let owned: Vec<String> = {
        let record = state.settlements.get(parent).expect("founding parent");
        projects(record)
            .filter(|project| owns_project(record, project))
            .map(|project| project.structure.clone())
            .collect()
    };
    for structure in owned {
        cancel_project(state, parent, &structure).expect("cancel admitted founding structure");
    }
    let record = state.settlements.get_mut(parent).unwrap();
    record.founding = None;
    record.revision = record.revision.saturating_add(1);
}

/// Returns true only while this expedition owns the planning turn. Material
/// shortages leave ordinary native extraction and crafting active.
pub(super) fn plan(state: &mut TickState, parent: SettlementId) -> bool {
    let record = state.settlements.get(parent).unwrap();
    let pending = orders(record).next().is_some();
    if record.founding.is_none() {
        if pending {
            return false;
        }
        admit(state, parent);
    }
    let Some(expedition) = state.settlements.get(parent).unwrap().founding.clone() else {
        return false;
    };
    if !household_ready(state, parent, &expedition.household, false) {
        cancel(state, parent);
        return false;
    }
    for (name, origin) in expedition.sites() {
        let record = state.settlements.get(parent).unwrap();
        // One project per site: a site under construction is never admitted
        // twice, and a finished one is never rebuilt.
        if projects(record).any(|project| is_site(project, name, origin))
            || executor::built_at(state, parent, name, origin)
        {
            continue;
        }
        // A full project set keeps this expedition's turn, as an active
        // project did while the store held one.
        if claim_slot(state, parent).is_err() {
            return true;
        }
        if pending {
            return false;
        }
        let blueprint = blueprints::get(&state.registry, name).expect("authored outpost");
        let images = executor::source_images(state, parent);
        let Some((species, color)) = funded_variant(
            state,
            parent,
            &blueprint.level(1).unwrap().materials,
            &images,
        ) else {
            return false;
        };
        let species = species.to_owned();
        let record = state.settlements.get(parent).unwrap();
        if !site_free(state, record, origin, blueprint.footprint(Rotation(0))) {
            return true;
        }
        let project = Project {
            settlement: parent,
            blueprint: name.into(),
            level: 1,
            origin,
            rotation: 0,
            building: None,
            structure: String::new(),
            ordered: false,
            builder: None,
            order_seq: None,
        };
        return begin(state, project, &species, color);
    }
    // Every site is admitted. While the expedition's own projects build, the
    // parent's owner orders and autonomy keep their free slots; the turn is
    // held only for the final handover.
    let record = state.settlements.get(parent).unwrap();
    if projects(record).any(|project| owns_project(record, project)) {
        return false;
    }
    finish(state, parent, &expedition);
    true
}

/// Every fallible operation (including ledger ownership transfer) is prepared
/// before mutation. The native tick's one WAL batch publishes the whole result.
fn finish(state: &mut TickState, parent: SettlementId, expedition: &FoundingExpedition) -> bool {
    if validate_claims(state).is_err()
        || !household_ready(state, parent, &expedition.household, false)
    {
        return false;
    }
    let source = state.settlements.get(parent).unwrap();
    // Handover waits for the expedition's own projects only, and never carries
    // away a villager who is bound as a builder on any project.
    if projects(source).any(|project| owns_project(source, project))
        || member_bound(state, parent, &expedition.household)
        || member_owes_carry(state, parent, &expedition.household)
        || source.revision > u64::MAX - 2
        || source.households[&expedition.household].revision == u64::MAX
    {
        return false;
    }
    let mut certificates = Vec::with_capacity(4);
    for (name, origin) in expedition.sites() {
        let blueprint = blueprints::get(&state.registry, name).unwrap();
        let bounds = blueprint
            .level(1)
            .unwrap()
            .rotated(Rotation(0))
            .bounds(origin);
        if source
            .buildings
            .values()
            .any(|building| overlaps(building.bounds, bounds))
        {
            return false;
        }
        let Ok(points) = buildings::inspect(state, blueprint.kind, 1, bounds) else {
            return false;
        };
        certificates.push((blueprint.kind, bounds, points));
    }
    let Ok(identity) = state.settlements.next_generated_identity(
        state.settlement_sequence,
        u64::from(u32::MAX),
        |next| format!("colony_{next}"),
    ) else {
        return false;
    };
    let child = identity.id();
    let Ok(transfer) =
        executor::prepare_founding_transfer(state, parent, child, &expedition.sites())
    else {
        return false;
    };
    let owner = source.owner.clone().expect("validated founding owner");
    let owner_name = source.owner_name.clone();
    // The source reservation is consumed by this same synchronous tick. Every
    // fallible check above has completed; creation now admits against all
    // remaining claims, and certificates belong directly to the daughter.
    state.settlements.get_mut(parent).unwrap().founding = None;
    state
        .settlements
        .create_owned(
            &mut state.settlement_sequence,
            identity,
            owner,
            expedition.anchor(),
            CHILD_RADIUS,
        )
        .expect("prevalidated daughter identity");
    for (kind, bounds, _) in certificates {
        buildings::certify(state, child, kind, bounds).expect("prevalidated daughter certificate");
    }
    state.settlements.get_mut(child).unwrap().owner_name = owner_name;
    executor::commit_founding_transfer(state, transfer);
    // The complete small household remains alive and unreserved; destination
    // is new and cannot contain its identity. No body or inventory is copied.
    super::super::households::relocate(state, parent, &expedition.household, child)
        .expect("prevalidated founding household relocation");
    let record = state.settlements.get_mut(parent).unwrap();
    record.founding = None;
    record.revision += 1;
    tracing::info!(target: "settlement_audit", parent = parent.0, settlement = child.0,
        tick = state.tick, game_time = state.tick_control.game_ticks(state.tick),
        household = %expedition.household, "settlement_daughter_founded");
    true
}

#[cfg(test)]
#[path = "construction_founding_tests.rs"]
pub(super) mod tests;

#[cfg(test)]
#[path = "construction_founding_household_tests.rs"]
mod household_tests;
