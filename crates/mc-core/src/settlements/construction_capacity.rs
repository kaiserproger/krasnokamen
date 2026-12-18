//! One additional street interval, never a speculative claim. The normal
//! funded sweep must first rule out every current frontage. Only then may
//! later slices look for a witness on the next ring, with the *old* property
//! rights. A click requests a fresh pair of proofs; it never surveys or grows.
use super::*;
use crate::settlements::registry::MAX_RADIUS;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(in crate::settlements) enum Phase {
    Unloaded,
    Changed,
    Limit,
    Claimed,
    NoLot,
    Scouting,
    Offer,
    Recheck,
    Confirming,
    Grow,
}

#[derive(Debug, Clone, Copy)]
pub(in crate::settlements) struct Notice {
    pub(in crate::settlements) phase: Phase,
    pub(in crate::settlements) target: u32,
    pub(in crate::settlements) order: Option<u64>,
    since: u64,
}

/// Read the intersecting chunk columns, not the street walk: a missing
/// approach may have hidden an entire block of lots from that walk. A chunk
/// which arrived or changed mid-sweep requires a new proof, not a wider town.
fn coverage(
    state: &TickState,
    town: &SettlementRecord,
    radius: u32,
    since: u64,
) -> Result<(), Phase> {
    let [x, _, z] = town.anchor;
    let r = radius as i32;
    let intersects = |cx: i32, cz: i32| {
        let dx = i64::from(x - x.clamp(cx * 16, cx * 16 + 15));
        let dz = i64::from(z - z.clamp(cz * 16, cz * 16 + 15));
        dx * dx + dz * dz <= i64::from(r * r)
    };
    for cx in (x - r).div_euclid(16)..=(x + r).div_euclid(16) {
        for cz in (z - r).div_euclid(16)..=(z + r).div_euclid(16) {
            if !intersects(cx, cz) {
                continue;
            }
            let revision = state.world.chunk_revision(cx, cz);
            if revision == u64::MAX {
                return Err(Phase::Unloaded);
            }
            if revision > since {
                return Err(Phase::Changed);
            }
        }
    }
    if state
        .world
        .pending_block_chunks()
        .iter()
        .any(|p| intersects(p.x, p.z))
    {
        return Err(Phase::Changed);
    }
    Ok(())
}

fn available(state: &TickState, town: &SettlementRecord, target: u32) -> bool {
    state
        .settlements
        .claim_available(town.id, town.anchor, target)
        && town
            .founding
            .as_ref()
            .is_none_or(|claim| !founding::sphere_overlaps(town.anchor, target, claim.bounds()))
}

impl Notice {
    /// A stale dialog cannot approve another building or a later identical order.
    pub(in crate::settlements) fn key(self, name: &str, from: u32) -> String {
        format!(
            "{name}:{from}:{}:{}",
            self.target,
            self.order.unwrap_or_default()
        )
    }

    pub(super) fn scouting(self) -> bool {
        matches!(self.phase, Phase::Scouting | Phase::Confirming)
    }

    /// Only a completed, funded walk reaches this point. A normal search
    /// keeps running after a refusal, so opening a local site always wins.
    pub(super) fn exhausted(
        state: &TickState,
        town: &SettlementRecord,
        order: Option<u64>,
        since: Option<u64>,
        previous: Option<Self>,
    ) -> Self {
        let target = (town.radius + layout::PERIOD as u32).min(MAX_RADIUS);
        let since = since.filter(|_| town.radius < MAX_RADIUS);
        let phase = if target == town.radius {
            Phase::Limit
        } else if let Err(reason) = coverage(state, town, town.radius, since.unwrap_or(u64::MAX)) {
            reason
        } else if since.is_none() {
            Phase::Changed
        } else if !available(state, town, target) {
            Phase::Claimed
        } else if let Some(old) = previous
            && old.order == order
            && matches!(old.phase, Phase::Offer | Phase::NoLot)
            && old.unchanged(state, town)
        {
            return old;
        } else if previous.is_some_and(|old| old.phase == Phase::Recheck && old.order == order) {
            Phase::Confirming
        } else {
            Phase::Scouting
        };
        Self {
            phase,
            target,
            order,
            since: since.unwrap_or_default(),
        }
    }

    // Do not repeatedly forecast the same ring on a static rejection. Unlike
    // the inner proof, the outer ring need not be wholly loaded to show a lot.
    fn unchanged(self, state: &TickState, town: &SettlementRecord) -> bool {
        let [x, _, z] = town.anchor;
        let r = self.target as i32;
        ((x - r).div_euclid(16)..=(x + r).div_euclid(16)).all(|cx| {
            ((z - r).div_euclid(16)..=(z + r).div_euclid(16)).all(|cz| {
                let rev = state.world.chunk_revision(cx, cz);
                rev == u64::MAX || rev <= self.since
            })
        })
    }

    pub(super) fn finish(&mut self, state: &TickState, town: &SettlementRecord, witness: bool) {
        self.phase = if let Err(reason) = coverage(state, town, town.radius, self.since) {
            reason
        } else if !available(state, town, self.target) {
            Phase::Claimed
        } else if !witness {
            Phase::NoLot
        } else if town.owner.is_none() || self.phase == Phase::Confirming {
            Phase::Grow
        } else {
            Phase::Offer
        };
    }
}

/// Discard an approval when another project can start instead, or a walk
/// already holds a local lot. Growth is published solely by the registry;
/// work still needs its own normal admission on the newly covered ground.
pub(in crate::settlements::construction) fn publish(
    state: &mut TickState,
    id: SettlementId,
    mut sweeps: Sweeps,
    local: bool,
) -> bool {
    if local {
        sweeps.capacity.clear();
    } else if let Some(target) = sweeps
        .capacity
        .values()
        .find(|notice| notice.phase == Phase::Grow)
        .map(|notice| notice.target)
    {
        state.settlements.grow_radius(id, target);
        return true;
    }
    state.settlements.site_sweep.insert(id, sweeps);
    false
}

pub(in crate::settlements::construction) fn cancel(
    state: &mut TickState,
    id: SettlementId,
    order: &OwnerOrder,
) {
    if let Some(sweeps) = state.settlements.site_sweep.get_mut(&id)
        && sweeps
            .capacity
            .get(&order.blueprint)
            .is_some_and(|n| n.order == Some(order.seq))
    {
        sweeps.capacity.remove(&order.blueprint);
        sweeps.live.remove(&order.blueprint);
    }
}

pub(in crate::settlements) fn status<'a>(
    state: &'a TickState,
    town: &SettlementRecord,
) -> Option<(&'a str, Notice)> {
    let sweeps = state.settlements.site_sweep.get(&town.id)?;
    sweeps
        .capacity
        .iter()
        .filter(|(name, notice)| match notice.order {
            Some(seq) => orders(town).any(|order| {
                order.seq == seq && order.building.is_none() && order.blueprint == **name
            }),
            None => orders(town).next().is_none(),
        })
        .min_by_key(|(_, notice)| (notice.phase != Phase::Offer, notice.order))
        .map(|(name, notice)| (name.as_str(), *notice))
}

pub(in crate::settlements) fn confirm(
    state: &mut TickState,
    id: SettlementId,
    offer: &str,
) -> bool {
    let Some(town) = state.settlements.get(id) else {
        return false;
    };
    let Some((name, notice)) = status(state, town) else {
        return false;
    };
    if notice.phase != Phase::Offer
        || town.owner.is_none()
        || offer != notice.key(name, town.radius)
        || !available(state, town, notice.target)
        || (notice.order.is_some() && buildable(state, id, name).is_err())
    {
        return false;
    }
    let blueprint = blueprints::get(&state.registry, name).expect("catalog offer");
    let sweeps = state
        .settlements
        .site_sweep
        .get_mut(&id)
        .expect("live offer");
    sweeps.live.remove(&blueprint.id);
    sweeps
        .capacity
        .get_mut(&blueprint.id)
        .expect("live offer")
        .phase = Phase::Recheck;
    if notice.order.is_some() {
        site_turn::enter(state, id);
    }
    true
}
