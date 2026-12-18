use super::*;
use crate::nether::structures::FortressPlan;
use mc_nbt::Tag;
use mc_world::chunk::GeneratedStructureSite;
use std::collections::{HashMap, HashSet, VecDeque};

type Cell = (i32, i32);
const DIR: [Cell; 4] = [(0, -1), (1, 0), (0, 1), (-1, 0)];

fn column(p: BlockPos) -> Cell {
    (p.x, p.z)
}

fn field(p: BlockPos) -> ChunkPos {
    ChunkPos {
        x: p.x.div_euclid(16),
        z: p.z.div_euclid(16),
    }
}

fn tag<'a>(fields: &'a [(String, Tag)], key: &str) -> &'a Tag {
    &fields.iter().find(|(name, _)| name == key).unwrap().1
}

fn compound(value: &Tag) -> &[(String, Tag)] {
    let Tag::Compound(data) = value else {
        panic!("{value:?}")
    };
    data
}

fn check_start(site: &GeneratedStructureSite, c: &Chunk, min: BlockPos, max: BlockPos) {
    let starts = mc_world::structure_starts::read(&c.extras, c.pos, false).unwrap();
    let native = starts.iter().find(|s| s.structure == site.structure);
    if site.start_chunk != (c.pos.x, c.pos.z) {
        assert!(native.is_none(), "duplicate fortress start in {:?}", c.pos);
        return;
    }
    assert_eq!(native.unwrap().position, site.position);
    let data = compound(tag(&c.extras, "structures"));
    let starts = compound(tag(data, "starts"));
    let start = compound(tag(starts, "minecraft:fortress"));
    assert_eq!(
        tag(start, "BB"),
        &Tag::IntArray(vec![min.x, min.y, min.z, max.x, max.y, max.z])
    );
    assert_ne!((min.y, max.y), (30, 71), "ambiguous old cross start");
}

fn check_order(g: &NetherGenerator, first: &Chunk) {
    let again = g.generate(first.pos);
    assert_eq!(first.block_entities, again.block_entities);
    assert_eq!(first.chests, again.chests);
    assert_eq!(first.extras, again.extras);
    for x in 0..16 {
        for z in 0..16 {
            for y in 0..128 {
                assert_eq!(
                    first.get_block(x, y, z),
                    again.get_block(x, y, z),
                    "order changed {:?} {x} {y} {z}",
                    first.pos
                );
            }
        }
    }
}

#[derive(Clone, Copy)]
struct Floor {
    feet: i32,
    uphill: Option<Cell>,
}

// Only accept dry, three-high passages, without jumping onto a whole block,
// squeezing under the roof, opening a chest or removing an obstacle.
fn reachable(walk: &HashMap<Cell, Floor>, start: Cell, cut: Option<Cell>) -> HashMap<Cell, Cell> {
    let mut queue = VecDeque::from([start]);
    let mut visited = HashMap::from([(start, start)]);
    while let Some((x, z)) = queue.pop_front() {
        let a = walk[&(x, z)];
        for (dx, dz) in DIR {
            let next = (x + dx, z + dz);
            let Some(b) = walk.get(&next) else { continue };
            if cut.is_some_and(|(u, v)| {
                let (i, j) = (next.0 - start.0, next.1 - start.1);
                i * u + j * v == 7 && (i * v - j * u).abs() <= 2
            }) {
                continue;
            }
            let pass = match b.feet - a.feet {
                0 => true,
                1 => b.uphill == Some((dx, dz)),
                -1 => a.uphill == Some((-dx, -dz)),
                _ => false,
            };
            if pass && let std::collections::hash_map::Entry::Vacant(entry) = visited.entry(next) {
                entry.insert((x, z));
                queue.push_back(next);
            }
        }
    }
    visited
}

fn inspect(g: &NetherGenerator, site: &GeneratedStructureSite, reverse: bool) -> (i32, i32, i32) {
    let (cx, cz) = site.start_chunk;
    let plan = FortressPlan::new(g.seed, cx, cz);
    let (min, max) = plan.bounds();
    let owner = ChunkPos { x: cx, z: cz };
    let (geometry, spawn_pieces) = NetherGenerator::citadel_geometry(g.seed, owner);
    assert_eq!(
        (geometry.min, geometry.max, geometry.anchor),
        (min, max, site.position)
    );
    assert!(plan.pieces().eq(spawn_pieces.iter().copied()));
    let mut diagonals = 0;
    let hub = site.position;
    for p in [min, max] {
        assert!((p.x - hub.x).abs().max((p.z - hub.z).abs()) <= 39);
    }
    let mut chunks = HashMap::new();
    for x in field(min).x..=field(max).x {
        for z in field(min).z..=field(max).z {
            let pos = ChunkPos { x, z };
            let c = g.generate(pos);
            check_start(site, &c, min, max);
            assert!(NetherGenerator::legacy_fortress_owners(&c).next().is_none());
            let touched = spawn_pieces.iter().any(|(a, b)| {
                a.x <= x * 16 + 15 && b.x >= x * 16 && a.z <= z * 16 + 15 && b.z >= z * 16
            });
            let expected = (touched && pos != owner).then_some(owner);
            assert!(NetherGenerator::citadel_owners(&c).eq(expected), "{pos:?}");
            if touched && x != cx && z != cz {
                diagonals += 1;
            }
            chunks.insert(pos, c);
        }
    }
    assert!(diagonals > 0);
    if reverse {
        for x in (field(min).x..=field(max).x).rev() {
            for z in (field(min).z..=field(max).z).rev() {
                check_order(g, &chunks[&ChunkPos { x, z }]);
            }
        }
    }
    let at = |p: BlockPos| {
        chunks[&field(p)]
            .get_block(p.x.rem_euclid(16) as u8, p.y, p.z.rem_euclid(16) as u8)
            .unwrap()
    };
    let name = |p| g.registry.by_id(at(p)).unwrap().block.id.path();
    let mut walk = HashMap::new();
    let mut spawners = Vec::new();
    let mut rewards = Vec::new();
    let mut plants = Vec::new();
    let mut columns = HashSet::new();
    let mut halls = Vec::new();
    let mut lava = 0;
    let mut stairs = 0;
    let mut piers = 0;
    let mut open = 0;
    let mut gallery = 0;
    let mut high = 0;
    for (a, b) in plan.pieces() {
        if (b.x - a.x).min(b.z - a.z) >= 6 {
            halls.push(((a.x + b.x) / 2, (a.z + b.z) / 2));
        }
        for x in a.x..=b.x {
            for z in a.z..=b.z {
                assert!(columns.insert((x, z)), "overlapping pieces at {x},{z}");
                let deck = BlockPos { x, y: a.y, z };
                let pos = |dy| BlockPos {
                    y: deck.y + dy,
                    ..deck
                };
                assert!(
                    matches!(name(pos(-2)), "nether_bricks" | "red_nether_bricks"),
                    "missing deck support {deck:?}: {} at y={} start={cx},{cz}, neighbours={:?}",
                    name(pos(-2)),
                    a.y - 2,
                    g.structure_sites_in_region((cx - 3, cz - 3), (cx + 3, cz + 3))
                );
                piers += usize::from(name(BlockPos { y: min.y, ..deck }) == "nether_bricks");
                for y in a.y + 1..=b.y {
                    let p = BlockPos { x, y, z };
                    match name(p) {
                        "spawner" => spawners.push(p),
                        "chest" => rewards.push(p),
                        "nether_wart" => {
                            assert_eq!(name(deck), "soul_sand");
                            assert_eq!(y, a.y + 1);
                            plants.push(p);
                        }
                        "air" => continue,
                        "nether_bricks"
                        | "red_nether_bricks"
                        | "chiseled_nether_bricks"
                        | "nether_brick_fence"
                        | "soul_lantern" => {}
                        other => panic!("foreign block {other} intrudes into piece at {p:?}"),
                    }
                    high = high.max(y);
                }
                let uphill = match name(deck) {
                    "nether_brick_stairs" => {
                        stairs += 1;
                        let props = &g.registry.by_id(at(deck)).unwrap().properties;
                        let face = props.iter().find(|(k, _)| k == "facing").unwrap();
                        Some(match face.1.as_str() {
                            "north" => (0, -1),
                            "east" => (1, 0),
                            "south" => (0, 1),
                            "west" => (-1, 0),
                            _ => unreachable!(),
                        })
                    }
                    "lava" => {
                        lava += 1;
                        for (dx, dz) in DIR {
                            assert!(matches!(
                                name(BlockPos {
                                    x: x + dx,
                                    z: z + dz,
                                    ..deck
                                }),
                                "nether_bricks" | "red_nether_bricks"
                            ));
                        }
                        continue;
                    }
                    "nether_bricks" | "red_nether_bricks" => None,
                    "magma_block" | "soul_sand" => continue,
                    other => panic!("unexpected deck {other} at {deck:?}"),
                };
                if (1..=3).all(|dy| at(pos(dy)) == g.air) {
                    walk.insert(
                        (x, z),
                        Floor {
                            feet: a.y + 1,
                            uphill,
                        },
                    );
                    if (4..=b.y - a.y).all(|dy| at(pos(dy)) == g.air) {
                        open += 1;
                    } else {
                        gallery += 1;
                    }
                }
            }
        }
    }
    assert_eq!(high, max.y, "start misses the crown");
    assert!(piers > 0 && lava > 0 && stairs > 0 && open > 0 && gallery > 0);
    assert_eq!(spawners.len(), 1);
    let tower = spawners[0];
    let bytes = &chunks[&field(tower)].block_entities[&tower];
    let nbt = mc_nbt::read_network(&mut bytes.as_slice()).unwrap();
    let payload = compound(&nbt);
    let data = compound(tag(payload, "SpawnData"));
    assert_eq!(
        tag(compound(tag(data, "entity")), "id"),
        &Tag::String("minecraft:blaze".into())
    );
    for (axis, value) in [("x", tower.x), ("y", tower.y), ("z", tower.z)] {
        assert_eq!(tag(payload, axis), &Tag::Int(value));
    }
    assert_eq!(rewards.len(), 2);
    let mut seeds = HashSet::new();
    for &p in &rewards {
        let chest = &chunks[&field(p)].chests[&p];
        assert!(chest.slots.iter().all(|slot| slot.count == 0));
        assert_eq!(
            chest.loot_table.as_ref().unwrap().as_str(),
            "minecraft:chests/nether_bridge"
        );
        assert!(seeds.insert(chest.loot_seed));
        check_loot(p, chest);
        assert_eq!(at(BlockPos { y: p.y + 1, ..p }), g.air);
    }
    assert!(plants.len() >= 12);
    let start = column(hub);
    assert_eq!(walk[&start].feet, hub.y);
    let paths = reachable(&walk, start, None);
    let near = |p: BlockPos, cells: &HashMap<Cell, Cell>| {
        DIR.into_iter()
            .map(|(dx, dz)| (p.x + dx, p.z + dz))
            .find(|cell| cells.contains_key(cell) && (walk[cell].feet - p.y).abs() <= 1)
            .unwrap_or_else(|| panic!("no route to {p:?} from {hub:?}"))
    };
    let feet = |p: Cell| (p.0, walk[&p].feet, p.1);
    let approach = *paths
        .keys()
        .min_by_key(|&&p| {
            let (dx, dz) = ((p.0 - hub.x).abs(), (p.1 - hub.z).abs());
            (walk[&p].feet, dx.min(dz), (dx.max(dz) - 36).abs(), p)
        })
        .unwrap();
    assert!(feet(approach).1 < hub.y - 5 && tower.y > hub.y + 5);
    // Cross both quay exits on real terrain, not just between deck nodes.
    // Walk at least twenty blocks off the masonry by single steps.
    let (u, v) = ((approach.0 - hub.x).signum(), (approach.1 - hub.z).signum());
    let approach_y = walk[&approach].feet;
    for distance in 0..=36 {
        let cell = (approach.0 - distance * u, approach.1 - distance * v);
        assert!(
            paths.contains_key(&cell),
            "blocked central ascent at {cell:?}"
        );
        if distance > 0 {
            let prev = (cell.0 + u, cell.1 + v);
            let rise = walk[&cell].feet - walk[&prev].feet;
            assert!(rise == 0 || (rise == 1 && walk[&cell].uphill == Some((-u, -v))));
        }
    }
    let edge = BlockPos {
        x: approach.0 + u * 3,
        y: approach_y,
        z: approach.1 + v * 3,
    };
    assert_eq!(name(edge), "nether_bricks", "false way out over the sea");
    for (dx, dz) in [(-v, u), (v, -u)] {
        let exit = (approach.0 + dx * 3, approach.1 + dz * 3);
        assert!(paths.contains_key(&exit));
        let first = BlockPos {
            x: exit.0 + dx,
            y: approach_y,
            z: exit.1 + dz,
        };
        let dry = |p: BlockPos| {
            chunks.contains_key(&field(p))
                && !columns.contains(&column(p))
                && matches!(
                    name(BlockPos { y: p.y - 1, ..p }),
                    "netherrack" | "basalt" | "blackstone" | "soul_soil"
                )
                && (0..3).all(|dy| at(BlockPos { y: p.y + dy, ..p }) == g.air)
        };
        assert!(
            dry(first),
            "no dry way off the quay at {:?}",
            feet(approach)
        );
        let mut queue = VecDeque::from([first]);
        let mut seen = HashSet::from([first]);
        let mut toe = None;
        while let Some(p) = queue.pop_front() {
            if (p.x - approach.0) * dx + (p.z - approach.1) * dz >= 26 {
                toe = Some(p);
                break;
            }
            for (a, b) in DIR {
                for dy in -1..=1 {
                    let q = BlockPos {
                        x: p.x + a,
                        y: p.y + dy,
                        z: p.z + b,
                    };
                    if dry(q) && seen.insert(q) {
                        queue.push_back(q);
                    }
                }
            }
        }
        eprintln!(
            "dry approach {:?} exit={first:?} bank={:?}",
            feet(approach),
            toe.expect("stranded quay")
        );
    }
    let garden = near(plants[0], &paths);
    let chests = rewards
        .iter()
        .map(|&p| feet(near(p, &paths)))
        .collect::<Vec<_>>();
    let lookout = near(tower, &paths);
    for p in rewards.iter().chain([&tower]) {
        let mut at = near(*p, &paths);
        let mut turns = vec![feet(at)];
        while at != start {
            let prev = paths[&at];
            let before = paths[&prev];
            if prev == start
                || before.0 + at.0 != 2 * prev.0
                || before.1 + at.1 != 2 * prev.1
                || walk[&before].feet + walk[&at].feet != 2 * walk[&prev].feet
            {
                turns.push(feet(prev));
            }
            at = prev;
        }
        turns.reverse();
        eprintln!("hub to {p:?} via {turns:?}");
    }
    let waypoints = halls
        .into_iter()
        .map(|p| {
            let point = if p == column(tower) { lookout } else { p };
            assert!(paths.contains_key(&point), "isolated hall at {point:?}");
            feet(point)
        })
        .collect::<Vec<_>>();
    eprintln!("safe hall feet in generation order: {waypoints:?}");
    // Cutting any one exit from the crossing must leave a return through
    // the other side. A dead-end arm or a single choke will fail this test.
    let mut exits = 0;
    for dir in DIR {
        let exit = (hub.x + dir.0 * 7, hub.z + dir.1 * 7);
        if paths.contains_key(&exit) {
            exits += 1;
            let around = reachable(&walk, start, Some(dir));
            near(tower, &around);
            near(plants[0], &around);
        }
    }
    assert!(exits >= 3);
    eprintln!(
        "seed={} start={cx},{cz} bounds={min:?}..{max:?} chunks={} footprint={} reachable={} stairs={stairs} piers={piers} lava={lava} open={open} covered={gallery} exits={exits} wart={} approach={:?} hub={hub:?} garden={:?} rewards={chests:?} spawner_approach={:?} spawner={tower:?}",
        g.seed,
        chunks.len(),
        columns.len(),
        paths.len(),
        plants.len(),
        feet(approach),
        feet(garden),
        feet(lookout)
    );
    (max.x - min.x, max.z - min.z, exits)
}

pub(super) fn play_generated_routes(g: &NetherGenerator) {
    let id = Identifier::parse("minecraft:fortress").unwrap();
    let targets = std::slice::from_ref(&id);
    let sites = (0..=4)
        .flat_map(|ring| g.structure_candidates_in_ring(targets, (0, 0), ring))
        .flat_map(|candidate| g.structure_sites_at(targets, candidate))
        .take(2);
    let mut layouts = HashSet::new();
    let mut starts = HashSet::new();
    for site in sites {
        assert!(starts.insert(site.start_chunk));
        layouts.insert(inspect(g, &site, starts.len() == 1));
    }
    assert_eq!(starts.len(), 2);
    assert!(
        layouts.len() > 1,
        "all fortresses have the same extent and forks"
    );
}

#[test]
fn fortress_decks_survive_neighbouring_structure_stamps() {
    let g = generator();
    // The third nearby fortress at seed 1234 once lost its deck support at
    // (266, 62, -152). Exercise that whole field, not just the affected voxel.
    let sites = g.structure_sites_in_region((14, -12), (18, -8));
    let site = sites
        .iter()
        .find(|s| s.structure.path() == "fortress")
        .unwrap();
    inspect(g, site, false);
}
