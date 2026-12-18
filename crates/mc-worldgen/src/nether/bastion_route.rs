//! Trace the least invasive breach through the authored courses. Only the
//! resulting footfalls live in the start cache, not a second copy of the ruin.
use super::*;
use std::cmp::Reverse;
use std::collections::BinaryHeap;

#[derive(Clone, Copy, Default)]
struct Column {
    wall: u128,
    protected: u128,
    inhabitants: u128,
}

impl Column {
    fn cost(self, y: i32) -> Option<u32> {
        // Clearance for a step in either direction, not merely a standing body.
        let floor = 1_u128 << (y - 1);
        let head = 7_u128 << y;
        if (self.protected | self.inhabitants) & (floor | head) != 0 {
            return None;
        }
        Some(2 + 16 * (self.wall & head).count_ones() + 4 * u32::from(self.wall & floor == 0))
    }
}

pub(super) fn trace(
    s: &NetherStructures,
    g: &NetherGenerator,
    b: &Bastion,
    gate: &Gate,
) -> Vec<BlockPos> {
    let (lo, hi) = b.core;
    let width = (hi.x - lo.x + 1) as usize;
    let area = width * (hi.z - lo.z + 1) as usize;
    let col = |p: BlockPos| (p.z - lo.z) as usize * width + (p.x - lo.x) as usize;
    let mut columns = vec![Column::default(); area];
    for piece in b.plan.pieces() {
        let PlanElement::Single { template, .. } = &piece.element else {
            continue;
        };
        let t = s
            .bastions
            .closure()
            .piece(template)
            .expect("resolved bastion piece");
        // The vault island is assembled *on top of* a lava piece. Unioning
        // the masks would classify even its dry chest surround as lava.
        let mut record = |local, state| {
            let p = placed(piece, local);
            let c = &mut columns[col(p)];
            let bit = 1_u128 << p.y;
            c.wall = (c.wall & !bit) | (u128::from(state != g.air) << p.y);
            c.protected &= !bit;
            if state == s.bastion_palette.gold || state == g.lava {
                c.protected |= bit;
            }
        };
        for block in t.blocks() {
            record(block.pos, block.state);
        }
        for &pos in t.air_cells() {
            record(pos, g.air);
        }
        for jigsaw in t.jigsaws() {
            record(jigsaw.pos, jigsaw.final_state);
        }
        for local in t
            .chests()
            .iter()
            .map(|c| c.pos)
            .chain(t.block_entities().iter().map(|e| e.pos))
        {
            let p = placed(piece, local);
            columns[col(p)].protected |= 3 << p.y;
        }
        for entity in t.entities() {
            let p = placed(piece, entity.block_position);
            // The marker settles one block. Neither its floor nor the two
            // occupied cells may become a stair or a cleared passage.
            columns[col(p)].inhabitants |= 15 << (p.y - 2);
        }
    }

    // Search only between the two levels, allowing a rest on any course.
    // Cardinal, monotone stairs avoid cliff drops and stacked switchbacks.
    let a = gate.door;
    let prize = gate.prize;
    let base = a.y.min(prize.y);
    let levels = (a.y - prize.y).unsigned_abs() as usize + 1;
    let index = |p: BlockPos| (p.y - base) as usize * area + col(p);
    let position = |i: usize| BlockPos {
        x: lo.x + (i % width) as i32,
        y: base + (i / area) as i32,
        z: lo.z + ((i % area) / width) as i32,
    };
    let mut steps = vec![(u32::MAX, u32::MAX); area * levels];
    let mut front = BinaryHeap::new();
    let distance = |p: BlockPos| (prize.x - p.x).unsigned_abs() + (prize.z - p.z).unsigned_abs();
    if columns[col(a)].cost(a.y).is_none() {
        return Vec::new();
    }
    steps[index(a)] = (0, u32::MAX);
    front.push(Reverse((0, 0, index(a))));
    while let Some(Reverse((_, cost, i))) = front.pop() {
        if cost != steps[i].0 {
            continue;
        }
        let p = position(i);
        if p.y == prize.y && distance(p) == 1 {
            let mut path = Vec::new();
            let mut current = i as u32;
            while current != u32::MAX {
                path.push(position(current as usize));
                current = steps[current as usize].1;
            }
            path.reverse();
            return path;
        }
        for (dx, dz) in [(1, 0), (0, 1), (-1, 0), (0, -1)] {
            let (x, z) = (p.x + dx, p.z + dz);
            if !(lo.x..=hi.x).contains(&x) || !(lo.z..=hi.z).contains(&z) {
                continue;
            }
            for dy in 0..=i32::from(p.y != prize.y) {
                let q = BlockPos {
                    x,
                    y: p.y + dy * (prize.y - p.y).signum(),
                    z,
                };
                let Some(price) = columns[col(q)].cost(q.y) else {
                    continue;
                };
                let candidate = cost + price;
                let next = index(q);
                if candidate >= steps[next].0 {
                    continue;
                }
                // A stair run cannot reverse into its own headroom. A switchback
                // over the same column needs room for the floor and three air
                // cells. Earlier levels are farther away (monotone grades).
                let mut prior = steps[i].1;
                while prior != u32::MAX {
                    let j = prior as usize;
                    if (j / area).abs_diff(next / area) >= 4 {
                        prior = u32::MAX;
                        break;
                    }
                    if j % area == next % area {
                        break;
                    }
                    prior = steps[j].1;
                }
                if prior == u32::MAX {
                    steps[next] = (candidate, i as u32);
                    let left = distance(q)
                        .saturating_sub(1)
                        .max((q.y - prize.y).unsigned_abs());
                    front.push(Reverse((candidate + 2 * left, candidate, next)));
                }
            }
        }
    }
    Vec::new()
}

pub(super) fn mend(
    s: &NetherStructures,
    g: &NetherGenerator,
    chunk: &mut Chunk,
    path: &[BlockPos],
) {
    for (index, &p) in path.iter().enumerate() {
        if !owns(chunk, p) {
            continue;
        }
        let floor = match index % 12 {
            0 => g.palette.glowstone,
            6 => s.bastion_palette.chiseled,
            _ => s.bastion_palette.polished,
        };
        let step = [index.wrapping_sub(1), index + 1]
            .into_iter()
            .filter_map(|i| path.get(i))
            .find(|q| q.y > p.y)
            .map_or(g.air, |&q| stair(&s.bastion_palette, p, q));
        for y in p.y - 1..=p.y + 2 {
            let pos = BlockPos { y, ..p };
            if !chunk.chests.contains_key(&pos) && !chunk.block_entities.contains_key(&pos) {
                let block = match y - p.y {
                    -1 => floor,
                    0 => step,
                    _ => g.air,
                };
                put(chunk, p.x, y, p.z, block);
            }
        }
    }
}
