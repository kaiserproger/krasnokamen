//! Traverse actual decorated blocks. A break in one lava transect could just
//! be an island, and a high ceiling alone doesn't make a walkable gallery.

use super::*;

const WIDTH: usize = 128;
const STRIDE: usize = WIDTH + 2;

#[derive(Clone, Copy)]
enum Cell {
    Closed,
    Lava { open: bool },
    Floor(i32),
}

fn surface(g: &NetherGenerator) -> Vec<Cell> {
    let mut map = vec![Cell::Closed; STRIDE * STRIDE];
    let p = &g.palette;
    let rock = [
        g.netherrack,
        p.basalt,
        p.blackstone,
        p.soul_soil,
        p.soul_sand,
    ];
    for cz in -4..4 {
        for cx in -4..4 {
            let chunk = g.generate(ChunkPos { x: cx, z: cz });
            for z in 0..16 {
                for x in 0..16 {
                    let at = |y| chunk.get_block(x, y, z).unwrap();
                    let i = (1 + (cz + 4) as usize * 16 + usize::from(z)) * STRIDE
                        + 1
                        + (cx + 4) as usize * 16
                        + usize::from(x);
                    if (1..32).rev().any(|y| at(y) == g.lava) {
                        // Connect even submerged tunnels to avoid mistaking a
                        // bridge over one pool for two separate basins.
                        let open = at(31) == g.lava && (32..44).all(|y| at(y) == g.air);
                        map[i] = Cell::Lava { open };
                    } else if let Some(y) = (32..90).find(|&y| {
                        let b = at(y);
                        (rock.contains(&b) || p.nylium.contains(&b))
                            && (1..=3).all(|dy| at(y + dy) == g.air)
                    }) {
                        map[i] = Cell::Floor(y);
                    }
                }
            }
        }
    }
    map
}

#[test]
fn separate_lava_bowls_and_continuous_dry_routes_survive_decoration() {
    let blocks = registry();
    let mut stack = Vec::new();
    for seed in [81, 1234, 712816] {
        let mut map = surface(&NetherGenerator::new(seed, blocks.clone()));
        let (mut pools, mut enclosed, mut walk) = (0, 0, 0);
        for start in 0..map.len() {
            if matches!(map[start], Cell::Closed) {
                continue;
            }
            stack.push((start, map[start]));
            map[start] = Cell::Closed;
            let (mut open, mut edge) = (0, false);
            while let Some((i, cell)) = stack.pop() {
                let (x, z) = (i % STRIDE, i / STRIDE);
                edge |= x == 1 || x == WIDTH || z == 1 || z == WIDTH;
                match cell {
                    Cell::Lava { open: true } => open += 1,
                    Cell::Floor(_) => {
                        walk = walk.max(x.abs_diff(start % STRIDE).max(z.abs_diff(start / STRIDE)));
                    }
                    _ => {}
                }
                for j in [i - 1, i + 1, i - STRIDE, i + STRIDE] {
                    let reachable = match (cell, map[j]) {
                        (Cell::Lava { .. }, Cell::Lava { .. }) => true,
                        (Cell::Floor(a), Cell::Floor(b)) => a.abs_diff(b) <= 1,
                        _ => false,
                    };
                    if reachable {
                        stack.push((j, map[j]));
                        map[j] = Cell::Closed;
                    }
                }
            }
            if open >= 32 {
                pools += 1;
                enclosed += usize::from(!edge);
            }
        }
        eprintln!("seed={seed} pools={pools} enclosed={enclosed} dry_span={walk}");
        if pools >= 2 && enclosed > 0 && walk >= 32 {
            return;
        }
    }
    panic!("no enclosed open pool separate from another basin alongside a dry route");
}
