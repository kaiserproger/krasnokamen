//! Within one depth interval all leaves pay the same depth penalty. One
//! ordered traversal finds the nearest leaf per interval for the whole column.
use super::Node;

const GROUPS: usize = 4;
const AXES: [usize; 5] = [0, 1, 2, 3, 5];
// Six squared differences of at most 10^9 fit in i64, including the
// scalar search's +1 for a non-retained previous winner.
const LIMIT: u64 = 500_000_000;
type Range = [i64; 2];

#[derive(Default)]
pub(super) struct DepthGroups {
    ranges: [Range; GROUPS],
    len: usize,
}

impl DepthGroups {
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
            column.visit(tree, ranges);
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
