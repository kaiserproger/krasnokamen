//! A quay at the foot of the actual ruin. Local +forward points OUT to land.
use super::*;

#[derive(Clone, Copy, PartialEq)]
enum House {
    Span,
    Pens,
    Courts,
    Vault,
}

pub(super) struct Gate {
    house: House,
    pub(super) prize: BlockPos,
    pub(super) door: BlockPos,
    pub(super) outward: (i32, i32),
    pub(super) length: i32,
    landing: i32,
}

impl Gate {
    pub(super) fn select(
        source: &VillagePlanSource,
        g: &NetherGenerator,
        plan: &VillagePlan,
        lo: BlockPos,
        hi: BlockPos,
    ) -> Option<Self> {
        let root = &plan.pieces()[0];
        let PlanElement::Single { template, .. } = &root.element else {
            return None;
        };
        let house = match template.path().split('/').nth(1)? {
            "bridge" => House::Span,
            "hoglin_stable" => House::Pens,
            "units" => House::Courts,
            "treasure" => House::Vault,
            _ => return None,
        };
        let centre = plan.assembly().origin;
        let mut prizes = Vec::new();
        let mut deck = None;
        for piece in plan.pieces() {
            let PlanElement::Single { template, .. } = &piece.element else {
                continue;
            };
            let t = source.closure().piece(template)?;
            if house == House::Span && template.path().contains("/bridge_pieces/") {
                // Follow the imported span, including the rotated offset from
                // the start. Its broadest intact course is the deck.
                let mut courses = [0; 128];
                for block in t.blocks() {
                    courses[(piece.position.y + block.pos[1]) as usize] += 1;
                }
                deck = courses
                    .iter()
                    .enumerate()
                    .max_by_key(|(_, count)| **count)
                    .map(|(y, _)| (y as i32 + 1, piece.bounds_min, piece.bounds_max));
            }
            for chest in t.chests() {
                let p = placed(piece, chest.pos);
                let key = chest.loot_table.as_ref().map(|id| id.path());
                let principal = match house {
                    House::Span => key == Some("chests/bastion_bridge"),
                    House::Pens => key == Some("chests/bastion_hoglin_stable"),
                    House::Courts => template.path().contains("/center_pieces/"),
                    House::Vault => key == Some("chests/bastion_treasure"),
                };
                prizes.push((!principal, p));
            }
        }
        let preferred = match house {
            House::Span => [-1, 0, 0],
            House::Pens | House::Courts => [1, 0, 0],
            House::Vault => [0, 0, 1],
        };
        let [dx, _, dz] = root.rotation.transform(preferred);
        let mut best = None;
        let mut score = i32::MAX;
        for (index, (u, v)) in [(dx, dz), (-dz, dx), (dz, -dx), (-dx, -dz)]
            .into_iter()
            .enumerate()
        {
            // A span facing a solid ridge is still a landmark; put the
            // entrance on a flanking rampart rather than in a blind tunnel.
            let (y, a, b) = deck.filter(|_| index == 0).unwrap_or_else(|| {
                let lift = match house {
                    House::Span => 28,
                    House::Pens => 5,
                    House::Courts => 4,
                    House::Vault => 12,
                };
                (centre.y + lift, root.bounds_min, root.bounds_max)
            });
            let x = match u {
                -1 => lo.x,
                1 => hi.x,
                _ => a.x + (b.x - a.x) / 2,
            };
            let z = match v {
                -1 => lo.z,
                1 => hi.z,
                _ => a.z + (b.z - a.z) / 2,
            };
            let door = BlockPos {
                x,
                y: y.clamp(33, 104),
                z,
            };
            let (_, prize) = prizes.iter().min_by_key(|(secondary, p)| {
                (
                    *secondary,
                    (p.y - y).abs() + (p.x - x).abs() + (p.z - z).abs(),
                )
            })?;
            for length in [22, 18, 15] {
                let (ex, ez) = (x + u * (length + 1), z + v * (length + 1));
                let column = g.density_column(ex, ez);
                let slope = length - 7;
                // Prefer a real beach within stair range, then an open dock
                // over lava. A cut through a ridge is the most expensive exit.
                let (cost, landing) = ((door.y - slope).max(33)..=(door.y + slope).min(118))
                    .map(|h| {
                        let blocked = (0..4)
                            .filter(|dy| NetherGenerator::solid(&column, h + dy))
                            .count();
                        let afloat = !NetherGenerator::solid(&column, h - 1);
                        let coast = if afloat {
                            20 + (h - NETHER_LAVA_LEVEL)
                        } else {
                            (h - door.y).abs()
                        };
                        let flank = if deck.is_some() && index != 0 { 45 } else { 0 };
                        let cost = coast + 100 * blocked as i32 + 9 * index as i32 + flank;
                        (cost, h)
                    })
                    .min()?;
                if cost < score {
                    score = cost;
                    best = Some(Self {
                        house,
                        prize: *prize,
                        door,
                        outward: (u, v),
                        length,
                        landing,
                    });
                }
            }
        }
        best
    }

    pub(super) fn point(&self, forward: i32, side: i32) -> BlockPos {
        let (u, v) = self.outward;
        let steps = (forward - 5).clamp(0, self.length - 7);
        BlockPos {
            x: self.door.x + u * forward - v * side,
            y: self.door.y + (self.landing - self.door.y) * steps / (self.length - 7),
            z: self.door.z + v * forward + u * side,
        }
    }

    pub(super) fn expand(&self, min: &mut BlockPos, max: &mut BlockPos) {
        for side in [-8, 8] {
            let p = self.point(self.length + 2, side);
            min.x = min.x.min(p.x);
            min.z = min.z.min(p.z);
            max.x = max.x.max(p.x);
            max.z = max.z.max(p.z);
        }
        max.y = max.y.max((self.door.y + 15).max(self.landing + 8).min(122));
    }

    pub(super) fn write(&self, g: &NetherGenerator, chunk: &mut Chunk, palette: &BastionPalette) {
        for forward in 1..=self.length + 2 {
            // The first bay is a gatehouse. Further out the road narrows to a
            // broken parapet and fans into the landing again.
            let bay = forward <= 5;
            let beach = forward > self.length;
            let width = if bay {
                4
            } else if beach {
                2
            } else if forward > self.length - 3 {
                3
            } else {
                2
            };
            for side in -8_i32..=8 {
                let p = self.point(forward, side);
                if !owns(chunk, p) {
                    continue;
                }
                let d = side.abs();
                let clear = if bay {
                    16 - d * d / 5
                } else if beach {
                    5 - d
                } else {
                    9 - d
                };
                for y in p.y..(p.y + clear).min(123) {
                    put(chunk, p.x, y, p.z, g.air);
                }
                if d > width {
                    continue;
                }
                // Include the step *off* the last polished slab. Otherwise the
                // solver picks raw land that a subsequent tree, spike or stamp
                // can block, or that is only air above a lava inlet.
                if beach {
                    for y in (24..p.y).rev() {
                        let state =
                            chunk.get_block(p.x.rem_euclid(16) as u8, y, p.z.rem_euclid(16) as u8);
                        if y < p.y - 1 && state != Some(g.air) && state != Some(g.lava) {
                            break;
                        }
                        put(chunk, p.x, y, p.z, g.palette.blackstone);
                    }
                    continue;
                }
                let stone = if g.hash(p.x, p.y, p.z, 0x51554159).is_multiple_of(7) {
                    palette.cracked
                } else {
                    palette.bricks
                };
                let leg =
                    (forward == 2 || forward == 5 || forward % 6 == 0 || forward == self.length)
                        && d >= width - 1;
                for y in (if leg { 24 } else { p.y - 2 }..p.y).rev() {
                    let state =
                        chunk.get_block(p.x.rem_euclid(16) as u8, y, p.z.rem_euclid(16) as u8);
                    if y < p.y - 2 && state != Some(g.air) && state != Some(g.lava) {
                        break;
                    }
                    let block = if y == p.y - 1 {
                        if d == 0 { palette.polished } else { stone }
                    } else if y < p.y - 3 {
                        g.palette.basalt
                    } else {
                        g.palette.blackstone
                    };
                    put(chunk, p.x, y, p.z, block);
                }
                if d < 2 {
                    for adjacent in [forward - 1, forward + 1] {
                        let next = self.point(adjacent, side);
                        if next.y > p.y {
                            put(chunk, p.x, p.y, p.z, stair(palette, p, next));
                        }
                    }
                }
                if bay {
                    self.arch(chunk, palette, p, side, forward);
                } else if d == width && forward % 4 == 0 && forward < self.length - 2 {
                    put(chunk, p.x, p.y, p.z, palette.chiseled);
                    put(chunk, p.x, p.y + 1, p.z, palette.lantern);
                }
            }
        }
    }

    fn arch(&self, chunk: &mut Chunk, p: &BastionPalette, at: BlockPos, side: i32, row: i32) {
        let mut set = |h, s| put(chunk, at.x, at.y + h, at.z, s);
        let d = side.abs();
        let rib = row == 2 || row == 5;
        match self.house {
            House::Span => {
                // Two leaning tusks, open to the sky above the span.
                if rib && d >= 3 {
                    for h in 0..=5 + (4 - d) * 3 {
                        set(h, p.bricks);
                    }
                    set(6 + (4 - d) * 3, p.chiseled);
                } else if rib && d == 2 {
                    set(8, p.polished);
                    set(9, p.chiseled);
                    set(10, p.lantern);
                }
            }
            House::Pens => {
                // Low comb roof and open chain screens.
                if d == 3 {
                    for h in 0..4 {
                        set(h, if rib { p.bricks } else { p.chain });
                    }
                }
                if rib || d == 3 {
                    set(4, p.polished);
                }
                if rib && d % 2 == 0 {
                    set(5, p.chiseled);
                }
                if rib && d == 4 {
                    set(6, p.lantern);
                }
            }
            House::Courts => {
                // Offset two-storey arcade with an inhabited-looking balcony.
                if d == 3 && rib {
                    for h in 0..=if side < 0 { 9 } else { 6 } {
                        set(h, p.bricks);
                    }
                }
                if d <= 3 && (rib || row == 3) {
                    set(5, p.polished);
                }
                if side < 0 && rib {
                    set(9, p.chiseled);
                }
                if d == 2 && rib {
                    set(6, p.lantern);
                }
            }
            House::Vault => {
                // Tall stepped crown with an inset eye and barred flanks.
                if d >= 3 {
                    for h in 0..(12 - d) {
                        set(h, if rib || d == 4 { p.bricks } else { p.chain });
                    }
                }
                if rib {
                    for h in (8 - d / 2)..=(12 - d) {
                        set(h, p.polished);
                    }
                    set(13 - d, p.chiseled);
                    if d == 0 || d == 4 {
                        set(14 - d, p.lantern);
                    }
                }
            }
        }
        if d == 2 && row == 1 {
            set(0, p.chiseled);
            set(1, p.lantern);
        }
    }
}
