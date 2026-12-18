use super::*;
use std::collections::BTreeMap;
use std::sync::LazyLock;

mod halo;
mod survey;

fn generator(seed: i64) -> NetherGenerator {
    static BLOCKS: LazyLock<Arc<BlockRegistry>> = LazyLock::new(|| {
        Arc::new(
            BlockRegistry::from_report(&mc_data::blocks::krasnokamen_required_blocks_report())
                .unwrap(),
        )
    });
    NetherGenerator::new(seed, BLOCKS.clone())
}

fn bare(g: &NetherGenerator, pos: ChunkPos) -> Chunk {
    Chunk::empty_with_geometry(pos, g.air, g.biomes[0].clone(), g.geometry)
}

#[test]
fn ledge_keeps_both_root_beds_and_prunes_the_stranded_tip_only() {
    let g = generator(1234);
    let p = &g.palette;
    // An upturned four-block blade. Leave its fourth block in open air, but
    // remove the only path to it by putting two nylium shelves through the rib.
    let floor = 43;
    let lip = floor + 11;
    let (x, z) = (-40..=40)
        .flat_map(|a| (-40..=40).map(move |b| (9 * a + 4i32, 9 * b + 4i32)))
        .find(|&(x, z)| {
            (4..=11).contains(&x.rem_euclid(16))
                && (4..=11).contains(&z.rem_euclid(16))
                && [x + 2, x + 3].iter().all(|&wx| {
                    g.biome_index(wx, z - 1) == 2
                        && (1..=4).contains(&(g.hash(wx, lip, z - 1, 0x504c414e54) % 13))
                })
        })
        .expect("warped site with two eligible roots");
    let pos = ChunkPos {
        x: x.div_euclid(16),
        z: z.div_euclid(16),
    };
    let (lx, lz) = (x.rem_euclid(16) as u8, z.rem_euclid(16) as u8);
    for ledge in [false, true] {
        let mut chunk = bare(&g, pos);
        let _ = chunk.set_block(lx, floor, lz, p.nylium[1]);
        if ledge {
            for dx in [2, 3] {
                for y in floor..lip {
                    let _ = chunk.set_block(lx + dx, y, lz - 1, g.netherrack);
                }
                let _ = chunk.set_block(lx + dx, lip, lz - 1, p.nylium[1]);
            }
        }
        let mut plan = Plan {
            kind: Kind::Fungus(1),
            x,
            y: floor,
            z,
            columns: [Column::default(); AREA],
        };
        plan.grow(256);
        assert!(plan.fit(&g, &chunk, &Sites::new(pos, &[])));
        plan.paint(&g, &mut chunk);
        g.decorate_reserved(&mut chunk, &[]);
        assert_eq!(chunk.get_block(lx + 1, lip - 1, lz), Some(p.wart[1]));
        for dx in [2, 3] {
            let ground = if ledge { p.nylium[1] } else { p.wart[1] };
            let above = if ledge { p.roots[1] } else { g.air };
            assert_eq!(chunk.get_block(lx + dx, lip, lz - 1), Some(ground));
            assert_eq!(chunk.get_block(lx + dx, lip + 1, lz - 1), Some(above));
        }
        let tip = if ledge { g.air } else { p.wart[1] };
        assert_eq!(chunk.get_block(lx + 4, lip, lz - 1), Some(tip));
    }
}

#[test]
fn branches_remain_connected_to_natural_support_in_both_generation_orders() {
    let g = generator(1234);
    let mut seen = [0; 4];
    let mut crossed = [0; 4];
    let mut reserved = [false; 4];
    for (offset, biome) in [1, 2, 0, 1, 2, 0].into_iter().enumerate() {
        let pos = region(&g, biome, offset as i32 * 31);
        let chunks = grove(&g, pos, false);
        let reversed = grove(&g, pos, true);
        for (key, a) in &chunks {
            let b = &reversed[key];
            for x in 0..16 {
                for z in 0..16 {
                    for y in 32..123 {
                        assert_eq!(
                            a.get_block(x, y, z),
                            b.get_block(x, y, z),
                            "{key:?} {x} {y} {z}"
                        );
                    }
                }
            }
        }
        for component in components(&g, &chunks) {
            let (kind, root) = classify(&g, &chunks, &component);
            seen[kind] += 1;
            let remote = component
                .keys()
                .filter(|&&pt| chunk_key(pt) != chunk_key(root))
                .max_by_key(|&&(x, _, z)| (x - root.0).abs().max((z - root.2).abs()));
            if let Some(&tip) = remote {
                crossed[kind] += 1;
                // Adjacent crowns may touch. Choose a single tree so we can
                // require every piece, including its distant root, to disappear.
                if !reserved[kind]
                    && (tip.0 < 0 || tip.2 < 0)
                    && component.keys().all(|&(x, _, z)| {
                        x.div_euclid(SIDE) == root.0.div_euclid(SIDE)
                            && z.div_euclid(SIDE) == root.2.div_euclid(SIDE)
                    })
                {
                    check_reservation(&g, &component, root, tip);
                    reserved[kind] = true;
                }
            }
        }
        if reserved.iter().all(|&done| done) {
            break;
        }
    }
    eprintln!("whole components crimson/warped/lantern/pendant {seen:?}, crossed {crossed:?}");
    assert!(seen.iter().all(|&n| n > 0));
    assert!(
        reserved[0] || reserved[1],
        "no reserved forest seam {reserved:?}"
    );
    assert!(
        reserved[2] || reserved[3],
        "no reserved light seam {reserved:?}"
    );
}

type Point = (i32, i32, i32);
type Grove = BTreeMap<(i32, i32), Chunk>;
type Component = BTreeMap<Point, BlockStateId>;

fn region(g: &NetherGenerator, biome: usize, offset: i32) -> ChunkPos {
    (offset..offset + 1024)
        .map(|i| ChunkPos {
            x: -160 + (i * 31) % 251,
            z: -160 + (i * 53) % 257,
        })
        .find(|p| {
            let (x, z) = (p.x * 16 + 8, p.z * 16 + 8);
            g.biome_index(x, z) == biome && g.floor(x, z).is_some()
        })
        .expect("region with an open forest floor")
}

fn grove(g: &NetherGenerator, pos: ChunkPos, reverse: bool) -> Grove {
    let sign = if reverse { -1 } else { 1 };
    let mut result = Grove::new();
    for dx in -1..=1 {
        for dz in -1..=1 {
            let x = pos.x + dx * sign;
            let z = pos.z + dz * sign;
            result.insert((x, z), g.generate(ChunkPos { x, z }));
        }
    }
    result
}

fn chunk_key((x, _, z): Point) -> (i32, i32) {
    (x.div_euclid(16), z.div_euclid(16))
}

fn at(chunks: &Grove, pt @ (x, y, z): Point) -> Option<BlockStateId> {
    chunks
        .get(&chunk_key(pt))?
        .get_block(x.rem_euclid(16) as u8, y, z.rem_euclid(16) as u8)
}

fn components(g: &NetherGenerator, chunks: &Grove) -> Vec<Component> {
    let p = &g.palette;
    let mut remaining = Component::new();
    for (&(cx, cz), chunk) in chunks {
        for lx in 0..16 {
            for lz in 0..16 {
                let x = cx * 16 + i32::from(lx);
                let z = cz * 16 + i32::from(lz);
                for y in 32..123 {
                    let b = chunk.get_block(lx, y, lz).unwrap();
                    if b == g.air || b == g.netherrack {
                        continue;
                    }
                    if p.stems.contains(&b)
                        || p.wart.contains(&b)
                        || [p.shroomlight, p.glowstone, p.lantern_wood].contains(&b)
                    {
                        remaining.insert((x, y, z), b);
                    } else if p.vines.contains(&b) || p.vine_bodies.contains(&b) {
                        let k = usize::from(b == p.vines[1] || b == p.vine_bodies[1]);
                        let step = if k == 0 { -1 } else { 1 };
                        let support = if k == 0 { p.wart[0] } else { p.nylium[1] };
                        let base = chunk.get_block(lx, y - step, lz).unwrap();
                        assert!(
                            [support, p.vine_bodies[k]].contains(&base),
                            "vine at {x} {y} {z}"
                        );
                        if b == p.vine_bodies[k] {
                            let next = chunk.get_block(lx, y + step, lz).unwrap();
                            assert!([p.vines[k], p.vine_bodies[k]].contains(&next));
                        }
                    } else if p.roots.contains(&b) || p.fungi.contains(&b) || b == p.sprouts {
                        assert!(p.nylium.contains(&chunk.get_block(lx, y - 1, lz).unwrap()));
                    }
                }
            }
        }
    }
    let mut complete = Vec::new();
    let luminous = |block| [p.glowstone, p.lantern_wood].contains(&block);
    while let Some((first, b)) = remaining.pop_first() {
        let mut members = Component::from([(first, b)]);
        let mut stack = vec![first];
        let mut edge = false;
        while let Some((x, y, z)) = stack.pop() {
            for pt in [
                (x - 1, y, z),
                (x + 1, y, z),
                (x, y - 1, z),
                (x, y + 1, z),
                (x, y, z - 1),
                (x, y, z + 1),
            ] {
                if let Some(&block) = remaining.get(&pt) {
                    // A nearby fungus is not a substitute for the missing
                    // natural support of a hanging or rising light.
                    if luminous(block) == luminous(b) {
                        remaining.remove(&pt);
                        members.insert(pt, block);
                        stack.push(pt);
                    }
                } else if !chunks.contains_key(&chunk_key(pt)) {
                    edge = true;
                }
            }
        }
        if !edge {
            complete.push(members);
        }
    }
    complete
}

fn classify(g: &NetherGenerator, chunks: &Grove, c: &Component) -> (usize, Point) {
    let p = &g.palette;
    for (&pt, &block) in c {
        let (x, y, z) = pt;
        if let Some(k) = p.stems.iter().position(|&b| b == block)
            && at(chunks, (x, y - 1, z)) == Some(p.nylium[k])
        {
            assert!(c.values().any(|&b| b == p.wart[k]));
            assert!(c.values().any(|&b| b == p.shroomlight));
            let arms = [(1, 0), (-1, 0), (0, 1), (0, -1)]
                .into_iter()
                .filter(|&(dx, dz)| {
                    (y + 2..=y + 12).any(|h| c.get(&(x + dx, h, z + dz)) == Some(&block))
                })
                .count();
            assert!(arms >= 2, "unbranched tree on {pt:?}");
            assert!(c.contains_key(&(x, y + 7, z)), "short tree on {pt:?}");
            return (k, pt);
        }
        if block == p.lantern_wood && g.solid_at(x, y - 1, z) {
            assert!(at(chunks, (x, y - 1, z)).is_some_and(|b| b != g.air && b != g.lava));
            assert!(
                c.iter().any(|(&(a, h, b), &id)| {
                    (a, b) == (x, z) && h >= y + 9 && id == p.glowstone
                }),
                "no central light high above the forks at {pt:?}"
            );
            let arms = [(1, 0), (-1, 0), (0, 1), (0, -1)]
                .into_iter()
                .filter(|&(dx, dz)| {
                    c.iter().any(|(&(a, h, b), &id)| {
                        id == p.glowstone && (a - x) * dx + (b - z) * dz >= 2 && h >= y + 5
                    })
                })
                .count();
            assert!(arms >= 3, "missing illuminated forks at {pt:?}");
            assert!(
                c.keys()
                    .any(|&(a, h, b)| h >= y + 6 && (a - x).abs() + (b - z).abs() >= 3)
            );
            assert!(c.values().filter(|&&b| b == p.glowstone).count() >= 6);
            return (2, pt);
        }
    }
    let root = c
        .keys()
        .copied()
        .filter(|&(x, y, z)| g.solid_at(x, y + 1, z) && c.get(&(x, y - 1, z)) == Some(&p.glowstone))
        .max_by_key(|pt| pt.1)
        .unwrap_or_else(|| panic!("floating component {c:?}"));
    assert!(
        c.keys()
            .any(|&(x, y, z)| y < root.1 - 2 && (x - root.0).abs() + (z - root.2).abs() >= 3),
        "no diverging arm below {root:?}: {c:?}"
    );
    let (x, y, z) = root;
    let ceiling = at(chunks, (x, y + 1, z)).unwrap();
    assert!(ceiling != g.air && ceiling != g.lava);
    let drops = [(1, 0), (-1, 0), (0, 1), (0, -1)]
        .into_iter()
        .filter(|&(dx, dz)| {
            c.keys().any(|&(a, h, b)| {
                (a - x) * dx + (b - z) * dz >= 2 && h <= y - 4 && c.contains_key(&(a, h + 1, b))
            })
        })
        .count();
    assert!(drops >= 3, "no distinct pendant drops at {root:?}: {c:?}");
    (3, root)
}

fn check_reservation(g: &NetherGenerator, c: &Component, root: Point, (x, y, z): Point) {
    // Approach with one inclusive corner on the tip and another reservation
    // just outside the entire crown. Expanding the rectangles breaks the control.
    let bricks = try_resolve(&g.registry, "minecraft:nether_bricks").unwrap();
    let outside = ([root.0 - 6, root.2 - 1], [root.0 - 5, root.2 + 1]);
    let approach = ([x, z], [x, z]);
    let mut keys: Vec<_> = c.keys().copied().map(chunk_key).collect();
    keys.sort_unstable();
    keys.dedup();
    let render = |keys: &[(i32, i32)], sites: &[Reservation], built: bool| {
        let mut chunks = Grove::new();
        for &(cx, cz) in keys {
            let mut chunk = bare(g, ChunkPos { x: cx, z: cz });
            g.fill_landscape(&mut chunk);
            if built {
                for (h, b) in [(y - 1, bricks), (y, g.air), (y + 1, g.air), (y + 2, bricks)] {
                    put(&mut chunk, x, h, z, b);
                }
            }
            let selected: Vec<_> = sites
                .iter()
                .copied()
                .filter(|&([x0, z0], [x1, z1])| {
                    x0 <= cx * 16 + 23
                        && x1 >= cx * 16 - 8
                        && z0 <= cz * 16 + 23
                        && z1 >= cz * 16 - 8
                })
                .collect();
            g.decorate_reserved(&mut chunk, &selected);
            chunks.insert((cx, cz), chunk);
        }
        chunks
    };
    let control = render(&keys, &[outside], false);
    let chunks = render(&keys, &[outside, approach], true);
    keys.reverse();
    let reversed = render(&keys, &[approach, outside], true);
    for (&pt, &block) in c {
        assert_eq!(
            at(&control, pt),
            Some(block),
            "halo wrongly reserved {pt:?}"
        );
        assert_ne!(
            at(&chunks, pt),
            Some(block),
            "cut branch left behind at {pt:?}"
        );
    }
    for (h, b) in [(y - 1, bricks), (y, g.air), (y + 1, g.air), (y + 2, bricks)] {
        assert_eq!(at(&chunks, (x, h, z)), Some(b));
    }
    for (key, chunk) in chunks {
        let other = &reversed[&key];
        for lx in 0..16 {
            for lz in 0..16 {
                for h in 0..=NETHER_CEILING_Y {
                    assert_eq!(
                        chunk.get_block(lx, h, lz),
                        other.get_block(lx, h, lz),
                        "reservation order at {key:?} {lx} {h} {lz}"
                    );
                }
            }
        }
    }
}
