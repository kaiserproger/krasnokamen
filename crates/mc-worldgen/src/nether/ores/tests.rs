use super::*;
use std::collections::BTreeMap;

// Give every attempt a host. This separates the placement distribution from
// changes to the lava sea, caves and surface blocks in particular seeds.
fn rock(g: &NetherGenerator, pos: ChunkPos) -> Chunk {
    let mut chunk = Chunk::empty_with_geometry(pos, g.air, g.biomes[0].clone(), g.geometry);
    chunk.sections[..8].fill(mc_world::ChunkSection::filled(g.netherrack, g.air));
    chunk
}

#[test]
fn debris_rejects_air_and_lava_on_each_face() {
    let g = generator();
    let debris = state(g, "minecraft:ancient_debris");
    let (pos, x, y, z) = (-16..0)
        .find_map(|cx| {
            let pos = ChunkPos { x: cx, z: -1 };
            let mut chunk = rock(g, pos);
            g.apply_ores(&mut chunk);
            for x in 1..15 {
                for z in 1..15 {
                    for y in 8..=24 {
                        if chunk.get_block(x, y, z) == Some(debris) {
                            return Some((pos, x, y, z));
                        }
                    }
                }
            }
            None
        })
        .expect("low interior debris deposit");
    let replay = |host, (nx, ny, nz), neighbour| {
        let mut chunk = rock(g, pos);
        chunk.set_block(x, y, z, host).unwrap();
        chunk.set_block(nx, ny, nz, neighbour).unwrap();
        g.apply_ores(&mut chunk);
        assert_eq!(chunk.get_block(nx, ny, nz), Some(neighbour));
        chunk.get_block(x, y, z).unwrap()
    };
    for face in [
        (x - 1, y, z),
        (x + 1, y, z),
        (x, y - 1, z),
        (x, y + 1, z),
        (x, y, z - 1),
        (x, y, z + 1),
    ] {
        assert_eq!(replay(g.netherrack, face, g.bedrock), debris);
        assert_eq!(replay(g.netherrack, face, g.lava), g.netherrack);
        assert_eq!(replay(g.netherrack, face, g.air), g.netherrack);
    }
    let side = (x + 1, y, z);
    for host in [g.palette.basalt, g.palette.blackstone] {
        assert_eq!(replay(host, side, g.bedrock), debris);
    }
    for host in [g.bedrock, g.lava, g.air, g.palette.nylium[0]] {
        assert_eq!(replay(host, side, g.bedrock), host);
    }
}

#[test]
fn rock_surface_yields_richer_deltas_and_separate_low_and_high_debris() {
    let g = generator();
    let gold = state(g, "minecraft:nether_gold_ore");
    let quartz = state(g, "minecraft:nether_quartz_ore");
    let debris = state(g, "minecraft:ancient_debris");
    let mut samples = [0; 2];
    let mut veins = [[0; 2]; 2];
    let (mut low, mut high, mut empty, mut single) = (0, 0, 0, 0);
    // Equal amounts of rock in each climate remove the confounding effect
    // of basalt replacing netherrack on the surface of a delta.
    for i in -1024..1024 {
        let pos = ChunkPos {
            x: i * 11,
            z: i * 7,
        };
        let delta = |x, z| g.biome_index(pos.x * 16 + x, pos.z * 16 + z) == 4;
        let region = usize::from(delta(8, 8));
        if samples[region] == 64
            || [(-2, -2), (-2, 17), (17, -2), (17, 17)]
                .into_iter()
                .any(|(x, z)| usize::from(delta(x, z)) != region)
        {
            continue;
        }
        let mut chunk = rock(g, pos);
        g.apply_ores(&mut chunk);
        let mut fragments = 0;
        for x in 0..16 {
            for z in 0..16 {
                for y in 1..=122 {
                    let block = chunk.get_block(x, y, z).unwrap();
                    if block == quartz {
                        veins[region][0] += 1;
                    } else if block == gold {
                        veins[region][1] += 1;
                    } else if block == debris {
                        fragments += 1;
                        if y < 32 {
                            low += 1;
                        } else {
                            high += 1;
                        }
                    }
                }
            }
        }
        empty += i32::from(fragments == 0);
        single += i32::from(fragments == 1);
        samples[region] += 1;
        if samples == [64; 2] {
            break;
        }
    }
    assert_eq!(samples, [64; 2], "both climates sampled");
    for (normal, deltas) in veins[0].into_iter().zip(veins[1]) {
        assert!(deltas * 2 > normal * 3, "ore blocks {veins:?}");
    }
    assert!(low > high && high > 0, "debris low={low} high={high}");
    assert!(single > empty && empty > 0, "single={single} empty={empty}");
}

#[test]
fn deposits_cross_negative_chunk_seams_in_either_order() {
    let g = generator();
    let debris = state(g, "minecraft:ancient_debris");
    let gold = state(g, "minecraft:nether_gold_ore");
    let quartz = state(g, "minecraft:nether_quartz_ore");
    let mut positions: Vec<_> = (-4..0)
        .flat_map(|x| (-4..0).map(move |z| ChunkPos { x, z }))
        .collect();
    positions.push(ChunkPos {
        x: -1_874_999,
        z: 1_874_999,
    });
    for x in [1, 3] {
        for z in [1, 3] {
            positions.push(ChunkPos { x, z });
        }
    }
    let sample = |positions: &[ChunkPos]| {
        let mut cells = BTreeMap::new();
        for &pos in positions {
            let mut chunk = rock(g, pos);
            g.apply_ores(&mut chunk);
            for x in 0..16 {
                for z in 0..16 {
                    for y in 0..NETHER_HEIGHT {
                        let id = chunk.get_block(x, y, z).unwrap();
                        if [debris, quartz, gold].contains(&id) {
                            assert!((1..=122).contains(&y));
                            let wx = pos.x * 16 + i32::from(x);
                            let wz = pos.z * 16 + i32::from(z);
                            cells.insert((wx, y, wz), id);
                        }
                    }
                }
            }
        }
        cells
    };
    let cells = sample(&positions);
    positions.reverse();
    assert_eq!(cells, sample(&positions));
    // Opposite source chunks must not clone the same local deposits.
    let mut positive = 0;
    let mut repeated = 0;
    for (&(x, y, z), id) in &cells {
        if x > 0 && z > 0 {
            positive += 1;
            let opposite = (x - 32 * x.div_euclid(16), y, z - 32 * z.div_euclid(16));
            repeated += i32::from(cells.get(&opposite) == Some(id));
        }
    }
    assert!(repeated * 2 < positive, "copied {repeated} / {positive}");
    for ore in [quartz, gold] {
        for (dx, dz) in [(1, 0), (0, 1)] {
            assert!(
                cells.iter().any(|(&(x, y, z), &id)| {
                    id == ore
                        && (dx * x + dz * z).rem_euclid(16) == 15
                        && cells.get(&(x + dx, y, z + dz)) == Some(&ore)
                }),
                "missing {ore:?} crossing ({dx},{dz})"
            );
        }
    }
}
