//! Bastions retain their imported assembly, absolute start and placement stream.
//! Fit rock to its stepped outline first; mend one route after degradation.
use super::*;
use crate::village::plan_source::{PlanElement, PlanPiece, VillagePlan};
use std::sync::OnceLock;

#[path = "bastion_gate.rs"]
mod gate;
#[path = "bastion_route.rs"]
mod route;
use gate::Gate;

pub(super) const REACH: i32 = 24;
const SHOULDER: i32 = 10;

#[cfg(test)]
#[path = "bastion_tests.rs"]
mod tests;

pub(super) struct BastionPalette {
    bricks: BlockStateId,
    cracked: BlockStateId,
    chiseled: BlockStateId,
    polished: BlockStateId,
    chain: BlockStateId,
    lantern: BlockStateId,
    gold: BlockStateId,
    stairs: [BlockStateId; 4],
}

impl BastionPalette {
    pub(super) fn load(registry: &BlockRegistry) -> Result<Self, String> {
        let b = |name| try_resolve(registry, name).map_err(|e| e.to_string());
        let stair = |facing: &str| {
            registry
                .by_name_and_props_or_default(
                    &id("minecraft:polished_blackstone_brick_stairs"),
                    &[("facing".into(), facing.into())],
                )
                .ok_or_else(|| format!("missing bastion stairs facing {facing}"))
        };
        Ok(Self {
            bricks: b("minecraft:polished_blackstone_bricks")?,
            cracked: b("minecraft:cracked_polished_blackstone_bricks")?,
            chiseled: b("minecraft:chiseled_polished_blackstone")?,
            polished: b("minecraft:polished_blackstone")?,
            chain: b("minecraft:iron_chain")?,
            lantern: b("minecraft:lantern")?,
            gold: b("minecraft:gold_block")?,
            stairs: [
                stair("east")?,
                stair("south")?,
                stair("west")?,
                stair("north")?,
            ],
        })
    }
}

fn stair(palette: &BastionPalette, p: BlockPos, higher: BlockPos) -> BlockStateId {
    let face = match (higher.x - p.x, higher.z - p.z) {
        (1, 0) => 0,
        (0, 1) => 1,
        (-1, 0) => 2,
        (0, -1) => 3,
        _ => unreachable!("cardinal stair run"),
    };
    palette.stairs[face]
}

pub(super) struct Bastion {
    pub(super) plan: Arc<VillagePlan>,
    pub(super) min: BlockPos,
    pub(super) max: BlockPos,
    core: (BlockPos, BlockPos),
    gate: Option<Gate>,
    route: OnceLock<Vec<BlockPos>>,
}

fn placed(piece: &PlanPiece, local: [i32; 3]) -> BlockPos {
    let [x, y, z] = piece.rotation.transform(local);
    BlockPos {
        x: piece.position.x + x,
        y: piece.position.y + y,
        z: piece.position.z + z,
    }
}

impl Bastion {
    pub(super) fn new(source: &VillagePlanSource, g: &NetherGenerator, plan: VillagePlan) -> Self {
        let (lo, hi) = plan::piece_bounds(&plan);
        let gate = Gate::select(source, g, &plan, lo, hi);
        let mut min = BlockPos {
            x: lo.x - SHOULDER,
            y: lo.y.min(24),
            z: lo.z - SHOULDER,
        };
        let mut max = BlockPos {
            x: hi.x + SHOULDER,
            y: hi.y.max((hi.y + 6).min(122)),
            z: hi.z + SHOULDER,
        };
        if let Some(gate) = &gate {
            gate.expand(&mut min, &mut max);
        }
        Self {
            plan: Arc::new(plan),
            min,
            max,
            core: (lo, hi),
            gate,
            route: OnceLock::new(),
        }
    }

    pub(super) fn site(&self) -> GeneratedStructureSite {
        plan::jigsaw_site(&self.plan)
    }

    // Unite the *local* heights of the pieces, not the huge enclosing box. The
    // short cells of a stable and the air beneath a bridge must stay distinct
    // from the towers. A ragged sloping lip rejoins the original cavern.
    fn excavate(&self, g: &NetherGenerator, chunk: &mut Chunk) {
        let (ox, oz) = (chunk.pos.x * 16, chunk.pos.z * 16);
        let mut cuts = [(i32::MAX, i32::MIN); 256];
        for piece in self.plan.pieces() {
            let (a, b) = (piece.bounds_min, piece.bounds_max);
            for z in (a.z - SHOULDER).max(oz)..=(b.z + SHOULDER).min(oz + 15) {
                let dz = z - z.clamp(a.z, b.z);
                for x in (a.x - SHOULDER).max(ox)..=(b.x + SHOULDER).min(ox + 15) {
                    let dx = x - x.clamp(a.x, b.x);
                    let distance = (dx * dx + dz * dz).isqrt();
                    if distance > SHOULDER {
                        continue;
                    }
                    let cut = &mut cuts[((z - oz) * 16 + x - ox) as usize];
                    let retreat = (distance - 3).max(0).pow(2);
                    cut.0 = cut.0.min(a.y + retreat / 2);
                    cut.1 = cut.1.max(b.y + 4 - retreat);
                }
            }
        }
        for (index, (bottom, top)) in cuts.into_iter().enumerate() {
            if bottom > top {
                continue;
            }
            let (x, z) = ((index % 16) as u8, (index / 16) as u8);
            let rock = g.hash(
                (ox + i32::from(x)).div_euclid(3),
                0,
                (oz + i32::from(z)).div_euclid(3),
                0x5343415250,
            );
            let top = (top + (rock % 5) as i32 - 2).min(122);
            for y in bottom.max(NETHER_LAVA_LEVEL)..=top {
                if chunk.get_block(x, y, z) != Some(g.air) {
                    chunk.set_block(x, y, z, g.air);
                }
            }
        }
    }

    // Weathering can remove the last course under a guard, including on
    // the treasure island over lava. Keep the imported marker and claim
    // untouched; mend only a missing landing, not the surrounding ruin.
    fn landings(&self, s: &NetherStructures, g: &NetherGenerator, chunk: &mut Chunk) {
        let (ox, oz) = (chunk.pos.x * 16, chunk.pos.z * 16);
        for piece in self.plan.pieces() {
            if piece.bounds_min.x > ox + 15
                || piece.bounds_max.x < ox
                || piece.bounds_min.z > oz + 15
                || piece.bounds_max.z < oz
            {
                continue;
            }
            let PlanElement::Single { template, .. } = &piece.element else {
                continue;
            };
            let t = s
                .bastions
                .closure()
                .piece(template)
                .expect("resolved bastion piece");
            for entity in t.entities() {
                let p = placed(piece, entity.block_position);
                if !owns(chunk, p) {
                    continue;
                }
                let (x, z) = ((p.x - ox) as u8, (p.z - oz) as u8);
                if chunk.get_block(x, p.y - 1, z) == Some(g.air)
                    && chunk.get_block(x, p.y - 2, z) == Some(g.air)
                {
                    chunk.set_block(x, p.y - 2, z, s.bastion_palette.bricks);
                }
            }
        }
    }

    // A broken perimeter can hang above the sea. Continue only the masonry
    // at the foot of the building, never the floating walkways inside it.
    fn footings(&self, g: &NetherGenerator, chunk: &mut Chunk, palette: &BastionPalette) {
        let (lo, hi) = self.core;
        let (ox, oz) = (chunk.pos.x * 16, chunk.pos.z * 16);
        for x in lo.x.max(ox)..=hi.x.min(ox + 15) {
            for z in lo.z.max(oz)..=hi.z.min(oz + 15) {
                let (lx, lz) = ((x - ox) as u8, (z - oz) as u8);
                // Start under the highest surviving foundation course. An
                // isolated block down at the waterline is not evidence that
                // the wall above it actually reaches that block.
                let mut pier = false;
                for y in (24..=lo.y.max(34)).rev() {
                    let s = chunk.get_block(lx, y, lz).expect("bastion foundation");
                    if y >= lo.y
                        && [
                            g.palette.blackstone,
                            palette.bricks,
                            palette.cracked,
                            palette.chiseled,
                            palette.polished,
                        ]
                        .contains(&s)
                    {
                        pier = true;
                    } else if pier && (s == g.air || (s == g.lava && y < NETHER_LAVA_LEVEL)) {
                        chunk.set_block(lx, y, lz, g.palette.blackstone);
                    } else if y <= lo.y {
                        break;
                    } else {
                        pier = false;
                    }
                }
            }
        }
    }
}

pub(super) fn write_bastions(
    structures: &NetherStructures,
    g: &NetherGenerator,
    chunk: &mut Chunk,
    bastions: &[Arc<Bastion>],
) {
    if bastions.is_empty() {
        return;
    }
    let mut plans = Vec::new();
    for b in bastions {
        b.excavate(g, chunk);
        if b.plan.affects_chunk(chunk.pos.x, chunk.pos.z) {
            plans.push(Arc::clone(&b.plan));
        }
    }
    // The reservation includes the exterior approach and its air clearance.
    for b in bastions {
        if let Some(gate) = &b.gate {
            gate.write(g, chunk, &structures.bastion_palette);
        }
    }
    if let Some(plans) = VillagePlanSet::from_plans(plans) {
        structures
            .bastions
            .write_plans(chunk, &plans, &mut [false; 256], &|_, _| 33, g.air)
            .expect("validated bastion templates");
    }
    for b in bastions {
        b.landings(structures, g, chunk);
        b.footings(g, chunk, &structures.bastion_palette);
        if let Some(gate) = &b.gate {
            let path = b.route.get_or_init(|| route::trace(structures, g, b, gate));
            route::mend(structures, g, chunk, path);
        }
    }
}
