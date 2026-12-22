//! Immutable startup data: registries, collision classes, mob blueprints.
//!
//! Built once in [`Core::open`](crate::core::Core::open) and shared by
//! reference afterwards. Everything here is read-only on the tick path.
//!
//! Unit tests clone a process-wide embedded template: expensive deterministic
//! resolution runs once, while each fixture retains its own mutable tables.

use std::sync::Arc;

use mc_data::Identifier;
use mc_data::blocks::krasnokamen_required_blocks_report;
use mc_data::entity_types::krasnokamen_required_entity_types;
use mc_data::items::krasnokamen_required_items;
use mc_physics::BlockMaterialIds;
use mc_world::BlockRegistry;

use crate::config::CoreError;
use mc_blueprint::{MobBlueprint, finish_blueprints, vanilla_blueprints};

#[path = "registry_fortress.rs"]
mod fortress;

type LoadedVanillaData = (
    mc_data::item_components::ItemFactsTable,
    Arc<mc_data::tags::TagsData>,
    Vec<mc_data::recipes::Recipe>,
    mc_data::loot::LootTables,
    mc_data::block_mining::BlockMiningTable,
    Arc<mc_worldgen::vanilla_features::CacheTags>,
);

/// One cooking product a settlement tends. It lives beside the recipe table
/// it indexes (D65: the domain `villager` module gains no inbound paths for a
/// table the registry owns).
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Product {
    Iron,
    Stone,
    Charcoal,
    Collection,
}

impl Product {
    pub(crate) const TENDED: [Self; 3] = [Self::Iron, Self::Charcoal, Self::Stone];

    pub(crate) fn recipe(
        self,
        registry: &CoreRegistry,
        raw: Option<u32>,
    ) -> Option<SmeltingRecipe> {
        if self == Self::Charcoal {
            let recipes = &registry.charcoal_recipes;
            return match raw {
                Some(raw) => recipes
                    .binary_search_by_key(&raw, |recipe| recipe.raw)
                    .ok()
                    .map(|index| recipes[index]),
                None => recipes.first().copied(),
            };
        }
        registry
            .smelting
            .get(self as usize)
            .copied()
            .flatten()
            .filter(|recipe| raw.is_none_or(|raw| recipe.raw == raw))
    }
}

/// Immutable native recipe facts, resolved when the registry is admitted.
#[derive(Debug, Clone, Copy)]
pub(crate) struct SmeltingRecipe {
    pub raw: u32,
    pub output: u32,
    pub cook_ticks: u32,
}

fn resolve_smelting(
    items: &mc_data::items::ItemRegistry,
    item_facts: &mc_data::item_components::ItemFactsTable,
    tags: &mc_data::tags::TagsData,
    recipes: &[mc_data::recipes::Recipe],
) -> ([Option<SmeltingRecipe>; 2], Arc<[SmeltingRecipe]>) {
    use mc_inventory::furnace::{cook_time, cooking_recipe};
    let rules = mc_inventory::ItemRules {
        items,
        facts: item_facts,
        tags,
        recipes,
    };
    let find = |raw, output: &Identifier| {
        let recipe = cooking_recipe(
            &rules,
            mc_data::recipes::CookingKind::Furnace,
            &mc_data::ItemStack::new(raw, 1),
        )?;
        // The native furnace chooses the first match, not the first desired
        // result. Only one-to-one recipes fit the worker's physical promises.
        (&recipe.result.item == output && recipe.result.count == 1).then_some(SmeltingRecipe {
            raw,
            output: items.id_of(output)?,
            cook_ticks: cook_time(recipe) as u32,
        })
    };
    let fixed = [("raw_iron", "iron_ingot"), ("cobblestone", "stone")].map(|(raw, output)| {
        let raw = items.id_of(&Identifier::parse(raw).expect("valid item id"))?;
        find(raw, &Identifier::parse(output).expect("valid item id"))
    });
    let output = Identifier::parse("charcoal").expect("valid item id");
    let mut charcoal: Vec<_> = tags
        .raw_ids(mc_data::tags::ITEM_REGISTRY, "minecraft:logs_that_burn")
        .into_iter()
        .flatten()
        .filter_map(|&raw| find(u32::try_from(raw).ok()?, &output))
        .collect();
    charcoal.sort_unstable_by_key(|recipe| recipe.raw);
    (fixed, charcoal.into())
}

/// Dense contact-hazard flags indexed by global block-state id, built once
/// at registry load so the tick never matches names or reads properties.
pub(crate) const HAZARD_WATER: u8 = 0x01;
pub(crate) const HAZARD_LAVA: u8 = 0x02;
pub(crate) const HAZARD_FIRE: u8 = 0x04;
pub(crate) const HAZARD_CACTUS: u8 = 0x08;
pub(crate) const HAZARD_BERRY: u8 = 0x10;
pub(crate) const HAZARD_CAMPFIRE: u8 = 0x20;
pub(crate) const HAZARD_MAGMA: u8 = 0x40;
pub(crate) const HAZARD_SOUL_CAMPFIRE: u8 = 0x80;

/// Everything the tick reads but never writes. Cloned only to install a
/// datapack reload's recipes and loot.
#[cfg_attr(not(test), derive(Clone))]
pub struct CoreRegistry {
    stable: Arc<RegistryTables>,
    /// Crafting/furnace recipes, index = recipe display id (contract).
    pub recipes: Vec<mc_data::recipes::Recipe>,
    /// The admitted native furnace recipes used by settlement tenders.
    pub(crate) smelting: [Option<SmeltingRecipe>; 2],
    charcoal_recipes: Arc<[SmeltingRecipe]>,
    /// Ordered recipe-dependent construction candidates.
    pub(crate) construction_crafting: Arc<crate::settlements::construction_crafting::Index>,
    /// Reloadable datapack selector predicates.
    pub(crate) predicates: std::collections::BTreeMap<String, serde_json::Value>,
    /// Selected, startup-validated datapack structure IDs; no tick filesystem scan.
    pub(crate) datapack_structures: Arc<[Identifier]>,
    pub(crate) structure_catalog: Option<Arc<mc_chunk_loader::StructureCatalog>>,
    /// Block loot tables used by native block breaks.
    pub loot: mc_data::loot::LootTables,
    /// Reloadable container loot, including selected datapack namespaces.
    pub chest_loot: Arc<mc_data::loot::chest_26_1_2::ChestLootCatalog>,
}

/// Startup-only tables shared by successive native content snapshots.
#[cfg_attr(test, derive(Clone))]
pub struct RegistryTables {
    /// Dense global block state table.
    pub blocks: Arc<BlockRegistry>,
    /// Item name <-> protocol id table.
    pub items: std::sync::Arc<mc_data::items::ItemRegistry>,
    text_language: Arc<std::collections::HashMap<String, String>>,
    pub(crate) preferred_furnace_fuel: [Option<u32>; 2],
    /// Entity name <-> protocol id table.
    pub entity_types: mc_data::entity_types::EntityTypeRegistry,
    /// Physics collision classification over global state ids.
    pub materials: BlockMaterialIds,
    /// Exact context-free collision boxes indexed densely by global state id.
    pub(crate) collision_boxes: Vec<Box<[mc_physics::BlockCollisionBox]>>,
    /// Fingerprinted selection outlines and native positional offsets.
    pub(crate) outlines: Vec<crate::pov_ray::OutlineState>,
    /// Largest box height in sixteenths, including fences and walls.
    pub(crate) max_collision_box_y: u8,
    /// Upper bound for ordinary collision candidates per sampled cell.
    pub(crate) max_collision_boxes_per_cell: usize,
    /// Resolved block states the tick needs by name.
    pub states: ResolvedStates,
    /// Mob blueprints keyed by blueprint key (protocol entity type id, or a
    /// data-defined [`CUSTOM_TYPE_FLAG`](mc_blueprint::CUSTOM_TYPE_FLAG)
    /// key). Mutate only through methods that rebuild `blueprint_index`.
    pub(crate) blueprints: Vec<(u32, MobBlueprint)>,
    /// Dense key -> position in `blueprints` (`u32::MAX` = none); vanilla
    /// keys first, data-defined ordinals after `ENTITY_TYPE_COUNT`.
    blueprint_index: Vec<u32>,
    /// Per-blueprint motion gate classification, aligned with `blueprints`.
    blueprint_special: Vec<Option<crate::hostile::Special>>,
    blueprint_goal_masks: Vec<u64>,
    /// Vanilla biome creature weights and herd sizes, resolved at startup.
    pub biome_spawns: mc_data::biomes::BiomeSpawnRules,
    pub(crate) fortress: fortress::FortressSpawns,
    /// Item entity blueprint: protocol type id of `minecraft:item`.
    pub item_type_id: u32,
    /// Protocol type ids of the passive breeder pair.
    pub cow_type_id: u32,
    /// Protocol type id of the hostile chaser.
    pub zombie_type_id: u32,
    /// Item id of `minecraft:shears` (shearing wool mobs).
    pub shears_item: Option<u32>,
    /// Battle kit and body identities, resolved once with the stable registry.
    pub(crate) battle_ids: crate::battle::ids::Ids,
    /// Item facts (stack sizes, food, use durations) for [`ItemRules`](mc_inventory::ItemRules).
    pub item_facts: mc_data::item_components::ItemFactsTable,
    /// Canonical vanilla tags, shared with village processors and biome gates.
    pub tags: Arc<mc_data::tags::TagsData>,
    /// View over the already-loaded registry/tag data; no worldgen reload or copy.
    pub(crate) worldgen_tags: Option<Arc<mc_worldgen::vanilla_features::CacheTags>>,
    pub advancements: Arc<mc_data::advancements::AdvancementTree>,
    /// Immutable advancement block properties/tags, populated once per state.
    pub(crate) advancement_blocks: Vec<std::sync::OnceLock<serde_json::Value>>,
    pub(crate) advancement_reward_loot:
        std::collections::BTreeMap<String, mc_data::loot::chest_26_1_2::ChestLootTable>,
    pub enchantments: mc_inventory::enchanting::EnchantmentCatalog,
    /// Immutable catalogs loaded from the same selected vanilla directory.
    pub entity_loot: Arc<mc_data::loot::entity_26_1_2::EntityLootCatalog>,
    pub entity_loot_lookups: Arc<mc_data::loot::entity_26_1_2::VanillaEntityLootLookups>,
    pub fishing_loot: Arc<mc_data::loot::fishing_26_1_2::FishingLootTables>,
    pub trial_loot: Arc<mc_data::trial_loot::TrialLootTables>,
    /// Vanilla block-mining table (correct-tool-for-drops gate).
    pub mining: mc_data::block_mining::BlockMiningTable,
    /// Farming meaning of every block state (crops, farmland, soil).
    pub farming: crate::farming::FarmStates,
    /// Dense per-state contact-hazard flags (`HAZARD_*`); index is the global
    /// state id. Water covers every level; berry only `age != 0` states and
    /// campfire only `lit == true` states, so the tick needs no properties.
    pub(crate) hazard_flags: Vec<u8>,
    /// Dense per-state flags of `#minecraft:mob_interactable_doors` (wooden and
    /// copper doors, every state) indexed by global state id, built once at
    /// load from the tag so the A* hot path needs no registry lookup. Both
    /// registry modes carry the tag. Shared (`Arc`) so world constructors clone
    /// without copying the table.
    pub(crate) mob_interactable_doors: Arc<[bool]>,
    /// Dense per-state flag, indexed by global state id: flowing fluid washes
    /// the block away (pops its loot). Vanilla 26.3 `FlowingFluid.canHoldFluid`:
    /// the `washed_away_by_fluids` block tag, minus every `LiquidBlockContainer`
    /// (kelp, kelp_plant, seagrass, tall_seagrass refuse a fluid; waterloggable
    /// blocks only take a source, never a flow). Empty without that tag.
    pub(crate) washed_by_fluids: Arc<[bool]>,
    /// Dense vanilla log/soil tag membership for bounded whole-tree proof.
    /// Shared immutable startup tables; no tag lookup or copy during selection.
    pub(crate) tree_logs: Arc<[bool]>,
    pub(crate) tree_soil: Arc<[bool]>,
    /// Native world-fire state, attachment, support and ignition tables.
    pub(crate) fire_states: crate::fire::FireStates,
    /// Per-state blast resistance (`reports/block_explosion.json`); absent
    /// without a vanilla data dir (see [`crate::explosion::blast_resistance`]).
    pub explosion: Option<mc_data::block_explosion::BlockExplosionTable>,
    /// Exact vanilla light, opacity and suffocation oracle, shared by worlds.
    pub light: Arc<mc_data::block_light::BlockLightTable>,
    pub(crate) map_colors: Arc<[u8]>,
    /// Configure rules admitted before world loading; terrain consumes tree/clay rules.
    pub(crate) plugin_rules: Option<mc_script::GameplayRules>,
    /// Deployment-owned ore policy, applied before spawn discovery and generation.
    pub(crate) plugin_ore_profile: Option<mc_script::PluginWorldgenOreProfile>,
    /// Verified package artifacts for the network's Loader catalog.
    pub plugin_client_bundles: Vec<mc_script::ClientBundle>,
    /// Admitted authored identities; their definitions live only in `item_facts`.
    pub(crate) plugin_item_ids: Vec<Identifier>,
    /// Authored work identities, resolved through the same native facts authority.
    pub(crate) plugin_work_recipe_ids: Vec<Identifier>,
    /// Plugin-authored crafting recipes (also present in `recipes`), kept for the world identity.
    pub(crate) plugin_crafting_recipes: Vec<mc_data::recipes::Recipe>,
    /// Plugin-authored block-tool rules admitted against the block registry.
    pub(crate) block_tools: crate::block_tools::BlockToolTable,
    pub(crate) paintings: Vec<crate::painting::Variant>,
    /// Plugin Loader blocks stored on reserved vanilla carrier states (ADR 0018).
    pub(crate) carrier_blocks: mc_carrier_blocks::CarrierBlocks,
}

impl std::ops::Deref for CoreRegistry {
    type Target = RegistryTables;

    fn deref(&self) -> &Self::Target {
        &self.stable
    }
}

impl std::ops::DerefMut for CoreRegistry {
    fn deref_mut(&mut self) -> &mut Self::Target {
        Arc::get_mut(&mut self.stable).expect("startup registry tables already published")
    }
}

#[cfg(test)]
impl Clone for CoreRegistry {
    fn clone(&self) -> Self {
        Self {
            stable: Arc::new((*self.stable).clone()),
            recipes: self.recipes.clone(),
            smelting: self.smelting,
            charcoal_recipes: Arc::clone(&self.charcoal_recipes),
            loot: self.loot.clone(),
            chest_loot: Arc::clone(&self.chest_loot),
            construction_crafting: Arc::clone(&self.construction_crafting),
            predicates: self.predicates.clone(),
            datapack_structures: Arc::clone(&self.datapack_structures),
            structure_catalog: self.structure_catalog.clone(),
        }
    }
}

impl std::fmt::Debug for CoreRegistry {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("CoreRegistry")
            .field("recipes", &self.recipes.len())
            .finish_non_exhaustive()
    }
}

impl CoreRegistry {
    pub(crate) fn plant_rules(&self) -> mc_plants::rules::PlantRules<'_> {
        mc_plants::rules::PlantRules::new(
            &self.blocks,
            &self.materials,
            &self.light,
            self.states.air,
        )
    }

    /// Enabled datapack structures, including those with no resident starts yet.
    pub fn datapack_structures(&self) -> &[Identifier] {
        &self.datapack_structures
    }

    /// Copy only reloadable catalogs; immutable startup tables stay shared.
    pub(crate) fn prepare_content(&self) -> Self {
        Self {
            stable: Arc::clone(&self.stable),
            recipes: self.recipes.clone(),
            smelting: self.smelting,
            charcoal_recipes: Arc::clone(&self.charcoal_recipes),
            construction_crafting: Arc::clone(&self.construction_crafting),
            predicates: self.predicates.clone(),
            datapack_structures: Arc::clone(&self.datapack_structures),
            structure_catalog: self.structure_catalog.clone(),
            loot: self.loot.clone(),
            chest_loot: Arc::clone(&self.chest_loot),
        }
    }

    pub(crate) fn refresh_recipe_indexes(&mut self) {
        (self.smelting, self.charcoal_recipes) =
            resolve_smelting(&self.items, &self.item_facts, &self.tags, &self.recipes);
        self.construction_crafting =
            Arc::new(crate::settlements::construction_crafting::Index::build(
                &self.items,
                &self.item_facts,
                &self.tags,
                &self.recipes,
            ));
    }

    /// [`ItemRules`](mc_inventory::ItemRules) over immutable startup data.
    #[must_use]
    pub fn item_rules(&self) -> mc_inventory::ItemRules<'_> {
        mc_inventory::ItemRules {
            items: &self.items,
            facts: &self.item_facts,
            tags: &self.tags,
            recipes: &self.recipes,
        }
    }

    /// How many plugin-authored block-tool rules were admitted at startup.
    #[must_use]
    pub fn block_tool_rule_count(&self) -> usize {
        self.block_tools.rules().len()
    }

    /// The plugin Loader block stored on `state`, if it is a reserved carrier state.
    #[must_use]
    pub fn carrier_block_id(&self, state: u32) -> Option<&Identifier> {
        self.carrier_blocks.for_state(state).map(|block| &block.id)
    }

    /// Borrow all canonical custom item definitions from the admitted facts.
    pub fn plugin_items(
        &self,
    ) -> impl Iterator<Item = &mc_data::item_components::CustomItemDefinition> {
        self.plugin_item_ids.iter().map(|id| {
            self.item_facts
                .custom(id)
                .expect("admitted plugin item is installed in native facts")
        })
    }

    /// Installed identities owned by the native catalog, not a plugin namespace.
    #[must_use]
    pub fn is_native_item(&self, id: &Identifier) -> bool {
        self.item_facts.custom(id).is_some()
            && crate::settlements::startup::ITEMS
                .iter()
                .any(|(native_id, ..)| *native_id == id.as_str())
    }
}

/// Frequently used block states, resolved once at startup.
#[derive(Debug, Clone, Copy)]
pub struct ResolvedStates {
    pub air: u32,
    pub stone: u32,
    pub dirt: u32,
    pub sand: u32,
    pub gravel: u32,
    pub water: u32,
    pub torch: u32,
    pub grass_block: u32,
    pub obsidian: u32,
    pub cobblestone: u32,
    /// Upward pointed tips, dry then waterlogged, resolved before ticking.
    pub stalagmite_tips: [u32; 2],
    /// `water` / `lava` by `level` (0 source, 1-7 flowing, 8-15 falling).
    pub water_levels: [u32; 16],
    pub lava_levels: [u32; 16],
}

impl CoreRegistry {
    /// Shared server language for vanilla plain-text component projection.
    #[must_use]
    pub fn text_language(&self) -> &Arc<std::collections::HashMap<String, String>> {
        &self.text_language
    }

    pub fn load(vanilla_data_dir: Option<&std::path::Path>) -> Result<Self, CoreError> {
        #[cfg(test)]
        if vanilla_data_dir.is_none() {
            static EMBEDDED: std::sync::LazyLock<Result<CoreRegistry, CoreError>> =
                std::sync::LazyLock::new(|| CoreRegistry::load_uncached(None));
            return EMBEDDED.clone();
        }
        Self::load_uncached(vanilla_data_dir)
    }

    fn load_uncached(vanilla_data_dir: Option<&std::path::Path>) -> Result<Self, CoreError> {
        #[cfg(test)]
        let fixture_root =
            std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../data/vanilla");
        #[cfg(test)]
        let root = vanilla_data_dir.unwrap_or(&fixture_root);
        #[cfg(not(test))]
        let root = vanilla_data_dir.ok_or_else(|| {
            CoreError::Registry("vanilla content directory must be selected before startup".into())
        })?;
        let language_path = root.join("assets/minecraft/lang/en_us.json");
        let language = std::fs::read(&language_path).map_err(|error| {
            CoreError::Registry(format!("read {}: {error}", language_path.display()))
        })?;
        let text_language = Arc::new(serde_json::from_slice(&language).map_err(|error| {
            CoreError::Registry(format!("parse {}: {error}", language_path.display()))
        })?);
        tracing::info!(stage = "registries", "Loading game registries and loot");
        let report = krasnokamen_required_blocks_report();
        let blocks = Arc::new(
            BlockRegistry::from_report(&report)
                .map_err(|err| CoreError::Registry(err.to_string()))?,
        );
        let items = krasnokamen_required_items();
        let entity_types = krasnokamen_required_entity_types();
        let entity_loot = Arc::new(
            mc_data::loot::entity_26_1_2::load_vanilla(root).map_err(CoreError::Registry)?,
        );
        let entity_loot_lookups = Arc::new(
            mc_data::loot::entity_26_1_2::load_vanilla_lookups(root)
                .map_err(CoreError::Registry)?,
        );
        let chest_loot =
            Arc::new(mc_data::loot::chest_26_1_2::load_vanilla(root).map_err(CoreError::Registry)?);
        let fishing_loot = Arc::new(
            mc_data::loot::fishing_26_1_2::FishingLootTables::load(root)
                .map_err(CoreError::Registry)?,
        );
        let trial_loot = Arc::new(
            mc_data::trial_loot::TrialLootTables::load(root).map_err(CoreError::Registry)?,
        );
        let light = Arc::new(
            mc_data::block_light::load(root.join("reports/block_light.json"), &report)
                .map_err(|error| CoreError::Registry(error.to_string()))?,
        );
        let map_colors: Vec<u8> = serde_json::from_slice(
            &std::fs::read(root.join("reports/block_map_colors.json")).map_err(|e| {
                CoreError::Registry(format!(
                    "map colors: {e}; run tools/extract-block-map-colors.sh"
                ))
            })?,
        )
        .map_err(|e| CoreError::Registry(format!("map colors: {e}")))?;
        if map_colors.len() != blocks.len() || map_colors.iter().any(|c| *c >= 62) {
            return Err(CoreError::Registry("invalid map color registry".into()));
        }
        let (item_facts, tags, recipes, loot, mining, worldgen_tags) = match vanilla_data_dir {
            Some(dir) => {
                let (item_facts, tags, recipes, loot, mining, worldgen_tags) =
                    Self::load_full_data(dir, &items, &blocks)?;
                (item_facts, tags, recipes, loot, mining, Some(worldgen_tags))
            }
            None => (
                mc_data::item_components::krasnokamen_required_item_facts(),
                Arc::new(mc_data::tags::krasnokamen_required_client_tags(
                    &items, &report,
                )),
                mc_data::recipes::krasnokamen_required_recipes(),
                mc_data::loot::load_builtin(root)
                    .map_err(|error| CoreError::Registry(error.to_string()))?,
                mc_data::block_mining::BlockMiningTable::default(),
                None,
            ),
        };
        let (smelting, charcoal_recipes) = resolve_smelting(&items, &item_facts, &tags, &recipes);
        let construction_crafting =
            Arc::new(crate::settlements::construction_crafting::Index::build(
                &items,
                &item_facts,
                &tags,
                &recipes,
            ));
        let biome_spawns = match vanilla_data_dir {
            Some(dir) => mc_data::biomes::load_biome_spawn_rules(
                dir.join("data")
                    .join("minecraft")
                    .join("worldgen")
                    .join("biome"),
            )
            .map_err(|err| CoreError::Registry(err.to_string()))?,
            None => mc_data::biomes::krasnokamen_required_biome_spawn_rules(),
        };
        let explosion = match vanilla_data_dir {
            Some(dir) => match mc_data::block_explosion::load_block_explosion_report(
                dir.join("reports").join("block_explosion.json"),
            ) {
                Ok(table) => Some(table),
                Err(mc_data::block_explosion::BlockExplosionError::Missing(_)) => None,
                Err(err) => return Err(CoreError::Registry(err.to_string())),
            },
            None => None,
        };
        let states = ResolvedStates::resolve(&blocks)?;
        let farming = crate::farming::FarmStates::resolve(&blocks)?;
        let fire_states = crate::fire::FireStates::resolve(&blocks)?;
        let water_states: Vec<u32> = blocks
            .states()
            .filter(|state| state.block.id.as_str() == "minecraft:water")
            .map(|state| state.id.0)
            .collect();
        let lava_states: Vec<u32> = blocks
            .states()
            .filter(|state| state.block.id.as_str() == "minecraft:lava")
            .map(|state| state.id.0)
            .collect();
        let shapes = mc_data::collision_shapes::vanilla_collision_shapes();
        let passable = blocks
            .states()
            .filter(|state| {
                !matches!(
                    state.block.id.as_str(),
                    "minecraft:water" | "minecraft:lava"
                )
            })
            .filter(|state| {
                shapes
                    .get_for_state(state.id.0, &state.block.id, &state.properties)
                    .is_some_and(|shape| shape.is_empty())
            })
            .map(|state| state.id.0)
            .collect();
        let materials = BlockMaterialIds::new(
            states.air,
            water_states.first().copied(),
            lava_states.first().copied(),
        )
        .with_water_states(water_states)
        .with_lava_states(lava_states)
        .with_passable(passable);
        let state_count = blocks
            .states()
            .map(|state| state.id.0 as usize + 1)
            .max()
            .unwrap_or(0);
        let washed_away: std::collections::HashSet<i32> = tags
            .raw_ids(
                mc_data::tags::BLOCK_REGISTRY,
                "minecraft:washed_away_by_fluids",
            )
            .unwrap_or_default()
            .iter()
            .copied()
            .collect();
        let mut washed_by_fluids = vec![false; state_count];
        let mut hazard_flags = vec![0u8; state_count];
        let mut mob_interactable_doors = vec![false; state_count];
        let door_blocks = tags
            .raw_ids(
                mc_data::tags::BLOCK_REGISTRY,
                "minecraft:mob_interactable_doors",
            )
            .unwrap_or(&[]);
        let log_blocks = tags
            .raw_ids(mc_data::tags::BLOCK_REGISTRY, "minecraft:logs")
            .unwrap_or(&[]);
        let soil_blocks = tags
            .raw_ids(mc_data::tags::BLOCK_REGISTRY, "minecraft:dirt")
            .unwrap_or(&[]);
        let mut tree_logs = vec![false; state_count];
        let mut tree_soil = vec![false; state_count];
        for state in blocks.states() {
            let name = state.block.id.as_str();
            let mut flags = 0u8;
            if name == "minecraft:water" {
                flags |= HAZARD_WATER;
            } else if name == "minecraft:lava" {
                flags |= HAZARD_LAVA;
            } else if name == "minecraft:fire" || name == "minecraft:soul_fire" {
                flags |= HAZARD_FIRE;
            } else if name == "minecraft:cactus" {
                flags |= HAZARD_CACTUS;
            } else if name == "minecraft:sweet_berry_bush"
                && state
                    .properties
                    .iter()
                    .any(|(name, value)| name == "age" && value != "0")
            {
                flags |= HAZARD_BERRY;
            } else if (name == "minecraft:campfire" || name == "minecraft:soul_campfire")
                && state
                    .properties
                    .iter()
                    .any(|(name, value)| name == "lit" && value == "true")
            {
                flags |= if name == "minecraft:soul_campfire" {
                    HAZARD_SOUL_CAMPFIRE
                } else {
                    HAZARD_CAMPFIRE
                };
            } else if name == "minecraft:magma_block" {
                flags |= HAZARD_MAGMA;
            }
            hazard_flags[state.id.0 as usize] = flags;
            mob_interactable_doors[state.id.0 as usize] = door_blocks.contains(&state.block.raw_id);
            tree_logs[state.id.0 as usize] = log_blocks.contains(&state.block.raw_id);
            tree_soil[state.id.0 as usize] =
                soil_blocks.contains(&state.block.raw_id) || farming.is_farmland(state.id.0);
            washed_by_fluids[state.id.0 as usize] = washed_away.contains(&state.block.raw_id)
                && !matches!(
                    state.block.id.path(),
                    "kelp" | "kelp_plant" | "seagrass" | "tall_seagrass"
                )
                && state.properties.iter().all(|(key, _)| key != "waterlogged");
        }
        let mob_interactable_doors: Arc<[bool]> = mob_interactable_doors.into();
        let washed_by_fluids: Arc<[bool]> = washed_by_fluids.into();
        let tree_logs: Arc<[bool]> = tree_logs.into();
        let tree_soil: Arc<[bool]> = tree_soil.into();
        let mut collision_boxes = vec![Box::default(); state_count];
        let outline_shapes = mc_data::outline_shapes::vanilla_outline_shapes();
        let mut outlines = vec![crate::pov_ray::OutlineState::default(); state_count];
        let mut max_collision_box_y = 16;
        // Missing/unknown states emit one conservative full-block box.
        let mut max_collision_boxes_per_cell = 1;
        for state in blocks.states() {
            let shape = outline_shapes
                .get_for_state(state.id.0, &state.block.id, &state.properties)
                .ok_or_else(|| {
                    CoreError::Registry(format!("missing vanilla outline for state {}", state.id.0))
                })?;
            let horizontal = crate::pov_ray::offset_bounds(state.block.id.as_str());
            outlines[state.id.0 as usize] = crate::pov_ray::OutlineState {
                shape: Some(shape),
                horizontal,
            };
            let boxes: Box<[_]> =
                match shapes.get_for_state(state.id.0, &state.block.id, &state.properties) {
                    Some(shape) => shape
                        .iter()
                        .map(|collision_box| {
                            mc_physics::BlockCollisionBox::from_fixed_4096(
                                collision_box.coordinates(),
                            )
                            .expect("validated vanilla collision box")
                        })
                        .collect(),
                    None if materials.classify(state.id.0).is_solid() => {
                        Box::new([mc_physics::BlockCollisionBox::FULL_BLOCK])
                    }
                    None => Box::default(),
                };
            for collision_box in &boxes {
                let height = (i32::from(collision_box.coordinates()[4]) + 255) / 256;
                max_collision_box_y =
                    max_collision_box_y.max(u8::try_from(height).map_err(|_| {
                        CoreError::Registry("collision box exceeds scan height".into())
                    })?);
            }
            max_collision_boxes_per_cell = max_collision_boxes_per_cell.max(boxes.len());
            collision_boxes[state.id.0 as usize] = boxes;
        }
        let mut blueprints = vanilla_blueprints(&entity_types, &items, &entity_loot);
        crate::special_mobs::extend_blueprints(&entity_types, &entity_loot, &mut blueprints);
        crate::copper_golem::extend_blueprints(&entity_types, &mut blueprints);
        crate::end_fight::extend_blueprints(&entity_types, &mut blueprints);
        mc_blueprint::species::extend_blueprints(
            &entity_types,
            &items,
            &entity_loot,
            &mut blueprints,
        );
        crate::projectiles::extend_blueprints(&entity_types, &mut blueprints);
        crate::vehicles::extend_blueprints(&entity_types, &mut blueprints);
        finish_blueprints(&entity_types, &mut blueprints);
        mc_blueprint::species::apply_food_tags(&tags, &mut blueprints);
        let name = |id: &str| Identifier::parse(id).expect("vanilla entity identifier parses");
        let item_type_id = entity_types
            .id_of(&name("minecraft:item"))
            .ok_or_else(|| CoreError::Registry("missing minecraft:item".to_owned()))?;
        let cow_type_id = entity_types
            .id_of(&name("minecraft:cow"))
            .ok_or_else(|| CoreError::Registry("missing minecraft:cow".to_owned()))?;
        let zombie_type_id = entity_types
            .id_of(&name("minecraft:zombie"))
            .ok_or_else(|| CoreError::Registry("missing minecraft:zombie".to_owned()))?;
        let shears_item =
            items.id_of(&Identifier::parse("minecraft:shears").expect("item id parses"));
        let battle_ids =
            crate::battle::ids::Ids::load(&items, &entity_types).map_err(CoreError::Registry)?;
        let enchantments = mc_inventory::enchanting::EnchantmentCatalog::load(root)
            .map_err(CoreError::Registry)?;
        let advancements = Arc::new(match vanilla_data_dir {
            Some(dir) => mc_data::advancements::AdvancementTree::load(dir)
                .map_err(|error| CoreError::Registry(error.to_string()))?,
            None => mc_data::advancements::AdvancementTree::default(),
        });
        let advancement_reward_loot = match vanilla_data_dir {
            Some(dir) => crate::advancements::load_reward_loot(dir, &advancements, &items)?,
            None => Default::default(),
        };
        let advancement_blocks = (0..blocks.len())
            .map(|_| std::sync::OnceLock::new())
            .collect();
        let fortress = fortress::FortressSpawns::load(root, &blocks, &entity_types, &blueprints)?;
        let preferred_furnace_fuel = ["coal", "charcoal"]
            .map(|name| items.id_of(&Identifier::parse(name).expect("valid item id")));
        Ok(Self {
            recipes,
            construction_crafting,
            smelting,
            charcoal_recipes,
            loot,
            chest_loot,
            predicates: std::collections::BTreeMap::new(),
            datapack_structures: Arc::from([]),
            structure_catalog: None,
            stable: Arc::new(RegistryTables {
                blocks,
                shears_item,
                battle_ids,
                items: Arc::new(items),
                text_language,
                preferred_furnace_fuel,
                entity_loot,
                entity_loot_lookups,
                fishing_loot,
                trial_loot,
                mining,
                explosion,
                light,
                map_colors: map_colors.into(),
                entity_types,
                materials,
                collision_boxes,
                outlines,
                max_collision_box_y,
                max_collision_boxes_per_cell,
                states,
                blueprint_index: index_blueprints(&blueprints),
                blueprint_special: blueprints
                    .iter()
                    .map(|(_, blueprint)| crate::hostile::special_of(blueprint))
                    .collect(),
                blueprint_goal_masks: blueprints
                    .iter()
                    .map(|(_, blueprint)| {
                        blueprint
                            .goals
                            .iter()
                            .fold(0u64, |mask, goal| mask | (1u64 << goal.kind as u32))
                    })
                    .collect(),
                blueprints,
                biome_spawns,
                fortress,
                item_type_id,
                cow_type_id,
                zombie_type_id,
                item_facts,
                tags,
                worldgen_tags,
                advancements,
                advancement_blocks,
                advancement_reward_loot,
                enchantments,
                farming,
                hazard_flags,
                mob_interactable_doors,
                washed_by_fluids,
                tree_logs,
                tree_soil,
                fire_states,
                plugin_rules: None,
                plugin_ore_profile: None,
                plugin_client_bundles: Vec::new(),
                plugin_item_ids: Vec::new(),
                plugin_work_recipe_ids: Vec::new(),
                plugin_crafting_recipes: Vec::new(),
                block_tools: crate::block_tools::BlockToolTable::default(),
                paintings: crate::painting::load(root)?,
                carrier_blocks: mc_carrier_blocks::CarrierBlocks::default(),
            }),
        })
    }

    /// Full vanilla data from the content cache. Missing data is a startup
    /// error; there is no fallback (a partial table would silently change
    /// drops/crafting).
    fn load_full_data(
        dir: &std::path::Path,
        items: &mc_data::items::ItemRegistry,
        blocks: &Arc<BlockRegistry>,
    ) -> Result<LoadedVanillaData, CoreError> {
        let fail = |what: &str| {
            CoreError::Registry(format!("vanilla {what} missing at {}", dir.display()))
        };
        tracing::info!(stage = "item_components", "Loading item components");
        let item_facts = mc_data::item_components::load_item_facts(
            dir.join("reports")
                .join("minecraft")
                .join("components")
                .join("item"),
        )
        .map_err(|err| CoreError::Registry(err.to_string()))?;
        if item_facts.is_empty() {
            return Err(fail("item facts"));
        }
        tracing::info!(stage = "tags", "Loading registries and tags");
        let data =
            Arc::new(mc_data::load(dir).map_err(|err| CoreError::Registry(err.to_string()))?);
        // Resolved wire tags alone do not contain the furnace burn-time table.
        let tags = mc_data::tags::load(dir, &data)
            .map_err(|err| CoreError::Registry(err.to_string()))?
            .with_vanilla_fuel_values(items);
        if tags.total_tags() == 0 {
            return Err(fail("tags"));
        }
        let tags = Arc::new(tags);
        let worldgen_tags = Arc::new(mc_worldgen::vanilla_features::CacheTags::new(
            Arc::clone(blocks),
            data,
            Arc::clone(&tags),
        ));
        tracing::info!(stage = "loot", "Loading block loot");
        let mut loot = mc_data::loot::load_vanilla_subset(
            dir.join("data").join("minecraft").join("loot_table"),
        )
        .map_err(|err| CoreError::Registry(err.to_string()))?;
        if loot.total_drops() == 0 {
            return Err(fail("loot tables"));
        }
        let builtin_loot = mc_data::loot::load_builtin(dir)
            .map_err(|error| CoreError::Registry(error.to_string()))?;
        loot.fill_missing_from(&builtin_loot);
        tracing::info!(stage = "recipes", "Loading crafting recipes");
        let mut recipes =
            mc_data::recipes::load_recipes(dir.join("data").join("minecraft").join("recipe"))
                .map_err(|err| CoreError::Registry(err.to_string()))?;
        if recipes.is_empty() {
            return Err(fail("recipes"));
        }
        // Embedded ids stay available when the cache lacks them (v1 shape).
        let embedded = mc_data::recipes::krasnokamen_required_recipes();
        let mut by_id: std::collections::BTreeMap<_, _> = recipes
            .into_iter()
            .map(|recipe| (recipe.id.clone(), recipe))
            .collect();
        recipes = Vec::with_capacity(embedded.len() + by_id.len());
        for fallback in embedded {
            recipes.push(by_id.remove(&fallback.id).unwrap_or(fallback));
        }
        recipes.extend(by_id.into_values());
        let mining = mc_data::block_mining::load(dir.join("reports").join("block_mining.json"))
            .map_err(|err| CoreError::Registry(err.to_string()))?;
        tracing::info!(stage = "game_data_ready", "Game data ready");
        Ok((item_facts, tags, recipes, loot, mining, worldgen_tags))
    }

    /// Blueprint for a blueprint key, if the core simulates it. O(1): the
    /// tick reads capabilities through this on every mob.
    #[must_use]
    pub fn blueprint(&self, type_id: u32) -> Option<&MobBlueprint> {
        let at = *self.blueprint_index.get(index_slot(type_id))?;
        self.blueprints
            .get(at as usize)
            .filter(|(id, _)| *id == type_id)
            .map(|(_, blueprint)| blueprint)
    }

    /// Resolve the native identity, including admitted plugin mob names.
    #[must_use]
    pub fn entity_type_id(&self, name: &str) -> Option<u32> {
        self.blueprints
            .iter()
            .find(|(_, blueprint)| blueprint.name == name)
            .map(|(key, _)| *key)
            .or_else(|| {
                Identifier::parse(name)
                    .ok()
                    .and_then(|id| self.entity_types.id_of(&id))
            })
    }

    /// Native identity, never the presentation alias of a custom mob.
    #[must_use]
    pub fn entity_type_name(&self, type_id: u32) -> Option<&str> {
        self.blueprint(type_id)
            .map(|blueprint| blueprint.name.as_str())
            .or_else(|| {
                mc_data::entity_types::entity_type_contract_26_1_2_by_protocol_id(type_id)
                    .map(|contract| contract.name)
            })
    }

    /// Admit one data-defined blueprint (ADR 0016) and return its key. Any
    /// bound violation, unknown reference or duplicate id is a load error.
    pub fn register_blueprint(
        &mut self,
        definition: mc_blueprint::MobBlueprintDef,
    ) -> Result<u32, CoreError> {
        if self
            .blueprints
            .iter()
            .any(|(_, blueprint)| blueprint.name == definition.id.as_str())
        {
            return Err(CoreError::Registry(format!(
                "mob blueprint {} is already registered",
                definition.id
            )));
        }
        let ordinal = self
            .blueprints
            .iter()
            .filter(|(id, _)| {
                id & mc_blueprint::CUSTOM_TYPE_FLAG != 0
                    && *id != *crate::vehicles::carriage::TYPE_ID
            })
            .count();
        let blueprint = definition
            .admit(ordinal, &self.entity_types, &self.entity_loot)
            .map_err(CoreError::Registry)?;
        let key = blueprint.type_id;
        self.install_blueprint(blueprint);
        Ok(key)
    }

    pub(crate) fn install_blueprint(&mut self, blueprint: MobBlueprint) {
        self.blueprints.push((blueprint.type_id, blueprint));
        self.rebuild_blueprint_cache();
    }

    /// Drop blueprints (fixtures that test a missing type).
    #[cfg(test)]
    pub(crate) fn retain_blueprints(&mut self, keep: impl FnMut(&(u32, MobBlueprint)) -> bool) {
        self.blueprints.retain(keep);
        self.rebuild_blueprint_cache();
    }

    fn rebuild_blueprint_cache(&mut self) {
        self.blueprint_index = index_blueprints(&self.blueprints);
        self.blueprint_special = self
            .blueprints
            .iter()
            .map(|(_, blueprint)| crate::hostile::special_of(blueprint))
            .collect();
        self.blueprint_goal_masks = self
            .blueprints
            .iter()
            .map(|(_, blueprint)| {
                blueprint
                    .goals
                    .iter()
                    .fold(0u64, |mask, goal| mask | (1u64 << goal.kind as u32))
            })
            .collect();
    }

    /// Blueprint together with its cached special and `MeleeChase` goal bit.
    pub(crate) fn blueprint_motion(
        &self,
        type_id: u32,
    ) -> Option<(&MobBlueprint, Option<crate::hostile::Special>, bool)> {
        let at = *self.blueprint_index.get(index_slot(type_id))?;
        let (id, blueprint) = self.blueprints.get(at as usize)?;
        if *id != type_id {
            return None;
        }
        Some((
            blueprint,
            self.blueprint_special.get(at as usize).copied().flatten(),
            self.blueprint_goal_masks
                .get(at as usize)
                .is_some_and(|mask| {
                    mask & (1u64 << mc_blueprint::GoalKind::MeleeChase as u32) != 0
                }),
        ))
    }
}

fn index_slot(type_id: u32) -> usize {
    if type_id & mc_blueprint::CUSTOM_TYPE_FLAG == 0 {
        type_id as usize
    } else {
        mc_data::entity_types::ENTITY_TYPE_COUNT + ((type_id >> 16) & 0x7FFF) as usize
    }
}

/// First registration of a key wins, like the former linear lookup.
fn index_blueprints(blueprints: &[(u32, MobBlueprint)]) -> Vec<u32> {
    let mut index = vec![u32::MAX; mc_data::entity_types::ENTITY_TYPE_COUNT];
    for (at, (type_id, _)) in blueprints.iter().enumerate() {
        let slot = index_slot(*type_id);
        if slot >= index.len() {
            index.resize(slot + 1, u32::MAX);
        }
        if index[slot] == u32::MAX {
            index[slot] = at as u32;
        }
    }
    index
}

impl ResolvedStates {
    fn resolve(blocks: &BlockRegistry) -> Result<Self, CoreError> {
        let default_of = |name: &str| {
            let id = Identifier::parse(name).expect("vanilla block identifier parses");
            blocks
                .block(&id)
                .map(|block| block.default.0)
                .ok_or_else(|| CoreError::Registry(format!("missing {name}")))
        };
        let levels = |name: &str| -> Result<[u32; 16], CoreError> {
            let id = Identifier::parse(name).expect("vanilla block identifier parses");
            let mut out = [0; 16];
            for (level, slot) in out.iter_mut().enumerate() {
                *slot = blocks
                    .by_name_and_props(&id, &[("level".to_owned(), level.to_string())])
                    .map(|state| state.0)
                    .ok_or_else(|| CoreError::Registry(format!("missing {name} level {level}")))?;
            }
            Ok(out)
        };
        let dripstone = Identifier::parse(mc_data::blocks::POINTED_DRIPSTONE)
            .expect("vanilla block identifier parses");
        let block = blocks
            .block(&dripstone)
            .ok_or_else(|| CoreError::Registry(format!("missing {dripstone:?}")))?;
        let mut stalagmite_tips = [0; 2];
        for (tip, waterlogged) in stalagmite_tips.iter_mut().zip(["false", "true"]) {
            *tip = block
                .states
                .iter()
                .find_map(|id| {
                    let state = blocks.by_id(*id)?;
                    [
                        ("vertical_direction", "up"),
                        ("thickness", "tip"),
                        ("waterlogged", waterlogged),
                    ]
                    .iter()
                    .all(|(key, value)| {
                        state.properties.iter().any(|(k, v)| k == key && v == value)
                    })
                    .then_some(id.0)
                })
                .ok_or_else(|| {
                    CoreError::Registry(format!(
                        "missing {dripstone:?} upward tip waterlogged={waterlogged}"
                    ))
                })?;
        }
        Ok(Self {
            air: default_of("minecraft:air")?,
            stone: default_of("minecraft:stone")?,
            dirt: default_of("minecraft:dirt")?,
            sand: default_of("minecraft:sand")?,
            gravel: default_of("minecraft:gravel")?,
            water: default_of("minecraft:water")?,
            torch: default_of("minecraft:torch")?,
            grass_block: default_of("minecraft:grass_block")?,
            obsidian: default_of("minecraft:obsidian")?,
            cobblestone: default_of("minecraft:cobblestone")?,
            stalagmite_tips,
            water_levels: levels("minecraft:water")?,
            lava_levels: levels("minecraft:lava")?,
        })
    }
}

#[cfg(test)]
#[path = "registry_inventory_tests.rs"]
mod inventory_tests;

#[cfg(test)]
mod tests {
    use super::{CoreRegistry, Product};
    use std::sync::Arc;

    #[test]
    fn iron_smelting_fact_tracks_first_matching_recipe_and_tags() {
        use mc_data::Identifier;
        use mc_data::recipes::{
            Ingredient, IngredientAlternative, Recipe, RecipeKind, RecipeResult, SmeltingRecipe,
        };
        use std::collections::BTreeMap;

        let id = |name: &str| Identifier::parse(name).unwrap();
        let mut registry = CoreRegistry::load(None).expect("embedded registry");
        let raw = registry.items.id_of(&id("minecraft:raw_iron")).unwrap();
        let iron = registry.items.id_of(&id("minecraft:iron_ingot")).unwrap();
        let recipe = |name, ingredient, output, ticks| Recipe {
            id: id(name),
            kind: RecipeKind::Smelting(SmeltingRecipe {
                ingredient: Ingredient {
                    alternatives: vec![ingredient],
                },
                cooking_time: ticks,
                experience_milli: 0,
            }),
            result: RecipeResult {
                item: id(output),
                count: 1,
                stew_effects: Vec::new(),
            },
            show_notification: true,
        };
        let tag = id("test:raw_iron");
        registry.recipes = vec![
            recipe(
                "test:wrong_output",
                IngredientAlternative::Item(id("minecraft:raw_iron")),
                "minecraft:gold_ingot",
                4,
            ),
            recipe(
                "test:tagged",
                IngredientAlternative::Tag(tag.clone()),
                "minecraft:iron_ingot",
                0,
            ),
            recipe(
                "test:direct",
                IngredientAlternative::Item(id("minecraft:raw_iron")),
                "minecraft:iron_ingot",
                37,
            ),
        ];
        registry.tags = Arc::new(mc_data::tags::TagsData::from_registries(BTreeMap::from([
            (
                id(mc_data::tags::ITEM_REGISTRY),
                BTreeMap::from([(tag.clone(), vec![raw as i32])]),
            ),
        ])));
        registry.refresh_recipe_indexes();
        assert!(registry.smelting[Product::Iron as usize].is_none());
        registry.recipes.remove(0);
        registry.refresh_recipe_indexes();
        let fact = registry.smelting[Product::Iron as usize].expect("tagged recipe matches");
        assert_eq!((fact.raw, fact.output, fact.cook_ticks), (raw, iron, 1));

        Arc::make_mut(&mut registry.tags)
            .registries
            .get_mut(&id(mc_data::tags::ITEM_REGISTRY))
            .unwrap()
            .get_mut(&tag)
            .unwrap()
            .clear();
        registry.refresh_recipe_indexes();
        assert_eq!(
            registry.smelting[Product::Iron as usize]
                .unwrap()
                .cook_ticks,
            37
        );
        registry.recipes.clear();
        registry.refresh_recipe_indexes();
        assert!(registry.smelting.iter().all(Option::is_none));
    }

    #[test]
    fn embedded_template_shares_immutable_blocks_but_isolates_fixture_edits() {
        let mut first = CoreRegistry::load(None).expect("embedded registry");
        let second = CoreRegistry::load(None).expect("embedded registry");
        assert!(Arc::ptr_eq(&first.blocks, &second.blocks));
        assert!(Arc::ptr_eq(&first.items, &second.items));
        assert!(Arc::ptr_eq(&first.light, &second.light));
        assert!(Arc::ptr_eq(&first.entity_loot, &second.entity_loot));
        assert!(Arc::ptr_eq(&first.chest_loot, &second.chest_loot));
        assert!(Arc::ptr_eq(&first.fishing_loot, &second.fishing_loot));
        assert!(Arc::ptr_eq(&first.trial_loot, &second.trial_loot));
        assert!(!first.recipes.is_empty());
        first.recipes.clear();
        Arc::make_mut(&mut first.tags).registries.clear();
        let third = CoreRegistry::load(None).expect("embedded registry");
        assert_eq!(third.recipes.len(), second.recipes.len());
        assert_eq!(third.tags.registries, second.tags.registries);
    }

    #[test]
    fn mob_interactable_doors_table_follows_the_26_3_tag() {
        // The embedded tag set and the imported 26.3 data directory (which
        // resolves `#wooden_doors` from the data pack) agree.
        let vanilla = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../data/vanilla");
        for registry in [
            CoreRegistry::load(None).expect("embedded registry"),
            CoreRegistry::load(Some(&vanilla)).expect("imported registry"),
        ] {
            assert_mob_interactable_doors(&registry);
        }
    }

    fn assert_mob_interactable_doors(registry: &CoreRegistry) {
        // 26.3 #minecraft:mob_interactable_doors: #wooden_doors (poplar included)
        // plus the eight copper doors; the iron door is not a member.
        let wooden = [
            "oak", "spruce", "birch", "jungle", "acacia", "dark_oak", "pale_oak", "crimson",
            "warped", "mangrove", "bamboo", "cherry", "poplar",
        ]
        .map(|wood| format!("minecraft:{wood}_door"));
        let copper = ["", "exposed_", "weathered_", "oxidized_"]
            .into_iter()
            .flat_map(|age| {
                ["", "waxed_"].map(move |wax| format!("minecraft:{wax}{age}copper_door"))
            });
        let members: Vec<String> = wooden.into_iter().chain(copper).collect();
        assert_eq!(members.len(), 21);
        for state in registry.blocks.states() {
            assert_eq!(
                registry
                    .mob_interactable_doors
                    .get(state.id.0 as usize)
                    .copied(),
                Some(members.iter().any(|name| name == state.block.id.as_str())),
                "mob_interactable_doors mismatch for {}",
                state.block.id
            );
        }
        // Every state of a member (open or closed, lower or upper half) is
        // flagged; the iron door stays out.
        for name in &members {
            let id = mc_data::Identifier::parse(name).expect("door id parses");
            let block = registry.blocks.block(&id).expect("door block present");
            assert!(!block.states.is_empty(), "{name} has states");
            for state_id in &block.states {
                assert_eq!(
                    registry
                        .mob_interactable_doors
                        .get(state_id.0 as usize)
                        .copied(),
                    Some(true),
                    "{name} state {} must be interactable",
                    state_id.0
                );
            }
        }
        let iron = mc_data::Identifier::parse("minecraft:iron_door").expect("door id parses");
        for state_id in &registry.blocks.block(&iron).expect("iron door").states {
            assert_eq!(
                registry
                    .mob_interactable_doors
                    .get(state_id.0 as usize)
                    .copied(),
                Some(false)
            );
        }
        assert_eq!(
            registry.mob_interactable_doors.get(usize::MAX).copied(),
            None
        );
    }
    #[test]
    fn selected_root_must_supply_catalogs_even_after_a_fixture_loaded() {
        let _fixture = CoreRegistry::load(None).expect("local vanilla fixture");
        let empty = tempfile::tempdir().unwrap();
        // The selected root supplies every catalog, not the cached fixture's: a valid
        // language file lets the load proceed to the still-absent loot tables.
        let lang_dir = empty.path().join("assets/minecraft/lang");
        std::fs::create_dir_all(&lang_dir).unwrap();
        std::fs::write(lang_dir.join("en_us.json"), "{}").unwrap();
        let error = CoreRegistry::load(Some(empty.path()))
            .unwrap_err()
            .to_string();
        assert!(
            error.contains("data/minecraft/loot_table/entities/allay.json"),
            "{error}"
        );
        assert!(
            error.contains(&empty.path().display().to_string()),
            "{error}"
        );
    }
}
