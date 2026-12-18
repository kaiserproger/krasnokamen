//! Compile the Nether subset of the ore graph once, before chunk generation.

use super::*;
use crate::vanilla_features::{BlockTagIndex, CacheTags};
use mc_data::ResourcePath;
use mc_data::worldgen_ores::{HeightAnchor, OreFeature, OrePlacementCount};
use serde_json::Value;
use std::path::Path;

// Order matters where two deposits compete for the same host rock.
const PASSES: [&str; 6] = [
    "ore_gold_nether",
    "ore_gold_deltas",
    "ore_quartz_nether",
    "ore_quartz_deltas",
    "ore_ancient_debris_large",
    "ore_debris_small",
];

impl NetherGenerator {
    pub(in crate::nether) fn load_ores(
        &mut self,
        root: &Path,
        tags: &CacheTags,
    ) -> Result<(), String> {
        let data = root.join("data/minecraft");
        let worldgen = data.join("worldgen");
        let features =
            mc_data::worldgen_ores::load_ore_features(&worldgen).map_err(|e| e.to_string())?;
        let biomes = mc_data::biomes::load_biome_worldgen_data(
            worldgen.join("biome"),
            data.join("tags/worldgen/biome"),
        )
        .map_err(|e| e.to_string())?;
        let mut passes = Vec::with_capacity(PASSES.len());
        for name in PASSES {
            let feature = features
                .iter()
                .find(|f| f.placed_feature.path() == name)
                .ok_or_else(|| format!("missing Nether placed feature {name}"))?;
            let active = biomes.biomes_for_feature(&feature.placed_feature);
            let scope = self.biomes.each_ref().map(|id| active.contains(id));
            let pass = self
                .compile_ore(&worldgen, tags, feature, scope)
                .map_err(|e| format!("{name}: {e}"))?;
            passes.push(pass);
        }
        self.ores = passes;
        Ok(())
    }

    fn compile_ore(
        &self,
        worldgen: &Path,
        tags: &CacheTags,
        feature: &OreFeature,
        biomes: [bool; 5],
    ) -> Result<OrePass, String> {
        let height = feature.placement.height.as_ref().ok_or("missing height")?;
        let anchor = |a| match a {
            HeightAnchor::Absolute(y) | HeightAnchor::AboveBottom(y) => y,
            HeightAnchor::BelowTop(y) => NETHER_CEILING_Y.saturating_sub(y),
        };
        let (min, max) = (anchor(height.min), anchor(height.max));
        let count = match feature.placement.count {
            Some(OrePlacementCount::Constant(n)) => n,
            None => 1,
            _ => return Err("unsupported nonconstant count".into()),
        };
        if count > 64
            || min < 1
            || max >= NETHER_CEILING_Y
            || min > max
            || feature.placement.rarity_chance.is_some()
            || !matches!(
                height.kind.as_str(),
                "minecraft:uniform" | "minecraft:trapezoid"
            )
            || !matches!(feature.discard_chance_on_air_exposure, 0.0 | 1.0)
        {
            return Err("unsupported Nether ore placement".into());
        }
        let [target] = feature.targets.as_slice() else {
            return Err("expected one Nether ore target".into());
        };
        let state = self
            .registry
            .block(&target.state)
            .ok_or_else(|| format!("missing {}", target.state))?
            .default;
        // The shared ore reader projects out the feature type and block_match
        // operand. Never infer scatter or substrate from the air discard flag.
        let config = read_config(worldgen, &feature.configured_feature)?;
        let shape = match (config["type"].as_str(), feature.size) {
            (Some("minecraft:ore"), 8..=16) => Shape::Vein,
            (Some("minecraft:scattered_ore"), 1..=3) => Shape::Scatter,
            _ => return Err("unsupported Nether ore shape or size".into()),
        };
        let predicate = &config["config"]["targets"][0]["target"];
        let hosts = match (
            predicate["predicate_type"].as_str(),
            &target.replaceable_tag,
        ) {
            (Some("minecraft:block_match"), None)
                if predicate["block"] == "minecraft:netherrack" =>
            {
                vec![self.netherrack]
            }
            (Some("minecraft:tag_match"), Some(tag))
                if tag.as_str() == "minecraft:base_stone_nether" =>
            {
                let hosts: Vec<_> = [
                    self.netherrack,
                    self.palette.basalt,
                    self.palette.blackstone,
                ]
                .into_iter()
                .map(|id| &self.registry.by_id(id).expect("registered terrain").block)
                .filter(|block| tags.block_in_tag(tag, &block.id))
                .flat_map(|block| block.states.iter().copied())
                .collect();
                if hosts.is_empty() {
                    return Err(format!("missing or empty #{tag}"));
                }
                hosts
            }
            _ => return Err("unsupported Nether ore substrate".into()),
        };
        Ok(OrePass {
            state,
            count,
            min,
            max,
            triangular: height.kind.path() == "trapezoid",
            size: feature.size as i32,
            buried: feature.discard_chance_on_air_exposure == 1.0,
            biomes,
            shape,
            hosts,
        })
    }
}

fn read_config(root: &Path, id: &Identifier) -> Result<Value, String> {
    let mut path = ResourcePath::from_identifier_path(id).map_err(|e| e.to_string())?;
    path.set_extension("json").map_err(|e| e.to_string())?;
    let resource = path
        .open_existing_under(&root.join("configured_feature"))
        .map_err(|e| e.to_string())?
        .ok_or_else(|| format!("missing configured feature {id}"))?;
    let (path, file) = resource.into_parts();
    serde_json::from_reader(std::io::BufReader::new(file))
        .map_err(|e| format!("{}: {e}", path.display()))
}
