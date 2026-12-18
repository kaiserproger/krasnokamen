//! Tick-owned records. Membership remains exclusively in villager columns.
use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};

use mc_domain::EntityId;

pub(crate) const MAX_RADIUS: u32 = 256;
/// Population growth rule: a settlement is at least `GROWTH_PER_RESIDENT *
/// residents` blocks wide, capped at `MAX_RADIUS`. The record's radius only
/// ever rises, so the created radius is a floor.
pub(crate) const GROWTH_PER_RESIDENT: u32 = 4;

/// Stable global identity, allocated monotonically for founded and generated towns.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(transparent)]
pub struct SettlementId(pub u64);

pub(super) struct AvailableIdentity {
    id: SettlementId,
    name: String,
}

impl AvailableIdentity {
    pub(super) fn id(&self) -> SettlementId {
        self.id
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SettlementRecord {
    pub id: SettlementId,
    pub name: String,
    pub owner: Option<String>,
    /// Last authenticated display name; UUID `owner` remains the authority.
    #[serde(default)]
    pub owner_name: Option<String>,
    /// All invitations and accepted player roles share this village's original
    /// manager list. The founder stays separate and is never a grantee.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(super) managers: Vec<super::management::Grant>,
    pub anchor: [i32; 3],
    pub radius: u32,
    pub revision: u64,
    /// Last submission sequence handed to an owner request; the queue is
    /// ordered by it so a restored request keeps its place (D8 review P2-3).
    /// No default: a row written before this field refuses to decode
    /// (DESIGN.md:25), because a silent 0 would re-order the restored queue.
    pub order_seq: u64,
    #[serde(default)]
    pub household_sequence: u64,
    #[serde(default)]
    pub households: BTreeMap<String, super::households::Household>,
    #[serde(default)]
    pub building_sequence: u64,
    #[serde(default)]
    pub buildings: BTreeMap<super::buildings::BuildingId, super::buildings::Building>,
    /// Lumberjack roots survive growth and restart. Felling their exact root
    /// cell retires the planting in the same transaction as conserved drops.
    #[serde(default)]
    pub planted_trees: std::collections::BTreeSet<[i32; 3]>,
    #[serde(default)]
    pub district: Option<super::districts::DistrictPlan>,
    #[serde(default)]
    pub(crate) economy: super::economy::State,
    /// Stable worldgen provenance, retained after claim or rename.
    #[serde(default)]
    pub village_source: Option<String>,
    #[serde(default)]
    pub bootstrap_storage: Option<[i32; 3]>,
    /// Active construction projects, in admission order. D8: several projects
    /// build at once; no `serde(default)`, so a row without this key refuses.
    pub projects: Vec<super::construction::Project>,
    /// Reference to the canonical committed one-cell furnace structure.
    /// Discovery validates the ledger record and live block, not this pointer alone.
    #[serde(default)]
    pub(crate) furnace_workstation: Option<String>,
    /// Owner requests in submission order. The planner starts the head unless a
    /// later request is funded; no `serde(default)`, so a row without this key
    /// refuses.
    pub orders: Vec<super::construction::OwnerOrder>,
    #[serde(default)]
    pub construction_cursor: u32,
    /// Material debts of released builders, per item: the exact load each body
    /// still owes storage. The slot is freed at once; the debt survives a
    /// restart and is drained by the construction pass, independent of which
    /// project is active (R4-1). No `serde(default)`: a row without the key
    /// refuses (DESIGN.md:25).
    pub carry_pending: std::collections::BTreeMap<uuid::Uuid, Vec<(u32, u32)>>,
    #[serde(default)]
    pub founding: Option<super::construction::FoundingExpedition>,
}

/// One absolute post-image or tombstone, not an aggregate registry blob.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RecordImage {
    pub id: SettlementId,
    pub value: Option<SettlementRecord>,
}

#[derive(Debug, Default)]
pub struct Registry {
    records: BTreeMap<SettlementId, SettlementRecord>,
    touched: BTreeSet<SettlementId>,
    // Runtime presentation inputs, independent of economic revisions and WAL drains.
    pub(super) label_buildings: BTreeSet<super::buildings::BuildingId>,
    pub(super) bell_records_changed: bool,
    owner_sessions: Option<(u64, std::sync::Arc<[crate::dimensions::RosterPlayer]>)>,
    high_water: u64,
    /// Global, append-only grants; swapped through dimension ticks with the
    /// other global authorities, never removed with settlement records.
    pub(super) starter_chests: super::starter_chest::Grants,
    pub(super) charters: super::charter::Book,
    /// Derived and rebuilt after hydration; never serialized or journaled.
    counts: BTreeMap<SettlementId, usize>,
    /// Derived occupancy index: last counted settlement per entity.
    /// Hydrated by `rebuild_counts` alongside `counts`; never serialized.
    resident_settlement: BTreeMap<EntityId, SettlementId>,
    /// Inverse of the same living occupancy projection, independent of position.
    /// Rebuilt with counts after recovery; never serialized or journaled.
    resident_ids: BTreeMap<SettlementId, BTreeSet<EntityId>>,
    household_counts: BTreeMap<SettlementId, BTreeMap<String, usize>>,
    resident_household: BTreeMap<EntityId, (SettlementId, String)>,
    /// Global living population for locally owned households; rebuilt from
    /// every dimension's native columns, never saved in settlement rows.
    household_sizes: BTreeMap<String, usize>,
    /// Global-tail reconciliation for explicit household membership mutations.
    /// Runtime work only: never a second persisted roster.
    household_changes: BTreeSet<String>,
    /// Derived work queue: no idle-town or terminal-receipt tick scan.
    economic_active: BTreeSet<SettlementId>,
    /// Derived work queue: settlements whose resident count changed and whose
    /// radius must be re-checked against the growth rule.
    radius_pending: BTreeSet<SettlementId>,
    /// Immutable generated evidence, populated off-tick and never persisted.
    pub(crate) forest: std::sync::Mutex<super::forestry::Cache>,
    /// Exact-input funding and wood-reservation proof results; derived,
    /// bounded and never persisted (a hit re-checks the whole key).
    pub(super) funding: std::sync::Mutex<super::construction_crafting::FundingMemo>,
    /// Stalled-work watch, one entry per active project: progress, refusal and
    /// recovery are per project so one stuck site never masks another.
    /// Runtime only, never persisted.
    pub(super) builder_watch: BTreeMap<(SettlementId, String), super::construction::BuilderWatch>,
    /// Residents whose last route to storage failed, with the tick that
    /// failure stops standing (`construction::builders`). Runtime only, never
    /// persisted.
    pub(super) storage_unreached: BTreeMap<uuid::Uuid, u64>,
    /// Pending-site refusal sweeps, derived and never persisted.
    pub(super) site_watch: BTreeMap<SettlementId, super::construction::site_refusals::Watch>,
    /// Last refusal reported to the owner per queued request, so a queue slot
    /// retried every planning pass pages the owner once per distinct reason.
    /// Runtime only, never persisted.
    pub(super) order_refusal: BTreeMap<(SettlementId, u64), String>,
    /// Whole-sweep cheapest-lot scratch, derived and never persisted. A restart
    /// discards it and restarts the sweep from the persisted cursor.
    pub(super) site_sweep: BTreeMap<SettlementId, super::construction::site_refusals::Sweeps>,
    /// Phase-log rate limit for one town's planner verdict; never persisted.
    pub(super) plan_log: BTreeMap<SettlementId, super::decision_log::Window>,
    /// Courtship gate counters between two phase-log samples, per town; never
    /// persisted.
    pub(crate) courtship_log: BTreeMap<SettlementId, super::decision_log::Courtship>,
    /// Independent outpost survey position; the registry is its runtime
    /// authority, journaled and checkpointed as its own durable side row so a
    /// restart continues the sweep instead of repeating it.
    pub(super) founding_cursor: BTreeMap<SettlementId, u32>,
    /// Survey positions advanced this tick; the WAL entry is emitted once each.
    pub(super) founding_cursor_changed: BTreeSet<SettlementId>,
    /// Settlements whose funded new building searches for a site, with the
    /// sequence of the order searched last; derived and never persisted
    /// (`construction::site_turn`).
    pub(super) site_orders: BTreeMap<SettlementId, u64>,
    /// The settlement the last order turn served.
    pub(super) site_turn: Option<SettlementId>,
    /// Dimension-local replanting proof scratch; runtime only, never persisted.
    pub(super) site_proofs: super::construction::site_turn::SiteProofs,
    /// Migration transit custody (ADR 0023), owned and encoded by the transit
    /// module: `transit/<uuid>` rows and Transit WAL images.
    pub(super) transit: super::transit::Ledger,
    /// Migration policy observations, owned by the migration module; runtime
    /// only, never persisted.
    pub(super) migration: super::migration::State,
}

impl SettlementRecord {
    /// Autonomous settlements must be claimed before even an operator may
    /// mutate them through player management commands or dialogs.
    pub(crate) fn can_manage(&self, actor: &str, operator: bool) -> bool {
        self.can_administer(actor, operator)
            || (self.owner.is_some()
                && !self.managers.is_empty()
                && actor.parse::<uuid::Uuid>().is_ok_and(|uuid| {
                    super::management::active_role(self, uuid)
                        .is_some_and(super::management::Role::manages)
                }))
    }

    /// Dissolution and personal inventory custody are not delegable.
    pub(crate) fn can_administer(&self, actor: &str, operator: bool) -> bool {
        self.owner
            .as_deref()
            .is_some_and(|owner| owner == actor || operator)
    }

    pub(crate) fn contains(&self, at: [i32; 3]) -> bool {
        self.within_radius(at, self.radius)
    }

    /// Geometry only. A forecast never grants property rights outside `contains`.
    pub(super) fn within_radius(&self, at: [i32; 3], radius: u32) -> bool {
        at.iter()
            .zip(self.anchor)
            .map(|(a, b)| (i64::from(*a) - i64::from(b)).pow(2))
            .sum::<i64>()
            <= i64::from(radius).pow(2)
    }

    /// In a sphere it suffices to test the farthest corner, on all three axes.
    pub(super) fn encloses(&self, bounds: mc_script::ScriptWorldBounds, radius: u32) -> bool {
        let far: [i32; 3] = std::array::from_fn(|axis| {
            let (lo, hi) = (bounds.min[axis], bounds.max[axis]);
            if lo.abs_diff(self.anchor[axis]) > hi.abs_diff(self.anchor[axis]) {
                lo
            } else {
                hi
            }
        });
        far.iter()
            .zip(self.anchor)
            .map(|(a, b)| (i128::from(*a) - i128::from(b)).pow(2))
            .sum::<i128>()
            <= i128::from(radius).pow(2)
    }
    /// Cheap overestimate of the heap this record owns, for the journal
    /// queue's byte budget: map element counts times element size, string
    /// capacities and item-stack heaps; fixed-size endpoint/fence records get
    /// a flat allowance. Never serializes.
    pub(crate) fn heap_estimate(&self) -> usize {
        use crate::journal_budget::{
            NESTED_STATE_ALLOWANCE as FIXED, stacks_heap, tree_root, tree_slot,
        };
        use mc_script::ScriptSettlementBuildingRef as Building;
        use std::mem::size_of;
        // Inline key+value bytes of a tree element, with node slack priced in.
        let key =
            |key: &String, value: usize| key.capacity() + tree_slot(size_of::<String>() + value);
        let opt = |text: &Option<String>| text.as_ref().map_or(0, String::capacity);
        let building = |building: &Building| {
            size_of::<Building>()
                + building.kind.capacity()
                + building.id.capacity()
                + building.purpose.capacity()
        };
        let households = self
            .households
            .iter()
            .map(|(id, household)| {
                key(id, size_of::<super::households::Household>())
                    + household.id.capacity()
                    + opt(&household.needs)
                    + opt(&household.policy)
            })
            .sum::<usize>();
        let district = self.district.as_ref().map_or(0, |plan| {
            plan.owner.capacity()
                + plan.branch.capacity()
                + plan.buildings.capacity() * size_of::<Building>()
                + plan.buildings.iter().map(building).sum::<usize>()
        });
        let jobs = self
            .economy
            .production
            .jobs
            .iter()
            .map(|(id, job)| {
                key(id, size_of::<super::production::Job>())
                    + job.id.capacity()
                    + job.owner.capacity()
                    + job.recipe.capacity()
                    + job.recipe_revision.capacity()
                    + job.dimension.capacity()
                    + opt(&job.paused)
                    + building(&job.building)
                    + job.receipts.capacity() * size_of::<super::production::Receipt>()
                    + job
                        .receipts
                        .iter()
                        .map(|receipt| {
                            receipt.job.capacity()
                                + receipt.recipe.capacity()
                                + receipt.recipe_revision.capacity()
                                + stacks_heap(&receipt.inputs)
                                + stacks_heap(&receipt.outputs)
                                + receipt.tool_wear.capacity()
                                    * size_of::<super::production::ToolWear>()
                                + receipt
                                    .tool_wear
                                    .iter()
                                    .map(|wear| wear.item.capacity())
                                    .sum::<usize>()
                        })
                        .sum::<usize>()
            })
            .sum::<usize>();
        let commerce = &self.economy.commerce;
        let contracts = commerce
            .employments
            .keys()
            .map(|id| key(id, size_of::<super::commerce::Employment>()) + FIXED)
            .sum::<usize>()
            + commerce
                .quotes
                .iter()
                .map(|(id, quote)| {
                    key(id, size_of::<super::commerce::Quote>())
                        + crate::journal_budget::item_heap(&quote.goods)
                        + FIXED
                })
                .sum::<usize>()
            + commerce
                .mandates
                .iter()
                .map(|(id, mandate)| {
                    key(id, size_of::<super::commerce::EscrowMandate>())
                        + mandate.shipment.capacity()
                        + FIXED
                })
                .sum::<usize>();
        let shipments = self
            .economy
            .caravan
            .shipments
            .iter()
            .map(|(id, shipment)| {
                key(id, size_of::<super::caravan::Shipment>())
                    + shipment.id.capacity()
                    + shipment.owner.capacity()
                    + opt(&shipment.paid_mandate)
                    + opt(&shipment.blocked)
                    + crate::journal_budget::item_heap(&shipment.manifest)
                    + shipment.waypoints.capacity() * size_of::<[i32; 3]>()
                    + shipment.carry.capacity() * size_of::<super::caravan::CarryLot>()
                    // Two container refs, three inventory fences, three receipts.
                    + 4 * FIXED
            })
            .sum::<usize>();
        let buildings = self
            .buildings
            .values()
            .map(|building| {
                size_of::<super::buildings::Building>()
                    + building.work_points.capacity() * size_of::<[i32; 3]>()
            })
            .sum::<usize>();
        let root = |len: usize, value: usize| tree_root(len, size_of::<String>() + value);
        let roots = root(
            self.households.len(),
            size_of::<super::households::Household>(),
        ) + root(
            self.economy.production.jobs.len(),
            size_of::<super::production::Job>(),
        ) + root(
            commerce.employments.len(),
            size_of::<super::commerce::Employment>(),
        ) + root(commerce.quotes.len(), size_of::<super::commerce::Quote>())
            + root(
                commerce.mandates.len(),
                size_of::<super::commerce::EscrowMandate>(),
            )
            + root(
                self.economy.caravan.shipments.len(),
                size_of::<super::caravan::Shipment>(),
            )
            + root(
                self.buildings.len(),
                size_of::<super::buildings::Building>(),
            );
        let planted = root(self.planted_trees.len(), size_of::<[i32; 3]>());
        self.name.capacity()
            + opt(&self.owner)
            + opt(&self.village_source)
            + opt(&self.owner_name)
            + self.managers.capacity() * size_of::<super::management::Grant>()
            + self
                .managers
                .iter()
                .map(|grant| grant.name.capacity())
                .sum::<usize>()
            + opt(&self.furnace_workstation)
            + super::construction::record_heap_bytes(self)
            + self
                .founding
                .as_ref()
                .map_or(0, |founding| founding.household.capacity())
            + roots
            + households
            + district
            + jobs
            + contracts
            + shipments
            + buildings
            + planted
    }
}

pub fn valid_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 64
        && name
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'_' | b'-'))
}

pub fn validate_record(record: &SettlementRecord) -> Result<(), &'static str> {
    if record.id.0 == 0 || record.revision == 0 {
        return Err("invalid settlement identity or revision");
    }
    if !valid_name(&record.name)
        || record
            .owner
            .as_ref()
            .is_some_and(|owner| owner.is_empty() || owner.len() > 128)
    {
        return Err("invalid settlement name or owner");
    }
    if !(1..=MAX_RADIUS).contains(&record.radius) {
        return Err("settlement radius must be in 1..=256");
    }
    if record
        .bootstrap_storage
        .is_some_and(|at| !record.contains(at))
    {
        return Err("bootstrap storage outside settlement radius");
    }
    if record.planted_trees.iter().any(|root| {
        root.iter()
            .zip(record.anchor)
            .any(|(at, anchor)| at.abs_diff(anchor) > record.radius)
            || !record.contains(*root)
    }) {
        return Err("planted sapling origin outside settlement radius");
    }
    super::management::validate(record)?;
    super::construction::validate_record(record)?;
    super::construction::founding::validate_record(record)?;
    super::households::validate_record(record)?;
    super::buildings::validate_record_buildings(record)?;
    if let Some(district) = &record.district {
        super::districts::validate(district)?;
    }
    super::economy::validate(&record.economy)?;
    Ok(())
}

impl Registry {
    pub fn records(&self) -> impl Iterator<Item = &SettlementRecord> {
        self.records.values()
    }
    pub(super) fn refresh_owner_names(
        &mut self,
        connections: &crate::tick::Connections,
        roster: &std::sync::Arc<[crate::dimensions::RosterPlayer]>,
    ) {
        let generation = connections.membership_generation();
        if self
            .owner_sessions
            .as_ref()
            .is_some_and(|(seen, old)| *seen == generation && std::sync::Arc::ptr_eq(old, roster))
        {
            return;
        }
        self.owner_sessions = Some((generation, std::sync::Arc::clone(roster)));
        for record in self.records.values_mut() {
            let Some(owner) = record
                .owner
                .as_deref()
                .and_then(|owner| uuid::Uuid::parse_str(owner).ok())
            else {
                continue;
            };
            let Some(name) = super::presentation::connected_name(connections, owner)
                .or_else(|| super::presentation::roster_name(roster, owner))
            else {
                continue;
            };
            if record.owner_name.as_deref() != Some(name) {
                record.owner_name = Some(name.to_owned());
                // Display-only: do not invalidate economic/command revisions.
                self.touched.insert(record.id);
                self.bell_records_changed = true;
            }
        }
    }

    pub fn get(&self, id: SettlementId) -> Option<&SettlementRecord> {
        self.records.get(&id)
    }

    /// Mutation custody records a touched-only settlement post-image.
    pub(crate) fn get_mut(&mut self, id: SettlementId) -> Option<&mut SettlementRecord> {
        if !self.records.contains_key(&id) {
            return None;
        }
        self.touched.insert(id);
        self.records.get_mut(&id)
    }

    /// Temporary domain extraction is restored before finishing the mutation.
    /// Do not mark touched on reads, pauses, or idempotent command replays.
    pub(super) fn economy_for_tick(&mut self, id: SettlementId) -> &mut super::economy::State {
        &mut self
            .records
            .get_mut(&id)
            .expect("native economic settlement")
            .economy
    }

    pub(super) fn finish_economy(&mut self, id: SettlementId, revision: u64, changed: bool) {
        if !changed {
            return;
        }
        let record = self
            .records
            .get_mut(&id)
            .expect("native economic settlement");
        record.economy.refresh_routes();
        record.revision = revision;
        self.touched.insert(id);
        if super::economy::active(&record.economy) {
            self.economic_active.insert(id);
        } else {
            self.economic_active.remove(&id);
        }
    }

    pub(super) fn next_economy(&self, after: Option<SettlementId>) -> Option<SettlementId> {
        use std::ops::Bound::{Excluded, Unbounded};
        self.economic_active
            .range((after.map_or(Unbounded, Excluded), Unbounded))
            .next()
            .copied()
    }

    pub(super) fn queue_household_change(&mut self, household: String) {
        self.household_changes.insert(household);
    }

    pub(super) fn take_household_changes(&mut self) -> BTreeSet<String> {
        std::mem::take(&mut self.household_changes)
    }

    pub fn find(&self, name: &str) -> Option<&SettlementRecord> {
        self.records.values().find(|record| record.name == name)
    }

    pub(super) fn find_village(&self, source: &str) -> Option<&SettlementRecord> {
        self.records
            .values()
            .find(|record| record.village_source.as_deref() == Some(source))
    }

    pub fn high_water(&self) -> u64 {
        self.high_water
    }

    pub fn set_high_water(&mut self, value: u64) {
        self.high_water = self.high_water.max(value);
    }

    fn next_id(&self, sequence: u64) -> Result<SettlementId, &'static str> {
        sequence
            .max(self.high_water)
            .checked_add(1)
            .map(SettlementId)
            .ok_or("settlement identity exhausted")
    }

    /// Select an unused generated name without spending the sequence. The
    /// matching ID is published only if the caller admits the settlement.
    pub(super) fn next_generated_identity(
        &self,
        sequence: u64,
        limit: u64,
        name_for: impl Fn(u64) -> String,
    ) -> Result<AvailableIdentity, &'static str> {
        for next in self.next_id(sequence)?.0..=limit {
            let name = name_for(next);
            if self.find(&name).is_none() && !self.charters.named(&name) {
                return Ok(AvailableIdentity {
                    id: SettlementId(next),
                    name,
                });
            }
        }
        Err("settlement identity exhausted")
    }

    pub(super) fn claim_available(&self, id: SettlementId, anchor: [i32; 3], radius: u32) -> bool {
        if self.charters.overlaps(anchor, radius) {
            return false;
        }
        self.records.values().all(|other| {
            other.id == id
                || other.founding.as_ref().is_none_or(|site| {
                    !super::construction::founding::sphere_overlaps(anchor, radius, site.bounds())
                })
        })
    }

    pub(super) fn grow_radius(&mut self, id: SettlementId, radius: u32) {
        let Some(record) = self.records.get(&id) else {
            return;
        };
        if record.radius >= radius || !self.claim_available(id, record.anchor, radius) {
            return;
        }
        let record = self.records.get_mut(&id).unwrap();
        record.radius = radius;
        record.revision = record.revision.saturating_add(1);
        self.site_sweep.remove(&id);
        self.site_watch.remove(&id);
        self.touched.insert(id);
        self.bell_records_changed = true;
    }

    pub fn create(
        &mut self,
        sequence: &mut u64,
        name: String,
        owner: String,
        anchor: [i32; 3],
        radius: u32,
    ) -> Result<SettlementId, &'static str> {
        if self.find(&name).is_some() {
            return Err("settlement name already exists");
        }
        let identity = AvailableIdentity {
            id: self.next_id(*sequence)?,
            name,
        };
        self.create_owned(sequence, identity, owner, anchor, radius)
    }

    pub(super) fn create_owned(
        &mut self,
        sequence: &mut u64,
        identity: AvailableIdentity,
        owner: String,
        anchor: [i32; 3],
        radius: u32,
    ) -> Result<SettlementId, &'static str> {
        let AvailableIdentity { id, name } = identity;
        if self.charters.named(&name) {
            return Err("settlement name reserved for a paid charter");
        }
        let record = SettlementRecord {
            order_seq: 0,
            id,
            name,
            owner: Some(owner),
            owner_name: None,
            managers: Vec::new(),
            anchor,
            radius,
            revision: 1,
            household_sequence: 0,
            households: BTreeMap::new(),
            building_sequence: 0,
            buildings: BTreeMap::new(),
            planted_trees: Default::default(),
            district: None,
            economy: super::economy::State::default(),
            village_source: None,
            bootstrap_storage: None,
            projects: Vec::new(),
            furnace_workstation: None,
            orders: Vec::new(),
            construction_cursor: 0,
            carry_pending: Default::default(),
            founding: None,
        };
        validate_record(&record)?;
        if !self.claim_available(id, anchor, radius) {
            return Err("settlement overlaps a founding expedition claim");
        }
        self.records.insert(id, record);
        self.economic_active.insert(id);
        self.touched.insert(id);
        self.bell_records_changed = true;
        self.owner_sessions = None;
        self.high_water = id.0;
        *sequence = id.0;
        Ok(id)
    }

    /// Reuse saved worldgen provenance across claim, rename and restart; new
    /// villages share the existing settlement sequence with founded towns.
    pub(crate) fn adopt_village(
        &mut self,
        sequence: &mut u64,
        source: &str,
        anchor: [i32; 3],
    ) -> Result<SettlementId, &'static str> {
        if let Some(record) = self.find_village(source) {
            return Ok(record.id);
        }
        let AvailableIdentity { id, name } =
            self.next_generated_identity(*sequence, u64::MAX, |next| {
                format!("village_{next:08x}")
            })?;
        let record = SettlementRecord {
            order_seq: 0,
            id,
            name,
            owner: None,
            owner_name: None,
            managers: Vec::new(),
            anchor,
            radius: super::commands::DEFAULT_RADIUS,
            revision: 1,
            household_sequence: 0,
            households: BTreeMap::new(),
            building_sequence: 0,
            buildings: BTreeMap::new(),
            planted_trees: Default::default(),
            district: None,
            economy: super::economy::State::default(),
            village_source: Some(source.to_owned()),
            bootstrap_storage: None,
            projects: Vec::new(),
            furnace_workstation: None,
            orders: Vec::new(),
            construction_cursor: 0,
            carry_pending: Default::default(),
            founding: None,
        };
        validate_record(&record)?;
        if !self.claim_available(id, anchor, record.radius) {
            return Err("settlement overlaps a founding expedition claim");
        }
        self.records.insert(id, record);
        self.economic_active.insert(id);
        self.touched.insert(id);
        self.bell_records_changed = true;
        self.owner_sessions = None;
        self.high_water = id.0;
        *sequence = id.0;
        Ok(id)
    }

    pub(crate) fn claim(
        &mut self,
        id: SettlementId,
        owner: String,
        at: [i32; 3],
    ) -> Result<(), &'static str> {
        if owner.is_empty() || owner.len() > 128 {
            return Err("invalid settlement owner");
        }
        let record = self.records.get_mut(&id).ok_or("settlement not found")?;
        if record.owner.is_some() {
            return Err("settlement already has an owner");
        }
        if !record.contains(at) {
            return Err("stand inside the settlement to claim it");
        }
        let revision = record
            .revision
            .checked_add(1)
            .ok_or("settlement revision exhausted")?;
        record.owner = Some(owner);
        record.owner_name = None;
        record.revision = revision;
        self.touched.insert(id);
        self.bell_records_changed = true;
        self.owner_sessions = None;
        Ok(())
    }

    pub fn rename(&mut self, id: SettlementId, name: String) -> Result<(), &'static str> {
        if !valid_name(&name) {
            return Err("invalid settlement name");
        }
        if self.charters.named(&name) || self.find(&name).is_some_and(|record| record.id != id) {
            return Err("settlement name already exists");
        }
        let record = self.records.get_mut(&id).ok_or("settlement not found")?;
        if record.name == name {
            return Ok(());
        }
        let revision = record
            .revision
            .checked_add(1)
            .ok_or("settlement revision exhausted")?;
        record.name = name;
        record.revision = revision;
        self.touched.insert(id);
        self.bell_records_changed = true;
        Ok(())
    }

    pub fn remove(&mut self, id: SettlementId) -> bool {
        let Some(record) = self.records.remove(&id) else {
            return false;
        };
        self.bell_records_changed = true;
        self.label_buildings
            .extend(record.buildings.keys().copied());
        for household in record.households.keys() {
            self.household_sizes.remove(household);
        }
        self.counts.remove(&id);
        self.economic_active.remove(&id);
        self.site_watch.remove(&id);
        self.site_sweep.remove(&id);
        self.plan_log.remove(&id);
        self.courtship_log.remove(&id);
        self.founding_cursor.remove(&id);
        self.founding_cursor_changed.remove(&id);
        self.site_orders.remove(&id);
        self.order_refusal
            .retain(|(settlement, _), _| *settlement != id);
        self.resident_settlement.retain(|_, sid| *sid != id);
        self.resident_ids.remove(&id);
        self.household_counts.remove(&id);
        self.resident_household.retain(|_, (sid, _)| *sid != id);
        self.touched.insert(id);
        true
    }

    pub fn take_images(&mut self) -> Vec<RecordImage> {
        std::mem::take(&mut self.touched)
            .into_iter()
            .map(|id| RecordImage {
                id,
                value: self.records.get(&id).cloned(),
            })
            .collect()
    }

    pub fn images(&self) -> Vec<RecordImage> {
        self.records
            .values()
            .map(|record| RecordImage {
                id: record.id,
                value: Some(record.clone()),
            })
            .collect()
    }

    pub(super) fn removed_ids(&self) -> impl Iterator<Item = SettlementId> + '_ {
        self.touched
            .iter()
            .copied()
            .filter(|id| !self.records.contains_key(id))
    }

    /// The persistence boundary validates the row before applying it.
    pub fn apply_image(&mut self, image: RecordImage) {
        self.high_water = self.high_water.max(image.id.0);
        let old = self.records.get(&image.id);
        let new = image.value.as_ref();
        // A replay can replace a certificate without increasing its revision.
        // Keep the unchanged-map fast path; a single edit must not resurvey
        // every other building in the town.
        if old.map(|r| &r.buildings) != new.map(|r| &r.buildings) {
            if let Some(previous) = old {
                self.label_buildings.extend(
                    previous
                        .buildings
                        .keys()
                        .copied()
                        .filter(|id| new.is_none_or(|r| !r.buildings.contains_key(id))),
                );
            }
            if let Some(next) = new {
                self.label_buildings
                    .extend(next.buildings.iter().filter_map(|(&id, building)| {
                        (old.and_then(|r| r.buildings.get(&id)) != Some(building)).then_some(id)
                    }));
            }
        }
        if !matches!((old, new), (Some(a), Some(b)) if a.name == b.name
            && a.owner == b.owner && a.owner_name == b.owner_name
            && a.radius == b.radius && a.anchor == b.anchor)
        {
            self.bell_records_changed = true;
            self.owner_sessions = None;
        }
        if let Some(mut record) = image.value {
            record.economy.refresh_routes();
            if super::economy::active(&record.economy) {
                self.economic_active.insert(image.id);
            } else {
                self.economic_active.remove(&image.id);
            }
            self.records.insert(image.id, record);
        } else {
            self.economic_active.remove(&image.id);
            self.site_watch.remove(&image.id);
            self.site_sweep.remove(&image.id);
            self.plan_log.remove(&image.id);
            self.courtship_log.remove(&image.id);
            self.founding_cursor.remove(&image.id);
            self.founding_cursor_changed.remove(&image.id);
            self.site_orders.remove(&image.id);
            self.order_refusal
                .retain(|(settlement, _), _| *settlement != image.id);
            if let Some(record) = self.records.remove(&image.id) {
                for household in record.households.keys() {
                    self.household_sizes.remove(household);
                }
            }
            self.counts.remove(&image.id);
            self.resident_settlement.retain(|_, sid| *sid != image.id);
            self.resident_ids.remove(&image.id);
            self.household_counts.remove(&image.id);
            self.resident_household
                .retain(|_, (sid, _)| *sid != image.id);
        }
    }
    pub fn member_count(&self, id: SettlementId) -> usize {
        self.counts.get(&id).copied().unwrap_or(0)
    }

    pub(crate) fn member_ids(&self, id: SettlementId) -> impl Iterator<Item = EntityId> + '_ {
        self.resident_ids.get(&id).into_iter().flatten().copied()
    }

    pub(super) fn clear_counts(&mut self) {
        for count in self.counts.values_mut() {
            *count = 0;
        }
        self.resident_settlement.clear();
        self.resident_ids.clear();
        self.household_counts.clear();
        self.resident_household.clear();
    }

    pub(super) fn count_member(&mut self, id: SettlementId) {
        *self.counts.entry(id).or_default() += 1;
        self.radius_pending.insert(id);
    }

    /// Raise radii whose resident count outgrew them; persisted through the
    /// normal record image like every other record change.
    pub(super) fn grow_radii(&mut self) {
        while let Some(id) = self.radius_pending.pop_first() {
            let residents = u32::try_from(self.member_count(id)).unwrap_or(u32::MAX);
            let wanted = GROWTH_PER_RESIDENT
                .saturating_mul(residents)
                .min(MAX_RADIUS);
            self.grow_radius(id, wanted);
        }
    }

    /// Change the occupancy projection only when this entity's share changes.
    pub(super) fn update_resident(&mut self, entity: EntityId, new: Option<SettlementId>) {
        let old = self.resident_settlement.get(&entity).copied();
        if old == new {
            return;
        }
        if let Some(id) = old {
            self.resident_settlement.remove(&entity);
            if let Some(members) = self.resident_ids.get_mut(&id) {
                members.remove(&entity);
                if members.is_empty() {
                    self.resident_ids.remove(&id);
                }
            }
            if let Some(count) = self.counts.get_mut(&id) {
                *count -= 1;
            }
        }
        if let Some(id) = new {
            self.count_member(id);
            self.resident_settlement.insert(entity, id);
            self.resident_ids.entry(id).or_default().insert(entity);
        }
    }

    pub(crate) fn household_count(&self, settlement: SettlementId, household: &str) -> usize {
        self.household_counts
            .get(&settlement)
            .and_then(|counts| counts.get(household))
            .copied()
            .unwrap_or(0)
    }

    pub(crate) fn household_size(&self, household: &str) -> usize {
        self.household_sizes.get(household).copied().unwrap_or(0)
    }

    /// Advance this settlement's outpost survey. Marking the change is what
    /// makes the position durable; an unchanged position writes nothing.
    pub(super) fn set_founding_cursor(&mut self, id: SettlementId, cursor: u32) {
        if self.founding_cursor.get(&id).copied() == Some(cursor) {
            return;
        }
        self.founding_cursor.insert(id, cursor);
        self.founding_cursor_changed.insert(id);
    }

    /// Recovery's only writer: hydrate from the checkpoint and its WAL tail.
    pub(super) fn apply_founding_cursor(&mut self, id: SettlementId, cursor: u32) {
        self.founding_cursor.insert(id, cursor);
    }

    pub(super) fn founding_surveys(&self) -> impl Iterator<Item = (SettlementId, u32)> + '_ {
        self.founding_cursor
            .iter()
            .map(|(&id, &cursor)| (id, cursor))
    }

    /// Survey positions advanced this tick, in one durable row each.
    pub(super) fn take_founding_cursor_changes(&mut self) -> Vec<(SettlementId, u32)> {
        std::mem::take(&mut self.founding_cursor_changed)
            .into_iter()
            .filter_map(|id| self.founding_cursor.get(&id).map(|&cursor| (id, cursor)))
            .collect()
    }

    pub(super) fn set_household_size(&mut self, household: &str, size: usize) {
        if size == 0 {
            self.household_sizes.remove(household);
        } else if let Some(current) = self.household_sizes.get_mut(household) {
            *current = size;
        } else {
            self.household_sizes.insert(household.to_owned(), size);
        }
    }

    pub(super) fn rebuild_household_sizes(&mut self, sizes: &BTreeMap<String, usize>) {
        self.household_sizes.clear();
        for record in self.records.values() {
            for household in record.households.keys() {
                if let Some(&size) = sizes.get(household)
                    && size > 0
                {
                    self.household_sizes.insert(household.clone(), size);
                }
            }
        }
    }

    pub(super) fn update_household(
        &mut self,
        entity: EntityId,
        new: Option<(SettlementId, &str)>,
        notify: bool,
    ) {
        if self
            .resident_household
            .get(&entity)
            .map(|(id, family)| (*id, family.as_str()))
            == new
        {
            return;
        }
        if let Some((settlement, household)) = self.resident_household.remove(&entity) {
            if let Some(count) = self
                .household_counts
                .get_mut(&settlement)
                .and_then(|counts| counts.get_mut(&household))
            {
                *count -= 1;
            }
            if notify {
                self.household_changes.insert(household);
            }
        }
        if let Some((settlement, household)) = new {
            *self
                .household_counts
                .entry(settlement)
                .or_default()
                .entry(household.to_owned())
                .or_default() += 1;
            self.resident_household
                .insert(entity, (settlement, household.to_owned()));
            if notify && !self.household_changes.contains(household) {
                self.household_changes.insert(household.to_owned());
            }
        }
    }
}

#[cfg(test)]
#[path = "registry_tests.rs"]
mod tests;
