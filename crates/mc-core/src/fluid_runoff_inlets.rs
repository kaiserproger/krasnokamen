//! Transient addresses, not fluid work or a second deadline queue. The
//! original owner/cold wait controls activation. Actual cell replacement
//! cancels its references even when the folded image is unchanged.
use super::{BlockPos, ChunkPos, chunk};
use rustc_hash::FxHashMap;
use std::collections::BTreeMap;

pub(super) type Seam = [i32; 4];
type Link = (Seam, u64);

// One link per live inlet and reachable seam (within a single pressure
// window). Stable contact order per seam; no allocation for ordinary waits.
#[derive(Debug, Default)]
pub(crate) struct Inlets {
    next: u64,
    ordered: BTreeMap<Link, BlockPos>,
    sources: FxHashMap<ChunkPos, FxHashMap<BlockPos, Vec<Link>>>,
}

impl Inlets {
    pub(super) fn remember(&mut self, at: BlockPos, seams: &[Seam]) {
        if seams.is_empty() {
            return;
        }
        let links = self
            .sources
            .entry(chunk(at))
            .or_default()
            .entry(at)
            .or_default();
        for &seam in seams {
            if links.iter().any(|&(held, _)| held == seam) {
                continue;
            }
            self.next += 1;
            let link = (seam, self.next);
            self.ordered.insert(link, at);
            links.push(link);
        }
    }

    pub(super) fn through(&self) -> u64 {
        self.next
    }

    pub(super) fn first(&self, seam: Seam) -> Option<(u64, BlockPos)> {
        self.ordered
            .range((seam, 0)..=(seam, u64::MAX))
            .next()
            .map(|(&(_, id), &at)| (id, at))
    }

    // An inactive third column is still the source. Move it past this
    // activation's fence, without blocking other inlets on the same seam.
    pub(super) fn postpone(&mut self, seam: Seam, id: u64, at: BlockPos) {
        let old = (seam, id);
        self.next += 1;
        let new = (seam, self.next);
        let links = self
            .sources
            .get_mut(&chunk(at))
            .expect("registered column")
            .get_mut(&at)
            .expect("registered inlet");
        *links
            .iter_mut()
            .find(|key| **key == old)
            .expect("registered seam") = new;
        self.ordered.remove(&old);
        self.ordered.insert(new, at);
    }

    // Consume just this dependency. A different cold edge can be the
    // required continuation of the same inlet.
    pub(super) fn release(&mut self, seam: Seam, id: u64, at: BlockPos) {
        let link = (seam, id);
        self.ordered.remove(&link);
        let owner = chunk(at);
        let column = self
            .sources
            .get_mut(&owner)
            .expect("registered inlet column");
        let links = column.get_mut(&at).expect("registered inlet");
        links.retain(|&other| other != link);
        if links.is_empty() {
            column.remove(&at);
            if column.is_empty() {
                self.sources.remove(&owner);
            }
        }
    }

    pub(crate) fn cancel(&mut self, at: BlockPos) {
        if self.sources.is_empty() {
            return;
        }
        let pos = chunk(at);
        if let Some(column) = self.sources.get_mut(&pos)
            && let Some(links) = column.remove(&at)
        {
            for link in links {
                self.ordered.remove(&link);
            }
            if column.is_empty() {
                self.sources.remove(&pos);
            }
        }
    }

    pub(super) fn evict(&mut self, pos: ChunkPos) {
        if let Some(column) = self.sources.remove(&pos) {
            for link in column.into_values().flatten() {
                self.ordered.remove(&link);
            }
        }
    }
}
