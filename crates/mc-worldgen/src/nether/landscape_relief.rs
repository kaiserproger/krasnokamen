//! One plan-free rock profile per world column. Distances are in blocks;
//! the same zero crossings drive the fill, adjacent ore faces and plant anchors.

use super::*;

pub(super) struct Climate {
    pub biome: usize,
    interior: f64,
}

impl Climate {
    pub(super) fn at(seed: i64, x: f64, z: f64) -> Self {
        // Short, oblique folds break up long watershed boundaries. The margin
        // over the runner-up fades relief out on *both* sides of a biome seam.
        let fold = value_noise_2d((x - z) / 54.0, (x + z) / 54.0, seed ^ 0x464f4c44);
        let heat = value_noise_2d(x / 160.0, z / 160.0, seed ^ 0x54454d50) + 0.19 * fold;
        let wet = value_noise_2d(x / 160.0, z / 160.0, seed ^ 0x48554d49) - 0.16 * fold;
        let (biome, score, other) = if heat.abs() > wet.abs() {
            (if heat > 0.0 { 1 } else { 2 }, heat.abs(), wet.abs())
        } else {
            (if wet < 0.0 { 3 } else { 4 }, wet.abs(), heat.abs())
        };
        Self {
            biome: if score < 0.30 { 0 } else { biome },
            interior: ((score - other.max(0.30)) * 4.0).clamp(0.0, 1.0),
        }
    }
}

// The broad banks follow the zero contours of a field independent of the
// cavern folds. Their junctions make clearings; the cores of the intervening
// basins retain the old deep channels. This is continuous across biome seams.
pub(super) fn bank(seed: i64, x: f64, z: f64) -> f64 {
    let channel = value_noise_2d((x + z) / 32.0, (x - z) / 32.0, seed ^ 0x42414e4b);
    ((0.44 - channel.abs()) / 0.20).clamp(0.0, 1.0)
}

pub(super) struct Relief {
    pub biome: usize,
    bed: f64,
    bank: f64,
    vault: f64,
    fold_y: f64,
    half_width: f64,
    shelf: f64,
    crust: f64,
    u: f64,
    v: f64,
}

/// A subsurface basalt flow with occasional blackstone seams. The four
/// adjacent profiles keep the flow behind exposed walls even at chunk edges.
pub(super) struct Intrusion {
    mask: u128,
    stone: BlockStateId,
}

impl Relief {
    pub(super) fn at(g: &NetherGenerator, x: i32, z: i32) -> Self {
        let (x, z) = (f64::from(x), f64::from(z));
        let Climate { biome, interior } = Climate::at(g.seed, x, z);
        let (u, v) = (0.8 * x + 0.6 * z, 0.8 * z - 0.6 * x);
        let basin = value_noise_2d(u / 71.0, v / 71.0, g.seed ^ 0x42415349);
        let loft = value_noise_2d(x / 53.0, z / 53.0, g.seed ^ 0x4c4f4654);
        let spur = value_noise_2d(x / 21.0, z / 21.0, g.seed ^ 0x53505552);
        let crag = value_noise_2d(u / 9.0, v / 9.0, g.seed ^ 0x43524147);
        let shale = value_noise_2d(x / 3.5, z / 3.5, g.seed ^ 0x52494d);
        let mut rib =
            value_noise_2d(u / 39.0, v / 39.0, g.seed ^ 0x524942) + 0.34 * spur + 0.17 * crag;
        let mut bed = 36.0 + 20.0 * basin + 6.0 * spur + 1.8 * crag + 0.8 * shale;
        let mut vault = 101.0 + 15.0 * loft - 5.0 * spur - 5.0 * crag - 2.5 * shale;
        let mut fold_y = 62.0 + 17.0 * loft + 10.0 * basin + 3.0 * spur;
        match biome {
            // Raised crimson banks, split-level galleries above warped hollows.
            1 => bed += interior * (6.0 + 4.0 * spur),
            2 => {
                fold_y += 6.0 * interior;
                rib += 0.16 * interior;
                vault += 5.0 * interior;
            }
            // Long wind-scoured troughs with low dunes and high, open roofs.
            3 => {
                let dune = value_noise_2d(u / 36.0, v / 8.0, g.seed ^ 0x44554e45);
                bed += interior * (4.5 * dune - 3.5 - crag);
                vault += 8.0 * interior;
                rib -= 0.17 * interior;
            }
            // Offset benches of broken columns around pools; the same joints
            // extend downwards from the vault, not just up from dry land.
            4 => {
                let pipes = ((shale + 0.25 * spur).max(0.0) * 5.0).floor();
                bed += interior * (2.5 * pipes + 4.0 * crag - 4.5);
                vault -= interior * (3.0 * pipes + 5.0);
            }
            _ => {}
        }
        // An eroded rib first forms a shelf. Its thicker spine raises the
        // bed and lowers the vault until both galleries pinch shut at a pier.
        let pier = ((rib - 0.54) * 2.45).clamp(0.0, 1.0);
        bed += 24.0 * pier;
        // Deepen the channels without steepening the paths on the banks.
        bed -= (39.0 - bed).clamp(0.0, 17.0) * 0.32;
        // A slowly graded top, not the same horizontal plane everywhere.
        // Fade out against the high buttresses instead of cutting slots in them.
        let path = bank(g.seed, x, z);
        let bank = path * ((57.0 - bed) / 9.0).clamp(0.0, 1.0);
        let terrace = 42.0 + 6.0 * basin + 2.0 * loft;
        // Grade the high galleries independently. Leave the lower wind-cut
        // shelves ragged. Move only the upper face of a thick rib, so a
        // graded path does not fill the tunnel beneath it.
        let half_width = 18.0 * rib;
        let shelf = path
            * ((rib - 0.22) * 4.0).clamp(0.0, 1.0)
            * ((fold_y + half_width - 64.0) / 6.0).clamp(0.0, 1.0);
        let lift = (10.0 - half_width - 3.0 * spur) * shelf * 0.5;
        Self {
            biome,
            bed: lerp(bed.max(7.0), terrace, bank),
            bank,
            vault: (vault - 17.0 * pier).min(118.0),
            fold_y: fold_y + lift,
            half_width: half_width + lift,
            shelf,
            crust: crag + 0.45 * shale,
            u: u / 13.0,
            v: v / 13.0,
        }
    }

    pub(super) fn density(&self, seed: i64, y: f64) -> f64 {
        let bed = self.bed - y;
        let fold = self.half_width - (y - self.fold_y).abs();
        let rock = bed.max(y - self.vault).max(fold);
        // Chip only the faces. Deep rock and long spans of open air don't
        // need a 3-D sample. Taper continuously into the untouched distance.
        if rock.abs() >= 8.0 {
            return rock;
        }
        let weathering = if bed >= rock {
            1.0 - self.bank
        } else if y >= self.fold_y && fold >= rock {
            1.0 - self.shelf
        } else {
            1.0
        };
        if weathering == 0.0 {
            return rock;
        }
        let cut = value_noise_3d(self.u, y / 11.0, self.v, seed ^ 0x43415645);
        rock + (8.0 - rock.abs()) * 0.40 * weathering * cut
    }

    pub(super) fn column(&self, seed: i64) -> [f64; 17] {
        std::array::from_fn(|i| self.density(seed, (i * 8) as f64))
    }

    pub(super) fn solid_mask(&self, seed: i64) -> u128 {
        let column = self.column(seed);
        let mut mask = 1 | (u128::MAX << (NETHER_CEILING_Y - NETHER_CEILING_BAND));
        for (band, samples) in column.windows(2).enumerate() {
            let y = band * 8;
            // Only a zero crossing can change material inside a linear band.
            if (samples[0] > 0.0) == (samples[1] > 0.0) {
                if samples[0] > 0.0 {
                    mask |= 0xff << y;
                }
            } else {
                for level in y..y + 8 {
                    mask |= u128::from(NetherGenerator::solid(&column, level as i32)) << level;
                }
            }
        }
        mask
    }

    pub(super) fn intrusion(
        &self,
        g: &NetherGenerator,
        side: impl Fn(i32, i32) -> u128,
    ) -> Option<Intrusion> {
        if self.biome != 4 {
            return None;
        }
        // Broad feeder zones penetrate the lower beds and taper beneath the
        // cap. Colder gaps leave continuous seams of the original host rock.
        let melt = value_noise_2d(self.u, self.v, g.seed ^ 0x4d454c54);
        if melt < -0.35 {
            return None;
        }
        let bottom = (11.0 - 8.0 * melt) as i32;
        let top = (115.0 + 12.0 * melt) as i32;
        let layers = (u128::MAX << bottom) & (u128::MAX >> (127 - top));
        Some(Intrusion {
            mask: layers & side(1, 0) & side(-1, 0) & side(0, 1) & side(0, -1),
            stone: if self.crust < -0.68 {
                g.palette.blackstone
            } else {
                g.palette.basalt
            },
        })
    }

    pub(super) fn rock(
        &self,
        g: &NetherGenerator,
        y: i32,
        depth: i32,
        underside: bool,
        intrusion: Option<&Intrusion>,
    ) -> BlockStateId {
        let p = &g.palette;
        // Keep the hot fringe below dry anchors. Every exposed forest floor
        // from Y=33 upwards must be reliable nylium for the canopy pass.
        if (NETHER_LAVA_LEVEL - 3..=NETHER_LAVA_LEVEL).contains(&y) && depth <= 1 {
            if self.crust > 0.54 {
                return p.magma;
            }
            if self.crust > -0.20 && self.biome != 3 {
                return p.blackstone;
            }
        }
        // Scoured cuts expose the parent rock through the soil and basalt.
        // The ordinary mineral passes still decide where a vein actually is.
        if matches!(self.biome, 3 | 4)
            && (34..=90).contains(&y)
            && self.bank > 0.0
            && self.crust < -0.25
        {
            return g.netherrack;
        }
        match self.biome {
            1 | 2 if depth == 0 && y >= NETHER_LAVA_LEVEL => p.nylium[self.biome - 1],
            3 if depth <= 2 || underside => {
                if self.crust > 0.05 && depth <= 1 {
                    p.soul_sand
                } else {
                    p.soul_soil
                }
            }
            4 if depth <= 4 || underside => {
                if depth == 0 || self.crust > 0.22 {
                    p.basalt
                } else {
                    p.blackstone
                }
            }
            4 => intrusion
                .filter(|flow| flow.mask & (1 << y) != 0)
                .map_or(g.netherrack, |flow| flow.stone),
            _ => g.netherrack,
        }
    }
}
