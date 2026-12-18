//! A lumberjack's replanting proof: the future crown must keep building access
//! and a free lot for every house blueprint, proved under the server's one
//! site budget (owner D42, `site_turn`).
use mc_script::ScriptWorldBounds;

use super::{executor, founding, site_free_claim, site_refusals, site_turn};
use crate::settlements::blueprints::{self, Rotation};
use crate::settlements::buildings::BuildingKind;
use crate::settlements::{SettlementId, SettlementRecord, layout};
use crate::tick::TickState;

/// A lumberjack's replanting verdict at a root (owner D42).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Replant {
    Plant,
    /// The crown would take held ground, building access or the last free
    /// house lot, or that cannot be proved: the root is skipped.
    Refused,
    /// The house-lot proof needs site budget it has not had yet: the
    /// lumberjack keeps the stump and asks again on a later tick.
    NotYet,
}

/// Reuse the executor's reservation, including the admitted clearing corridor.
/// Finished structures stay protected; spent road and meadow work does not.
/// The house-lot proofs examine lots from `budget` (`site_turn`).
pub(super) fn replant_check(
    state: &TickState,
    root: [i32; 3],
    budget: &mut site_turn::SiteBudget,
) -> Replant {
    let crown = crate::settlements::forestry::PLANTED_CROWN_RADIUS as i32;
    let Ok(bounds) = ScriptWorldBounds::new(
        [
            root[0].saturating_sub(crown),
            root[1],
            root[2].saturating_sub(crown),
        ],
        [
            root[0].saturating_add(crown),
            root[1]
                .saturating_add(64)
                .min(state.world.geometry().max_y() - 1),
            root[2].saturating_add(crown),
        ],
    ) else {
        return Replant::Refused;
    };
    if executor::area_held(state, bounds) {
        budget.shared().remove(&root);
        return Replant::Refused;
    }
    let mut towns = affected(state, bounds).peekable();
    let Some(first) = towns.next() else {
        budget.shared().remove(&root);
        return Replant::Plant;
    };
    // A denied take still registers this dimension's demand. Don't walk
    // a saved survey or allocate a replacement when no progress is possible.
    if budget.slices() == 0 {
        if let Some(pass) = budget.shared().get_mut(&root) {
            pass.touched = state.tick;
        }
        return layout::planting_verdict(state, first, bounds, budget);
    }
    let waiting = budget.shared().remove(&root);
    if towns.peek().is_none() {
        return layout::planting_verdict(state, first, bounds, budget);
    }

    let before = forest_activity(state);
    let previous = waiting.filter(|pass| {
        pass.forest.is_none_or(|stamp| stamp == before.evidence) && pass.ledger.current(state)
    });
    let mut forest = previous.as_ref().and_then(|pass| pass.forest);
    let mut missed = false;
    // Keep the live ID order. Reuse only individual towns with identical
    // inputs, and always spend a current slice on the last town even after
    // a removal. No terminal answer lives beyond this proof.
    let mut reused = 0;
    let mut towns = std::iter::once(first).chain(towns).enumerate().peekable();
    while let Some((index, record)) = towns.next() {
        if towns.peek().is_some()
            && let Some(saved) = previous.as_ref().and_then(|p| p.towns.get(index))
            && saved.current(state, record)
        {
            reused += 1;
            continue;
        }
        match layout::planting_verdict(state, record, bounds, budget) {
            Replant::Plant => {
                if towns.peek().is_some() {
                    let after = forest_activity(state);
                    if after.reads != before.reads {
                        forest = Some(before.evidence);
                        // A missing cell can acquire evidence on the next read.
                        // Never carry this survey across that asynchronous gap.
                        missed = after.misses != before.misses;
                    }
                }
            }
            Replant::Refused => return Replant::Refused,
            Replant::NotYet => {
                if index != 0 && !missed && forest_current(state, forest) {
                    let pass = if let Some(mut pass) =
                        previous.filter(|p| reused == index && p.towns.len() == index)
                    {
                        pass.touched = state.tick;
                        Some(pass)
                    } else {
                        SharedCrown::capture(state, bounds, index, forest)
                    };
                    if let Some(pass) = pass {
                        budget.shared().insert(root, pass);
                    }
                }
                return Replant::NotYet;
            }
        }
    }
    // Only forest evidence can change through &TickState during a survey.
    if reused != 0 && !forest_current(state, forest) {
        return Replant::NotYet;
    }
    Replant::Plant
}

fn affected(
    state: &TickState,
    bounds: ScriptWorldBounds,
) -> impl Iterator<Item = &SettlementRecord> {
    state.settlements.records().filter(move |record| {
        // Street headroom and lots stay inside the territory's horizontal
        // extent. Outpost claims may lie outside it.
        let horizontal = ScriptWorldBounds::new(
            [bounds.min[0], record.anchor[1], bounds.min[2]],
            [bounds.max[0], record.anchor[1], bounds.max[2]],
        )
        .expect("valid crown projection");
        founding::sphere_overlaps(record.anchor, record.radius, horizontal)
            || record.founding.as_ref().is_some_and(|expedition| {
                let claim = expedition.bounds();
                [0, 2].into_iter().all(|axis| {
                    bounds.min[axis] <= claim.max[axis] && claim.min[axis] <= bounds.max[axis]
                })
            })
    })
}

struct ForestActivity {
    reads: u64,
    misses: u64,
    evidence: (u64, Option<bool>),
}

fn forest_activity(state: &TickState) -> ForestActivity {
    let cache = state
        .settlements
        .forest
        .lock()
        .expect("forest cache poisoned");
    ForestActivity {
        reads: cache.reads(),
        misses: cache.misses(),
        evidence: cache.evidence(),
    }
}

fn forest_current(state: &TickState, saved: Option<(u64, Option<bool>)>) -> bool {
    saved.is_none_or(|stamp| stamp == forest_activity(state).evidence)
}

/// The prefix of one unfinished proof. Only coordinate projections, no world,
/// chunks, inventories, workers, project manifests or strong ledger references.
/// Captured only on a real deferral after at least one successful town.
#[derive(Debug)]
pub(super) struct SharedCrown {
    pub(super) touched: u64,
    ledger: crate::plugin_structures::LedgerIdentity,
    forest: Option<(u64, Option<bool>)>,
    towns: Vec<TownSurvey>,
}

impl SharedCrown {
    fn capture(
        state: &TickState,
        crown: ScriptWorldBounds,
        count: usize,
        forest: Option<(u64, Option<bool>)>,
    ) -> Option<Self> {
        Some(Self {
            touched: state.tick,
            ledger: crate::plugin_structures::ledger_identity(state)?,
            forest,
            towns: affected(state, crown)
                .take(count)
                .map(|town| TownSurvey::capture(state, town))
                .collect::<Option<_>>()?,
        })
    }
}

/// Geometry, not economic revisions. The civil walk reads certificates,
/// mounted project handles and neighbouring claims/roots, but not the stock,
/// builder assignments or contents of containers.
#[derive(Debug)]
struct TownSurvey {
    id: SettlementId,
    anchor: [i32; 3],
    radius: u32,
    revision: u64,
    resident: usize,
    history: (bool, u64, u64),
    certificates: Vec<(BuildingKind, u8, ScriptWorldBounds, bool)>,
    projects: Vec<(Box<str>, bool)>,
    local: Vec<Local>,
}

#[derive(Debug, PartialEq)]
enum Local {
    Claim(SettlementId, [i32; 3]),
    Root(SettlementId, [i32; 3]),
    Container((i32, i32, i32)),
    UnloggedPlayer(f64, f64),
}

fn certificates(
    town: &SettlementRecord,
) -> impl Iterator<Item = (BuildingKind, u8, ScriptWorldBounds, bool)> + '_ {
    town.buildings
        .values()
        .map(|b| (b.kind, b.level, b.bounds, b.natural_zone))
}

fn mounted(town: &SettlementRecord) -> impl Iterator<Item = (&str, bool)> {
    super::projects(town)
        .filter(|p| !p.structure.is_empty())
        .map(|p| (p.structure.as_str(), p.blueprint == layout::ROAD))
}

impl TownSurvey {
    fn capture(state: &TickState, town: &SettlementRecord) -> Option<Self> {
        let area = Region::around(town);
        let revision = state.world.revision_now();
        Some(Self {
            id: town.id,
            anchor: town.anchor,
            radius: town.radius,
            revision,
            history: state.block_log.site_history(None, |at| area.contains(at))?,
            resident: area.resident(state, revision)?,
            certificates: certificates(town).collect(),
            projects: mounted(town)
                .map(|(handle, road)| (handle.into(), road))
                .collect(),
            local: area.inputs(state).collect(),
        })
    }

    fn current(&self, state: &TickState, town: &SettlementRecord) -> bool {
        let area = Region::around(town);
        self.id == town.id
            && self.anchor == town.anchor
            && self.radius == town.radius
            && state
                .block_log
                .site_history(Some(self.history), |at| area.contains(at))
                .is_some()
            && area.resident(state, self.revision) == Some(self.resident)
            && certificates(town).eq(self.certificates.iter().copied())
            && mounted(town).eq(self
                .projects
                .iter()
                .map(|(handle, road)| (&**handle, *road)))
            && {
                let mut live = area.inputs(state);
                self.local
                    .iter()
                    .all(|saved| live.next().as_ref() == Some(saved))
                    && live.next().is_none()
            }
    }
}

#[derive(Clone, Copy)]
struct Region {
    x: [i32; 2],
    z: [i32; 2],
}

impl Region {
    fn around(town: &SettlementRecord) -> Self {
        // From street to lot (+2 and up to 13), terrain ring (8), exact
        // ramp route (64) and collision neighbours. Covers the shorter
        // detour, fluid-shell and tree halos. Each town has its own window:
        // never bridge the distance to a remote founding claim.
        let reach = layout::RING.max(town.radius as i32) + 96;
        let span = |v: i32| [v.saturating_sub(reach), v.saturating_add(reach)];
        Self {
            x: span(town.anchor[0]),
            z: span(town.anchor[2]),
        }
    }

    fn contains(self, [x, _, z]: [i32; 3]) -> bool {
        (self.x[0]..=self.x[1]).contains(&x) && (self.z[0]..=self.z[1]).contains(&z)
    }

    /// Every admission (including reload), fold or light change advances
    /// the wire revision. In their absence the resident set can only shrink:
    /// a count catches eviction, without storing a single chunk or chunk key.
    fn resident(self, state: &TickState, since: u64) -> Option<usize> {
        // Unfolded writes are already authoritative. Never copy a potentially
        // large edit batch into a continuation or trust a pre-fold revision.
        if !state.world.overlay_is_empty()
            && state
                .world
                .overlay_entries()
                .any(|((x, y, z), _)| self.contains([x, y, z]))
        {
            return None;
        }
        let [x0, x1] = self.x.map(|x| x.div_euclid(16));
        let [z0, z1] = self.z.map(|z| z.div_euclid(16));
        let mut count = 0;
        for x in x0..=x1 {
            for z in z0..=z1 {
                match state.world.chunk_revision(x, z) {
                    u64::MAX => {}
                    revision if revision > since => return None,
                    _ => count += 1,
                }
            }
        }
        Some(count)
    }

    fn inputs(self, state: &TickState) -> impl Iterator<Item = Local> + '_ {
        let [x0, x1] = self.x;
        let [z0, z1] = self.z;
        let neighbors = state.settlements.records().flat_map(move |town| {
            let claims = town
                .founding
                .iter()
                .filter(move |site| {
                    let bounds = site.bounds();
                    bounds.min[0] <= x1
                        && bounds.max[0] >= x0
                        && bounds.min[2] <= z1
                        && bounds.max[2] >= z0
                })
                .map(move |site| Local::Claim(town.id, site.destination));
            let roots = town
                .planted_trees
                .range([x0, i32::MIN, i32::MIN]..=[x1, i32::MAX, i32::MAX])
                .filter(move |at| (z0..=z1).contains(&at[2]))
                .copied()
                .map(move |root| Local::Root(town.id, root));
            claims.chain(roots)
        });
        let containers = state
            .block_entities
            .range((x0, i32::MIN, i32::MIN)..=(x1, i32::MAX, i32::MAX))
            .filter(move |((_, _, z), _)| (z0..=z1).contains(z))
            .map(|(&at, _)| Local::Container(at));
        let players = (!state.block_log.enabled())
            .then(|| state.players.keys())
            .into_iter()
            .flatten()
            .filter_map(move |id| {
                let [x, _, z] = state.entities.pos(state.entities.slot_of(*id)?);
                (x >= f64::from(x0) - 32.0
                    && x <= f64::from(x1) + 32.0
                    && z >= f64::from(z0) - 32.0
                    && z <= f64::from(z1) + 32.0)
                    .then_some(Local::UnloggedPlayer(x, z))
            });
        neighbors.chain(containers).chain(players)
    }
}

/// A street frontage: the road cell a lot's door faces and the lot's normal.
pub(in crate::settlements) type Front = ([i32; 3], [i32; 2]);

/// What a finished scan of a crowned walk found.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(in crate::settlements) enum HouseLot {
    /// A free lot faces this frontage.
    Free(Front),
    /// Every frontage was examined and no lot is free.
    None,
}

/// How far one proposed crown's scan of its crowned walk has got for one
/// house blueprint (owner D42): a planting that waits ("not yet") continues
/// it on the lumberjack's next proof. Runtime only.
#[derive(Debug, Default)]
pub(crate) struct CrownScan {
    /// The frontage the running scan started from; `None` while no scan runs.
    from: Option<Front>,
    /// Frontages examined from it.
    done: u32,
    /// The tick of the last proof that used it.
    pub(super) touched: u64,
}

impl CrownScan {
    /// No scan of this crown's walk is running.
    pub(in crate::settlements) fn idle(&self) -> bool {
        self.from.is_none()
    }
}

/// The lot checks of one replanting proof: what its slice has left, and the
/// answer of every lot it already checked. A proof reads one tick's world,
/// so an answer holds for the whole proof, and two house blueprints of one
/// footprint share their lots and checks.
#[derive(Default)]
pub(in crate::settlements) struct LotChecks {
    /// Site checks the proof may still run.
    pub(in crate::settlements) lots: u32,
    survey: site_refusals::Survey<'static>,
    seen: std::collections::HashMap<([i32; 3], [u8; 3]), bool>,
}

impl LotChecks {
    pub(in crate::settlements) fn new(lots: u32) -> Self {
        Self {
            lots,
            ..Self::default()
        }
    }
}

/// Whether the lot of `blueprint` facing `front` on `network` is free;
/// geometrically feasible housing, independent of today's material balance.
/// A site check takes one of the proof's lots; `None` when none is left.
fn free_house_lot(
    state: &TickState,
    network: &mut layout::Network<'_>,
    blueprint: &blueprints::Blueprint,
    front: Front,
    checks: &mut LotChecks,
) -> Option<bool> {
    let Some(lot) = network.lot(blueprint, front.0, front.1) else {
        return Some(false);
    };
    let size = blueprint.footprint(Rotation::from_quarter_turns(lot.rotation));
    if let Some(&free) = checks.seen.get(&(lot.origin, size)) {
        return Some(free);
    }
    checks.lots = checks.lots.checked_sub(1)?;
    site_refusals::examined();
    let record = network.record();
    let free = site_free_claim(state, record, lot.origin, size, None, &mut checks.survey);
    checks.seen.insert((lot.origin, size), free);
    Some(free)
}

/// Whether the crowned walk (`network`, frontages `fronts`) holds the lot of
/// `blueprint` facing `front` and it is free now; `None` without a lot left.
pub(in crate::settlements) fn keeps_free_lot(
    state: &TickState,
    network: &mut layout::Network<'_>,
    fronts: &[Front],
    blueprint: &blueprints::Blueprint,
    front: Front,
    checks: &mut LotChecks,
) -> Option<bool> {
    if !fronts.contains(&front) {
        return Some(false);
    }
    free_house_lot(state, network, blueprint, front, checks)
}

/// Whether planting `crown` takes a lot of `blueprint` that is free now from
/// the plain walk `plain`: a lot whose frontage the crowned walk (frontages
/// `crowned`) lost, or whose footprint, door or verge column the crown covers.
/// Every other lot is the same on both walks. Checked in this proof only, so
/// the answer is never older than the proof; `None` when the proof's lots run
/// out first.
pub(in crate::settlements) fn takes_free_lot(
    state: &TickState,
    plain: &mut layout::Network<'_>,
    crowned: &[Front],
    crown: ScriptWorldBounds,
    blueprint: &blueprints::Blueprint,
    checks: &mut LotChecks,
) -> Option<bool> {
    let kept: std::collections::HashSet<&Front> = crowned.iter().collect();
    for front in plain.frontage() {
        if (!kept.contains(&front) || layout::crown_touches_lot(blueprint, front.0, front.1, crown))
            && free_house_lot(state, plain, blueprint, front, checks)?
        {
            return Some(true);
        }
    }
    Some(false)
}

/// Continue this crown's scan of its crowned walk (`network`, frontages
/// `fronts`) for a free lot of `blueprint`, in walking order from the
/// frontage the scan started at; a long walk is finished over several proofs
/// (`progress`). `None` when the proof's lots run out first; a finished scan
/// leaves `progress` idle.
pub(in crate::settlements) fn crowned_house_lot(
    state: &TickState,
    network: &mut layout::Network<'_>,
    fronts: &[Front],
    blueprint: &blueprints::Blueprint,
    progress: &mut CrownScan,
    checks: &mut LotChecks,
) -> Option<HouseLot> {
    if let Some(&first) = fronts.first() {
        let start = *progress.from.get_or_insert(first);
        let start = fronts.iter().position(|front| *front == start).unwrap_or(0);
        while (progress.done as usize) < fronts.len() {
            let front = fronts[(start + progress.done as usize) % fronts.len()];
            if free_house_lot(state, network, blueprint, front, checks)? {
                progress.from = None;
                progress.done = 0;
                return Some(HouseLot::Free(front));
            }
            progress.done += 1;
        }
    }
    progress.from = None;
    progress.done = 0;
    Some(HouseLot::None)
}
