//! Native plant plans record all tracked block reads as merge preimages.

use std::cell::RefCell;

use mc_data::block_light::BlockLightTable;
use mc_physics::BlockMaterialIds;
use mc_world::plant_rules_26_1_2::{self as rules, PlantBlockEdit, PlantBlockRead};
use mc_world::{BlockPos, BlockRegistry, BlockStateId};
use rustc_hash::FxHashMap;

use crate::chorus;
use crate::neighbors::horizontal;
use crate::properties::{prop, with_prop};

#[path = "plants_growth.rs"]
mod growth;

/// Block changes and the preimages required to merge them atomically.
pub struct Plan {
    pub writes: Vec<(BlockPos, u32)>,
    pub expects: Vec<(BlockPos, u32)>,
    /// The host must pay this donor on the serial image before applying a drip.
    pub drip: Option<(BlockPos, mc_data::block_facts::FluidKind)>,
}

/// Immutable block facts required by plant rules.
pub struct PlantRules<'a> {
    blocks: &'a BlockRegistry,
    materials: &'a BlockMaterialIds,
    light: &'a BlockLightTable,
    air: u32,
}

/// One hatched egg birth: species plus spawn position.
pub type HatchBirth = (&'static str, [f64; 3]);

struct Read<'a, W> {
    world: &'a W,
    rules: &'a PlantRules<'a>,
    reads: RefCell<FxHashMap<BlockPos, u32>>,
}

impl<W: PlantBlockRead> PlantBlockRead for Read<'_, W> {
    fn get_cached_block(&self, pos: BlockPos) -> Option<BlockStateId> {
        let id = self.world.get_cached_block(pos)?;
        self.reads.borrow_mut().entry(pos).or_insert(id.0);
        Some(id)
    }

    fn combined_light_at(&self, pos: BlockPos) -> Option<u8> {
        self.world.combined_light_at(pos)
    }
}

impl<'a> PlantRules<'a> {
    #[inline]
    pub fn new(
        blocks: &'a BlockRegistry,
        materials: &'a BlockMaterialIds,
        light: &'a BlockLightTable,
        air: u32,
    ) -> Self {
        Self {
            blocks,
            materials,
            light,
            air,
        }
    }

    fn plan<W: PlantBlockRead>(
        &self,
        world: &W,
        at: BlockPos,
        f: impl FnOnce(&Read<'_, W>) -> Option<Vec<PlantBlockEdit>>,
    ) -> Option<Plan> {
        let read = Read {
            world,
            rules: self,
            reads: RefCell::new(FxHashMap::default()),
        };
        let id = read.get_cached_block(at)?.0;
        read.get_cached_block(BlockPos { y: at.y - 1, ..at })?;
        if self
            .blocks
            .by_id(BlockStateId(id))
            .is_some_and(|block| matches!(block.block.id.path(), "cocoa" | "cactus"))
        {
            for side in horizontal(at) {
                read.get_cached_block(side)?;
            }
        }
        let edits = f(&read)?;
        // Every output must be resident, even when the shared rule did not read it.
        for edit in &edits {
            read.get_cached_block(edit.pos)?;
        }
        Some(Plan {
            writes: edits
                .into_iter()
                .map(|edit| (edit.pos, edit.new_state.0))
                .collect(),
            expects: read.reads.into_inner().into_iter().collect(),
            drip: None,
        })
    }

    pub fn random_growth(
        &self,
        world: &impl PlantBlockRead,
        at: BlockPos,
        id: u32,
        seed: u64,
    ) -> Option<Plan> {
        let blocks = self.blocks;
        let current = blocks.by_id(BlockStateId(id))?;
        let path = current.block.id.path();
        let mut drip = None;
        let mut plan = self.plan(world, at, |read| match path {
            "kelp" | "cave_vines" | "weeping_vines" | "twisting_vines" | "vine"
            | "brown_mushroom" | "red_mushroom" => growth::random(read, at, id, seed),
            "pointed_dripstone" => growth::dripstone(read, at, id, seed, &mut drip),
            "budding_amethyst" => growth::amethyst(read, at, seed),
            "chorus_flower" => chorus::growth(blocks, read, at, BlockStateId(id), seed),
            "bamboo_sapling" => rules::bamboo_sapling_growth_edits(blocks, read, at, seed),
            "cactus" | "sugar_cane" | "bamboo" => {
                rules::vertical_plant_growth_edits(blocks, read, at, BlockStateId(id), seed)
            }
            _ if path.ends_with("_sapling") => {
                rules::sapling_tree_edits(blocks, read, at, BlockStateId(id), seed)
            }
            _ => {
                if let Some(new_state) = rules::next_crop_growth_state(blocks, BlockStateId(id)) {
                    if !rules::crop_growth_gate_passes(blocks, read, at, BlockStateId(id), seed) {
                        return None;
                    }
                    Some(vec![PlantBlockEdit { pos: at, new_state }])
                } else {
                    if !rules::crop_growth_gate_passes(blocks, read, at, BlockStateId(id), seed) {
                        return None;
                    }
                    rules::stem_fruit_edits(blocks, read, at, BlockStateId(id))
                }
            }
        })?;
        plan.drip = drip;
        Some(plan)
    }

    /// A turtle-egg random tick: block edits and unresolved birth positions.
    /// Scheduled sniffer eggs and frogspawn stay on the host's block clock.
    pub fn egg_hatch(
        &self,
        world: &impl PlantBlockRead,
        at: BlockPos,
        id: u32,
        seed: u64,
        night: bool,
    ) -> Option<(Vec<PlantBlockEdit>, Vec<HatchBirth>)> {
        let read = Read {
            world,
            rules: self,
            reads: RefCell::new(FxHashMap::default()),
        };
        read.get_cached_block(at)?;
        growth::hatch(&read, at, id, seed, night)
    }

    pub fn bonemeal(&self, world: &impl PlantBlockRead, at: BlockPos, seed: u64) -> Option<Plan> {
        let blocks = self.blocks;
        let id = world.get_cached_block(at).map(|id| id.0)?;
        // Vanilla's hanging propagule bone-meal target checks age, not survival.
        // An unsupported command-created propagule remains usable until a
        // neighbor update removes it.
        let hanging_propagule = blocks
            .by_id(BlockStateId(id))
            .is_some_and(|block| block.block.id.path() == "mangrove_propagule")
            && prop(blocks, id, "hanging") == Some("true");
        if !hanging_propagule && !self.can_stand(world, id, at) {
            return None;
        }
        self.plan(world, at, |read| {
            if let Some(edits) = growth::bonemeal(read, at, id, seed) {
                return Some(edits);
            }
            rules::bonemeal_growth_edits(blocks, read, at, BlockStateId(id), seed)
        })
    }

    pub fn can_stand(&self, world: &impl PlantBlockRead, id: u32, at: BlockPos) -> bool {
        let blocks = self.blocks;
        let Some(block) = blocks.by_id(BlockStateId(id)) else {
            return false;
        };
        let path = block.block.id.path();
        let below = BlockPos { y: at.y - 1, ..at };
        let Some(support) = path_at(blocks, world, below) else {
            // Missing boundary data must not destroy a resident plant.
            return true;
        };
        let sand = matches!(support, "sand" | "red_sand" | "suspicious_sand");
        match path {
            "chorus_flower" | "chorus_plant" => {
                chorus::supported(blocks, world, at, path == "chorus_flower")
            }
            "warped_roots" | "crimson_roots" | "nether_sprouts" | "warped_fungus"
            | "crimson_fungus" => {
                soil(support)
                    || matches!(
                        support,
                        "farmland" | "warped_nylium" | "crimson_nylium" | "soul_soil"
                    )
            }
            "twisting_vines" | "twisting_vines_plant" => {
                matches!(support, "twisting_vines" | "twisting_vines_plant")
                    || sturdy(blocks, world, at, below)
            }
            "wheat"
            | "carrots"
            | "potatoes"
            | "beetroots"
            | "melon_stem"
            | "pumpkin_stem"
            | "attached_melon_stem"
            | "attached_pumpkin_stem"
            | "torchflower_crop" => support == "farmland",
            "pitcher_crop" => {
                let half = prop(blocks, id, "half");
                if half == Some("upper") {
                    support == "pitcher_crop"
                        && world
                            .get_cached_block(below)
                            .map(|id| id.0)
                            .is_none_or(|other| prop(blocks, other, "half") == Some("lower"))
                } else {
                    support == "farmland"
                        && (prop(blocks, id, "age")
                            .and_then(|age| age.parse::<u32>().ok())
                            .is_none_or(|age| age < 3)
                            || path_at(blocks, world, BlockPos { y: at.y + 1, ..at })
                                .is_none_or(|path| path == "pitcher_crop"))
                }
            }
            "mangrove_propagule" => {
                if prop(blocks, id, "hanging") == Some("true") {
                    path_at(blocks, world, BlockPos { y: at.y + 1, ..at })
                        .is_none_or(|path| path == "mangrove_leaves")
                } else {
                    soil(support) || support == "farmland"
                }
            }
            "bell" => {
                let support = match prop(blocks, id, "attachment") {
                    Some("floor") => below,
                    Some("ceiling") => BlockPos { y: at.y + 1, ..at },
                    Some("single_wall" | "double_wall") => match prop(blocks, id, "facing") {
                        Some("north") => BlockPos { z: at.z - 1, ..at },
                        Some("south") => BlockPos { z: at.z + 1, ..at },
                        Some("west") => BlockPos { x: at.x - 1, ..at },
                        Some("east") => BlockPos { x: at.x + 1, ..at },
                        _ => return true,
                    },
                    _ => return true,
                };
                let other = BlockPos {
                    x: at.x * 2 - support.x,
                    y: at.y * 2 - support.y,
                    z: at.z * 2 - support.z,
                };
                sturdy(blocks, world, at, support)
                    || (prop(blocks, id, "attachment") == Some("double_wall")
                        && sturdy(blocks, world, at, other))
            }
            "nether_wart" => support == "soul_sand",
            "cactus" => {
                (support == "cactus" || sand)
                    && horizontal(at).iter().all(|pos| {
                        world
                            .get_cached_block(*pos)
                            .map(|id| id.0)
                            .is_none_or(|id| {
                                blocks
                                    .by_id(BlockStateId(id))
                                    .is_none_or(|block| block.block.id.path() != "lava")
                                    && !self.materials.classify(id).is_solid()
                            })
                    })
            }
            "sugar_cane" => {
                support == "sugar_cane"
                    || ((soil(support) || sand)
                        && horizontal(below).iter().any(|pos| {
                            path_at(blocks, world, *pos).is_none_or(|path| {
                                matches!(path, "water" | "flowing_water" | "frosted_ice")
                            }) || world
                                .get_cached_block(*pos)
                                .map(|id| id.0)
                                .is_some_and(|id| prop(blocks, id, "waterlogged") == Some("true"))
                        }))
            }
            "bamboo" | "bamboo_sapling" => {
                soil(support)
                    || sand
                    || matches!(
                        support,
                        "bamboo" | "bamboo_sapling" | "gravel" | "suspicious_gravel"
                    )
            }
            "cocoa" => {
                let (dx, dz) = match prop(blocks, id, "facing") {
                    Some("north") => (0, -1),
                    Some("south") => (0, 1),
                    Some("west") => (-1, 0),
                    Some("east") => (1, 0),
                    _ => return false,
                };
                path_at(
                    blocks,
                    world,
                    BlockPos {
                        x: at.x + dx,
                        z: at.z + dz,
                        ..at
                    },
                )
                .is_none_or(|path| {
                    matches!(
                        path,
                        "jungle_log"
                            | "jungle_wood"
                            | "stripped_jungle_log"
                            | "stripped_jungle_wood"
                    )
                })
            }
            _ if path.ends_with("_sapling") || path == "sweet_berry_bush" => {
                soil(support) || support == "farmland"
            }
            _ => true,
        }
    }
}

fn soil(path: &str) -> bool {
    matches!(
        path,
        "dirt"
            | "coarse_dirt"
            | "rooted_dirt"
            | "mud"
            | "muddy_mangrove_roots"
            | "moss_block"
            | "pale_moss_block"
            | "grass_block"
            | "podzol"
            | "mycelium"
    )
}

fn path_at<'a>(
    blocks: &'a BlockRegistry,
    world: &impl PlantBlockRead,
    at: BlockPos,
) -> Option<&'a str> {
    let id = world.get_cached_block(at).map(|id| id.0)?;
    Some(blocks.by_id(BlockStateId(id))?.block.id.path())
}

fn sturdy(
    blocks: &BlockRegistry,
    world: &impl PlantBlockRead,
    at: BlockPos,
    support: BlockPos,
) -> bool {
    use mc_data::block_facts::{SturdyFace, has_center_sturdy_face, has_full_sturdy_face};
    let Some(id) = world.get_cached_block(support).map(|id| id.0) else {
        return true;
    };
    let Some(block) = blocks.by_id(BlockStateId(id)) else {
        return true;
    };
    let face = if support.y < at.y {
        SturdyFace::Up
    } else if support.y > at.y {
        SturdyFace::Down
    } else if support.x < at.x {
        SturdyFace::East
    } else if support.x > at.x {
        SturdyFace::West
    } else if support.z < at.z {
        SturdyFace::South
    } else {
        SturdyFace::North
    };
    if support.y > at.y {
        has_center_sturdy_face(id, &block.block.id, &block.properties, face)
    } else {
        has_full_sturdy_face(id, &block.block.id, &block.properties, face)
    }
}

pub fn bell_wall_update(
    blocks: &BlockRegistry,
    world: &impl PlantBlockRead,
    at: BlockPos,
    id: u32,
) -> Option<u32> {
    if blocks.by_id(BlockStateId(id))?.block.id.path() != "bell"
        || prop(blocks, id, "attachment") != Some("double_wall")
    {
        return None;
    }
    let facing = prop(blocks, id, "facing")?;
    let (dx, dz, opposite) = match facing {
        "north" => (0, -1, "south"),
        "south" => (0, 1, "north"),
        "west" => (-1, 0, "east"),
        "east" => (1, 0, "west"),
        _ => return None,
    };
    let front = sturdy(
        blocks,
        world,
        at,
        BlockPos {
            x: at.x + dx,
            z: at.z + dz,
            ..at
        },
    );
    let back = sturdy(
        blocks,
        world,
        at,
        BlockPos {
            x: at.x - dx,
            z: at.z - dz,
            ..at
        },
    );
    if front == back {
        return None;
    }
    let single = with_prop(blocks, id, "attachment", "single_wall")?;
    with_prop(
        blocks,
        single,
        "facing",
        if front { facing } else { opposite },
    )
}

pub fn detached_stem(
    blocks: &BlockRegistry,
    world: &impl PlantBlockRead,
    at: BlockPos,
    id: u32,
) -> Option<u32> {
    let block = blocks.by_id(BlockStateId(id))?;
    let fruit = match block.block.id.path() {
        "attached_melon_stem" => "melon",
        "attached_pumpkin_stem" => "pumpkin",
        _ => return None,
    };
    let (dx, dz) = match prop(blocks, id, "facing")? {
        "north" => (0, -1),
        "south" => (0, 1),
        "west" => (-1, 0),
        "east" => (1, 0),
        _ => return None,
    };
    let path = path_at(
        blocks,
        world,
        BlockPos {
            x: at.x + dx,
            z: at.z + dz,
            ..at
        },
    )?;
    if path == fruit {
        return None;
    }
    let name = mc_data::Identifier::parse(format!("minecraft:{fruit}_stem")).ok()?;
    blocks
        .by_name_and_props(&name, &[("age".to_owned(), "7".to_owned())])
        .map(|id| id.0)
}
