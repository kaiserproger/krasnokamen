//! The site check reserves a 5×5 footprint. Compose the crown in that space
//! before touching the chunk, so overlapping lobes never write a leaf twice.

use super::{
    ColumnPlan, TerrainGenerator, TreeBlocks, TreeKind, TreeLeafOffset, tree_canopy_radius,
};
use mc_world::BlockStateId;

#[derive(Clone, Copy)]
enum Part {
    Empty,
    Leaf,
    Limb,
    Upright,
}

pub(super) struct Crown {
    // Layers relative to the top of the central stem, from -4 to +2.
    layers: [[Part; 25]; 7],
    blocks: TreeBlocks,
    limb: BlockStateId,
}

impl Crown {
    pub(super) fn new(
        generator: &TerrainGenerator,
        plan: &ColumnPlan,
        blocks: TreeBlocks,
        stem_top: i32,
    ) -> Self {
        let mut crown = Self {
            layers: [[Part::Empty; 25]; 7],
            blocks,
            limb: blocks.log,
        };
        // The low bits also admit trees by spacing. Use independent high bits
        // for the form and its compass direction, including in even-spaced packs.
        let (sx, sz) = [(1_i8, 0_i8), (0, 1), (-1, 0), (0, -1)][(plan.hash >> 60 & 3) as usize];
        let mut disk = |side: i8, relative_y: i32, radius: i8| {
            for dz in -radius..=radius {
                for dx in -radius..=radius {
                    let x = dx + side * sx;
                    let z = dz + side * sz;
                    if x == 0 && z == 0 && relative_y <= 0 {
                        continue; // central stem
                    }
                    let offset = TreeLeafOffset {
                        relative_y,
                        dx,
                        dz,
                        radius,
                    };
                    if generator.tree_leaf_is_present(plan, blocks.kind, stem_top, offset) {
                        crown.set(x, relative_y, z, Part::Leaf);
                    }
                }
            }
        };
        // Arms are (side, elbow height, tip height). A horizontal log joins
        // the stem face to the first upright, never just corner to corner.
        let arms: &[(i8, i32, i32)] = match (blocks.kind, plan.hash >> 62) {
            (TreeKind::Oak, 0) => {
                // Two staggered low lobes under a broad high crown.
                disk(1, -2, 1);
                disk(1, -1, 1);
                disk(-1, -1, 1);
                disk(0, 0, 2);
                disk(0, 1, 1);
                &[(1, -3, -2), (-1, -2, -1)]
            }
            (TreeKind::Birch, 0 | 1) => {
                for y in -3..=0 {
                    disk(0, y, 1);
                }
                disk(0, 1, 0);
                &[]
            }
            (TreeKind::Spruce, 0) => {
                // Pine: a short high tuft over exposed bark.
                disk(0, -2, 2);
                disk(0, -1, 1);
                disk(0, 0, 1);
                disk(0, 1, 0);
                &[]
            }
            (TreeKind::Spruce, 1) => {
                // Separate skirts with a narrow waist.
                for y in [-4, -2] {
                    disk(0, y, 2);
                    disk(0, y + 1, 1);
                }
                disk(0, 0, 1);
                disk(0, 1, 0);
                &[]
            }
            (TreeKind::Jungle, 0 | 1) => {
                disk(1, -3, 1);
                disk(1, -2, 1);
                disk(0, -1, 2);
                disk(0, 0, 2);
                disk(0, 1, 1);
                &[(1, -4, -3)]
            }
            (TreeKind::JungleBush, 0 | 1) => {
                disk(0, 0, 1);
                disk(0, 1, 1);
                disk(0, 2, 0);
                &[]
            }
            (TreeKind::Acacia, form) => {
                // A bent leader with a flat parasol, sometimes a second,
                // lower table on the opposite side of the fork.
                disk(0, 1, 2);
                disk(1, 2, 1);
                if form < 2 {
                    disk(-1, 0, 1);
                    &[(1, 0, 1), (-1, -1, 0)]
                } else {
                    // Without a lower fork, the skirt follows the bend of
                    // the leader and wraps its elbow under the parasol.
                    disk(1, 0, 1);
                    &[(1, 0, 1)]
                }
            }
            (TreeKind::Mangrove, 0 | 1) => {
                disk(1, -2, 1);
                disk(1, -1, 1);
                disk(-1, -1, 1);
                disk(-1, 0, 1);
                disk(0, 0, 1);
                disk(0, 1, 0);
                &[(1, -3, -1), (-1, -2, 0)]
            }
            (kind, _) => {
                for y in -4..=2 {
                    if let Some(radius) = tree_canopy_radius(kind, y) {
                        disk(0, y, radius);
                    }
                }
                &[]
            }
        };
        if !arms.is_empty() {
            let axis = if sx == 0 { "z" } else { "x" };
            let registry = &generator.blocks;
            let log = registry.by_id(blocks.log).expect("resolved tree log");
            // Reduced registries can have a single unoriented log state.
            if let Some(state) = log.block.states.iter().copied().find(|&id| {
                registry.by_id(id).is_some_and(|state| {
                    state
                        .properties
                        .iter()
                        .any(|(k, v)| k == "axis" && v == axis)
                })
            }) {
                crown.limb = state;
            }
        }
        for &(side, elbow, tip) in arms {
            crown.set(side * sx, elbow, side * sz, Part::Limb);
            for y in elbow + 1..=tip {
                crown.set(side * sx, y, side * sz, Part::Upright);
            }
        }
        crown
    }

    fn set(&mut self, x: i8, y: i32, z: i8, part: Part) {
        self.layers[(y + 4) as usize][((z + 2) * 5 + x + 2) as usize] = part;
    }

    pub(super) fn prune_blocked_leaves(
        &mut self,
        stem_depth: i32,
        blocked: impl Fn(i8, i32, i8) -> bool,
        may_prune: impl Fn(i8, i32, i8) -> bool,
    ) -> bool {
        for (row, layer) in self.layers.iter_mut().enumerate() {
            let y = row as i32 - 4;
            for (index, part) in layer.iter_mut().enumerate() {
                let x = (index % 5) as i8 - 2;
                let z = (index / 5) as i8 - 2;
                if matches!(part, Part::Empty) || !blocked(x, y, z) {
                    continue;
                }
                if !matches!(part, Part::Leaf) || !may_prune(x, y, z) {
                    return false;
                }
                *part = Part::Empty;
            }
        }
        self.has_supported_crown(stem_depth)
    }

    fn has_supported_crown(&self, stem_depth: i32) -> bool {
        const WEST: u32 = 0b00001_00001_00001_00001_00001;
        const EAST: u32 = WEST << 4;
        const CENTRE: u32 = 1 << 12;
        let mut leaves = [0; 7];
        let mut supported = [0; 7];
        for (row, layer) in self.layers.iter().enumerate() {
            if (-stem_depth..=0).contains(&(row as i32 - 4)) {
                supported[row] = CENTRE;
            }
            for (index, part) in layer.iter().enumerate() {
                match part {
                    Part::Leaf => leaves[row] |= 1 << index,
                    Part::Upright | Part::Limb => supported[row] |= 1 << index,
                    Part::Empty => {}
                }
            }
        }
        if leaves[5..].iter().all(|&row| row == 0) {
            return false;
        }
        // Flood six faces from this tree's wood, with the same six-block
        // limit as leaf decay. The edge masks prevent wrapping across rows.
        for _ in 0..6 {
            let previous = supported;
            for (row, bits) in supported.iter_mut().enumerate() {
                let here = previous[row];
                let neighbours = ((here & !EAST) << 1)
                    | ((here & !WEST) >> 1)
                    | (here << 5)
                    | (here >> 5)
                    | previous.get(row.wrapping_sub(1)).copied().unwrap_or(0)
                    | previous.get(row + 1).copied().unwrap_or(0);
                *bits |= neighbours & leaves[row];
            }
            if (0..leaves.len()).all(|row| leaves[row] & !supported[row] == 0) {
                return true;
            }
        }
        false
    }

    pub(super) fn sites(&self) -> impl Iterator<Item = (i8, i32, i8, BlockStateId)> + '_ {
        self.layers
            .iter()
            .enumerate()
            .flat_map(move |(row, layer)| {
                layer.iter().enumerate().filter_map(move |(index, part)| {
                    let state = match part {
                        Part::Empty => return None,
                        Part::Leaf => self.blocks.leaves,
                        Part::Limb => self.limb,
                        Part::Upright => self.blocks.log,
                    };
                    Some((
                        (index % 5) as i8 - 2,
                        row as i32 - 4,
                        (index / 5) as i8 - 2,
                        state,
                    ))
                })
            })
    }
}

#[cfg(test)]
#[test]
fn entrance_pruning_rejects_wood_conflicts_and_leaf_islands() {
    let crown = || {
        let blocks = TreeBlocks {
            kind: TreeKind::Oak,
            log: BlockStateId(1),
            leaves: BlockStateId(2),
        };
        let mut crown = Crown {
            layers: [[Part::Empty; 25]; 7],
            blocks,
            limb: blocks.log,
        };
        crown.set(0, 1, 0, Part::Leaf);
        crown.set(1, 0, 0, Part::Leaf);
        crown.set(2, 0, 0, Part::Leaf);
        crown.set(0, 0, 1, Part::Limb);
        crown
    };
    let clip = |at| move |x, y, z| (x, y, z) == at;
    let may_prune = |_, _, _| true;
    assert!(crown().prune_blocked_leaves(3, clip((2, 0, 0)), may_prune));
    assert!(!crown().prune_blocked_leaves(3, clip((1, 0, 0)), may_prune));
    assert!(!crown().prune_blocked_leaves(3, clip((0, 0, 1)), may_prune));
    assert!(!crown().prune_blocked_leaves(3, clip((0, 1, 0)), may_prune));
}
