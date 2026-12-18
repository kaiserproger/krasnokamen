use serde::{Deserialize, Serialize};

pub type Pos = [i32; 3];
pub const CYCLE: u64 = 40;
const HOPPER: u8 = 32;
const CAPACITOR: u8 = 16;
const COAL_ENERGY: u8 = 8;

/// A vein belongs to a geological district, not to an installation. Its address
/// never depends on the player, surface height, block states or plugin lifetime.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct Field(i32, i32);

pub struct Vein {
    pub center: Pos,
    pub resource: &'static str,
    pub capacity: u16,
}

impl Field {
    pub fn at([x, _, z]: Pos) -> Self {
        Self(x.div_euclid(32), z.div_euclid(32))
    }

    pub fn key(self) -> String {
        format!("seam-{}-{}", self.0, self.1)
    }

    pub fn vein(self) -> Vein {
        // Coordinate mixing is fixed across architectures and server restarts.
        // Leave room for a full three-block radius on every side of the lens.
        let mut n = (self.0 as u32 as u64) << 32 | self.1 as u32 as u64;
        n = n.wrapping_add(0x9e37_79b9_7f4a_7c15);
        n = (n ^ (n >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        n = (n ^ (n >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        n ^= n >> 31;
        let x = self.0 * 32 + 8 + (n & 15) as i32;
        let z = self.1 * 32 + 8 + ((n >> 4) & 15) as i32;
        let y = -12 - ((n >> 8) % 41) as i32;
        Vein {
            center: [x, y, z],
            resource: match y {
                ..=-45 => "minecraft:raw_gold",
                -44..=-25 => "minecraft:raw_iron",
                _ => "minecraft:raw_copper",
            },
            capacity: 24 + 2 * ((n >> 16) % 21) as u16,
        }
    }
}

impl Vein {
    pub fn reachable(&self, [x, y, z]: Pos) -> bool {
        let [cx, cy, cz] = self.center;
        (cy + 4..=cy + 192).contains(&y) && (x - cx).pow(2) + (z - cz).pow(2) <= 9
    }

    pub fn samples(&self) -> [Pos; 3] {
        let [x, y, z] = self.center;
        [[x, y - 2, z], [x, y, z], [x, y + 2, z]]
    }
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Rig {
    pub owner: String,
    /// Drill, one or more paid cable cells, then the dedicated dynamo.
    pub path: Vec<Pos>,
}

/// The whole economic decision fits in one CAS. In particular neither an
/// interrupted callback nor a replacement rig can separate ore from its debit.
#[derive(Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Mine {
    pub rig: Option<Rig>,
    pub remaining: u16,
    pub gravel: u8,
    pub coal: u8,
    pub charge: u8,
    pub next_cycle: u64,
}

impl Mine {
    pub fn new(vein: &Vein) -> Self {
        Self { remaining: vein.capacity, ..Self::default() }
    }

    pub fn due(&self, beat: u64) -> bool {
        self.rig.is_some()
            && beat >= self.next_cycle
            && (self.charge < CAPACITOR || (self.remaining > 0 && self.gravel < HOPPER))
    }

    /// Burn only on demand. The unused seven units stay with this dynamo.
    fn draw(&mut self) -> bool {
        if self.charge == 0 {
            if self.coal == 0 {
                return false;
            }
            self.coal -= 1;
            self.charge = COAL_ENERGY;
        }
        self.charge -= 1;
        true
    }

    /// No offline catch-up. A single observation can produce at most one
    /// stroke and one water impulse, even when ticks jump or a timer repeats.
    pub fn cycle(&mut self, tick: u64, flow: bool) -> bool {
        if tick < self.next_cycle {
            return false;
        }
        let before = self.charge;
        if flow {
            self.charge = (self.charge + 2).min(CAPACITOR);
        }
        if self.gravel < HOPPER && self.remaining > 0 && self.draw() {
            self.gravel += 1;
            self.remaining -= 1;
        } else if self.charge == before {
            return false;
        }
        self.next_cycle = tick + CYCLE;
        true
    }

    /// Hand sorting loses half the fraction. A powered separator recovers
    /// one raw unit per gravel instead, never more than was drilled.
    pub fn separate(&mut self, powered: bool) -> u8 {
        if !powered {
            let count = self.gravel / 2;
            self.gravel %= 2;
            return count;
        }
        let mut count = 0;
        while self.gravel > 0 && self.draw() {
            self.gravel -= 1;
            count += 1;
        }
        count
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn exhausted_seam_stays_empty_across_reinstallation_at_another_height() {
        let field = Field::at([-1, 70, -32]);
        let vein = field.vein();
        let [x, _, z] = vein.center;
        assert_eq!(Field::at([x + 3, 80, z]).key(), field.key());
        let mut mine = Mine::new(&vein);
        let mut recovered = 0;
        for cycle in 0..vein.capacity {
            let tick = CYCLE * u64::from(cycle);
            assert!(mine.cycle(tick, true));
            assert!(!mine.cycle(tick, true));
            recovered += u16::from(mine.separate(true));
        }
        let mut reopened: Mine = serde_json::from_slice(&serde_json::to_vec(&mine).unwrap()).unwrap();
        reopened.cycle(100_000, true);
        assert_eq!(recovered, vein.capacity);
        assert_eq!((reopened.remaining, reopened.separate(true)), (0, 0));
    }

    #[test]
    fn one_coal_pays_for_four_strokes_and_four_separations_not_a_fifth() {
        let mut mine = Mine { coal: 1, remaining: 20, ..Mine::default() };
        for i in 0..4 {
            assert!(mine.cycle(CYCLE * i, false));
        }
        assert_eq!(mine.separate(true), 4);
        assert!(!mine.cycle(10_000, false));
        assert_eq!((mine.coal, mine.charge, mine.remaining, mine.gravel), (0, 0, 16, 0));
    }
}
