use super::{BlockRegistry, CoreError, Identifier, MobBlueprint};
use mc_data::biomes::BiomeSpawnEntry;
use mc_data::entity_types::{EntityTypeRegistry, MobCategory};
use mc_data::village_data::{self, SpawnBoundingBox, VillageDataLoader};

/// Stable vanilla structure settings. No structure JSON, names or block
/// properties are resolved during the natural-spawn pass.
#[derive(Clone)]
pub(crate) struct FortressSpawns {
    pub(crate) monsters: Box<[BiomeSpawnEntry]>,
    pub(crate) bricks: u32,
    pub(crate) wart_block: u32,
    pub(crate) skeletons: [u32; 2],
}

impl FortressSpawns {
    pub(super) fn load(
        root: &std::path::Path,
        blocks: &BlockRegistry,
        types: &EntityTypeRegistry,
        blueprints: &[(u32, MobBlueprint)],
    ) -> Result<Self, CoreError> {
        let id = |name| Identifier::parse(name).expect("canonical identifier");
        let block = |name| {
            blocks
                .block(&id(name))
                .map(|b| b.default.0)
                .ok_or_else(|| CoreError::Registry(format!("missing {name}")))
        };
        let entity = |name| {
            types
                .id_of(&id(name))
                .ok_or_else(|| CoreError::Registry(format!("missing {name}")))
        };
        let table = VillageDataLoader::new(root.join("data/minecraft/worldgen"))
            .load_spawn_overrides(&id("minecraft:fortress"))
            .map_err(|e| CoreError::Registry(e.to_string()))?
            .into_iter()
            .find(|entry| entry.category == village_data::MobCategory::Monster)
            .ok_or_else(|| CoreError::Registry("missing fortress monster override".into()))?;
        if table.bounding_box != SpawnBoundingBox::Piece {
            return Err(CoreError::Registry(
                "expected fortress piece override".into(),
            ));
        }
        let mut monsters = Vec::with_capacity(table.spawns.len());
        for entry in table.spawns {
            if entry.min_count < 1
                || entry.max_count < entry.min_count
                || !types.id_of(&entry.entity_type).is_some_and(|ty| {
                    blueprints
                        .iter()
                        .any(|(id, bp)| *id == ty && bp.category == MobCategory::Monster)
                })
            {
                return Err(CoreError::Registry(format!(
                    "invalid fortress monster {entry:?}"
                )));
            }
            monsters.push(BiomeSpawnEntry {
                entity_type: entry.entity_type,
                weight: entry.weight as u32,
                min_count: entry.min_count as u32,
                max_count: entry.max_count as u32,
            });
        }
        Ok(Self {
            monsters: monsters.into_boxed_slice(),
            bricks: block("minecraft:nether_bricks")?,
            wart_block: block("minecraft:nether_wart_block")?,
            skeletons: [
                entity("minecraft:skeleton")?,
                entity("minecraft:wither_skeleton")?,
            ],
        })
    }
}
