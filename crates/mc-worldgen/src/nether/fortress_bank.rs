//! Fit land to the quay inside the reserved footprint. These are rock banks,
//! not fortress pieces: the saved spawn volumes stop at the masonry.
use super::super::owns;
use super::{FOUNDATION, Plan};
use crate::nether::{NETHER_LAVA_LEVEL, NetherGenerator};
use mc_world::Chunk;

impl Plan {
    pub(in crate::nether::structures) fn grade_banks(
        &self,
        g: &NetherGenerator,
        chunk: &mut Chunk,
    ) {
        let quay = self.rooms[0];
        let gate = self.rooms[1];
        let low = gate.z + gate.r + 1;
        let high = quay.z + quay.r;
        // Even the shorter west wing extends to 29. Both slopes fit between
        // its outer edge and the quay, clear of gate, barbican and spans.
        let start = quay.r + 1;
        let end = 26;
        let run = end - start;
        for sign in [-1, 1] {
            let a = self.world([sign * start, quay.y, low]);
            let b = self.world([sign * end, quay.y, high]);
            let (ox, oz) = (16 * chunk.pos.x, 16 * chunk.pos.z);
            if a.x.max(b.x) < ox
                || a.x.min(b.x) > ox + 15
                || a.z.max(b.z) < oz
                || a.z.min(b.z) > oz + 15
            {
                continue;
            }
            // Fit to the *first untouched* column across the toe, not the
            // height of the roof or the uppermost cave. Over open lava, end
            // at the waterline. Through rock prefer the shallowest cut.
            let mut best = (i32::MAX, 0, 0);
            for z in low + 2..=high - 2 {
                let toe = self.world([sign * (end + 1), 0, z]);
                let profile = g.density_column(toe.x, toe.z);
                let rock = |y| NetherGenerator::solid(&profile, y);
                for y in (quay.y - run).max(NETHER_LAVA_LEVEL + 1)..=quay.y + run {
                    let buried = (1..=4).filter(|dy| rock(y + dy)).count() as i32;
                    let cost = if rock(y) {
                        (y - quay.y).abs()
                    } else {
                        32 + y - NETHER_LAVA_LEVEL
                    };
                    best = best.min((cost * 8 + 800 * buried + (z - quay.z).abs(), y, z));
                }
            }
            let (_, target, bend) = best;
            for i in 0..=run {
                let centre = quay.z + (bend - quay.z) * i / run;
                let level = quay.y + (target - quay.y) * i / run;
                for z in low..=high {
                    let p = self.world([sign * (start + i), level, z]);
                    if !owns(chunk, p) {
                        continue;
                    }
                    let d = (centre - z).abs();
                    let hash = g.hash(p.x.div_euclid(3), 0, p.z.div_euclid(3), 0x51554159);
                    if d > 3 + (hash % 3) as i32 {
                        continue;
                    }
                    // Three dry columns along the spine. Offset, irregular
                    // shoulders slope down toward the existing cave floor.
                    let lip = (d - 1).max(0);
                    let y = (level - lip * (lip + 1) / 2).max(NETHER_LAVA_LEVEL);
                    let x = (p.x - ox) as u8;
                    let z = (p.z - oz) as u8;
                    let surface = match hash % 5 {
                        0 => g.palette.blackstone,
                        1 | 2 => g.palette.basalt,
                        _ => g.netherrack,
                    };
                    chunk.set_block(x, y, z, surface);
                    for h in (FOUNDATION..y).rev() {
                        let block = chunk.get_block(x, h, z);
                        if block != Some(g.air) && block != Some(g.lava) {
                            break;
                        }
                        chunk.set_block(x, h, z, g.palette.basalt);
                    }
                    for h in y + 1..=level + 6 - lip {
                        chunk.set_block(x, h, z, g.air);
                    }
                }
            }
        }
    }
}
