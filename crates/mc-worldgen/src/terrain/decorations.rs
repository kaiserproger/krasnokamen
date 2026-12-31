//! Tree, plant, cactus, sugar-cane, bamboo, melon-patch, bee-nest and kelp
//! placement.

use mc_nbt::{ListTag, Tag};
use mc_world::BlockPos;

use super::height::HeightContext;

use super::*;

#[cfg(test)]
pub(crate) mod diagnostics;
mod dispatch;

/// Columns per plains tree outside groves: vanilla `trees_plains` places one
/// tree with 5% chance per chunk (256 columns / 0.05).
const GRASSLAND_SPARSE_TREE_SPACING: u64 = 5120;

/// Melon patch centres (vanilla `patch_melon` rarity 6 / `patch_melon_sparse`
/// rarity 64 per chunk, jungle biomes only): one centre per this many
/// eligible columns in jungle/bamboo_jungle, and per a ~8x rarer spacing in
/// sparse_jungle. A patch fills a deterministic subset of the 5x5 around its
/// centre, mirroring the vanilla ±7 scatter with 64 tries.
const MELON_PATCH_SPACING: u64 = 2047;
const MELON_PATCH_SPARSE_SPACING: u64 = 16381;

/// Eligible oak/birch trees carrying a natural bee nest: one in this many
/// (rolled on hash bits the tree spacing does not use).
const BEE_NEST_SPACING: u64 = 29;

impl TerrainGenerator {
    pub(super) fn apply_decorations(
        &self,
        chunk: &mut Chunk,
        columns: &[ColumnPlan; 256],
        heights: &mut HeightContext<'_>,
        village: Option<&VillagePlanSet>,
    ) {
        let mut touched = [None; 256];
        let mut leaves = Vec::new();
        let mut has_fields = false;
        let mut dispatches = dispatch::BiomeDispatches::default();
        for lz in 0..16u8 {
            for lx in 0..16u8 {
                let idx = lz as usize * 16 + lx as usize;
                let plan = &columns[idx];
                if plan.biome.as_str() == mushrooms::FIELDS {
                    has_fields = true;
                    continue;
                }
                let height = plan.height;
                let Some(decoration_limit) = checked_y_offset(height, 8) else {
                    continue;
                };
                let Some(base_y) = checked_y_offset(height, 1) else {
                    continue;
                };
                if height <= self.geometry.min_y() || decoration_limit >= self.geometry.max_y() {
                    continue;
                }
                let dispatch = dispatches.get(self, &plan.biome);
                let surface = plan.surface;
                let h = plan.hash;

                let base_tree = dispatch
                    .base_tree_spacing
                    .is_some_and(|spacing| h.is_multiple_of(spacing));
                let tree_candidate = base_tree
                    || dispatch.grove.is_some_and(|rule| {
                        h.is_multiple_of(rule.spacing)
                            && plan.vegetation_density >= rule.density_threshold
                    });
                let grass_or_podzol = surface == self.grass_block || surface == self.podzol;
                let bamboo_candidate = self.decorations.bamboo.is_some()
                    && dispatch
                        .bamboo_spacing
                        .is_some_and(|spacing| h.is_multiple_of(spacing))
                    && grass_or_podzol;
                let cactus_candidate = self.decorations.cactus.is_some()
                    && dispatch.hot_dry
                    && surface == self.sand
                    && h.is_multiple_of(47);
                let sugar_cane_candidate = self.decorations.sugar_cane.is_some()
                    && dispatch.sugar_cane_group
                    && h.is_multiple_of(29);
                let melon_candidate = grass_or_podzol
                    && self.decorations.melon.is_some()
                    && dispatch
                        .melon_spacing
                        .is_some_and(|spacing| h.is_multiple_of(spacing));
                let plant = if grass_or_podzol {
                    dispatch.plant(&self.decorations, h)
                } else {
                    None
                };
                let ocean_top = dispatch.ocean
                    && checked_y_offset(height, 2)
                        .is_some_and(|minimum_top| plan.top_non_air > minimum_top);
                let ocean_kelp =
                    ocean_top && h.is_multiple_of(31) && self.decorations.kelp.is_some();
                let seagrass = self
                    .decorations
                    .seagrass
                    .filter(|_| ocean_top && h.is_multiple_of(17));
                let any_candidate = tree_candidate
                    || bamboo_candidate
                    || cactus_candidate
                    || sugar_cane_candidate
                    || plant.is_some()
                    || melon_candidate
                    || ocean_kelp
                    || seagrass.is_some();
                if !any_candidate {
                    continue;
                }

                #[cfg(test)]
                diagnostics::count_column_surface_read();
                if chunk.get_block(lx, height, lz) != Some(surface) {
                    continue;
                }

                if tree_candidate
                    && self.tree_site_is_stable(plan, heights)
                    && self.place_tree(
                        chunk,
                        plan,
                        dispatch.tree_blocks,
                        &mut touched,
                        &mut leaves,
                        village,
                    )
                {
                    self.maybe_place_bee_nest(
                        chunk,
                        plan,
                        dispatch.tree_blocks,
                        &mut touched,
                        village,
                    );
                    continue;
                }
                if bamboo_candidate && self.place_bamboo(chunk, plan, h, base_y, &mut touched) {
                    continue;
                }
                if cactus_candidate && self.place_cactus(chunk, lx, base_y, lz, &mut touched) {
                    continue;
                }
                if sugar_cane_candidate
                    && self.place_sugar_cane(chunk, lx, base_y, lz, &mut touched)
                {
                    continue;
                }
                if melon_candidate {
                    self.place_melon_patch(chunk, columns, plan, &mut touched, &mut dispatches);
                }
                if let Some(plant) = plant
                    && chunk.get_block(lx, base_y, lz) == Some(self.air)
                {
                    self.place_single(chunk, lx, base_y, lz, plant, &mut touched);
                }
                if ocean_kelp && self.place_kelp_column(chunk, plan, h, &mut touched) {
                    continue;
                }
                if let Some(seagrass) = seagrass
                    && chunk.get_block(lx, base_y, lz) == Some(self.water)
                {
                    self.place_single(chunk, lx, base_y, lz, seagrass, &mut touched);
                }
            }
        }
        if has_fields {
            self.place_mushrooms(chunk, columns, heights, &mut touched, village);
        }
        self.initialize_leaf_distances(chunk, &mut leaves);
        self.apply_sediments(chunk, columns);
        for lz in 0..16u8 {
            for lx in 0..16u8 {
                if let Some(top) = touched[lz as usize * 16 + lx as usize] {
                    self.refresh_known_top_column(chunk, lx, lz, top);
                }
            }
        }
    }

    pub(super) fn initialize_leaf_distances(
        &self,
        chunk: &mut Chunk,
        leaves: &mut Vec<(u8, i32, u8)>,
    ) {
        let palettes = &self.decorations.leaf_distances;
        let neighbours = |(x, y, z): (u8, i32, u8)| {
            [
                (-1, 0, 0),
                (1, 0, 0),
                (0, -1, 0),
                (0, 1, 0),
                (0, 0, -1),
                (0, 0, 1),
            ]
            .into_iter()
            .filter_map(move |(dx, dy, dz)| {
                let x = x.checked_add_signed(dx)?;
                let y = y.checked_add(dy)?;
                let z = z.checked_add_signed(dz)?;
                (x < 16 && z < 16).then_some((x, y, z))
            })
        };
        // Resolve the complete generated leaf graph before publishing the chunk.
        // Persistent remains false; later log removal uses ordinary scheduled decay.
        leaves.retain(|&(x, y, z)| {
            let state = chunk
                .get_block(x, y, z)
                .expect("generated leaf is in the chunk");
            let Some(palette) = palettes
                .iter()
                .flatten()
                .find(|palette| palette[6] == state)
            else {
                return false;
            };
            let supported = neighbours((x, y, z)).any(|(nx, ny, nz)| {
                chunk.get_block(nx, ny, nz).is_some_and(|state| {
                    self.decorations
                        .leaf_supports
                        .get(state.0 as usize)
                        .copied()
                        .unwrap_or(false)
                })
            });
            if supported {
                chunk.set_block(x, y, z, palette[0]);
            }
            supported
        });
        let mut start = 0;
        for distance in 2..=6 {
            let end = leaves.len();
            for index in start..end {
                for (x, y, z) in neighbours(leaves[index]) {
                    let Some(state) = chunk.get_block(x, y, z) else {
                        continue;
                    };
                    if let Some(palette) = palettes
                        .iter()
                        .flatten()
                        .find(|palette| palette[6] == state)
                    {
                        chunk.set_block(x, y, z, palette[distance - 1]);
                        leaves.push((x, y, z));
                    }
                }
            }
            start = end;
        }
    }

    pub(super) fn tree_site_is_stable(
        &self,
        plan: &ColumnPlan,
        heights: &mut HeightContext<'_>,
    ) -> bool {
        #[cfg(test)]
        diagnostics::count_tree_site_check();
        // Keep the trunk and nearby canopy footprint off sharp terrain ledges.
        // Neighbour heights come from the generation-local context — one shared
        // sampler + one plan memo — instead of 25 independent `surface_height`
        // queries that each re-run the density query and the village lookup.
        for dz in -2..=2 {
            for dx in -2..=2 {
                let Some(wx) = plan.wx.checked_add(dx) else {
                    return false;
                };
                let Some(wz) = plan.wz.checked_add(dz) else {
                    return false;
                };
                #[cfg(test)]
                diagnostics::count_tree_height_call();
                let neighbour = heights.adjusted_height(wx, wz);
                if (neighbour - plan.height).abs() > 1 {
                    return false;
                }
            }
        }
        true
    }

    pub(super) fn is_savanna(biome: &Identifier) -> bool {
        biome.path().contains("savanna")
    }

    pub(super) fn is_cold_forest(biome: &Identifier) -> bool {
        biome.path().contains("taiga") || biome.path() == "grove"
    }

    fn tree_density_threshold(&self, biome: &Identifier) -> Option<f64> {
        if let Some(rule) = self.tree_rules.get(biome) {
            return Some(rule.density_threshold);
        }
        if self.biomes.jungle.contains(biome) {
            Some(-0.55)
        } else if self.biomes.temperate_forest.contains(biome) {
            Some(-0.25)
        } else if self.biomes.swamp.contains(biome) {
            // Swamp trees root in wet soil wherever the tightened swamp band
            // applies; previously swamp had no branch here at all, which made
            // every swamp column barren by construction.
            Some(-0.45)
        } else if Self::is_cold_forest(biome) || Self::is_savanna(biome) {
            Some(-0.05)
        } else if self.biomes.grassland.contains(biome) {
            Some(0.0)
        } else {
            None
        }
    }

    #[cfg(test)]
    pub(super) fn tree_density_allows(&self, plan: &ColumnPlan) -> bool {
        self.tree_density_threshold(&plan.biome)
            .is_some_and(|threshold| plan.vegetation_density >= threshold)
    }

    /// Columns per tree a biome carries everywhere, before the vegetation
    /// field's denser groves (vanilla vegetation is per biome, never barren
    /// regions): plains `trees_plains` one tree in ~20 chunks, savanna
    /// `trees_savanna` ~1.1 per chunk, swamp 2 per chunk; forests, taiga and
    /// jungle keep their full spacing everywhere.
    fn base_tree_spacing(&self, biome: &Identifier, spacing: Option<u64>) -> Option<u64> {
        if self.biomes.grassland.contains(biome) {
            Some(GRASSLAND_SPARSE_TREE_SPACING)
        } else if Self::is_savanna(biome) {
            Some(233)
        } else if self.biomes.swamp.contains(biome) {
            Some(127)
        } else if self.biomes.jungle.contains(biome)
            || self.biomes.temperate_forest.contains(biome)
            || Self::is_cold_forest(biome)
        {
            spacing
        } else {
            None
        }
    }

    pub(super) fn tree_spacing_for_biome(&self, biome: &Identifier) -> Option<u64> {
        if let Some(rule) = self.tree_rules.get(biome) {
            return Some(rule.spacing);
        }
        if self.biomes.jungle.contains(biome) {
            // Vanilla jungle vegetation makes about 50 attempts per chunk,
            // mixing trees with a low bush layer rather than sparse trunks.
            Some(5)
        } else if self.biomes.temperate_forest.contains(biome) {
            Some(37)
        } else if self.biomes.swamp.contains(biome) {
            Some(31)
        } else if Self::is_cold_forest(biome) {
            Some(47)
        } else if Self::is_savanna(biome) {
            Some(113)
        } else if self.biomes.grassland.contains(biome) {
            Some(173)
        } else {
            None
        }
    }

    fn plant_spacing_for_biome(&self, biome: &Identifier) -> (u64, u64, u64) {
        if Self::is_savanna(biome) {
            (31, 127, 137)
        } else if self.biomes.jungle.contains(biome) {
            (13, 89, 97)
        } else if self.biomes.swamp.contains(biome) {
            (15, 71, 79)
        } else if self.biomes.temperate_forest.contains(biome) {
            (29, 127, 137)
        } else {
            // Common lowlands at 1/19 grass read as featureless lawns from
            // any distance; 1/15 keeps the existing moderate-cover test cap.
            (15, 61, 67)
        }
    }

    fn bamboo_spacing_for_biome(&self, biome: &Identifier) -> Option<u64> {
        // Vanilla placement: dense `bamboo`/`bamboo_vegetation` only in
        // bamboo_jungle, light `bamboo_light` (rarity 4 per chunk) only in
        // jungle proper, and no bamboo at all in sparse_jungle.
        if self.biomes.is_bamboo_jungle(biome) {
            Some(7)
        } else if biome.path() == "jungle" {
            Some(64)
        } else {
            None
        }
    }

    fn place_bamboo(
        &self,
        chunk: &mut Chunk,
        plan: &ColumnPlan,
        hash: u64,
        base_y: i32,
        touched: &mut [Option<i32>; 256],
    ) -> bool {
        let Some(bottom) = self.decorations.bamboo else {
            return false;
        };
        let mid = self.decorations.bamboo_mid.unwrap_or(bottom);
        let top = self.decorations.bamboo_top.unwrap_or(bottom);
        let stalk_height = 6 + ((hash >> 8) % 10) as i32;
        let Some(top_y) = checked_y_offset(base_y, stalk_height - 1) else {
            return false;
        };
        if top_y >= self.geometry.max_y() {
            return false;
        }
        // A stalk is one column: either the whole run is air and lands, or
        // nothing is placed (never a truncated stalk against a canopy).
        for y in base_y..=top_y {
            if chunk.get_block(plan.lx, y, plan.lz) != Some(self.air) {
                return false;
            }
        }
        self.place_single(chunk, plan.lx, base_y, plan.lz, bottom, touched);
        for y in base_y + 1..top_y {
            self.place_single(chunk, plan.lx, y, plan.lz, mid, touched);
        }
        self.place_single(chunk, plan.lx, top_y, plan.lz, top, touched);
        true
    }

    fn melon_patch_eligible(&self, biome: &Identifier) -> bool {
        // Vanilla `patch_melon`/`patch_melon_sparse` grow only in the three
        // jungle biomes (the widespread patch is the pumpkin, not the melon).
        self.biomes.jungle.contains(biome)
    }

    fn melon_patch_spacing(&self, biome: &Identifier) -> Option<u64> {
        if !self.melon_patch_eligible(biome) {
            return None;
        }
        if biome.path() == "sparse_jungle" {
            Some(MELON_PATCH_SPARSE_SPACING)
        } else {
            Some(MELON_PATCH_SPACING)
        }
    }

    fn place_melon_patch<'a>(
        &self,
        chunk: &mut Chunk,
        columns: &'a [ColumnPlan; 256],
        center: &ColumnPlan,
        touched: &mut [Option<i32>; 256],
        dispatches: &mut dispatch::BiomeDispatches<'a>,
    ) -> bool {
        let Some(melon) = self.decorations.melon else {
            return false;
        };
        // Keep the whole 5x5 patch inside the chunk that owns it: the same
        // 2..=13 margin trees use, so no patch is ever cut at a seam.
        if !(2..=13).contains(&center.lx) || !(2..=13).contains(&center.lz) {
            return false;
        }
        let mut placed = false;
        for dz in -2_i32..=2 {
            for dx in -2_i32..=2 {
                let is_center = dx == 0 && dz == 0;
                let patch_hash = feature_hash(
                    self.seed,
                    center.wx + dx,
                    center.height,
                    center.wz + dz,
                    0x4E45_4C4F,
                );
                if !is_center && patch_hash.is_multiple_of(3) {
                    continue;
                }
                let nx = (i32::from(center.lx) + dx) as u8;
                let nz = (i32::from(center.lz) + dz) as u8;
                let neighbour = &columns[nz as usize * 16 + nx as usize];
                // Vanilla predicate: replaceable cell directly above a
                // grass_block (podzol does not carry melon patches).
                if neighbour.surface != self.grass_block
                    || dispatches
                        .get(self, &neighbour.biome)
                        .melon_spacing
                        .is_none()
                {
                    continue;
                }
                let Some(base_y) = checked_y_offset(neighbour.height, 1) else {
                    continue;
                };
                if chunk.get_block(nx, neighbour.height, nz) != Some(neighbour.surface)
                    || chunk.get_block(nx, base_y, nz) != Some(self.air)
                {
                    continue;
                }
                self.place_single(chunk, nx, base_y, nz, melon, touched);
                placed = true;
            }
        }
        placed
    }

    /// Hang a natural bee nest on the side of a just-placed oak/birch tree,
    /// like vanilla's beehive decorator: the nest occupies the air cell
    /// beside a trunk log (the trunk itself stays whole and the canopy
    /// reachable), facing outward through a second clear-air cell where
    /// bees exit. Trunk and clearance are read back from the chunk, so
    /// canopy shape stays the tree module's business.
    fn maybe_place_bee_nest(
        &self,
        chunk: &mut Chunk,
        plan: &ColumnPlan,
        tree_blocks: Option<TreeBlocks>,
        touched: &mut [Option<i32>; 256],
        village: Option<&VillagePlanSet>,
    ) {
        let Some(blocks) = tree_blocks else {
            return;
        };
        if !matches!(blocks.kind, TreeKind::Oak | TreeKind::Birch) {
            return;
        }
        if !(plan.hash >> 24).is_multiple_of(BEE_NEST_SPACING) {
            return;
        }
        let Some(base_y) = checked_y_offset(plan.height, 1) else {
            return;
        };
        let mut trunk_len = 0_i32;
        let mut y = base_y;
        while trunk_len < 32 && chunk.get_block(plan.lx, y, plan.lz) == Some(blocks.log) {
            trunk_len += 1;
            let Some(next) = checked_y_offset(y, 1) else {
                return;
            };
            y = next;
        }
        if trunk_len < 4 {
            return;
        }
        // Low on the trunk, below where oak/birch canopies start (relative
        // -2 from the trunk top), so neither nest nor entrance is buried in
        // leaves. Heights are tried in this fixed order.
        const DIRECTIONS: [(i8, i8); 4] = [(0, -1), (0, 1), (-1, 0), (1, 0)];
        for nest_offset in [2_i32, 1, 0] {
            if nest_offset >= trunk_len {
                continue;
            }
            let nest_y = base_y + nest_offset;
            // Index order matches DecorationBlocks::bee_nest: north, south,
            // west, east. Rotation is rolled per (tree, height), then each
            // direction is tried until nest cell and entrance beyond it are
            // both clear air. Tree columns sit in the 2..=13 margin, so the
            // entrance cell is always inside this chunk.
            let rotation =
                (feature_hash(self.seed, plan.wx, nest_y, plan.wz, 0xBE35_5E57) % 4) as usize;
            for step in 0..4 {
                let direction = (rotation + step) % 4;
                let (dx, dz) = DIRECTIONS[direction];
                let (Some(nx), Some(nz)) = (
                    plan.lx.checked_add_signed(dx),
                    plan.lz.checked_add_signed(dz),
                ) else {
                    continue;
                };
                let (Some(ex), Some(ez)) = (nx.checked_add_signed(dx), nz.checked_add_signed(dz))
                else {
                    continue;
                };
                if chunk.get_block(nx, nest_y, nz) != Some(self.air)
                    || chunk.get_block(ex, nest_y, ez) != Some(self.air)
                {
                    continue;
                }
                let Some(nest) = self.decorations.bee_nest[direction] else {
                    continue;
                };
                let pos = BlockPos {
                    x: plan.wx + i32::from(dx),
                    y: nest_y,
                    z: plan.wz + i32::from(dz),
                };
                if village.is_some_and(|plans| plans.entrance_headroom(pos)) {
                    continue;
                }
                self.place_single(chunk, nx, nest_y, nz, nest, touched);
                chunk
                    .block_entities
                    .insert(pos, bee_nest_block_entity(pos.x, pos.y, pos.z, plan.hash));
                return;
            }
        }
    }

    fn place_cactus(
        &self,
        chunk: &mut Chunk,
        lx: u8,
        base_y: i32,
        lz: u8,
        touched: &mut [Option<i32>; 256],
    ) -> bool {
        let Some(cactus) = self.decorations.cactus else {
            return false;
        };
        let height =
            1 + (feature_hash(self.seed, lx as i32, base_y, lz as i32, 0xCA_C7) % 3) as i32;
        let Some(top_exclusive) = checked_y_offset(base_y, height) else {
            return false;
        };
        for y in base_y..top_exclusive {
            if chunk.get_block(lx, y, lz) != Some(self.air) {
                return false;
            }
        }
        for y in base_y..top_exclusive {
            self.place_single(chunk, lx, y, lz, cactus, touched);
        }
        true
    }

    fn place_sugar_cane(
        &self,
        chunk: &mut Chunk,
        lx: u8,
        base_y: i32,
        lz: u8,
        touched: &mut [Option<i32>; 256],
    ) -> bool {
        let Some(sugar_cane) = self.decorations.sugar_cane else {
            return false;
        };
        let Some(below_y) = checked_y_offset(base_y, -1) else {
            return false;
        };
        if chunk.get_block(lx, base_y, lz) != Some(self.air)
            || !self.has_adjacent_water(chunk, lx, below_y, lz)
        {
            return false;
        }
        self.place_single(chunk, lx, base_y, lz, sugar_cane, touched);
        if let Some(above_y) = checked_y_offset(base_y, 1)
            && chunk.get_block(lx, above_y, lz) == Some(self.air)
        {
            self.place_single(chunk, lx, above_y, lz, sugar_cane, touched);
        }
        true
    }

    fn has_adjacent_water(&self, chunk: &Chunk, lx: u8, y: i32, lz: u8) -> bool {
        [(1i8, 0i8), (-1, 0), (0, 1), (0, -1)]
            .into_iter()
            .any(|(dx, dz)| {
                let x = lx as i8 + dx;
                let z = lz as i8 + dz;
                if !(0..16).contains(&x) || !(0..16).contains(&z) {
                    return false;
                }
                let x = x as u8;
                let z = z as u8;
                chunk.get_block(x, y, z) == Some(self.water)
                    || checked_y_offset(y, 1).and_then(|above_y| chunk.get_block(x, above_y, z))
                        == Some(self.water)
            })
    }

    fn place_kelp_column(
        &self,
        chunk: &mut Chunk,
        plan: &ColumnPlan,
        hash: u64,
        touched: &mut [Option<i32>; 256],
    ) -> bool {
        let lx = plan.lx;
        let lz = plan.lz;
        let Some(base_y) = checked_y_offset(plan.height, 1) else {
            return false;
        };
        let water_top = plan.top_non_air;
        let Some(kelp) = self.decorations.kelp else {
            return false;
        };
        let stem = self.decorations.kelp_plant.unwrap_or(kelp);
        let available = i64::from(water_top) - i64::from(base_y) + 1;
        if available < 2 {
            return false;
        }
        let height = i64::from(2 + (hash % 5) as i32).min(available);
        let Ok(top_y) = i32::try_from(i64::from(base_y) + height - 1) else {
            return false;
        };
        for y in base_y..=top_y {
            if chunk.get_block(lx, y, lz) != Some(self.water) {
                return false;
            }
        }
        for y in base_y..top_y {
            self.place_single(chunk, lx, y, lz, stem, touched);
        }
        self.place_single(chunk, lx, top_y, lz, kelp, touched);
        true
    }

    pub(super) fn place_single(
        &self,
        chunk: &mut Chunk,
        lx: u8,
        y: i32,
        lz: u8,
        state: BlockStateId,
        touched: &mut [Option<i32>; 256],
    ) {
        if chunk.set_block(lx, y, lz, state).is_some() {
            let touched = &mut touched[lz as usize * 16 + lx as usize];
            *touched = Some(touched.map_or(y, |top| top.max(y)));
        }
    }
}

/// Block-entity bytes for a natural bee nest, in the exact shape the core
/// hive decoder (`Hive::decode`) reads: a `minecraft:beehive` compound with
/// 2-3 bee occupants (default bee fields, natural health 10 — the core
/// release path spawns exiters at 10.0 — not yet due to exit). mc-core's
/// Hive codec is pub(crate) and mc-core depends on mc-worldgen, so no
/// shared codec is reachable from here; this mirrors its wire shape.
fn bee_nest_block_entity(x: i32, y: i32, z: i32, hash: u64) -> Vec<u8> {
    let occupant_count = 2 + (hash >> 40) % 2;
    let occupants = (0..occupant_count)
        .map(|index| {
            let ticks_in_hive = ((hash >> (8 + index * 8)) % 599) as i32;
            Tag::Compound(vec![
                (
                    "entity_data".into(),
                    Tag::Compound(vec![
                        ("HasNectar".into(), Tag::Byte(0)),
                        ("HasStung".into(), Tag::Byte(0)),
                        ("TicksSincePollination".into(), Tag::Int(0)),
                        ("CannotEnterHiveTicks".into(), Tag::Int(0)),
                        ("CropsGrownSincePollination".into(), Tag::Int(0)),
                        ("anger_end_time".into(), Tag::Long(-1)),
                        ("krasnokamen:BeeStingTicks".into(), Tag::Int(0)),
                        ("krasnokamen:BeePollinationTicks".into(), Tag::Int(0)),
                        ("id".into(), Tag::String("minecraft:bee".into())),
                        ("Health".into(), Tag::Float(10.0)),
                    ]),
                ),
                ("ticks_in_hive".into(), Tag::Int(ticks_in_hive)),
                ("min_ticks_in_hive".into(), Tag::Int(600)),
            ])
        })
        .collect();
    let mut bytes = Vec::new();
    mc_nbt::write_network(
        &mut bytes,
        &Tag::Compound(vec![
            ("id".into(), Tag::String("minecraft:beehive".into())),
            ("x".into(), Tag::Int(x)),
            ("y".into(), Tag::Int(y)),
            ("z".into(), Tag::Int(z)),
            (
                "bees".into(),
                Tag::List(ListTag {
                    element_type: 10,
                    elements: occupants,
                }),
            ),
        ]),
    )
    .expect("generated bee nest block entity NBT is valid");
    bytes
}
