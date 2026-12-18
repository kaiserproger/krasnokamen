//! Survey ordinary destinations, without mining out a frame or bridging from
//! an emergency platform. Use the actual decorated blocks, not the noise field.
use super::*;
use std::collections::{HashMap, HashSet, VecDeque};

const SIDE: i32 = 96;
type Point = (i32, i32, i32);
const DIR: [(i32, i32); 4] = [(-1, 0), (0, -1), (1, 0), (0, 1)];

#[derive(Default, Clone, Copy)]
struct Column {
    ground: u128,
    air: u128,
    clear: u128,
    lava: u128,
    ore: u128,
    gold: u128,
}

fn field(g: &NetherGenerator, x0: i32, z0: i32) -> Vec<Column> {
    let mut map = vec![Column::default(); (SIDE * SIDE) as usize];
    let p = &g.palette;
    let ores =
        ["minecraft:nether_quartz_ore", "minecraft:nether_gold_ore"].map(|name| state(g, name));
    let debris = state(g, "minecraft:ancient_debris");
    let shapes = mc_data::collision_shapes::vanilla_collision_shapes();
    let passable = g
        .registry
        .states()
        .filter_map(|state| {
            let shape = shapes.get_for_state(state.id.0, &state.block.id, &state.properties)?;
            shape.is_empty().then_some(state.id)
        })
        .collect::<HashSet<_>>();
    let mut minerals = [[0usize; 4]; 3];
    let mut empty = 0;
    let mut biomes = HashSet::new();
    let mut stepped = 0;
    let mut sea = 0;
    let mut ticks = std::time::Duration::ZERO;
    for dz in -3..3 {
        for dx in -3..3 {
            let pos = ChunkPos {
                x: x0 + dx,
                z: z0 + dz,
            };
            let start = std::time::Instant::now();
            let chunk = g.generate(pos);
            ticks += start.elapsed();
            let mut fragments = 0;
            for z in 0..16 {
                for x in 0..16 {
                    if x % 4 == 0 && z % 4 == 0 {
                        biomes.insert(chunk.biomes[4].get(x / 4, 0, z / 4).clone());
                    }
                    let wx = (dx + 3) * 16 + i32::from(x);
                    let wz = (dz + 3) * 16 + i32::from(z);
                    let c = &mut map[(wz * SIDE + wx) as usize];
                    for y in 1..123 {
                        let b = chunk.get_block(x, y, z).unwrap();
                        if b == g.air {
                            c.air |= 1 << y;
                        } else if b == g.lava {
                            c.lava |= 1 << y;
                        } else if b == debris {
                            fragments += 1;
                            minerals[2][y as usize / 32] += 1;
                        } else if ores.contains(&b) {
                            minerals[usize::from(b == ores[1])][y as usize / 32] += 1;
                            c.ore |= 1 << y;
                            c.gold |= u128::from(b == ores[1]) << y;
                            c.ground |= 1 << y;
                        } else if [
                            g.netherrack,
                            p.basalt,
                            p.blackstone,
                            p.soul_soil,
                            p.soul_sand,
                        ]
                        .contains(&b)
                            || p.nylium.contains(&b)
                        {
                            c.ground |= 1 << y;
                        } else if passable.contains(&b) {
                            c.clear |= 1 << y;
                        }
                    }
                    c.clear |= c.air;
                    let floors = (c.ground << 1) & c.clear & (c.clear >> 1) & (c.clear >> 2);
                    stepped += usize::from(floors.count_ones() > 1);
                    sea += usize::from(c.lava & (1 << 31) != 0 && (c.air >> 32) & 255 == 255);
                }
            }
            empty += usize::from(fragments == 0);
        }
    }
    eprintln!(
        "seed={} centre={x0},{z0} chunks=36 biomes={} stacked={stepped} open_sea={sea} quartz/gold/debris_by_32={minerals:?} empty_debris={empty} generation={ticks:?}",
        g.seed,
        biomes.len()
    );
    let [quartz, gold, ancient] = minerals;
    assert!(quartz[0] > 0 && quartz[3] > 0 && gold[0] > 0 && gold[3] > 0);
    assert!(ancient[0] > ancient[1..].iter().sum::<usize>());
    map
}

fn at(map: &[Column], x: i32, z: i32) -> Column {
    if (0..SIDE).contains(&x) && (0..SIDE).contains(&z) {
        map[(z * SIDE + x) as usize]
    } else {
        Column::default()
    }
}

// Rank four clear columns as for a new frame. Keep the
// distinction between solid enough to *place* and a safe floor to walk on:
// a wart cap or magma can win the search, but is not a dry approach.
fn apron(map: &[Column], x_axis: bool, (tx, ty, tz): Point) -> Option<(Point, bool)> {
    let mut best = None;
    for x in tx - 16..=tx + 16 {
        for z in tz - 16..=tz + 16 {
            let row = |offset| {
                (-1..=2).fold((u128::MAX, u128::MAX), |(free, dry), along| {
                    let (u, v) = if x_axis {
                        (along, offset)
                    } else {
                        (offset, along)
                    };
                    let c = at(map, x + u, z + v);
                    let floor = !(c.clear | c.lava) << 1;
                    let mask = floor & c.air & (c.air >> 1) & (c.air >> 2) & (c.air >> 3);
                    (free & mask, dry & (c.ground << 1))
                })
            };
            let (mut choices, dry) = row(0);
            if choices == 0 {
                continue;
            }
            let (front, a) = row(-1);
            let (back, b) = row(1);
            while choices != 0 {
                let y = 127 - choices.leading_zeros() as i32;
                let bit = 1 << y;
                choices &= !bit;
                let narrow = front & back & bit == 0;
                let distance = (x - tx).pow(2) + (z - tz).pow(2) + (y - ty).pow(2);
                let safe = !narrow && dry & a & b & bit != 0;
                if best.is_none_or(|(rank, _, _)| (narrow, distance) < rank) {
                    best = Some(((narrow, distance), (x, y, z), safe));
                }
            }
        }
    }
    best.map(|(_, p, safe)| (p, safe))
}

fn world((x, y, z): Point, (cx, cz): (i32, i32)) -> Point {
    (x + cx * 16 - 48, y, z + cz * 16 - 48)
}

// Cardinal footfalls, allowing one-block jumps but no drops or mining. Keep
// predecessor positions for replay, including every change of direction/grade.
fn walk(map: &[Column], start: Point, x_axis: bool, centre: (i32, i32)) -> (i32, usize) {
    let (x0, y0, z0) = start;
    let mut queue = VecDeque::from([start]);
    let mut from = HashMap::from([(start, start)]);
    let mut reach = 0;
    let mut veins = HashSet::new();
    let mut mine = None;
    let mut shore = None;
    while let Some(p @ (x, y, z)) = queue.pop_front() {
        reach = reach.max((x - x0).abs().max((z - z0).abs()));
        let here = at(map, x, z);
        for (dx, dz) in DIR {
            let (u, v) = (x + dx, z + dz);
            let next = at(map, u, v);
            let (along, across) = if x_axis {
                (u - x0, v - z0)
            } else {
                (v - z0, u - x0)
            };
            // The frame overwrites its foundation and blocks both end posts.
            let frame = across == 0 && (-1..=2).contains(&along);
            if frame && (along == -1 || along == 2) && (y0 - 2..=y0 + 4).contains(&y) {
                continue;
            }
            if y <= 36 && next.lava & (1 << 31) != 0 && (next.air >> 32) & 31 == 31 {
                shore.get_or_insert((p, (u, 31, v)));
            }
            for dy in -1..=1 {
                let h = y + dy;
                let q = (u, h, v);
                if next.ore & (1 << h) != 0
                    && (dy >= 0 || next.clear & (1 << y) != 0)
                    && !(frame && h == y0 - 1)
                {
                    veins.insert(q);
                    mine.get_or_insert((p, q));
                }
                if next.ground & (1 << (h - 1)) != 0
                    && (next.clear >> h) & 3 == 3
                    && (dy <= 0 || here.clear & (1 << (y + 2)) != 0)
                    && (dy >= 0 || next.clear & (1 << (h + 2)) != 0)
                    && let std::collections::hash_map::Entry::Vacant(entry) = from.entry(q)
                {
                    entry.insert(p);
                    queue.push_back(q);
                }
            }
        }
    }
    if x_axis {
        for (kind, witness) in [("nether_quartz_ore", mine), ("lava", shore)] {
            let Some((mut p, block)) = witness else {
                continue;
            };
            let kind = if at(map, block.0, block.2).gold & (1 << block.1) != 0 {
                "nether_gold_ore"
            } else {
                kind
            };
            let mut route = vec![world(p, centre)];
            let mut last = None;
            while p != start {
                let prev = from[&p];
                let step = (p.0 - prev.0, p.1 - prev.1, p.2 - prev.2);
                if last.is_some_and(|s| s != step) {
                    route.push(world(p, centre));
                }
                last = Some(step);
                p = prev;
            }
            route.push(world(start, centre));
            route.reverse();
            eprintln!("{kind}={:?} route={route:?}", world(block, centre));
        }
    }
    (reach, veins.len())
}

#[test]
#[ignore = "requires the imported vanilla content cache"]
fn ordinary_arrivals_lead_beyond_the_apron_to_mineable_resources() {
    let mut totals = [0; 4];
    for seed in [81, 1234, 712816, -919] {
        let g = loaded_with_seed(seed);
        for (cx, cz) in [(0, 0), (-16, 30), (27, -13), (9, 19)] {
            let map = field(&g, cx, cz);
            for axis in [true, false] {
                let result = apron(&map, axis, (48, 72, 48)).map(|(pos, wide)| {
                    let (reach, ore) = walk(&map, pos, axis, (cx, cz));
                    totals[0] += 1;
                    totals[1] += usize::from(wide);
                    totals[2] += usize::from(reach >= 24);
                    totals[3] += usize::from(wide && reach >= 24 && ore > 0);
                    (world(pos, (cx, cz)), wide, reach, ore)
                });
                eprintln!("seed={seed} chunk={cx},{cz} x_axis={axis} arrival={result:?}");
            }
        }
    }
    eprintln!(
        "natural / wide dry / 24-block route / wide dry route with exposed ore: {totals:?} of 32"
    );
    assert!(
        totals[1] >= 28 && totals[2] >= 24 && totals[3] >= 20,
        "{totals:?}"
    );
}

#[test]
#[ignore = "requires the imported vanilla content cache"]
fn off_grid_arrivals_find_dry_egress_at_different_heights() {
    let mut reached = 0;
    for seed in [318, -85073, 19012026, i64::MAX] {
        let g = loaded_with_seed(seed);
        for (cx, cz) in [(-42, 11), (69, -83)] {
            let map = field(&g, cx, cz);
            for (axis, target) in [(true, (41, 52, 57)), (false, (54, 91, 43))] {
                let result = apron(&map, axis, target).map(|(p, dry)| {
                    let (reach, ore) = walk(&map, p, axis, (cx, cz));
                    reached += usize::from(dry && reach >= 24 && ore > 0);
                    (world(p, (cx, cz)), dry, reach, ore)
                });
                eprintln!(
                    "seed={seed} off-grid={:?} x_axis={axis} arrival={result:?}",
                    world(target, (cx, cz))
                );
            }
        }
    }
    eprintln!("off-grid dry route with exposed ore: {reached} of 16");
    assert!(
        reached >= 12,
        "dry, connected arrivals with ore: {reached}/16"
    );
}
