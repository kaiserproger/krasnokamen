//! The same small growth plan is solved on both sides of a chunk boundary.
//! Plots partition world XZ, not chunks. A second layer in a plot needs a
//! separate natural opening; nothing depends on an already decorated neighbour.

use super::*;
use shape::Column;

mod shape;

const RADIUS: i32 = 4;
const SIDE: i32 = 2 * RADIUS + 1;
const AREA: usize = (SIDE * SIDE) as usize;
const CENTRE: usize = AREA / 2;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Kind {
    Fungus(usize),
    Lantern,
    Pendant,
}

struct Plan {
    kind: Kind,
    x: i32,
    y: i32,
    z: i32,
    columns: [Column; AREA],
}

impl NetherGenerator {
    pub(super) fn decorate_overhangs(&self, chunk: &mut Chunk, sites: &Sites) {
        let ox = chunk.pos.x * 16;
        let oz = chunk.pos.z * 16;
        for gx in ox.div_euclid(SIDE)..=(ox + 15).div_euclid(SIDE) {
            for gz in oz.div_euclid(SIDE)..=(oz + 15).div_euclid(SIDE) {
                let roll = self.hash(gx, 0, gz, 0x43414e4f5059);
                let choice = roll % 100;
                // Per 81 columns, before cave and clearance gates. Keep light
                // sources sparse even in multi-storey caves. The two glow forms
                // need one extra block of margin to keep their forks intact.
                let jitter = if choice < 24 { 1 } else { 2 };
                let offset = |n| RADIUS - jitter + (n % (2 * jitter + 1) as u64) as i32;
                let x = gx * SIDE + offset(roll >> 8);
                let z = gz * SIDE + offset(roll >> 16);
                if !(ox - RADIUS..=ox + 15 + RADIUS).contains(&x)
                    || !(oz - RADIUS..=oz + 15 + RADIUS).contains(&z)
                    || sites.contains(x, z)
                {
                    continue;
                }
                let biome = self.biome_index(x, z);
                let kind = match choice {
                    0..=11 => Kind::Pendant,
                    12..=23 if biome <= 2 => Kind::Lantern,
                    _ if matches!(biome, 1 | 2) => Kind::Fungus(biome - 1),
                    _ => continue,
                };
                let column = self.density_column(x, z);
                let mut floor = NETHER_LAVA_LEVEL - 1;
                for roof in NETHER_LAVA_LEVEL..=123 {
                    if !Self::solid(&column, roof) {
                        continue;
                    }
                    if roof - floor >= 10 {
                        let y = if kind == Kind::Pendant { roof } else { floor };
                        if (33..123).contains(&y) {
                            let mut plan = Plan {
                                kind,
                                x,
                                y,
                                z,
                                columns: [Column::default(); AREA],
                            };
                            plan.grow(self.hash(x, y, z, 0x52494253));
                            if plan.fit(self, chunk, sites) {
                                plan.paint(self, chunk);
                            }
                        }
                    }
                    floor = roof;
                }
            }
        }
    }
}

impl Plan {
    fn direction(&self) -> i32 {
        if self.kind == Kind::Pendant { -1 } else { 1 }
    }

    fn world(&self, i: usize) -> (i32, i32) {
        (
            self.x + i as i32 % SIDE - RADIUS,
            self.z + i as i32 / SIDE - RADIUS,
        )
    }

    fn supported(&self, g: &NetherGenerator, chunk: &Chunk) -> bool {
        // Remote anchors use the same immutable density and biome as the local
        // floor scan. Ores preserve solidity; structures reserve the entire site.
        let Some((x, z)) = local_cell(chunk, self.x, self.y, self.z) else {
            return true;
        };
        let Some(block) = chunk.get_block(x, self.y, z) else {
            return false;
        };
        let p = &g.palette;
        match self.kind {
            Kind::Fungus(k) => block == p.nylium[k],
            Kind::Lantern | Kind::Pendant => {
                block == g.netherrack
                    || p.exposed_ores.contains(&block)
                    || p.nylium.contains(&block)
                    || [p.blackstone, p.basalt, p.soul_soil, p.soul_sand].contains(&block)
            }
        }
    }

    fn fit(&mut self, g: &NetherGenerator, chunk: &Chunk, sites: &Sites) -> bool {
        if !self.supported(g, chunk) {
            return false;
        }
        let step = self.direction();
        let mut clipped = false;
        for i in 0..AREA {
            let proposed = self.columns[i].filled;
            if proposed == 0 {
                continue;
            }
            let (x, z) = self.world(i);
            // Test even the far tips before pruning for plots or headroom.
            // Dropping only the protected voxels leaves a severed crown.
            if sites.contains(x, z) {
                return false;
            }
            // Only the broad fungus lobes can reach the next plot.
            if x.div_euclid(SIDE) != self.x.div_euclid(SIDE)
                || z.div_euclid(SIDE) != self.z.div_euclid(SIDE)
            {
                self.columns[i].filled = 0;
                clipped = true;
                continue;
            }
            let local = local_cell(chunk, x, self.y, z);
            let remote = local.is_none().then(|| g.density_column(x, z));
            let air = |y| {
                (NETHER_LAVA_LEVEL..123).contains(&y)
                    && match local {
                        Some((lx, lz)) => chunk.get_block(lx, y, lz) == Some(g.air),
                        None => !NetherGenerator::solid(remote.as_ref().unwrap(), y),
                    }
            };
            let mut bits = proposed;
            while bits != 0 {
                let level = bits.trailing_zeros() as i32 + 1;
                let y = self.y + step * level;
                // Two clear blocks under every overhang. Only the stalk may
                // rise straight from ground. Keep treetops off the roof.
                if !air(y)
                    || (step > 0 && !air(y + 1))
                    || ((i != CENTRE || step < 0) && !(air(y - 1) && air(y - 2)))
                {
                    if i == CENTRE || !matches!(self.kind, Kind::Fungus(_)) {
                        return false;
                    }
                    self.columns[i].filled &= !(1 << (level - 1));
                    clipped = true;
                }
                bits &= bits - 1;
            }
        }
        if !clipped {
            return true;
        }
        self.keep_attached();
        // A rock face can take a bite out of a bell or sail, not leave a pole.
        let stride = SIDE as usize;
        let arms = [CENTRE - 1, CENTRE + 1, CENTRE - stride, CENTRE + stride];
        arms.into_iter()
            .filter(|&i| self.columns[i].wood & self.columns[i].filled != 0)
            .count()
            >= 2
            && self.columns.iter().filter(|c| c.filled != 0).count() >= 12
            && self.columns.iter().any(|c| c.light & c.filled != 0)
    }

    // Flood from the supporting face, through faces only. Work on one 16-bit
    // vertical run at a time, before the final chunk clip, including the halo.
    fn keep_attached(&mut self) {
        let mut reached = [0u16; AREA];
        reached[CENTRE] = 1;
        loop {
            let mut changed = false;
            for i in 0..AREA {
                let full = self.columns[i].filled;
                if full == reached[i] {
                    continue;
                }
                let n = SIDE as usize;
                let mut near = reached[i];
                if !i.is_multiple_of(n) {
                    near |= reached[i - 1];
                }
                if i % n != n - 1 {
                    near |= reached[i + 1];
                }
                if i >= n {
                    near |= reached[i - n];
                }
                if i + n < AREA {
                    near |= reached[i + n];
                }
                let mut here = near & full;
                loop {
                    let more = (here | (here << 1) | (here >> 1)) & full;
                    if more == here {
                        break;
                    }
                    here = more;
                }
                if here != reached[i] {
                    reached[i] = here;
                    changed = true;
                }
            }
            if !changed {
                break;
            }
        }
        for (c, mask) in self.columns.iter_mut().zip(reached) {
            c.filled = mask;
        }
    }

    fn paint(&self, g: &NetherGenerator, chunk: &mut Chunk) {
        let p = &g.palette;
        let (wood, crown, light) = match self.kind {
            Kind::Fungus(k) => (p.stems[k], p.wart[k], p.shroomlight),
            Kind::Lantern | Kind::Pendant => (p.lantern_wood, p.glowstone, p.glowstone),
        };
        for (i, c) in self.columns.iter().enumerate() {
            if c.filled == 0 {
                continue;
            }
            let (x, z) = self.world(i);
            let Some((x, z)) = local_cell(chunk, x, self.y, z) else {
                continue;
            };
            let mut bits = c.filled;
            while bits != 0 {
                let shift = bits.trailing_zeros();
                let state = if c.light & (1 << shift) != 0 {
                    light
                } else if c.wood & (1 << shift) != 0 {
                    wood
                } else {
                    crown
                };
                let y = self.y + self.direction() * (shift as i32 + 1);
                let _ = chunk.set_block(x, y, z, state);
                bits &= bits - 1;
            }
            if c.tassel != 0 {
                let bottom = self.y + c.filled.trailing_zeros() as i32 + 1;
                let length = i32::from(c.tassel).min(bottom - self.y - 2);
                g.vine(chunk, (x, bottom, z), 0, length);
            }
        }
    }
}

#[cfg(test)]
mod tests;
