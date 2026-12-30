//! Bounded analogue of vanilla OreFeature's overlapping ellipsoids.
//!
//! Configured `size` is the number/extent of ellipsoids, not a promised block
//! count. Small features can legitimately place no blocks. Anchor randomness
//! remains coordinate-derived, rather than vanilla's chunk decoration stream.
//! Mirrors the 26.1.2 OreFeature `spreadXY=size/8`, `spreadY=2` and
//! `r=((sin(pi*step)+1)*nextDouble()*size/16+1)/2` block-center tests.

use crate::vanilla_features::{LegacyRandom, RandomSource};

use super::{MAX_ORE_VEIN_SIZE, ORE_VEIN_RADIUS};

const SIDE: usize = (ORE_VEIN_RADIUS * 2 + 1) as usize;
const VOLUME: usize = SIDE * SIDE * SIDE;

/// Invert the possible block offsets to bound anchors for the receiving
/// chunk. Every cell and slot has its own seed, so skipping whole cells
/// leaves the order and random draws of reachable veins unchanged.
pub(super) struct AnchorBounds {
    pub(super) x: std::ops::RangeInclusive<i64>,
    pub(super) z: std::ops::RangeInclusive<i64>,
    pub(super) max_y: i32,
}

impl AnchorBounds {
    pub(super) fn new(min_x: i64, min_z: i64, top: i32, size: usize) -> Self {
        // |center_x,z| <= s/8, center_y >= -2, radius <= s/16 + 1/2.
        // Block centres k+1/2 require k in [-1-3s/16, 3s/16] horizontally
        // and k >= -3-s/16 vertically. Keep equality; the next excluded
        // integer is at least 1/16 beyond the closed bound.
        let s = size as i32;
        let positive = i64::from((3 * s / 16).min(ORE_VEIN_RADIUS));
        let negative = i64::from((1 + 3 * s / 16).min(ORE_VEIN_RADIUS));
        let horizontal = |min: i64| min - positive..=min + 15 + negative;
        Self {
            x: horizontal(min_x),
            z: horizontal(min_z),
            max_y: top.saturating_add((3 + s / 16).min(ORE_VEIN_RADIUS)),
        }
    }
}

// An open radius <= N/2 can only touch the nearest N block centres.
// Project each axis once. Preserve the exact division and (xx + yy) + zz
// test, then consume set bits in x/y/z order, before any chunk clipping.
fn raster<const N: usize>(
    center: [f64; 3],
    radius: f64,
    emit: &mut impl FnMut([i32; 3]) -> bool,
) -> bool {
    let low = center.map(|v| {
        // Round to the nearest integer, ties toward +infinity. Compare
        // the fraction directly: adding 0.5 can round across a tie.
        let k = v as i32;
        let f = v - f64::from(k);
        k + i32::from(f >= 0.5) - i32::from(f < -0.5) - N as i32 / 2
    });
    let [x, y, z]: [[f64; N]; 3] = std::array::from_fn(|i| {
        std::array::from_fn(|j| {
            let d = (f64::from(low[i] + j as i32) + 0.5 - center[i]) / radius;
            d * d
        })
    });
    let mut cells = 0_u64;
    for (i, xx) in x.into_iter().enumerate() {
        for (j, yy) in y.into_iter().enumerate() {
            let xy = xx + yy;
            let mut row = 0;
            for (k, zz) in z.into_iter().enumerate() {
                row |= u64::from(xy + zz < 1.0) << k;
            }
            cells |= row << ((i * N + j) * N);
        }
    }
    while cells != 0 {
        let bit = cells.trailing_zeros() as usize;
        if emit([
            low[0] + (bit / (N * N)) as i32,
            low[1] + (bit / N % N) as i32,
            low[2] + (bit % N) as i32,
        ]) {
            return true;
        }
        cells &= cells - 1;
    }
    false
}

const STENCIL_LIMIT: usize = 20;

fn coefficients(step: usize, size: usize) -> [f64; 3] {
    let t = step as f64 / size as f64;
    [t, 1.0 - 2.0 * t, (std::f64::consts::PI * t).sin() + 1.0]
}

// All veins of one size follow the same interpolation schedule. Keep the
// factor before the random draw separate: folding size into it rounds early.
fn stencil_path(size: usize) -> &'static [[f64; 3]] {
    const LEN: usize = STENCIL_LIMIT * (STENCIL_LIMIT + 1) / 2;
    static PATHS: std::sync::LazyLock<[[f64; 3]; LEN]> = std::sync::LazyLock::new(|| {
        let mut paths = [[0.0; 3]; LEN];
        let mut next = 0;
        for n in 1..=STENCIL_LIMIT {
            for step in 0..n {
                paths[next] = coefficients(step, n);
                next += 1;
            }
        }
        paths
    });
    let start = size * (size - 1) / 2;
    &PATHS[start..start + size]
}

pub(super) fn ore_offsets(
    offsets: &mut [[i8; 3]; MAX_ORE_VEIN_SIZE],
    vein_hash: u64,
    size: usize,
) -> usize {
    let size = size.min(MAX_ORE_VEIN_SIZE);
    if size == 0 {
        return 0;
    }
    let mut random = LegacyRandom::new(vein_hash as i64);
    let angle = f64::from(random.next_float()) * std::f64::consts::PI;
    let dx = angle.sin() * size as f64 / 8.0;
    let dz = angle.cos() * size as f64 / 8.0;
    let start_y = f64::from(random.next_int_bounded(3) - 2);
    let end_y = f64::from(random.next_int_bounded(3) - 2);
    let mut visited = [false; VOLUME];
    let mut count = 0;
    let mut emit = |[x, y, z]: [i32; 3]| {
        let index = (x + ORE_VEIN_RADIUS) as usize
            + SIDE * (y + ORE_VEIN_RADIUS) as usize
            + SIDE * SIDE * (z + ORE_VEIN_RADIUS) as usize;
        if !visited[index] {
            visited[index] = true;
            offsets[count] = [x as i8, y as i8, z as i8];
            count += 1;
        }
        count == MAX_ORE_VEIN_SIZE
    };
    let dy = end_y - start_y;
    let stencil = (size <= STENCIL_LIMIT).then(|| {
        // Consecutive centres move along one line. Overestimate each step:
        // for centres within ±2.5 and radii in [0.5, 1.75], even 20 f64
        // steps and both normalized distance tests round by far less than
        // 1/4096 block. Near tangencies therefore still run the exact test.
        let travel = (4.0 * (dx * dx + dz * dz) + dy * dy).sqrt() / size as f64;
        (stencil_path(size), travel + 1.0 / 4096.0)
    });
    let mut covered = 0.0;
    for step in 0..size {
        let [t, along, factor] = match stencil {
            Some((path, _)) => path[step],
            None => coefficients(step, size),
        };
        let radius = factor * random.next_double() * size as f64 / 32.0 + 0.5;
        if let Some((_, travel)) = stencil {
            // A ball of this remaining radius is inside the last raster.
            // Its cells already have ordinals. Consume the draw above, but
            // never skip an earlier ball in favour of a future one.
            covered -= travel;
            if radius <= covered {
                continue;
            }
            covered = radius;
        }
        let center = [dx * along, start_y + dy * t, dz * along];
        // |x,z| <= 2.5, -2 <= y <= 0 and radius <= 1.75 for sizes
        // through 20: the entire four-wide stencil fits the ±4 halo.
        if size <= STENCIL_LIMIT {
            let full = if radius <= 1.0 {
                raster::<2>(center, radius, &mut emit)
            } else {
                raster::<4>(center, radius, &mut emit)
            };
            if full {
                return MAX_ORE_VEIN_SIZE;
            }
            continue;
        }
        // The fixed halo/storage caps also bound oversized custom features.
        // All embedded overworld ore sizes (3..=20) fit the spatial halo.
        let min = center.map(|value| (value - radius).floor() as i32);
        let max = center.map(|value| (value + radius).floor() as i32);
        for x in min[0].max(-ORE_VEIN_RADIUS)..=max[0].min(ORE_VEIN_RADIUS) {
            let nx = (f64::from(x) + 0.5 - center[0]) / radius;
            let xx = nx * nx;
            if xx >= 1.0 {
                continue;
            }
            for y in min[1].max(-ORE_VEIN_RADIUS)..=max[1].min(ORE_VEIN_RADIUS) {
                let ny = (f64::from(y) + 0.5 - center[1]) / radius;
                let xy = xx + ny * ny;
                if xy >= 1.0 {
                    continue;
                }
                for z in min[2].max(-ORE_VEIN_RADIUS)..=max[2].min(ORE_VEIN_RADIUS) {
                    let nz = (f64::from(z) + 0.5 - center[2]) / radius;
                    if xy + nz * nz >= 1.0 {
                        continue;
                    }
                    if emit([x, y, z]) {
                        return MAX_ORE_VEIN_SIZE;
                    }
                }
            }
        }
    }
    count
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ore_cells_keep_open_faces_and_exposure_ordinals() {
        // Exposure hashes include the original offset index. Compare the
        // complete ordered cells, even those outside a receiving chunk.
        for (center, radius) in [
            ([0.0, -0.5, 0.5], 0.5),
            ([0.5, -1.5, -0.5], 1.0),
            ([-0.5_f64.next_up(), -1.0, 0.5_f64.next_down()], 1.0),
            ([-2.5, -2.0, 2.5], 1.75),
            ([2.5, -0.5, -2.5], 1.75),
        ] {
            let mut expected = Vec::new();
            let axis = -ORE_VEIN_RADIUS..=ORE_VEIN_RADIUS;
            for x in axis.clone() {
                for y in axis.clone() {
                    for z in axis.clone() {
                        let cell = [x, y, z];
                        let mut distance = 0.0;
                        for i in 0..3 {
                            let d = (f64::from(cell[i]) + 0.5 - center[i]) / radius;
                            distance += d * d;
                        }
                        if distance < 1.0 {
                            expected.push(cell);
                        }
                    }
                }
            }
            let mut actual = Vec::new();
            let mut emit = |cell| {
                actual.push(cell);
                false
            };
            if radius <= 1.0 {
                raster::<2>(center, radius, &mut emit);
            } else {
                raster::<4>(center, radius, &mut emit);
            }
            assert_eq!(actual, expected, "{center:?}, {radius}");
        }
    }

    #[test]
    fn overlapping_spheres_keep_each_cells_first_exposure_index() {
        // Invert the traversal: find the first containing sphere for every
        // block, including those outside a receiving chunk. A later, larger
        // sphere may cover earlier ones but must not inherit their ordinals.
        for size in [4, 9, 17, 20] {
            for seed in 0..32 {
                let mut rng = LegacyRandom::new(seed);
                let angle = f64::from(rng.next_float()) * std::f64::consts::PI;
                let dx = angle.sin() * size as f64 / 8.0;
                let dz = angle.cos() * size as f64 / 8.0;
                let a = f64::from(rng.next_int_bounded(3) - 2);
                let b = f64::from(rng.next_int_bounded(3) - 2);
                let spheres: Vec<_> = (0..size)
                    .map(|i| {
                        let t = i as f64 / size as f64;
                        let factor = (std::f64::consts::PI * t).sin() + 1.0;
                        let r = factor * rng.next_double() * size as f64 / 32.0 + 0.5;
                        let u = 1.0 - 2.0 * t;
                        ([dx * u, a + (b - a) * t, dz * u], r)
                    })
                    .collect();
                let mut hits = Vec::new();
                for x in -4_i8..=4 {
                    for y in -4_i8..=4 {
                        for z in -4_i8..=4 {
                            let p = [x, y, z];
                            if let Some(i) = spheres.iter().position(|(center, radius)| {
                                let mut sum = 0.0;
                                for k in 0..3 {
                                    let d = (f64::from(p[k]) + 0.5 - center[k]) / radius;
                                    sum += d * d;
                                }
                                sum < 1.0
                            }) {
                                hits.push((i, p));
                            }
                        }
                    }
                }
                hits.sort_unstable();
                hits.truncate(MAX_ORE_VEIN_SIZE);
                let mut offsets = [[0; 3]; MAX_ORE_VEIN_SIZE];
                let n = ore_offsets(&mut offsets, seed as u64, size);
                assert!(offsets[..n].iter().copied().eq(hits.iter().map(|h| h.1)));
            }
        }
    }

    #[test]
    fn configured_size_is_not_a_guaranteed_block_count() {
        let mut offsets = [[0; 3]; MAX_ORE_VEIN_SIZE];
        for (size, band) in [
            (3, 0.1..0.8),
            (4, 1.5..2.5),
            (9, 5.0..8.0),
            (17, 20.0..28.0),
            (20, 28.0..45.0),
        ] {
            let total = (0..4096)
                .map(|seed| {
                    ore_offsets(
                        &mut offsets,
                        super::super::feature_hash(seed, 0, 0, 0, 0),
                        size,
                    )
                })
                .sum::<usize>();
            let average = total as f64 / 4096.0;
            println!("ore geometry size={size} blocks/attempt={average:.4}");
            assert!(
                band.contains(&average),
                "size {size}: {average} blocks/attempt"
            );
        }
    }

    #[test]
    fn geometry_is_deterministic_unique_and_bounded() {
        for size in [0, 3, 4, 9, 17, 20, 64, usize::MAX] {
            let mut first = [[0; 3]; MAX_ORE_VEIN_SIZE];
            let mut second = first;
            let count = ore_offsets(&mut first, 0x51, size);
            assert_eq!(count, ore_offsets(&mut second, 0x51, size));
            assert_eq!(first, second);
            for (index, offset) in first[..count].iter().enumerate() {
                assert!(!first[..index].contains(offset));
                assert!(
                    offset
                        .iter()
                        .all(|value| i32::from(*value).abs() <= ORE_VEIN_RADIUS)
                );
            }
        }
    }
}
