use super::landscape::put;
use super::*;
use crate::structures::{StructureTemplate, TemplateBlock, TemplateBlockEntity, TemplateChest};
use crate::vanilla_features::{BiomeTagIndex, BlockSemantics, CacheTags};
use crate::village::closure::load_jigsaw_closure;
use crate::village::piece::rotate_state;
use crate::village::plan_source::{VillagePlanSet, VillagePlanSource};
use crate::village::{RandomSpreadPlacement, Rotation, VillageDecor};
use mc_data::village_data::{PlacementSpec, RandomSpreadType, VillageDataLoader};
use mc_world::BlockPos;
use mc_world::chunk::GeneratedStructureSite;

#[path = "bastion.rs"]
mod bastion;
#[path = "bastion_start.rs"]
mod bastion_start;
#[path = "fortress.rs"]
mod fortress;
#[path = "fortress_owners.rs"]
mod fortress_owners;
#[path = "structures_plan.rs"]
mod plan;
use bastion::{BastionPalette, write_bastions};
use bastion_start::{BastionStarts, Complex};
pub(super) use fortress::Plan as FortressPlan;

pub(super) struct NetherStructures {
    complexes: RandomSpreadPlacement,
    fortress_weight: u64,
    total_weight: u64,
    pub(super) bastions: VillagePlanSource,
    bastion_starts: BastionStarts,
    bastion_palette: BastionPalette,
    citadel: fortress::Masonry,
    stamps: [StampSet; 2],
    tags: Arc<CacheTags>,
    biome_tags: [Identifier; 3],
}

struct StampSet {
    placement: RandomSpreadPlacement,
    name: &'static str,
    templates: Vec<[Stamp; 4]>,
    radius: i32,
}

impl StampSet {
    fn new(
        placement: RandomSpreadPlacement,
        name: &'static str,
        templates: Vec<[Stamp; 4]>,
    ) -> Self {
        let radius = templates
            .iter()
            .flatten()
            .flat_map(|s| [s.min[0], s.min[2], s.max[0], s.max[2]])
            .map(|offset| (8 + offset).div_euclid(16).abs())
            .max()
            .expect("at least one structure template");
        Self {
            placement,
            name,
            templates,
            radius,
        }
    }
}

struct Stamp {
    blocks: Vec<TemplateBlock>,
    chests: Vec<TemplateChest>,
    block_entities: Vec<TemplateBlockEntity>,
    air_cells: Vec<[i32; 3]>,
    min: [i32; 3],
    max: [i32; 3],
}

fn id(name: &str) -> Identifier {
    Identifier::parse(name).expect("static identifier")
}

fn biome_tag(root: &std::path::Path, name: &str) -> Result<Identifier, String> {
    let path = root
        .join("data/minecraft/worldgen/structure")
        .join(format!("{name}.json"));
    let value: serde_json::Value = serde_json::from_slice(
        &std::fs::read(&path).map_err(|e| format!("{}: {e}", path.display()))?,
    )
    .map_err(|e| e.to_string())?;
    let tag = value["biomes"]
        .as_str()
        .and_then(|s| s.strip_prefix('#'))
        .ok_or_else(|| format!("{name}: expected biome tag"))?;
    Identifier::parse(tag).map_err(|e| e.to_string())
}

fn nether_portal_state(
    registry: &BlockRegistry,
    state: BlockStateId,
) -> Result<BlockStateId, String> {
    let block = registry.by_id(state).ok_or("unregistered portal state")?;
    let name = match block.block.id.path() {
        "stone" | "cobblestone" | "mossy_cobblestone" => "minecraft:blackstone",
        "stone_bricks" | "mossy_stone_bricks" => "minecraft:polished_blackstone_bricks",
        "cracked_stone_bricks" => "minecraft:cracked_polished_blackstone_bricks",
        "chiseled_stone_bricks" => "minecraft:chiseled_polished_blackstone",
        "stone_brick_stairs" | "mossy_stone_brick_stairs" => {
            "minecraft:polished_blackstone_brick_stairs"
        }
        "stone_brick_slab" | "mossy_stone_brick_slab" => "minecraft:polished_blackstone_brick_slab",
        "stone_brick_wall" | "mossy_stone_brick_wall" => "minecraft:polished_blackstone_brick_wall",
        "cobblestone_stairs" | "mossy_cobblestone_stairs" => "minecraft:blackstone_stairs",
        "cobblestone_slab" | "mossy_cobblestone_slab" => "minecraft:blackstone_slab",
        "cobblestone_wall" | "mossy_cobblestone_wall" => "minecraft:blackstone_wall",
        _ => return Ok(state),
    };
    registry
        .by_name_and_props(&id(name), &block.properties)
        .ok_or_else(|| format!("unsupported Nether portal replacement {name}"))
}

fn placement(spec: &PlacementSpec) -> RandomSpreadPlacement {
    let PlacementSpec::RandomSpread(spec) = spec;
    RandomSpreadPlacement {
        spacing: spec.spacing,
        separation: spec.separation,
        salt: i64::from(spec.salt),
        triangular: spec.spread_type == RandomSpreadType::Triangular,
    }
}

fn templates(
    root: &std::path::Path,
    names: impl Iterator<Item = String>,
    registry: &BlockRegistry,
) -> Result<Vec<[Stamp; 4]>, String> {
    names
        .map(|name| {
            let template = StructureTemplate::from_nbt_file(
                root.join("data/minecraft/structure")
                    .join(format!("{name}.nbt")),
                registry,
            )
            .map_err(|e| e.to_string())?;
            let mut rotations = Vec::with_capacity(4);
            for rotation in [
                Rotation::None,
                Rotation::Clockwise90,
                Rotation::Clockwise180,
                Rotation::CounterClockwise90,
            ] {
                let blocks = template
                    .blocks()
                    .iter()
                    .map(|block| {
                        Ok(TemplateBlock {
                            pos: rotation.transform(block.pos),
                            state: rotate_state(
                                registry,
                                if name.starts_with("ruined_portal/") {
                                    nether_portal_state(registry, block.state)?
                                } else {
                                    block.state
                                },
                                rotation,
                            )
                            .ok_or_else(|| format!("{name}: unsupported rotation"))?,
                        })
                    })
                    .collect::<Result<Vec<_>, String>>()?;
                let chests = template
                    .chests()
                    .iter()
                    .map(|chest| {
                        let mut chest = chest.clone();
                        chest.pos = rotation.transform(chest.pos);
                        chest
                    })
                    .collect();
                let block_entities = template
                    .block_entities()
                    .iter()
                    .map(|entity| {
                        let mut entity = entity.clone();
                        entity.pos = rotation.transform(entity.pos);
                        entity
                    })
                    .collect();
                let mut min = [i32::MAX; 3];
                let mut max = [i32::MIN; 3];
                let size = template.size();
                for x in [0, size[0] - 1] {
                    for y in [0, size[1] - 1] {
                        for z in [0, size[2] - 1] {
                            let p = rotation.transform([x, y, z]);
                            for axis in 0..3 {
                                min[axis] = min[axis].min(p[axis]);
                                max[axis] = max[axis].max(p[axis]);
                            }
                        }
                    }
                }
                let air_cells = template
                    .air_cells()
                    .iter()
                    .map(|p| rotation.transform(*p))
                    .collect();
                rotations.push(Stamp {
                    blocks,
                    chests,
                    block_entities,
                    air_cells,
                    min,
                    max,
                });
            }
            Ok(rotations.try_into().ok().expect("four rotations"))
        })
        .collect()
}

impl NetherStructures {
    pub fn load(
        root: &std::path::Path,
        generator: &NetherGenerator,
        tags: Arc<CacheTags>,
    ) -> Result<Self, String> {
        let loader = VillageDataLoader::new(root.join("data/minecraft/worldgen"));
        let complex_id = id("minecraft:nether_complexes");
        let mut set = loader
            .load_structure_set(&complex_id)
            .map_err(|e| e.to_string())?;
        let complexes = placement(&set.placement);
        let total_weight = set.structures.iter().map(|s| s.weight as u64).sum();
        let fortress_weight = set
            .structures
            .iter()
            .find(|s| s.structure.path() == "fortress")
            .ok_or("nether_complexes lacks fortress")?
            .weight as u64;
        set.structures
            .retain(|s| s.structure.path() == "bastion_remnant");
        if set.structures.len() != 1 || total_weight <= fortress_weight {
            return Err("nether_complexes lacks bastion".into());
        }
        let mut closure = load_jigsaw_closure(root, &complex_id, set, &generator.registry)
            .map_err(|e| e.to_string())?;
        closure.dimension_bounds = (0, 128);
        let closure = Arc::new(closure);
        let decor = Arc::new(
            VillageDecor::compile(
                root,
                &closure,
                &BlockSemantics::new(&generator.registry, tags.as_ref()),
            )
            .map_err(|e| e.to_string())?,
        );
        let bastions = VillagePlanSource::new(
            closure,
            decor,
            generator.seed,
            Arc::clone(&generator.registry),
            tags.clone(),
            tags.clone(),
        )
        .map_err(|e| e.to_string())?;
        let fossils = placement(
            &loader
                .load_structure_set(&id("minecraft:nether_fossils"))
                .map_err(|e| e.to_string())?
                .placement,
        );
        let portals = placement(
            &loader
                .load_structure_set(&id("minecraft:ruined_portals"))
                .map_err(|e| e.to_string())?
                .placement,
        );
        Ok(Self {
            complexes,
            fortress_weight,
            total_weight,
            bastion_starts: BastionStarts::new(&bastions),
            bastion_palette: BastionPalette::load(&generator.registry)?,
            bastions,
            citadel: fortress::Masonry::load(&generator.registry)?,
            stamps: [
                StampSet::new(
                    fossils,
                    "minecraft:nether_fossil",
                    templates(
                        root,
                        (1..=14).map(|n| format!("nether_fossils/fossil_{n}")),
                        &generator.registry,
                    )?,
                ),
                StampSet::new(
                    portals,
                    "minecraft:ruined_portal_nether",
                    templates(
                        root,
                        (1..=10)
                            .map(|n| format!("ruined_portal/portal_{n}"))
                            .chain((1..=3).map(|n| format!("ruined_portal/giant_portal_{n}"))),
                        &generator.registry,
                    )?,
                ),
            ],
            biome_tags: [
                biome_tag(root, "fortress")?,
                biome_tag(root, "nether_fossil")?,
                biome_tag(root, "ruined_portal_nether")?,
            ],
            tags,
        })
    }

    fn allowed(&self, generator: &NetherGenerator, kind: usize, x: i32, z: i32) -> bool {
        self.tags.biome_in_tag(
            &self.biome_tags[kind],
            &generator.biomes[generator.biome_index(x, z)],
        )
    }

    pub fn candidates_in_ring(
        &self,
        generator: &NetherGenerator,
        targets: &[Identifier],
        centre: (i32, i32),
        ring: u32,
    ) -> Vec<ChunkPos> {
        let mut candidates = Vec::new();
        if targets.iter().any(|id| {
            matches!(
                id.as_str(),
                "minecraft:fortress" | "minecraft:bastion_remnant"
            )
        }) {
            candidates.extend(self.complexes.candidate_chunks_in_ring(
                generator.seed,
                centre,
                ring,
            ));
        }
        for set in &self.stamps {
            if targets.iter().any(|id| id.as_str() == set.name) {
                candidates.extend(set.placement.candidate_chunks_in_ring(
                    generator.seed,
                    centre,
                    ring,
                ));
            }
        }
        candidates
    }
}

fn owns(chunk: &Chunk, pos: BlockPos) -> bool {
    pos.x.div_euclid(16) == chunk.pos.x
        && pos.z.div_euclid(16) == chunk.pos.z
        && (1..123).contains(&pos.y)
}

impl Stamp {
    fn write(&self, chunk: &mut Chunk, origin: BlockPos, seed: u64, carve: Option<BlockStateId>) {
        let world = |p: [i32; 3]| BlockPos {
            x: origin.x + p[0],
            y: origin.y + p[1],
            z: origin.z + p[2],
        };
        if let Some(air) = carve {
            for &cell in &self.air_cells {
                let pos = world(cell);
                if owns(chunk, pos) {
                    put(chunk, pos.x, pos.y, pos.z, air);
                }
            }
        }
        for block in &self.blocks {
            let pos = world(block.pos);
            if owns(chunk, pos) {
                put(chunk, pos.x, pos.y, pos.z, block.state);
            }
        }
        for chest in &self.chests {
            let pos = world(chest.pos);
            if owns(chunk, pos) {
                chunk.chests.insert(
                    pos,
                    chest.unopened_contents(splitmix64(
                        seed ^ (pos.x as u64) ^ (pos.z as u64).rotate_left(32),
                    )),
                );
            }
        }
        for entity in &self.block_entities {
            let pos = world(entity.pos);
            if owns(chunk, pos) {
                chunk
                    .block_entities
                    .insert(pos, entity.at_world_position(pos));
            }
        }
    }
}
