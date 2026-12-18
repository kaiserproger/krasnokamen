//! One layout for initial terrain, crystal membership and fight rebuilds.
use crate::vanilla_features::{LegacyRandom, RandomSource};

/// Java floor(42·cos/sin(2·(−π + π/10·i))). Keep the exact cells for
/// imported fights; rounded coordinates and the Mth sine table both differ.
pub const CENTERS: [(i32, i32); 10] = [
    (42, 0),
    (33, 24),
    (12, 39),
    (-13, 39),
    (-34, 24),
    (-42, -1),
    (-34, -25),
    (-13, -40),
    (12, -40),
    (33, -25),
];

/// Inside the continuous stone band across even the widest footprint. Keep
/// the native shafts embedded without piercing the suspended island below.
pub const FOOTING_Y: i32 = 54;

#[derive(Clone, Copy)]
pub struct Spike {
    pub x: i32,
    pub z: i32,
    pub cap_y: i32,
    pub radius: i32,
    pub guarded: bool,
}

impl Spike {
    #[must_use]
    pub fn crystal(self) -> [f64; 3] {
        [
            f64::from(self.x) + 0.5,
            f64::from(self.cap_y + 1),
            f64::from(self.z) + 0.5,
        ]
    }

    /// World coordinates, including the narrow diagonal shoulders.
    pub fn columns(self) -> impl Iterator<Item = (i32, i32)> {
        let r = self.radius;
        (-r..=r).flat_map(move |dx| {
            (-r..=r)
                .filter(move |&dz| dx * dx + dz * dz <= r * r + 1)
                .map(move |dz| (self.x + dx, self.z + dz))
        })
    }
}

#[must_use]
pub fn ring(seed: i64) -> [Spike; CENTERS.len()] {
    let mut ranks: [i32; CENTERS.len()] = std::array::from_fn(|i| i as i32);
    let key = LegacyRandom::new(seed).next_long() & 65535;
    crate::village::solver::shuffle(&mut ranks, &mut LegacyRandom::new(key));
    std::array::from_fn(|index| {
        let (x, z) = CENTERS[index];
        let rank = ranks[index];
        Spike {
            x,
            z,
            cap_y: 76 + rank * 3,
            radius: 2 + rank / 3,
            guarded: matches!(rank, 1 | 2),
        }
    })
}
