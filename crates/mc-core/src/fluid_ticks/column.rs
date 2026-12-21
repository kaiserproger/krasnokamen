//! One ordered column. Only the search index drops the low six sequence bits:
//! rows retain their full order, even after a partial return or cold import.
use super::{DueTick, Order};
use std::collections::{BTreeMap, VecDeque, btree_map::Entry};
use std::ops::Bound::{Excluded, Unbounded};

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
struct PageKey(u64, i32, u64);

impl From<Order> for PageKey {
    fn from((deadline, priority, sequence): Order) -> Self {
        Self(deadline, priority, sequence >> 6)
    }
}

// Sparse columns need no additional allocation for a one-row deadline.
#[derive(Debug)]
enum Page {
    One(DueTick),
    Run(VecDeque<DueTick>),
}

impl Page {
    fn slices(&self) -> (&[DueTick], &[DueTick]) {
        match self {
            Self::One(row) => (std::slice::from_ref(row), &[]),
            Self::Run(rows) => rows.as_slices(),
        }
    }

    fn insert(&mut self, tick: DueTick) {
        // New schedules append. A return or recovery may fill an earlier hole;
        // global sequence uniqueness bounds that shift to a single 64-row page.
        if let Self::One(first) = self {
            let mut run = VecDeque::with_capacity(4);
            run.push_back(first.clone());
            *self = Self::Run(run);
        }
        let Self::Run(rows) = self else {
            unreachable!()
        };
        if rows.back().is_none_or(|back| back.sequence < tick.sequence) {
            rows.push_back(tick);
        } else {
            let at = rows.partition_point(|row| row.sequence < tick.sequence);
            rows.insert(at, tick);
        }
    }
}

#[derive(Debug, Default)]
pub(super) struct Column {
    pages: BTreeMap<PageKey, Page>,
    len: usize,
}

pub(super) enum Visit {
    Take,
    Skip,
    Stop,
}

impl Column {
    pub(super) fn len(&self) -> usize {
        self.len
    }

    pub(super) fn is_empty(&self) -> bool {
        self.pages.is_empty()
    }

    pub(super) fn first(&self) -> Option<Order> {
        self.pages.first_key_value().map(|(_, page)| match page {
            Page::One(row) => row.order(),
            Page::Run(rows) => rows[0].order(),
        })
    }

    pub(super) fn values(&self) -> impl Iterator<Item = &DueTick> {
        self.pages.values().flat_map(|page| {
            let (head, tail) = page.slices();
            head.iter().chain(tail)
        })
    }

    pub(super) fn insert(&mut self, tick: DueTick) {
        match self.pages.entry(tick.order().into()) {
            Entry::Vacant(entry) => {
                entry.insert(Page::One(tick));
            }
            Entry::Occupied(mut entry) => entry.get_mut().insert(tick),
        }
        self.len += 1;
    }

    /// The heap can point inside a page: unreadable rows stay in place until
    /// the next refresh, not the next visit to this column in the same drain.
    pub(super) fn drain_from(
        &mut self,
        start: Order,
        out: &mut Vec<DueTick>,
        mut visit: impl FnMut(&DueTick, usize) -> Visit,
    ) -> Option<Order> {
        let initial = PageKey::from(start);
        let mut key = initial;
        loop {
            let Entry::Occupied(mut entry) = self.pages.entry(key) else {
                unreachable!("indexed fluid page missing from column")
            };
            match entry.get_mut() {
                Page::One(row) => match visit(row, out.len()) {
                    Visit::Stop => return Some(row.order()),
                    Visit::Skip => (),
                    Visit::Take => {
                        let Page::One(row) = entry.remove() else {
                            unreachable!()
                        };
                        out.push(row);
                        self.len -= 1;
                    }
                },
                Page::Run(rows) => {
                    let mut i = if key == initial && rows[0].sequence != start.2 {
                        rows.binary_search_by_key(&start.2, |row| row.sequence)
                            .expect("indexed fluid row")
                    } else {
                        0
                    };
                    while let Some(row) = rows.get(i) {
                        match visit(row, out.len()) {
                            Visit::Stop => return Some(row.order()),
                            Visit::Skip => i += 1,
                            Visit::Take => {
                                out.push(rows.remove(i).expect("visited fluid row"));
                                self.len -= 1;
                            }
                        }
                    }
                    if rows.is_empty() {
                        entry.remove();
                    }
                }
            }
            let (&first, _) = self.pages.first_key_value()?;
            key = if first > key {
                first
            } else {
                *self.pages.range((Excluded(key), Unbounded)).next()?.0
            };
        }
    }
}
