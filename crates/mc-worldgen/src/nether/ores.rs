//! Chunk-local projection of world-space mineral deposits.

use super::*;
use crate::vanilla_features::{LegacyRandom, RandomSource};
use shape::Shape;

mod data;
mod shape;

pub(super) struct OrePass {
    state: BlockStateId,
    hosts: Vec<BlockStateId>,
    biomes: [bool; 5],
    count: u32,
    min: i32,
    max: i32,
    triangular: bool,
    size: i32,
    shape: Shape,
    buried: bool,
}

impl OrePass {
    fn height(&self, rng: &mut LegacyRandom) -> i32 {
        let range = self.max - self.min;
        self.min
            + if self.triangular {
                rng.next_int_bounded(range / 2 + 1) + rng.next_int_bounded((range + 1) / 2 + 1)
            } else {
                rng.next_int_bounded(range + 1)
            }
    }
}

impl NetherGenerator {
    pub(super) fn apply_ores(&self, chunk: &mut Chunk) {
        // Within one pass overlaps are idempotent. Between passes the earlier
        // host replacement wins, so resolve eligibility against current rock.
        for (index, ore) in self.ores.iter().enumerate() {
            let sites = self.ore_sites(chunk.pos, index, ore);
            for (i, mut levels) in sites.into_iter().enumerate() {
                let (x, z) = ((i % 16) as u8, (i / 16) as u8);
                while levels != 0 {
                    let y = levels.trailing_zeros() as i32;
                    levels &= levels - 1;
                    let block = chunk.get_block(x, y, z).expect("Nether ore height");
                    if ore.hosts.contains(&block)
                        && !(ore.buried && self.exposed(chunk, i32::from(x), y, i32::from(z)))
                    {
                        let _ = chunk.set_block(x, y, z, ore.state);
                    }
                }
            }
        }
    }

    fn ore_sites(&self, pos: ChunkPos, index: usize, ore: &OrePass) -> [u128; 256] {
        let mut sites = [0u128; 256];
        let reach = ore.shape.reach(ore.size);
        let relevant = -reach..16 + reach;
        let unrestricted = ore.biomes.iter().all(|&b| b);
        let stream = self.hash(0, index as i32, 0, 0x4f5245);
        for dx in -1..=1 {
            for dz in -1..=1 {
                // Pack signed coordinates losslessly: XOR of odd products
                // aliases opposite chunks (-x,-z) and (x,z).
                let source =
                    (u64::from((pos.x + dx) as u32) << 32) | u64::from((pos.z + dz) as u32);
                let key = splitmix64(stream ^ source);
                for attempt in 0..ore.count {
                    // Cull distant anchors before climate and shape draws.
                    let bits = splitmix64(key.wrapping_add(u64::from(attempt)));
                    let x = 16 * dx + (bits & 15) as i32;
                    let z = 16 * dz + ((bits >> 4) & 15) as i32;
                    if !relevant.contains(&x) || !relevant.contains(&z) {
                        continue;
                    }
                    if !unrestricted
                        && !ore.biomes[self.biome_index(pos.x * 16 + x, pos.z * 16 + z)]
                    {
                        continue;
                    }
                    let mut rng = LegacyRandom::new((bits >> 8) as i64);
                    let y = ore.height(&mut rng);
                    ore.grow(&mut rng, |i, j, k| {
                        let (lx, ly, lz) = (x + i, y + j, z + k);
                        if (0..16).contains(&lx)
                            && (0..16).contains(&lz)
                            && (1..NETHER_CEILING_Y - NETHER_CEILING_BAND).contains(&ly)
                        {
                            sites[(lz * 16 + lx) as usize] |= 1 << ly;
                        }
                    });
                }
            }
        }
        sites
    }

    fn exposed(&self, chunk: &Chunk, x: i32, y: i32, z: i32) -> bool {
        // Keep all six faces solid even below sea level. Ore replacement
        // preserves solidity; only a seam needs the immutable neighbour field.
        let open = |x: i32, y: i32, z: i32| {
            if (0..16).contains(&x) && (0..16).contains(&z) {
                let b = chunk
                    .get_block(x as u8, y, z as u8)
                    .expect("Nether ore face");
                b == self.air || b == self.lava
            } else {
                !self.solid_at(chunk.pos.x * 16 + x, y, chunk.pos.z * 16 + z)
            }
        };
        open(x, y - 1, z)
            || open(x, y + 1, z)
            || open(x - 1, y, z)
            || open(x + 1, y, z)
            || open(x, y, z - 1)
            || open(x, y, z + 1)
    }
}
