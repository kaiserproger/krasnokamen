//! One overworld side row per unfinished charter. No field is added to a
//! settlement record. Pre-charter worlds simply have no rows of this kind.
use super::*;
use crate::config::CoreError;
use crate::dimensions::Dimension;
use crate::journal::{JournalEntry, Replay};
use crate::native_checkpoint::record;
use crate::settlements::persistence::Tail;
use mc_world::native::NativeDomainRecord;
use std::sync::Arc;

pub(in crate::settlements) const PREFIX: &str = "settlement_charter/";
type Rows = BTreeMap<String, NativeDomainRecord>;

fn error(reason: impl std::fmt::Display) -> CoreError {
    CoreError::Storage(format!("native settlement charter: {reason}"))
}

fn key(owner: Uuid) -> String {
    format!("{PREFIX}{owner}")
}

pub(in crate::settlements) fn checkpoint_rows(
    state: &TickState,
    tick: u64,
    rows: &mut Rows,
) -> Result<(), CoreError> {
    for (&owner, claim) in &state.settlements.charters.entries {
        rows.insert(
            key(owner),
            record(tick, serde_json::to_vec(claim).map_err(error)?),
        );
    }
    Ok(())
}

pub(in crate::settlements) fn journal_entries(
    state: &mut TickState,
    entries: &mut Vec<JournalEntry>,
) {
    let book = &mut state.settlements.charters;
    for owner in std::mem::take(&mut book.touched) {
        let record = book
            .entries
            .get(&owner)
            .map(|claim| Arc::new(serde_json::to_string(claim).expect("bounded charter fields")));
        entries.push(JournalEntry::SettlementCharter { owner, record });
    }
}

fn decode(owner: Uuid, payload: &[u8]) -> Result<Entry, CoreError> {
    let entry: Entry =
        serde_json::from_slice(payload).map_err(|e| error(format!("{owner}: {e}")))?;
    let claim = match &entry {
        Entry::Party {
            owner: payer,
            contract,
            duty,
        } => {
            if *payer != owner
                || contract.resident == owner
                || !contract.personal
                || contract.paid != LOCAL
                || !duty.valid(owner, contract.resident)
            {
                return Err(error(format!("{owner}: invalid personal contract")));
            }
            return Ok(entry);
        }
        Entry::Plot(claim) => claim,
    };
    if claim.owner != owner
        || !super::super::valid_name(&claim.name)
        || claim.contract.is_some_and(|hire| {
            hire.resident == owner
                || (hire.personal && hire.paid != LOCAL)
                || (!hire.personal
                    && (claim.house.is_none() || !matches!(hire.paid, LOCAL | OUTSIDE)))
        })
    {
        return Err(error(format!("{owner}: invalid identity or contract")));
    }
    if let Some(house) = claim.house {
        let bounds = house.bounds;
        let goal = [house.goal.x, house.goal.y, house.goal.z];
        if bounds.validate().is_err()
            || !claim.encloses(bounds)
            || !(0..3).all(|i| bounds.min[i] < goal[i] && goal[i] < bounds.max[i])
        {
            return Err(error(format!("{owner}: invalid house or destination")));
        }
    }
    Ok(entry)
}

/// Offline checkpoint folding must also consume the tombstone. Otherwise
/// reopening a compacted world could issue another journey for a founded town.
pub(in crate::settlements) fn fold(
    rows: &mut Rows,
    tail: &Tail,
    tick: u64,
) -> Result<(), CoreError> {
    for (&owner, post) in &tail.charters {
        match post {
            Some(json) => {
                decode(owner, json.as_bytes())?;
                rows.insert(key(owner), record(tick, json.as_bytes().to_vec()));
            }
            None => {
                rows.remove(&key(owner));
            }
        }
    }
    Ok(())
}

pub(in crate::settlements) fn hydrate(
    state: &mut TickState,
    rows: &Rows,
    replay: &Replay,
) -> Result<(), CoreError> {
    let tail = &replay.settlement_tail.charters;
    if state.dimension != Dimension::Overworld {
        if !tail.is_empty() {
            return Err(error("charter outside the overworld"));
        }
        return Ok(());
    }
    let mut pending = BTreeMap::new();
    for (name, row) in rows {
        let Some(suffix) = name.strip_prefix(PREFIX) else {
            continue;
        };
        let owner = Uuid::parse_str(suffix).map_err(error)?;
        if row.version != 1 || key(owner) != *name {
            return Err(error(format!("{name}: invalid row version or key")));
        }
        pending.insert(owner, decode(owner, &row.payload)?);
    }
    for (&owner, post) in tail {
        if let Some(json) = post {
            pending.insert(owner, decode(owner, json.as_bytes())?);
        } else {
            pending.remove(&owner);
        }
    }
    // Compare only converged state: an arrival batch contains both a new town
    // and the deletion of the paid claim it consumed. Chunks need not be loaded.
    for (owner, entry) in pending {
        if entry.plot().is_some_and(|claim| !claim.available(state)) {
            return Err(error(format!("{owner}: conflicting name or land")));
        }
        let book = &mut state.settlements.charters;
        if book.entries.contains_key(&owner) {
            return Err(error(format!("{owner}: multiple charters")));
        }
        if let Some(contract) = entry.contract() {
            let std::collections::btree_map::Entry::Vacant(walker) =
                book.walkers.entry(contract.resident)
            else {
                return Err(error(format!("{owner}: resident hired twice")));
            };
            walker.insert(owner);
        }
        book.entries.insert(owner, entry);
    }
    Ok(())
}
