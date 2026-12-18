use super::*;
use crate::noise::{lerp, value_noise_2d, value_noise_3d};
use mc_world::{BiomeSection, PackedBitArray};

pub(super) const BIOMES: [&str; 5] = [
    "minecraft:nether_wastes",
    "minecraft:crimson_forest",
    "minecraft:warped_forest",
    "minecraft:soul_sand_valley",
    "minecraft:basalt_deltas",
];

pub(super) struct Palette {
    pub soul_sand: BlockStateId,
    pub soul_soil: BlockStateId,
    pub basalt: BlockStateId,
    pub blackstone: BlockStateId,
    pub magma: BlockStateId,
    pub nylium: [BlockStateId; 2],
    pub stems: [BlockStateId; 2],
    pub wart: [BlockStateId; 2],
    pub fungi: [BlockStateId; 2],
    pub roots: [BlockStateId; 2],
    pub shroomlight: BlockStateId,
    pub glowstone: BlockStateId,
    pub sprouts: BlockStateId,
    pub vines: [BlockStateId; 2],
    vine_bodies: [BlockStateId; 2],
    lantern_wood: BlockStateId,
    exposed_ores: [BlockStateId; 2],
}

impl Palette {
    pub fn load(registry: &BlockRegistry) -> Result<Self, NetherGeneratorError> {
        let b = |name| try_resolve(registry, name);
        Ok(Self {
            soul_sand: b("minecraft:soul_sand")?,
            soul_soil: b("minecraft:soul_soil")?,
            basalt: b("minecraft:basalt")?,
            blackstone: b("minecraft:blackstone")?,
            magma: b("minecraft:magma_block")?,
            nylium: [
                b("minecraft:crimson_nylium")?,
                b("minecraft:warped_nylium")?,
            ],
            stems: [b("minecraft:crimson_stem")?, b("minecraft:warped_stem")?],
            wart: [
                b("minecraft:nether_wart_block")?,
                b("minecraft:warped_wart_block")?,
            ],
            fungi: [
                b("minecraft:crimson_fungus")?,
                b("minecraft:warped_fungus")?,
            ],
            roots: [b("minecraft:crimson_roots")?, b("minecraft:warped_roots")?],
            shroomlight: b("minecraft:shroomlight")?,
            glowstone: b("minecraft:glowstone")?,
            sprouts: b("minecraft:nether_sprouts")?,
            vines: [
                b("minecraft:weeping_vines")?,
                b("minecraft:twisting_vines")?,
            ],
            vine_bodies: [
                b("minecraft:weeping_vines_plant")?,
                b("minecraft:twisting_vines_plant")?,
            ],
            lantern_wood: b("minecraft:warped_hyphae")?,
            exposed_ores: [
                b("minecraft:nether_quartz_ore")?,
                b("minecraft:nether_gold_ore")?,
            ],
        })
    }
}

impl NetherGenerator {
    pub(super) fn hash(&self, x: i32, y: i32, z: i32, salt: u64) -> u64 {
        splitmix64(
            (self.seed as u64)
                ^ (x as u64).wrapping_mul(0x9e3779b97f4a7c15)
                ^ (z as u64).wrapping_mul(0xbf58476d1ce4e5b9)
                ^ (y as u64).wrapping_mul(0x94d049bb133111eb)
                ^ salt,
        )
    }
}

#[path = "landscape_relief.rs"]
mod relief;

impl NetherGenerator {
    pub(super) fn biome_index(&self, x: i32, z: i32) -> usize {
        relief::Climate::at(self.seed, f64::from(x), f64::from(z)).biome
    }

    pub(super) fn density_column(&self, x: i32, z: i32) -> [f64; 17] {
        relief::Relief::at(self, x, z).column(self.seed)
    }

    pub(super) fn solid_at(&self, x: i32, y: i32, z: i32) -> bool {
        if !(1..123).contains(&y) {
            return true;
        }
        let profile = relief::Relief::at(self, x, z);
        let base = f64::from(y / 8 * 8);
        lerp(
            profile.density(self.seed, base),
            profile.density(self.seed, base + 8.0),
            f64::from(y % 8) / 8.0,
        ) > 0.0
    }

    pub(super) fn solid(column: &[f64; 17], y: i32) -> bool {
        if !(1..123).contains(&y) {
            return true;
        }
        let i = y as usize / 8;
        lerp(column[i], column[i + 1], (y % 8) as f64 / 8.0) > 0.0
    }

    pub(super) fn floor(&self, x: i32, z: i32) -> Option<i32> {
        let column = self.density_column(x, z);
        (33..90)
            .rev()
            .find(|&y| Self::solid(&column, y) && !(1..=10).any(|dy| Self::solid(&column, y + dy)))
    }

    pub(super) fn fill_landscape(&self, chunk: &mut Chunk) {
        // Start rock-dominated sections in single-state storage. The middle
        // galleries start empty; only deviations need individual palette writes.
        for section in [0, 1, 6, 7] {
            chunk.sections[section] = mc_world::ChunkSection::filled(self.netherrack, self.air);
        }
        // World-space columns are independent. Resolve them before applying
        // any material rules: delta intrusions also need the four side masks.
        let ox = chunk.pos.x * 16;
        let oz = chunk.pos.z * 16;
        let profiles: [_; 256] = std::array::from_fn(|i| {
            relief::Relief::at(self, ox + i as i32 % 16, oz + i as i32 / 16)
        });
        let masks = profiles.each_ref().map(|p| p.solid_mask(self.seed));
        let mut quarts = [0; 16];
        for z in 0..16u8 {
            let wz = oz + i32::from(z);
            for x in 0..16u8 {
                let wx = ox + i32::from(x);
                let index = usize::from(z * 16 + x);
                let profile = &profiles[index];
                if x % 4 == 2 && z % 4 == 2 {
                    quarts[usize::from(z / 4 * 4 + x / 4)] = profile.biome;
                }
                let solid = masks[index];
                let intrusion = profile.intrusion(self, |dx, dz| {
                    if let Some((lx, lz)) = local_cell(chunk, wx + dx, 1, wz + dz) {
                        masks[usize::from(lz * 16 + lx)]
                    } else {
                        relief::Relief::at(self, wx + dx, wz + dz).solid_mask(self.seed)
                    }
                });
                let mut depth = NETHER_CEILING_BAND + 1;
                for y in (0..=NETHER_CEILING_Y).rev() {
                    let state = if y == 0 || (y >= 123 && self.ceiling_is_bedrock(wx, y, wz)) {
                        self.bedrock
                    } else if y >= 123 {
                        self.netherrack
                    } else if solid & (1 << y) != 0 {
                        let underside = solid & (1 << (y - 1)) == 0;
                        let rock = profile.rock(self, y, depth, underside, intrusion.as_ref());
                        depth += 1;
                        rock
                    } else {
                        depth = 0;
                        if y < NETHER_LAVA_LEVEL {
                            self.lava
                        } else {
                            self.air
                        }
                    };
                    let initial = if (32..96).contains(&y) {
                        self.air
                    } else {
                        self.netherrack
                    };
                    if state != initial {
                        let _ = chunk.set_block(x, y, z, state);
                    }
                }
            }
        }
        // The column climate is shared by every height, including above the cap.
        let section = if quarts.iter().all(|&b| b == quarts[0]) {
            BiomeSection::filled(self.biomes[quarts[0]].clone())
        } else {
            let mut indices = PackedBitArray::zeroed(3, 64);
            for i in 0..64 {
                indices.set(i, quarts[i % 16] as u32);
            }
            BiomeSection::from_indirect(self.biomes.to_vec(), indices)
        };
        chunk.biomes.fill(section);
    }

    // Include structure approaches and cleared air, not just their solid walls.
    // A plan can touch this chunk at one tip and a reservation at the opposite
    // tip: the caller supplies inclusive world rectangles with an eight-block halo.
    pub(super) fn decorate_reserved(&self, chunk: &mut Chunk, reserved: &[Reservation]) {
        let sites = Sites::new(chunk.pos, reserved);
        self.decorate_overhangs(chunk, &sites);
        for x in 0..16u8 {
            let wx = chunk.pos.x * 16 + i32::from(x);
            for z in 0..16u8 {
                let wz = chunk.pos.z * 16 + i32::from(z);
                if sites.contains(wx, wz) {
                    continue;
                }
                let biome = self.biome_index(wx, wz);
                let ground = match biome {
                    1 | 2 => self.palette.nylium[biome - 1],
                    4 => self.palette.basalt,
                    _ => continue,
                };
                // Descending so a new basalt tip cannot seed another spike.
                for y in (33..117).rev() {
                    if chunk.get_block(x, y, z) != Some(ground)
                        || chunk.get_block(x, y + 1, z) != Some(self.air)
                    {
                        continue;
                    }
                    // Only clear the open spine. Retain cover on thin ledges
                    // and in sheltered pockets beneath the next overhang.
                    if matches!(y, 34..=50 | 64..=90)
                        && relief::bank(self.seed, f64::from(wx), f64::from(wz)) >= 1.0
                        && chunk.get_block(x, y - 1, z) != Some(self.air)
                        && (2..=4).all(|dy| chunk.get_block(x, y + dy, z) == Some(self.air))
                    {
                        continue;
                    }
                    let hash = self.hash(wx, y, wz, 0x504c414e54);
                    if biome != 4 {
                        let state = match hash % 13 {
                            0 if (hash >> 8).is_multiple_of(11) => self.palette.fungi[2 - biome],
                            0 => self.palette.fungi[biome - 1],
                            1..=4 => self.palette.roots[biome - 1],
                            5 if biome == 2 => self.palette.sprouts,
                            6 if biome == 2 => {
                                self.vine(chunk, (x, y, z), 1, 1 + ((hash >> 12) & 3) as i32);
                                continue;
                            }
                            _ => continue,
                        };
                        let _ = chunk.set_block(x, y + 1, z, state);
                    } else if hash.is_multiple_of(5) {
                        self.basalt_spike(chunk, x, y, z, 2 + (hash % 6) as i32);
                    } else if y < 38 && hash.is_multiple_of(3) {
                        let _ = chunk.set_block(x, y, z, self.palette.magma);
                    }
                }
            }
        }
    }

    fn basalt_spike(&self, chunk: &mut Chunk, x: u8, y: i32, z: u8, limit: i32) {
        // Stop at the first obstacle. Leave two blocks of clearance if it
        // is a pendant or a forest branch crossing the biome seam.
        let p = &self.palette;
        let mut height = limit;
        for dy in 1..=limit + 2 {
            let b = chunk
                .get_block(x, y + dy, z)
                .expect("Nether spike headroom");
            if b != self.air {
                let canopy = p.stems.contains(&b)
                    || p.wart.contains(&b)
                    || [p.shroomlight, p.glowstone, p.lantern_wood, p.vines[0]].contains(&b);
                height = limit.min(dy - 1 - if canopy { 2 } else { 0 });
                break;
            }
        }
        for dy in 1..=height {
            let _ = chunk.set_block(x, y + dy, z, p.basalt);
        }
    }

    fn vine(&self, chunk: &mut Chunk, (x, y, z): (u8, i32, u8), kind: usize, limit: i32) {
        let step = if kind == 0 { -1 } else { 1 };
        // Do not weld a twisting vine to a hanging tassel or a lower canopy
        // to a ledge. The open interval is shared by both growth directions.
        let gap = (1..=limit + 2)
            .take_while(|i| chunk.get_block(x, y + step * i, z) == Some(self.air))
            .count() as i32;
        let len = gap - 2;
        for i in 1..=len {
            let state = if i == len {
                self.palette.vines[kind]
            } else {
                self.palette.vine_bodies[kind]
            };
            let _ = chunk.set_block(x, y + step * i, z, state);
        }
    }
}

mod canopy;

type Reservation = ([i32; 2], [i32; 2]);

// A plot spans at most eight blocks between its farthest occupied columns.
// Rasterize only the caller's actual footprints, not their query halo.
struct Sites {
    x: i32,
    z: i32,
    rows: [u32; 32],
}

impl Sites {
    fn new(pos: ChunkPos, reserved: &[Reservation]) -> Self {
        let x = pos.x * 16 - 8;
        let z = pos.z * 16 - 8;
        let mut rows = [0; 32];
        for &([x0, z0], [x1, z1]) in reserved {
            let left = x0.max(x);
            let right = x1.min(x + 31);
            if left > right {
                continue;
            }
            let bits = (u32::MAX << (left - x)) & (u32::MAX >> (x + 31 - right));
            for wz in z0.max(z)..=z1.min(z + 31) {
                rows[(wz - z) as usize] |= bits;
            }
        }
        Self { x, z, rows }
    }

    fn contains(&self, x: i32, z: i32) -> bool {
        self.rows[(z - self.z) as usize] & (1 << (x - self.x)) != 0
    }
}

fn local_cell(chunk: &Chunk, x: i32, y: i32, z: i32) -> Option<(u8, u8)> {
    (x.div_euclid(16) == chunk.pos.x && z.div_euclid(16) == chunk.pos.z && (1..123).contains(&y))
        .then_some((x.rem_euclid(16) as u8, z.rem_euclid(16) as u8))
}

pub(super) fn put(chunk: &mut Chunk, x: i32, y: i32, z: i32, block: BlockStateId) {
    if let Some((x, z)) = local_cell(chunk, x, y, z) {
        let _ = chunk.set_block(x, y, z, block);
    }
}
