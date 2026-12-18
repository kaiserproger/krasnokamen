use super::*;
use std::cmp::Reverse;
use std::collections::{BTreeSet, HashMap, HashSet};
use std::time::{Duration, Instant};

fn owner(p: BlockPos) -> ChunkPos {
    ChunkPos {
        x: p.x.div_euclid(16),
        z: p.z.div_euclid(16),
    }
}

fn state(chunk: &Chunk, p: BlockPos) -> BlockStateId {
    chunk
        .get_block(p.x.rem_euclid(16) as u8, p.y, p.z.rem_euclid(16) as u8)
        .unwrap()
}

#[test]
fn bastion_routes_cross_real_chunk_edges_and_reach_authored_loot() {
    check_families(crate::nether::content_tests::generator());
    check_families(&crate::nether::content_tests::loaded_with_seed(81));
}

fn check_families(g: &NetherGenerator) {
    let s = g.structures.as_ref().unwrap();
    let mut sites = g.structure_sites_in_region((-115, -115), (115, 115));
    sites.retain(|s| s.structure.path() == "bastion_remnant");
    sites.sort_by_key(|s| s.start_chunk.0.pow(2) + s.start_chunk.1.pow(2));
    let mut seen = BTreeSet::new();
    for site in sites {
        let (cx, cz) = site.start_chunk;
        let Some(Complex::Bastion(b)) = s.complex(g, cx, cz) else {
            panic!("missing start")
        };
        let PlanElement::Single { template, .. } = &b.plan.pieces()[0].element else {
            panic!("not a template")
        };
        let family = template.path().split('/').nth(1).unwrap();
        if !seen.insert(family.to_string()) {
            continue;
        }
        check_ruin(g, s, &b, family);
        if seen.len() == 4 {
            break;
        }
    }
    assert_eq!(seen.len(), 4, "{seen:?}");
}

fn check_ruin(g: &NetherGenerator, s: &NetherStructures, b: &Bastion, family: &str) {
    let gate = b.gate.as_ref().unwrap();
    let interior = route::trace(s, g, b, gate);
    let plans = VillagePlanSet::from_plans(vec![Arc::clone(&b.plan)]).unwrap();
    let (mut expected_chests, mut expected_mobs) = (0, 0);
    for piece in b.plan.pieces() {
        let PlanElement::Single { template, .. } = &piece.element else {
            continue;
        };
        let t = s.bastions.closure().piece(template).unwrap();
        expected_chests += t.chests().len();
        expected_mobs += t.entities().len();
    }
    let mut claims = HashSet::new();
    let mut witness = std::collections::BTreeMap::new();
    let mut mobs = std::collections::BTreeMap::<String, usize>::new();
    let mut loot = std::collections::BTreeMap::<String, usize>::new();
    let mut chunks = HashMap::new();
    let mut generated = 0;
    let mut generation = Duration::ZERO;
    let mut before = 0;
    let mut gold = 0;
    let mut lava = 0;
    let mut magma_spawners = Vec::new();
    let mut headroom = 0;
    let mut floating = Vec::new();
    let (cx, cz) = b.plan.start_chunk();
    for x in owner(b.min).x..=owner(b.max).x {
        for z in owner(b.min).z..=owner(b.max).z {
            let pos = ChunkPos { x, z };
            assert!((x - cx).abs().max((z - cz).abs()) <= s.bastion_starts.radius);
            let now = Instant::now();
            let chunk = g.generate(pos);
            generation += now.elapsed();
            generated += 1;
            let mut original =
                Chunk::empty_with_geometry(pos, g.air, g.biomes[0].clone(), g.geometry);
            g.fill_landscape(&mut original);
            if b.plan.affects_chunk(x, z) {
                s.bastions
                    .write_plans(&mut original, &plans, &mut [false; 256], &|_, _| 33, g.air)
                    .unwrap();
            }
            for (p, contents) in &original.chests {
                assert_eq!(chunk.chests.get(p), Some(contents), "{family} {p:?}");
                let name = g.registry.by_id(state(&chunk, *p)).unwrap().block.id.path();
                assert_eq!(name, "chest", "{family} {p:?}");
                *loot
                    .entry(contents.loot_table.as_ref().unwrap().path().to_owned())
                    .or_default() += 1;
            }
            let actual = chunk
                .chests
                .values()
                .filter(|c| {
                    c.loot_table
                        .as_ref()
                        .is_some_and(|t| t.path().starts_with("chests/bastion_"))
                })
                .count();
            assert_eq!(actual, original.chests.len());
            let inhabitants = chunk.generated_entities();
            assert_eq!(inhabitants, original.generated_entities());
            for m in inhabitants {
                assert!(claims.insert(m.claim));
                let [x, y, z] = m.position.map(|v| v.floor() as i32);
                let marker = BlockPos { x, y, z };
                assert_eq!(owner(marker), pos, "{family}: marker in wrong chunk");
                // Authored positions are one block above the intended standing
                // cell. Check the air swept by the whole drop and the landing
                // of *every* inhabitant, not just one marker per species.
                let feet = if state(&chunk, BlockPos { y: y - 1, ..marker }) == g.air {
                    BlockPos { y: y - 1, ..marker }
                } else {
                    marker
                };
                assert!(
                    (feet.y..=y + 1).all(|y| state(&chunk, BlockPos { y, ..marker }) == g.air),
                    "{family}: blocked spawn at {marker:?}"
                );
                let floor = state(
                    &chunk,
                    BlockPos {
                        y: feet.y - 1,
                        ..feet
                    },
                );
                let support = g.registry.by_id(floor).unwrap();
                assert!(
                    mc_data::collision_shapes::vanilla_collision_shapes()
                        .get_for_state(floor.0, &support.block.id, &support.properties)
                        .is_some_and(|shape| shape.is_full_cube())
                        && floor != g.palette.magma,
                    "seed={} {family}: missing dry landing at {feet:?}, below {}",
                    g.seed,
                    support.block.id
                );
                witness
                    .entry(m.entity_type.clone())
                    .or_insert((m.position, feet));
                *mobs.entry(m.entity_type).or_default() += 1;
            }
            for (p, nbt) in &original.block_entities {
                assert_eq!(chunk.block_entities.get(p), Some(nbt));
                assert_eq!(state(&chunk, *p), state(&original, *p));
                let block = g.registry.by_id(state(&chunk, *p)).unwrap();
                if block.block.id.path() == "spawner" {
                    use mc_nbt::Tag;
                    let Tag::Compound(fields) = mc_nbt::read_network(&mut nbt.as_slice()).unwrap()
                    else {
                        panic!("invalid bastion spawner at {p:?}");
                    };
                    assert!(
                        fields.contains(&(
                            "SpawnData".into(),
                            Tag::Compound(vec![(
                                "entity".into(),
                                Tag::Compound(vec![(
                                    "id".into(),
                                    Tag::String("minecraft:magma_cube".into())
                                )])
                            )])
                        )),
                        "{p:?}: {fields:?}"
                    );
                    for (axis, value) in [("x", p.x), ("y", p.y), ("z", p.z)] {
                        assert!(fields.contains(&(axis.into(), Tag::Int(value))));
                    }
                    magma_spawners.push(*p);
                }
            }
            let sites = mc_world::structure_starts::read(&chunk.extras, pos, false).unwrap();
            assert_eq!(sites.contains(&b.site()), (x, z) == (cx, cz));
            for p in (1..=gate.length)
                .map(|n| gate.point(n, 0))
                .chain(interior.iter().copied())
            {
                if owner(p) != pos {
                    continue;
                }
                if state(&original, p) != g.air
                    || state(&original, BlockPos { y: p.y + 1, ..p }) != g.air
                {
                    before += 1;
                }
            }
            for lx in 0..16 {
                for lz in 0..16 {
                    assert_eq!(chunk.get_block(lx, 0, lz), Some(g.bedrock));
                    assert_eq!(chunk.get_block(lx, 127, lz), Some(g.bedrock));
                    let wx = x * 16 + i32::from(lx);
                    let wz = z * 16 + i32::from(lz);
                    if (b.core.0.x..=b.core.1.x).contains(&wx)
                        && (b.core.0.z..=b.core.1.z).contains(&wz)
                        && chunk.get_block(lx, 31, lz) == Some(g.palette.blackstone)
                        && chunk.get_block(lx, 32, lz) == Some(g.air)
                        && (33..=34).any(|y| {
                            [
                                Some(g.palette.blackstone),
                                Some(s.bastion_palette.bricks),
                                Some(s.bastion_palette.cracked),
                            ]
                            .contains(&chunk.get_block(lx, y, lz))
                        })
                    {
                        let column = (30..=35)
                            .map(|y| {
                                let b = chunk.get_block(lx, y, lz).unwrap();
                                g.registry.by_id(b).unwrap().block.id.path()
                            })
                            .collect::<Vec<_>>();
                        floating.push(((wx, 32, wz), column));
                    }
                    for y in 32..=b.core.1.y {
                        let block = chunk.get_block(lx, y, lz).unwrap();
                        gold += usize::from(block == s.bastion_palette.gold);
                        lava += usize::from(block == g.lava);
                        if block == g.air && original.get_block(lx, y, lz) == Some(g.netherrack) {
                            headroom += 1;
                        }
                    }
                }
            }
            chunks.insert(pos, chunk);
        }
    }
    let exit = gate.point(gate.length + 1, 0);
    let beyond = chunks
        .entry(owner(exit))
        .or_insert_with(|| g.generate(owner(exit)));
    let semantics = BlockSemantics::new(&g.registry, s.tags.as_ref());
    let floor = state(
        beyond,
        BlockPos {
            y: exit.y - 1,
            ..exit
        },
    );
    assert!(
        semantics.is_solid(floor) && floor != g.palette.magma,
        "{family} unsafe exit {exit:?}"
    );
    for dy in 0..3 {
        let block = state(
            beyond,
            BlockPos {
                y: exit.y + dy,
                ..exit
            },
        );
        assert!(
            !semantics.is_solid(block) && !semantics.is_liquid(block),
            "{family} buried exit {exit:?}"
        );
    }
    let mut path: Vec<_> = (1..=gate.length).rev().map(|n| gate.point(n, 0)).collect();
    path.extend_from_slice(&interior);
    let yaw = match gate.outward {
        (1, 0) => 90,
        (-1, 0) => -90,
        (0, 1) => 180,
        _ => 0,
    };
    eprintln!(
        "{family} seed={} start={:?} bounds={:?}..{:?} feet={:?} yaw={yaw} door={:?} prize={:?} steps={} before_blocked={before} relieved_rock={headroom} chunks={generated} elapsed={generation:?} gold={gold} lava={lava} loot={loot:?} mobs={mobs:?}",
        g.seed,
        b.site(),
        b.min,
        b.max,
        path[0],
        gate.door,
        gate.prize,
        path.len()
    );
    eprintln!("spawn markers with dry feet and headroom {witness:?}");
    assert!(
        witness.keys().eq(mobs.keys()),
        "obstructed inhabitants {mobs:?}"
    );
    let turns: Vec<_> = path
        .iter()
        .enumerate()
        .filter_map(|(i, p)| {
            if i > 0 && i + 1 < path.len() {
                let (a, b) = (path[i - 1], path[i + 1]);
                if a.x + b.x == 2 * p.x && a.y + b.y == 2 * p.y && a.z + b.z == 2 * p.z {
                    return None;
                }
            }
            Some((p.x, p.y, p.z))
        })
        .collect();
    eprintln!("route to prize {turns:?}");
    assert!(
        floating.is_empty(),
        "{family}: detached supports {floating:?} core={:?}",
        b.core
    );
    assert!(!mobs.is_empty());
    assert_eq!(claims.len(), expected_mobs);
    assert_eq!(loot.values().sum::<usize>(), expected_chests);
    if family == "treasure" {
        assert!(gold > 0 && lava > 0);
        assert!(loot.contains_key("chests/bastion_treasure"));
        assert!(
            !magma_spawners.is_empty(),
            "missing treasure magma cube spawner"
        );
        eprintln!("treasure magma cube spawners: {magma_spawners:?}");
    }
    assert!(chunks[&owner(gate.prize)].chests.contains_key(&gate.prize));
    crate::nether::content_tests::check_loot(
        gate.prize,
        &chunks[&owner(gate.prize)].chests[&gate.prize],
    );
    assert_eq!(
        state(
            &chunks[&owner(gate.prize)],
            BlockPos {
                y: gate.prize.y + 1,
                ..gate.prize
            }
        ),
        g.air,
        "{family}: blocked prize lid"
    );
    let end = path.last().unwrap();
    assert_eq!(
        (end.x - gate.prize.x).abs() + (end.z - gate.prize.z).abs(),
        1,
        "{family} no path"
    );
    assert_eq!(end.y, gate.prize.y);
    for (i, p) in path.iter().enumerate() {
        let chunk = &chunks[&owner(*p)];
        let floor = state(chunk, BlockPos { y: p.y - 1, ..*p });
        assert!(semantics.is_solid(floor), "{family} missing deck {p:?}");
        let up = path[i.saturating_sub(1)..=(i + 1).min(path.len() - 1)]
            .iter()
            .find(|q| q.y > p.y);
        let tile = state(chunk, *p);
        if let Some(q) = up {
            let block = g.registry.by_id(tile).unwrap();
            assert_eq!(block.block.id.path(), "polished_blackstone_brick_stairs");
            let expected = match (q.x - p.x, q.z - p.z) {
                (-1, 0) => "west",
                (1, 0) => "east",
                (0, -1) => "north",
                (0, 1) => "south",
                _ => panic!("non-cardinal stair"),
            };
            assert!(
                block
                    .properties
                    .iter()
                    .any(|(key, v)| key == "facing" && v == expected)
            );
        } else {
            assert_eq!(tile, g.air, "{family} blocked {p:?}");
        }
        for dy in 1..3 {
            assert_eq!(
                state(chunk, BlockPos { y: p.y + dy, ..*p }),
                g.air,
                "{family} blocked {p:?} dy={dy}"
            );
        }
    }
    let mut seam = None;
    for pair in path.windows(2) {
        let (a, b) = (pair[0], pair[1]);
        assert_eq!((a.x - b.x).abs() + (a.z - b.z).abs(), 1);
        assert!((a.y - b.y).abs() <= 1);
        if owner(a) != owner(b) {
            seam = Some([owner(a), owner(b)]);
        }
    }
    let mut seam = seam.expect("route did not cross a chunk seam");
    seam.sort_by_key(|p| Reverse((p.x, p.z)));
    for pos in seam {
        let fresh = g.generate(pos);
        let first = &chunks[&pos];
        assert_eq!(fresh.chests, first.chests);
        assert_eq!(fresh.block_entities, first.block_entities);
        assert_eq!(fresh.extras, first.extras);
        for x in 0..16 {
            for z in 0..16 {
                for y in 0..128 {
                    assert_eq!(fresh.get_block(x, y, z), first.get_block(x, y, z));
                }
            }
        }
    }
}
