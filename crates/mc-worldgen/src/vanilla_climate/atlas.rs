//! Each dense depth layer must tile the same five-dimensional box. Project
//! onto that box once: every leaf containing the projection is at exactly
//! the box distance and every other leaf is farther. On closed faces, edges
//! or corners take the earliest DFS leaf among all incident cells.
use super::*;

const SCAN: usize = 4;
const MAX_CELLS: usize = 1 << 16; // 256 KiB across all dense layers

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
struct Leaf {
    order: u16,
    id: u16,
}

struct Axis {
    cuts: Box<[i64]>,
    stride: usize,
}

enum Layer {
    Grid(Box<[Leaf]>),
    Sparse(Box<[(Leaf, [Range; 5])]>),
}

pub(super) struct Atlas {
    axes: [Axis; 5],
    layers: Box<[Layer]>,
}

impl Atlas {
    pub(super) fn compile(tree: &Node, rows: &[[Range; 7]], ranges: &[Range]) -> Option<Self> {
        if rows.len() > u16::MAX as usize || rows.len() <= SCAN {
            return None;
        }
        let mut dfs = Vec::with_capacity(rows.len());
        tree.leaves(&mut dfs);
        let mut groups = vec![Vec::new(); ranges.len()];
        for (order, id) in dfs.into_iter().enumerate() {
            let group = ranges.iter().position(|&r| r == rows[id][4]).unwrap();
            groups[group].push(Leaf {
                order: order as u16,
                id: id as u16,
            });
        }
        let dense = groups.iter().filter(|g| g.len() > SCAN);
        let count = dense.clone().count();
        if count == 0 {
            return None;
        }
        let mut axes = AXES.map(|i| {
            let mut cuts: Vec<_> = dense
                .clone()
                .flatten()
                .flat_map(|leaf| rows[leaf.id as usize][i])
                .collect();
            cuts.sort_unstable();
            cuts.dedup();
            Axis {
                cuts: cuts.into_boxed_slice(),
                stride: 0,
            }
        });
        let mut volume = 1usize;
        for axis in axes.iter_mut().rev() {
            let bands = axis.cuts.len() - 1;
            if bands == 0 || bands > MAX_CELLS / count / volume {
                return None;
            }
            axis.stride = volume;
            volume *= bands;
        }
        let mut layers = Vec::with_capacity(groups.len());
        for group in groups {
            let bounds = |leaf: Leaf| AXES.map(|i| rows[leaf.id as usize][i]);
            if group.len() <= SCAN {
                let leaves = group.into_iter().map(|leaf| (leaf, bounds(leaf))).collect();
                layers.push(Layer::Sparse(leaves));
            } else {
                let mut cells = vec![None; volume];
                for leaf in group {
                    cover(&axes, &bounds(leaf), &mut cells, leaf)?;
                }
                // A hole could have its nearest leaf outside the queried cell.
                layers.push(Layer::Grid(cells.into_iter().collect::<Option<_>>()?));
            }
        }
        Some(Self {
            axes,
            layers: layers.into_boxed_slice(),
        })
    }

    pub(super) fn project(&self, column: &mut Projection) {
        let mut distance = 0;
        let mut index = 0;
        let mut offsets = [0; 1 << AXES.len()];
        let mut len = 1;
        for (axis, x) in self.axes.iter().zip(column.key) {
            let cuts = &axis.cuts;
            let last = cuts.len() - 1;
            #[cfg(test)]
            atlas_tests::charge(|w| w.cuts += 2);
            distance += penalty(x, [cuts[0], cuts[last]]);
            let inside = &cuts[1..last];
            let band = inside.partition_point(|&cut| {
                #[cfg(test)]
                atlas_tests::charge(|w| w.cuts += 1);
                cut < x
            });
            index += band * axis.stride;
            if inside.get(band).is_some_and(|&cut| {
                #[cfg(test)]
                atlas_tests::charge(|w| w.cuts += 1);
                cut == x
            }) {
                for i in 0..len {
                    offsets[len + i] = offsets[i] + axis.stride;
                }
                len *= 2;
            }
        }
        for (winner, layer) in column.winners.iter_mut().zip(&self.layers) {
            let (cost, leaf) = match layer {
                Layer::Grid(cells) => {
                    let first = offsets[..len]
                        .iter()
                        .map(|&offset| {
                            #[cfg(test)]
                            atlas_tests::charge(|w| w.grid += 1);
                            cells[index + offset]
                        })
                        .min()
                        .unwrap();
                    (distance, first)
                }
                Layer::Sparse(rows) => rows
                    .iter()
                    .map(|(leaf, bounds)| {
                        #[cfg(test)]
                        atlas_tests::charge(|w| w.sparse += 1);
                        let d = column
                            .key
                            .into_iter()
                            .zip(bounds)
                            .map(|(x, &b)| penalty(x, b));
                        (d.sum(), *leaf)
                    })
                    .min()
                    .unwrap(),
            };
            *winner = Winner {
                distance: cost,
                order: leaf.order as usize,
                id: leaf.id as usize,
            };
        }
    }

    #[cfg(test)]
    pub(super) fn bytes(&self) -> usize {
        size_of::<Self>()
            + size_of_val(&*self.layers)
            + self
                .axes
                .iter()
                .map(|a| size_of_val(&*a.cuts))
                .sum::<usize>()
            + self
                .layers
                .iter()
                .map(|layer| match layer {
                    Layer::Grid(v) => size_of_val(&**v),
                    Layer::Sparse(v) => size_of_val(&**v),
                })
                .sum::<usize>()
    }
}

// Only positive-width boxes may contribute. A zero-width leaf could win a
// boundary without owning any adjacent cell. Overlap also disqualifies the
// atlas and bounds the total number of successful writes by MAX_CELLS.
fn cover(axes: &[Axis], bounds: &[Range], cells: &mut [Option<Leaf>], leaf: Leaf) -> Option<()> {
    let Some((axis, rest)) = axes.split_first() else {
        return cells[0].replace(leaf).is_none().then_some(());
    };
    let [lo, hi] = bounds[0];
    if lo == hi {
        return None;
    }
    let start = axis.cuts.binary_search(&lo).unwrap() * axis.stride;
    let end = axis.cuts.binary_search(&hi).unwrap() * axis.stride;
    for cell in cells[start..end].chunks_exact_mut(axis.stride) {
        cover(rest, &bounds[1..], cell, leaf)?;
    }
    Some(())
}
