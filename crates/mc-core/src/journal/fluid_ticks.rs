//! Streaming replay of scheduled fluid work. A frame can span multiple
//! distinct changes. Never advance the entire queue at a frame boundary.
use super::ReplayGameClock;
use crate::fluids::FluidTicksImage;
use mc_world::native::fluid_queue::FluidTickImage;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeSet, HashMap, HashSet};

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Delta {
    pub(crate) tick: u64,
    pub(crate) next_sequence: u64,
    pub(crate) added: Vec<FluidTickImage>,
    pub(crate) removed: Vec<u64>,
    pub(crate) covered: Vec<[i32; 2]>,
    pub(crate) retired: Vec<[i32; 2]>,
}

// Native deadlines include the held prefix up to their own capture. Subtract
// that prefix in wide signed space, including for already-overdue deadlines.
type Identity = ([i32; 3], crate::fluids::Fluid, bool, i128, i32);

fn identity(row: &FluidTickImage, held: u64) -> Result<Identity, String> {
    let (family, flowing) = crate::fluids::tick_identity(&row.fluid).ok_or_else(|| {
        format!(
            "cell {:?}: unsupported fluid identifier {}",
            row.pos, row.fluid
        )
    })?;
    Ok((
        row.pos,
        family,
        flowing,
        i128::from(row.deadline) - i128::from(held),
        row.priority,
    ))
}

fn column(row: &FluidTickImage) -> [i32; 2] {
    [row.pos[0].div_euclid(16), row.pos[2].div_euclid(16)]
}

#[derive(Debug, Default)]
struct Index {
    rows: HashMap<u64, (FluidTickImage, u64)>,
    identities: HashSet<Identity>,
    occupancy: HashMap<[i32; 2], usize>,
    next_sequence: u64,
}

impl Index {
    fn cover(&mut self, columns: &[[i32; 2]]) -> Result<(), String> {
        for &key in columns {
            if self.occupancy.insert(key, 0).is_some() {
                return Err(format!("chunk {key:?}: duplicate coverage"));
            }
        }
        Ok(())
    }

    fn add(&mut self, row: FluidTickImage, held: u64, next: u64) -> Result<(), String> {
        if row.sequence < self.next_sequence || row.sequence >= next {
            return Err(format!(
                "cell {:?}: sequence {} reused or not below next_sequence {next}",
                row.pos, row.sequence
            ));
        }
        let key = identity(&row, held)?;
        if let Some((prior, _)) = self.rows.get(&row.sequence) {
            let what = if prior.deadline == row.deadline && prior.priority == row.priority {
                "duplicate order"
            } else {
                "duplicate sequence"
            };
            return Err(format!("cell {:?}: {what} {}", row.pos, row.sequence));
        }
        if !self.identities.insert(key) {
            return Err(format!("cell {:?}: duplicate tick identity", row.pos));
        }
        *self
            .occupancy
            .get_mut(&column(&row))
            .ok_or_else(|| format!("cell {:?}: missing chunk coverage", row.pos))? += 1;
        self.rows.insert(row.sequence, (row, held));
        Ok(())
    }

    fn seed(base: FluidTicksImage, held: u64) -> Result<Self, String> {
        if base.next_sequence == u64::MAX {
            return Err("next_sequence has no scheduling headroom".into());
        }
        let mut index = Self::default();
        index.cover(&base.covered)?;
        index.rows.reserve(base.due.len());
        index.identities.reserve(base.due.len());
        for row in base.due {
            index.add(row, held, base.next_sequence)?;
        }
        index.next_sequence = base.next_sequence;
        Ok(index)
    }

    fn apply(&mut self, delta: &Delta, held: u64, base: &Baseline) -> Result<(), String> {
        if delta.next_sequence == u64::MAX || delta.next_sequence < self.next_sequence {
            return Err(format!(
                "next_sequence {} has no headroom or regressed from {}",
                delta.next_sequence, self.next_sequence
            ));
        }
        for sequence in &delta.removed {
            let Some((mut row, anchor)) = self.rows.remove(sequence) else {
                return Err(format!("removal of absent sequence {sequence}"));
            };
            self.identities.remove(&identity(&row, anchor)?);
            *self.occupancy.get_mut(&column(&row)).expect("covered row") -= 1;
            // A later deletion cannot hide overflow during a held interval.
            row.shift_native(held - anchor).map_err(|e| e.to_string())?;
        }
        // Removing the last row in WAL is not proof that the stale native
        // seed was cleared. Only a projected empty checkpoint permits retirement.
        if !delta.retired.windows(2).all(|p| p[0] < p[1]) {
            return Err("duplicate or unordered retirements".into());
        }
        for key in &delta.retired {
            if self.occupancy.remove(key) != Some(0) || base.counts.get(key) != Some(&0) {
                return Err(format!("chunk {key:?}: invalid retirement"));
            }
        }
        if delta
            .covered
            .iter()
            .any(|key| delta.retired.binary_search(key).is_ok())
        {
            return Err("conflicting coverage and retirement".into());
        }
        self.cover(&delta.covered)?;
        for row in &delta.added {
            self.add(row.clone(), held, delta.next_sequence)?;
        }
        self.next_sequence = delta.next_sequence;
        Ok(())
    }

    fn finish(self, held: u64) -> Result<FluidTicksImage, String> {
        let mut due = Vec::with_capacity(self.rows.len());
        for (mut row, anchor) in self.rows.into_values() {
            row.shift_native(held - anchor).map_err(|e| e.to_string())?;
            due.push(row);
        }
        due.sort_unstable_by_key(|row| (row.deadline, row.priority, row.sequence));
        let mut covered: Vec<_> = self.occupancy.into_keys().collect();
        covered.sort_unstable();
        Ok(FluidTicksImage {
            due,
            covered,
            next_sequence: self.next_sequence,
        })
    }
}

#[derive(Debug)]
struct Baseline {
    next: u64,
    counts: HashMap<[i32; 2], usize>,
}

/// Allocate only for a dimension with a delta. Keep one index for its whole
/// tail; last is the last accepted boundary, not the enclosing batch high.
#[derive(Debug, Default)]
pub(crate) struct Tail {
    last: Option<u64>,
    index: Option<Box<Index>>,
    // Sequences cannot be reused or updated. The original cardinality plus
    // the sequence fence therefore prove an exact match without retaining
    // (or decoding again) a second copy of the checkpoint rows.
    baseline: Option<Box<Baseline>>,
    skipped: BTreeSet<[i32; 2]>,
    shifted: bool,
    pub(crate) fault: Option<String>,
}

impl Tail {
    pub(crate) fn from_checkpoint(skipped: &BTreeSet<[i32; 2]>) -> Self {
        Self {
            skipped: skipped.clone(),
            ..Self::default()
        }
    }

    pub(crate) fn projected(
        &self,
        key: &[i32; 2],
        count: usize,
        mut sequences: impl Iterator<Item = u64>,
    ) -> bool {
        if self.last.is_none() || (self.shifted && count != 0) {
            return false;
        }
        self.baseline.as_deref().is_none_or(|base| {
            base.counts.get(key) == Some(&count) && sequences.all(|sequence| sequence < base.next)
        })
    }

    pub(super) fn apply(
        &mut self,
        image: &mut FluidTicksImage,
        delta: &Delta,
        lo: u64,
        hi: u64,
        game: &ReplayGameClock,
    ) -> Result<(), String> {
        let last = self.last.unwrap_or(game.start());
        if !(lo..=hi).contains(&delta.tick) || delta.tick <= last {
            return Err(format!(
                "tick {} is not a new boundary after {last} in {lo}..{hi}",
                delta.tick
            ));
        }
        if self.index.is_none() {
            let index = Index::seed(std::mem::take(image), game.held_after(game.start(), last))?;
            self.baseline.get_or_insert_with(|| {
                let mut counts = index.occupancy.clone();
                for key in &self.skipped {
                    counts.remove(key);
                }
                Box::new(Baseline {
                    next: index.next_sequence,
                    counts,
                })
            });
            self.index = Some(Box::new(index));
        }
        self.index.as_mut().expect("initialized index").apply(
            delta,
            game.held_after(game.start(), delta.tick),
            self.baseline.as_deref().expect("checkpoint membership"),
        )?;
        self.last = Some(delta.tick);
        Ok(())
    }

    pub(super) fn finish(
        &mut self,
        image: &mut FluidTicksImage,
        tick: u64,
        game: &ReplayGameClock,
    ) -> Result<(), String> {
        let last = self.last.unwrap_or(game.start());
        if tick < last {
            return Err(format!("final boundary {tick} predates {last}"));
        }
        self.shifted = game.held_after(game.start(), tick) != 0;
        if let Some(index) = self.index.take() {
            *image = index.finish(game.held_after(game.start(), tick))?;
        } else {
            image
                .shift_native(game.held_after(last, tick))
                .map_err(|e| e.to_string())?;
        }
        self.last = Some(tick);
        Ok(())
    }
}

#[cfg(test)]
#[path = "fluid_ticks_tests.rs"]
mod tests;
