//! End chunk router (generation only).
//!
//! Seeded suspended islands, a walkable central arena and the initial spike
//! ring. Generation and fight rebuilds use the same spike layout. The core
//! owns the podium, platform, cages, crystals and all subsequent changes.
//!
//! Outer islands retain the central void moat, chorus vegetation and bounded
//! purpur city/ship landmarks. Native tick admission owns their inhabitants
//! and reward custody; the core independently owns gateways and the boss fight.

use mc_data::Identifier;
use mc_world::{BlockRegistry, BlockStateId, Chunk, ChunkGenerator, ChunkGeometry, ChunkPos};

use std::sync::Arc;

#[path = "end/cities.rs"]
mod cities;
#[path = "end/gateways.rs"]
mod gateways;
#[path = "end/island.rs"]
mod island;
#[path = "end/outer.rs"]
mod outer;
#[path = "end/spikes.rs"]
pub mod spikes;

pub const END_MIN_Y: i32 = 0;
pub const END_HEIGHT: i32 = 256;

#[must_use]
pub fn end_geometry() -> ChunkGeometry {
    ChunkGeometry::new(END_MIN_Y, END_HEIGHT).expect("static end geometry")
}

/// Resolved End block ids plus generation constants. Holds the resolved
/// state ids it emits so `generate` stays allocation-free past `Chunk::empty`.
pub struct EndGenerator {
    seed: i64,
    geometry: ChunkGeometry,
    air: BlockStateId,
    end_stone: BlockStateId,
    obsidian: BlockStateId,
    bedrock: BlockStateId,
    spikes: [spikes::Spike; spikes::CENTERS.len()],
    biome: Identifier,
    outer: outer::Outer,
    cities: Option<cities::Cities>,
    gateways: Option<gateways::Gateways>,
}

#[derive(Debug, thiserror::Error)]
pub enum EndGeneratorError {
    #[error("block registry is missing {0}")]
    MissingRequiredBlock(&'static str),
    #[error("End generation resources: {0}")]
    Resources(String),
}

impl EndGenerator {
    /// Build a generator, failing on missing required vanilla blocks instead
    /// of panicking, so startup can report configuration errors.
    ///
    /// # Errors
    ///
    /// Returns [`EndGeneratorError::MissingRequiredBlock`] when the block
    /// registry lacks `minecraft:air`, `minecraft:end_stone`,
    /// `minecraft:obsidian`, or `minecraft:bedrock`.
    pub fn try_new(seed: i64, registry: Arc<BlockRegistry>) -> Result<Self, EndGeneratorError> {
        let air = try_resolve(registry.as_ref(), "minecraft:air")?;
        let end_stone = try_resolve(registry.as_ref(), "minecraft:end_stone")?;
        let obsidian = try_resolve(registry.as_ref(), "minecraft:obsidian")?;
        let bedrock = try_resolve(registry.as_ref(), "minecraft:bedrock")?;
        Ok(Self {
            seed,
            geometry: end_geometry(),
            air,
            end_stone,
            obsidian,
            bedrock,
            spikes: spikes::ring(seed),
            biome: Identifier::parse("minecraft:the_end").expect("static identifier"),
            outer: outer::Outer::new(&registry)?,
            cities: None,
            gateways: None,
        })
    }

    /// Build a generator, panicking on missing required blocks.
    ///
    /// # Panics
    ///
    /// Panics if the registry is missing required vanilla End blocks. Use
    /// [`EndGenerator::try_new`] for fallible startup validation.
    #[must_use]
    pub fn new(seed: i64, registry: Arc<BlockRegistry>) -> Self {
        Self::try_new(seed, registry).unwrap_or_else(|err| panic!("{err}"))
    }

    fn place_spikes(&self, chunk: &mut Chunk) {
        let x = chunk.pos.x * 16;
        let z = chunk.pos.z * 16;
        for &spike in &self.spikes {
            let r = spike.radius;
            if spike.x + r < x || spike.x - r >= x + 16 || spike.z + r < z || spike.z - r >= z + 16
            {
                continue;
            }
            for (wx, wz) in spike.columns() {
                if !(x..x + 16).contains(&wx) || !(z..z + 16).contains(&wz) {
                    continue;
                }
                for y in spikes::FOOTING_Y..spike.cap_y {
                    chunk.set_block((wx - x) as u8, y, (wz - z) as u8, self.obsidian);
                }
            }
            outer::put(chunk, spike.x, spike.cap_y, spike.z, self.bedrock);
        }
    }
}

fn try_resolve(
    registry: &BlockRegistry,
    name: &'static str,
) -> Result<BlockStateId, EndGeneratorError> {
    let id = Identifier::parse(name).expect("static identifier");
    registry
        .block(&id)
        .map(|block| block.default)
        .ok_or(EndGeneratorError::MissingRequiredBlock(name))
}

fn splitmix64(mut value: u64) -> u64 {
    value = value.wrapping_add(0x9E37_79B9_7F4A_7C15);
    value = (value ^ (value >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    value = (value ^ (value >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    value ^ (value >> 31)
}

impl ChunkGenerator for EndGenerator {
    fn structure_candidates_in_ring(
        &self,
        targets: &[Identifier],
        centre_chunk: (i32, i32),
        ring: u32,
    ) -> Vec<ChunkPos> {
        if self.cities.is_none() || !targets.iter().any(|id| id.as_str() == "minecraft:end_city") {
            return Vec::new();
        }
        self.outer
            .placement
            .candidate_chunks_in_ring(self.seed, centre_chunk, ring)
    }

    fn structure_sites_in_region(
        &self,
        min_chunk: (i32, i32),
        max_chunk: (i32, i32),
    ) -> Vec<mc_world::chunk::GeneratedStructureSite> {
        let mut sites = Vec::new();
        if self.cities.is_none() {
            return sites;
        }
        let spacing = self.outer.placement.spacing;
        for gx in min_chunk.0.div_euclid(spacing)..=max_chunk.0.div_euclid(spacing) {
            for gz in min_chunk.1.div_euclid(spacing)..=max_chunk.1.div_euclid(spacing) {
                let Some((x, y, z, _)) = self.city(gx, gz) else {
                    continue;
                };
                let start_chunk = (x.div_euclid(16), z.div_euclid(16));
                if start_chunk.0 < min_chunk.0
                    || start_chunk.0 > max_chunk.0
                    || start_chunk.1 < min_chunk.1
                    || start_chunk.1 > max_chunk.1
                {
                    continue;
                }
                sites.push(mc_world::chunk::GeneratedStructureSite {
                    structure: Identifier::parse("minecraft:end_city").expect("static identifier"),
                    position: mc_world::BlockPos { x, y, z },
                    start_chunk,
                });
            }
        }
        sites.sort_unstable_by_key(|site| site.start_chunk);
        sites
    }

    fn noise_biome(&self, world_x: i32, _y: i32, world_z: i32) -> Option<Identifier> {
        Some(self.biome_at(world_x, world_z).clone())
    }

    fn generate(&self, pos: ChunkPos) -> Chunk {
        let mut chunk = Chunk::empty_with_geometry(
            pos,
            self.air,
            self.biome_at(pos.x * 16 + 8, pos.z * 16 + 8).clone(),
            self.geometry,
        );
        self.fill_biomes(&mut chunk);
        let central = (-8..8).contains(&pos.x) && (-8..8).contains(&pos.z);
        for lz in 0..16_u8 {
            let wz = pos.z * 16 + i32::from(lz);
            let row: [_; 16] = std::array::from_fn(|lx| {
                let wx = pos.x * 16 + lx as i32;
                if central {
                    island::central(self.seed, f64::from(wx), f64::from(wz))
                } else {
                    self.outer_column(wx, wz)
                }
            });
            for (lx, column) in row.into_iter().enumerate() {
                if let Some((bottom, top)) = column {
                    for y in bottom..=top {
                        chunk.set_block(lx as u8, y, lz, self.end_stone);
                    }
                    if !central && top >= 60 {
                        self.plant_chorus(&mut chunk, pos.x * 16 + lx as i32, top, wz);
                    }
                }
            }
        }
        if central {
            self.place_spikes(&mut chunk);
        } else {
            self.decorate_outer(&mut chunk);
            self.decorate_gateways(&mut chunk);
        }
        chunk.status = "minecraft:full".into();
        chunk.mark_dirty();
        chunk
    }
}

#[cfg(test)]
#[path = "end/tests.rs"]
mod tests;
