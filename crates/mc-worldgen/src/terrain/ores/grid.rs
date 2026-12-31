//! Pure ore admission on the 4-block anchor grid. Neighbours share cell
//! columns, not biome, exposure or replacement decisions. A bit belongs to
//! one (rule, cell_y); the consumer transposes it back to z/x order.

use std::sync::{Mutex, TryLockError};

use super::*;

// The halo is at most one cell on each side of the four interior cells.
// Small veins can reach in from +x/+z but not from the negative margins.
const EDGE: i32 = ORE_ANCHOR_CELL_EDGE;
const SIDE: usize = 6;
const ALL: u64 = (1 << (SIDE * SIDE)) - 1;
const INNER: u64 = ALL & !(0b11_1111 | (ALL / 0b11_1111));
const _: () = assert!(EDGE == 4 && ORE_VEIN_RADIUS == EDGE);

// Include the two halo lanes of a 16-chunk front. Omitting them aliases
// opposite margins and also evicts whole fronts on power-of-two moves.
const STRIDE: usize = 16 * (16 / EDGE as usize) + 2;
type Stripe = std::sync::OnceLock<Box<[Mutex<Column>]>>;

// A shared decision saves one hash on the second reader but rehashes each
// occupied cell for its slot. At >= half occupancy, test and draw together.
fn screened(denominator: u64) -> bool {
    denominator > 2 * ORE_ANCHOR_CELL_VOLUME
}

struct Pass {
    rule: usize,
    size: usize,
    min_y: i32,
    max_y: i32,
    cells: u64,
    start: usize,
}

struct Test {
    top: i32,
    cell_y: i32,
    rule: usize,
    row: usize,
}

#[derive(Default)]
struct Column {
    key: [i32; 2],
    covered: [usize; 2],
    occupied: Box<[u64]>,
}

pub(in crate::terrain) struct AnchorGrid {
    passes: Vec<Pass>,
    denominators: Vec<u64>,
    // Two height prefixes: all 36 cells, then the 25 non-negative cells.
    tests: [Vec<Test>; 2],
    stripes: Box<[Stripe]>,
}

fn salt(rule: usize) -> u64 {
    0x0AE0_0000 ^ rule as u64
}

impl AnchorGrid {
    pub(super) fn new(generator: &TerrainGenerator) -> Self {
        let mut passes = Vec::new();
        let mut denominators = Vec::new();
        let mut tests = [Vec::new(), Vec::new()];
        for (index, rule) in generator.ores.rules().iter().enumerate() {
            let min_y = rule.y.min.max(generator.geometry.min_y() + 1);
            let max_y = rule.y.max.min(generator.geometry.max_y() - 1);
            if min_y > max_y {
                continue;
            }
            let size = (rule.size as usize).clamp(1, MAX_ORE_VEIN_SIZE);
            let reach = ore_veins::AnchorBounds::new(0, 0, 0, size);
            let inner = *reach.x.start() == 0;
            passes.push(Pass {
                rule: index,
                size,
                min_y,
                max_y,
                cells: if inner { INNER } else { ALL },
                start: denominators.len(),
            });
            for cell_y in min_y.div_euclid(EDGE)..=max_y.div_euclid(EDGE) {
                let bottom = cell_y * EDGE;
                let spacing = rule.spacing.at_y(bottom + EDGE / 2, rule.y).max(1);
                let denominator = spacing.saturating_mul(size as u64);
                if screened(denominator) {
                    tests[usize::from(inner)].push(Test {
                        top: min_y.max(bottom).saturating_sub(reach.max_y),
                        cell_y,
                        rule: index,
                        row: denominators.len(),
                    });
                }
                denominators.push(denominator);
            }
        }
        for group in &mut tests {
            group.sort_unstable_by_key(|test| test.top);
        }
        let stripes = if tests.iter().all(Vec::is_empty) {
            0
        } else {
            STRIDE
        };
        Self {
            passes,
            denominators,
            tests,
            stripes: (0..stripes).map(|_| Stripe::new()).collect(),
        }
    }

    fn project(&self, seed: i64, origin: [i32; 2], top: i32, rows: &mut [u64]) {
        let required = self
            .tests
            .each_ref()
            .map(|list| list.partition_point(|t| t.top <= top));
        if required == [0; 2] {
            return;
        }
        for dz in 0..SIDE {
            let z = origin[1] + dz as i32;
            let stripe = self.stripe(z);
            for dx in 0..SIDE {
                let bit = 1_u64 << (dz * SIDE + dx);
                let x = origin[0] + dx as i32;
                let slot = x.rem_euclid(STRIDE as i32) as usize;
                // A racing generator can calculate the pure answers itself. No
                // waits or locks survive into the ordered effects below.
                let mut private = Column::default();
                let mut lock;
                let column = match stripe[slot].try_lock() {
                    Ok(guard) => {
                        lock = guard;
                        &mut *lock
                    }
                    Err(TryLockError::WouldBlock) => &mut private,
                    Err(TryLockError::Poisoned(_)) => panic!("poisoned ore grid cell {x},{z}"),
                };
                if column.key != [x, z] {
                    column.key = [x, z];
                    column.covered = [0; 2];
                    column.occupied.fill(0);
                }
                for (group, &end) in required.iter().enumerate() {
                    let start = column.covered[group];
                    if end <= start || (group == 1 && bit & INNER == 0) {
                        continue;
                    }
                    for test in &self.tests[group][start..end] {
                        let hash = feature_hash(seed, x, test.cell_y, z, salt(test.rule));
                        if hash.rotate_left(29) % self.denominators[test.row]
                            < ORE_ANCHOR_CELL_VOLUME
                        {
                            if column.occupied.is_empty() {
                                column.occupied =
                                    vec![0; rows.len().div_ceil(64)].into_boxed_slice();
                            }
                            column.occupied[test.row / 64] |= 1 << (test.row % 64);
                        }
                    }
                    column.covered[group] = end;
                }
                for (word, &hits) in column.occupied.iter().enumerate() {
                    let mut remaining = hits;
                    while remaining != 0 {
                        rows[word * 64 + remaining.trailing_zeros() as usize] |= bit;
                        remaining &= remaining - 1;
                    }
                }
            }
        }
    }

    fn stripe(&self, z: i32) -> &[Mutex<Column>] {
        self.stripes[z.rem_euclid(STRIDE as i32) as usize]
            .get_or_init(|| (0..STRIDE).map(|_| Mutex::default()).collect())
    }

    pub(super) fn visit(
        &self,
        seed: i64,
        pos: ChunkPos,
        top: i32,
        mut emit: impl FnMut(usize, usize, [i32; 3], u64),
    ) {
        let origin = [pos.x * 4 - 1, pos.z * 4 - 1];
        let mut rows = vec![0; self.denominators.len()];
        self.project(seed, origin, top, &mut rows);
        for pass in &self.passes {
            // Even hot columns may have paid for a taller or wider consumer.
            // Restore this chunk's exact clipping before any external query.
            let bounds = ore_veins::AnchorBounds::new(
                i64::from(pos.x) * 16,
                i64::from(pos.z) * 16,
                top,
                pass.size,
            );
            let max_y = pass.max_y.min(bounds.max_y);
            if pass.min_y > max_y {
                continue;
            }
            let first = pass.min_y.div_euclid(EDGE);
            for cell_y in first..=max_y.div_euclid(EDGE) {
                let row = pass.start + (cell_y - first) as usize;
                let denominator = self.denominators[row];
                let sparse = screened(denominator);
                let mut live = if sparse {
                    rows[row] & pass.cells
                } else {
                    pass.cells
                };
                while live != 0 {
                    let lane = live.trailing_zeros() as usize;
                    live &= live - 1;
                    let x = origin[0] + (lane % SIDE) as i32;
                    let z = origin[1] + (lane / SIDE) as i32;
                    let hash = feature_hash(seed, x, cell_y, z, salt(pass.rule));
                    let count = if sparse {
                        1
                    } else {
                        let guaranteed = ORE_ANCHOR_CELL_VOLUME / denominator;
                        let remainder = ORE_ANCHOR_CELL_VOLUME % denominator;
                        let extra = u64::from(
                            remainder != 0 && hash.rotate_left(29) % denominator < remainder,
                        );
                        (guaranteed + extra).min(MAX_ORE_ANCHORS_PER_CELL as u64) as usize
                    };
                    if count == 0 {
                        continue;
                    }
                    let start = (hash & 63) as usize;
                    let step = ((hash >> 6) & 31) as usize * 2 + 1;
                    for slot in 0..count {
                        let i = (start + slot * step) & 63;
                        let ax = i64::from(x) * 4 + (i & 3) as i64;
                        let az = i64::from(z) * 4 + ((i >> 2) & 3) as i64;
                        let ay = cell_y * 4 + ((i >> 4) & 3) as i32;
                        if !(pass.min_y..=max_y).contains(&ay)
                            || !bounds.x.contains(&ax)
                            || !bounds.z.contains(&az)
                        {
                            continue;
                        }
                        if let (Ok(ax), Ok(az)) = (i32::try_from(ax), i32::try_from(az)) {
                            emit(
                                pass.rule,
                                pass.size,
                                [ax, ay, az],
                                salt(pass.rule) ^ slot as u64,
                            );
                        }
                    }
                }
            }
        }
    }
}
