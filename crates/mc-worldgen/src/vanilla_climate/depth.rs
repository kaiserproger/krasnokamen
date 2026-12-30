//! Within one depth interval all leaves pay the same depth penalty. One
//! projection finds the nearest leaf per interval for the whole column.
use super::Node;

#[path = "atlas.rs"]
mod atlas;
#[cfg(test)]
#[path = "atlas_tests.rs"]
mod atlas_tests;

const GROUPS: usize = 4;
const AXES: [usize; 5] = [0, 1, 2, 3, 5];
// Six squared differences of at most 10^9 fit in i64, including the
// scalar search's +1 for a non-retained previous winner.
pub(super) const LIMIT: u64 = 500_000_000;
type Range = [i64; 2];

#[derive(Default)]
pub(super) struct DepthGroups {
    ranges: [Range; GROUPS],
    len: usize,
    atlas: Option<Box<atlas::Atlas>>,
}

impl DepthGroups {
    /// For intervals ordered by both endpoints the difference of squared
    /// distances is monotone: its slope is twice the difference of the
    /// clamped coordinates. Adding the other axes and breaking ties by a
    /// fixed DFS order therefore leaves each winner one contiguous run.
    /// A strictly nested interval could win only in the middle.
    pub(super) fn ordered(&self) -> bool {
        let ranges = &self.ranges[..self.len];
        ranges
            .iter()
            .all(|[a, b]| !ranges.iter().any(|[c, d]| a < c && d < b))
    }

    pub(super) fn compile(
        parameters: &[[Range; 7]],
        fields: [usize; 6],
        y_free: &[bool],
    ) -> Option<Self> {
        if !AXES.iter().all(|&axis| y_free[fields[axis]]) {
            return None;
        }
        let mut groups = Self::default();
        for row in parameters {
            if row[6] != [0, 0]
                || row.iter().any(|&[lo, hi]| {
                    lo > hi || lo.unsigned_abs() > LIMIT || hi.unsigned_abs() > LIMIT
                })
            {
                return None;
            }
            let depth = row[4];
            if !groups.ranges[..groups.len].contains(&depth) {
                *groups.ranges.get_mut(groups.len)? = depth;
                groups.len += 1;
            }
        }
        Some(groups)
    }

    pub(super) fn indexed(mut self, tree: &Node, parameters: &[[Range; 7]]) -> Self {
        self.atlas =
            atlas::Atlas::compile(tree, parameters, &self.ranges[..self.len]).map(Box::new);
        self
    }
}

/// Emit [lo, hi), given the winners at both endpoints. Only a change
/// requires another scalar depth probe; each midpoint is visited once.
pub(super) fn runs(
    lo: usize,
    hi: usize,
    first: usize,
    last: usize,
    probe: &mut impl FnMut(usize) -> usize,
    emit: &mut impl FnMut(usize, usize),
) {
    if first == last || hi - lo == 1 {
        emit(hi - lo, first);
    } else {
        let mid = lo.midpoint(hi);
        let id = probe(mid);
        runs(lo, mid, first, id, probe, emit);
        runs(mid, hi, id, last, probe, emit);
    }
}

#[derive(Clone, Copy)]
struct Winner {
    distance: i64,
    order: usize,
    id: usize,
}

pub(super) struct Projection {
    key: [i64; 5],
    winners: [Winner; GROUPS],
    order: usize,
}

fn penalty(value: i64, [lo, hi]: Range) -> i64 {
    #[cfg(test)]
    atlas_tests::charge(|w| w.penalties += 1);
    let d = (value - hi).max(lo - value).max(0);
    d * d
}

impl Projection {
    pub(super) fn select(
        cache: &mut Option<Self>,
        groups: &DepthGroups,
        tree: &Node,
        target: [i64; 6],
    ) -> Option<usize> {
        if target.iter().any(|v| v.unsigned_abs() > LIMIT) {
            return None;
        }
        let key = AXES.map(|axis| target[axis]);
        let ranges = &groups.ranges[..groups.len];
        if cache.as_ref().is_none_or(|c| c.key != key) {
            let column = cache.insert(Self {
                key,
                winners: [Winner {
                    distance: i64::MAX,
                    order: 0,
                    id: 0,
                }; GROUPS],
                order: 0,
            });
            if let Some(atlas) = &groups.atlas {
                atlas.project(column);
            } else {
                column.visit(tree, ranges);
            }
        }
        // Every compiled group has a leaf and cannot be pruned until its
        // first hit. Exclude unused entries before adding the depth cost.
        ranges
            .iter()
            .zip(&cache.as_ref().unwrap().winners)
            .min_by_key(|&(&range, w)| (w.distance + penalty(target[4], range), w.order))
            .map(|(_, w)| w.id)
    }

    fn visit(&mut self, node: &Node, ranges: &[Range]) {
        #[cfg(test)]
        atlas_tests::charge(|w| w.tree += 1);
        let [lo, hi] = node.bounds[4];
        // Every descendant interval fits in this hull. Including an extra
        // interval only raises the limit, never prunes a possible winner.
        let mut limit = 0;
        for (&[a, b], winner) in ranges.iter().zip(&self.winners) {
            if lo <= a && b <= hi {
                limit = limit.max(winner.distance);
            }
        }
        let mut distance = 0;
        for (value, axis) in self.key.into_iter().zip(AXES) {
            distance += penalty(value, node.bounds[axis]);
            if distance >= limit {
                return;
            }
        }
        if let Some(id) = node.leaf {
            let group = ranges.iter().position(|&range| range == [lo, hi]).unwrap();
            // A nested interval can loosen the limit even at a leaf.
            if distance < self.winners[group].distance {
                // Successful replacements are a subsequence of the scalar DFS.
                // Their relative order resolves cross-group ties, not JSON id.
                self.order += 1;
                self.winners[group] = Winner {
                    distance,
                    order: self.order,
                    id,
                };
            }
        } else {
            for child in &node.children {
                self.visit(child, ranges);
            }
        }
    }
}
