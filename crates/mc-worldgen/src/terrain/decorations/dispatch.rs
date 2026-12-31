//! Chunk-local dispatch for independent vegetation rules.

use mc_data::Identifier;

use super::super::{BlockStateId, DecorationBlocks, TerrainGenerator, TreeBlocks, TreeRule};

pub(super) struct DecorationDispatch {
    pub(super) grove: Option<TreeRule>,
    pub(super) base_tree_spacing: Option<u64>,
    pub(super) tree_blocks: Option<TreeBlocks>,
    pub(super) bamboo_spacing: Option<u64>,
    pub(super) hot_dry: bool,
    pub(super) sugar_cane_group: bool,
    savanna: bool,
    swamp: bool,
    pub(super) melon_spacing: Option<u64>,
    plant_spacings: Option<(u64, u64, u64)>,
    pub(super) ocean: bool,
}

impl DecorationDispatch {
    pub(super) fn plant(&self, blocks: &DecorationBlocks, h: u64) -> Option<BlockStateId> {
        let (grass, flower, poppy) = self.plant_spacings?;
        if self.savanna {
            return blocks.short_grass.filter(|_| h.is_multiple_of(grass));
        }
        if h.is_multiple_of(1021) {
            return blocks.pumpkin;
        }
        if h.is_multiple_of(flower) {
            return if self.swamp {
                blocks.blue_orchid
            } else {
                blocks.dandelion
            };
        }
        if !self.swamp && h.is_multiple_of(poppy) {
            return blocks.poppy;
        }
        blocks.short_grass.filter(|_| h.is_multiple_of(grass))
    }
}

// Key by the full identifier, not a biome tag: custom groups may overlap.
// Keep the small local palette on the stack. On high-diversity input a miss
// only recomputes a pure rule set; it never changes column or effect order.
#[derive(Default)]
pub(super) struct BiomeDispatches<'a> {
    slots: [Option<(&'a str, DecorationDispatch)>; 4],
    next: usize,
}

impl<'a> BiomeDispatches<'a> {
    pub(super) fn get(
        &mut self,
        generator: &TerrainGenerator,
        biome: &'a Identifier,
    ) -> &DecorationDispatch {
        let key = biome.as_str();
        if let Some(index) = self
            .slots
            .iter()
            .position(|slot| slot.as_ref().is_some_and(|(seen, _)| *seen == key))
        {
            return &self.slots[index].as_ref().expect("matched biome").1;
        }
        let index = self.next;
        self.next = (index + 1) % self.slots.len();
        &self.slots[index]
            .insert((key, generator.decoration_dispatch(biome)))
            .1
    }
}

impl TerrainGenerator {
    fn decoration_dispatch(&self, biome: &Identifier) -> DecorationDispatch {
        #[cfg(test)]
        super::diagnostics::count_biome_dispatch();

        let savanna = Self::is_savanna(biome);
        let swamp = self.biomes.swamp.contains(biome);
        let plant_group = self.biomes.grassland.contains(biome)
            || self.biomes.temperate_forest.contains(biome)
            || self.biomes.jungle.contains(biome)
            || swamp
            || savanna;
        let tree_spacing = self.tree_spacing_for_biome(biome);
        let base_tree_spacing = self.base_tree_spacing(biome, tree_spacing);
        // Where both rolls use the same spacing the base always wins;
        // neither a density threshold nor a second modulo can affect the tree.
        let grove = tree_spacing
            .filter(|&step| Some(step) != base_tree_spacing)
            .and_then(|spacing| {
                self.tree_density_threshold(biome)
                    .map(|density_threshold| TreeRule {
                        spacing,
                        density_threshold,
                    })
            });
        DecorationDispatch {
            grove,
            base_tree_spacing,
            tree_blocks: self.tree_blocks_for_biome(biome),
            bamboo_spacing: self.bamboo_spacing_for_biome(biome),
            hot_dry: self.biomes.hot_dry.contains(biome),
            sugar_cane_group: self.biomes.beach.contains(biome)
                || self.biomes.river.contains(biome)
                || swamp,
            savanna,
            swamp,
            melon_spacing: self.melon_patch_spacing(biome),
            plant_spacings: plant_group.then(|| self.plant_spacing_for_biome(biome)),
            ocean: self.biomes.is_ocean(biome),
        }
    }
}
