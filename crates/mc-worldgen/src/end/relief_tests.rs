use super::*;
use std::collections::VecDeque;

const SEEDS: [i64; 3] = [42, 1234, -887_657_133_023];

fn index(x: i32, z: i32) -> usize {
    ((z + 128) * 256 + x + 128) as usize
}

// Flood the actual exposed floor, excluding the obsidian shafts. A step can
// climb one block, never leap a void or drop down a one-way cliff.
fn reachable(floor: &[i32]) -> Vec<bool> {
    let mut seen = vec![false; floor.len()];
    let start = index(100, 0);
    let mut queue = VecDeque::from([start]);
    seen[start] = true;
    while let Some(p) = queue.pop_front() {
        for q in [p - 1, p + 1, p - 256, p + 256] {
            if !seen[q] && floor[q] >= 0 && floor[p].abs_diff(floor[q]) <= 1 {
                seen[q] = true;
                queue.push_back(q);
            }
        }
    }
    seen
}

#[test]
fn suspended_bays_connect_arrival_podium_spikes_and_gateway_approaches() {
    let mut previous: Option<Vec<i32>> = None;
    for seed in SEEDS {
        let generator = EndGenerator::new(seed, end_registry());
        let mut floor = vec![-1; 256 * 256];
        let mut thin_edges = 0;
        let mut bays = 0;
        let mut headlands = 0;
        for cx in -8..8 {
            for cz in (-8..8).rev() {
                let chunk = generator.generate(ChunkPos { x: cx, z: cz });
                for lx in 0..16 {
                    for lz in 0..16 {
                        let (x, z) = (cx * 16 + i32::from(lx), cz * 16 + i32::from(lz));
                        let r2 = x * x + z * z;
                        let block = |y| get(&chunk, lx, y, lz);
                        assert_eq!(block(0), generator.air);
                        let Some(low) = (1..=70).find(|&y| block(y) != generator.air) else {
                            assert!(r2 > 75 * 75, "hole in arena {seed} {x} {z}");
                            bays += usize::from(r2 < 98 * 98);
                            continue;
                        };
                        assert_eq!(block(low), generator.end_stone);
                        assert!(x.abs() < 127 && z.abs() < 127, "truncated coast");
                        if block(70) == generator.obsidian {
                            assert!(low < 44);
                            continue;
                        }
                        let top = (low..70)
                            .rfind(|&y| block(y) == generator.end_stone)
                            .unwrap();
                        assert_eq!(block(top + 1), generator.air);
                        assert_eq!(block(top + 2), generator.air);
                        if r2 <= 25 * 25 {
                            assert!(top - low >= 24, "thin arena at {seed} {x} {z}");
                        }
                        headlands += usize::from(r2 > 117 * 117);
                        thin_edges += usize::from(r2 > 95 * 95 && top - low < 9);
                        floor[index(x, z)] = top;
                    }
                }
            }
        }
        assert!(
            bays > 100 && headlands > 100 && thin_edges > 500,
            "seed {seed}"
        );
        if let Some(other) = &previous {
            let changed = floor
                .iter()
                .zip(other)
                .filter(|(a, b)| (**a < 0) != (**b < 0))
                .count();
            assert!(changed > 2000, "seed only moved the pillars");
        }
        for x in 98..=102 {
            for z in -2..=2 {
                assert_eq!(floor[index(x, z)], 47, "platform substrate");
                floor[index(x, z)] = 48;
            }
        }
        let seen = reachable(&floor);
        for x in -5..=5 {
            for z in -5..=5 {
                if x * x + z * z <= 25 {
                    assert_eq!(floor[index(x, z)], 63);
                    assert!(seen[index(x, z)]);
                }
            }
        }
        for spike in &generator.spikes {
            for (dx, dz) in [(1, 0), (0, 1), (-1, 0), (0, -1)] {
                let margin = spike.radius + 3;
                assert!(seen[index(spike.x + dx * margin, spike.z + dz * margin)]);
            }
        }
        for i in 0..20 {
            let angle = std::f64::consts::TAU * (f64::from(i) / 20.0 - 1.0);
            let x = (96.0 * angle.cos()).floor() as i32;
            let z = (96.0 * angle.sin()).floor() as i32;
            assert!(seen[index(x, z)], "stranded gateway {seed} {x} {z}");
        }
        previous = Some(floor);
    }
}

#[test]
fn rotated_city_bases_span_chunks_on_suspended_stone() {
    for seed in SEEDS {
        let generator = template_generator(seed);
        let mut rotations = [false; 4];
        for gx in -16..=16 {
            for gz in -16..=16 {
                let Some((x, y, z, h)) = generator.city(gx, gz) else {
                    continue;
                };
                let turn = (h % 4) as usize;
                if rotations[turn] {
                    continue;
                }
                rotations[turn] = true;
                let dx = if matches!(turn, 1 | 2) { -1 } else { 1 };
                let dz = if matches!(turn, 2 | 3) { -1 } else { 1 };
                let mut chunks = BTreeMap::new();
                for i in 0..10 {
                    for j in 0..10 {
                        let (wx, wz) = (x + i * dx, z + j * dz);
                        let pos = (wx.div_euclid(16), wz.div_euclid(16));
                        let chunk = chunks
                            .entry(pos)
                            .or_insert_with(|| generator.generate(ChunkPos { x: pos.0, z: pos.1 }));
                        let block =
                            |y| get(chunk, wx.rem_euclid(16) as u8, y, wz.rem_euclid(16) as u8);
                        assert_eq!(block(0), generator.air);
                        for level in y - 5..y {
                            assert_eq!(
                                block(level),
                                generator.end_stone,
                                "{seed} {wx} {level} {wz}"
                            );
                        }
                    }
                }
                assert_eq!(chunks.len(), 4);
            }
        }
        assert_eq!(rotations, [true; 4]);
    }
}
