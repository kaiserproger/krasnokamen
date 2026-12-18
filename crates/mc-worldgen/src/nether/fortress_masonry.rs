//! Column painter for the Cinder Lock. Each horizontal cell belongs to one
//! piece only; in particular no adjoining bridge repaints a door or a chest.

use super::super::{TemplateBlockEntity, TemplateChest, owns};
use super::{BlockPos, FOUNDATION, HUB, Hall, Part, Plan, Room, Span, id};
use crate::nether::{NetherGenerator, try_resolve};
use mc_nbt::Tag;
use mc_world::{BlockRegistry, BlockStateId, ChestBlockEntity, Chunk};

pub(in crate::nether::structures) struct Masonry {
    brick: BlockStateId,
    red: BlockStateId,
    crest: BlockStateId,
    lantern: BlockStateId,
    fence: [BlockStateId; 2],
    stairs: [BlockStateId; 4],
    chest: [BlockStateId; 4],
    wart: [BlockStateId; 2],
    loot: TemplateChest,
    spawner: TemplateBlockEntity,
}

struct Column<'a> {
    chunk: &'a mut Chunk,
    pos: BlockPos,
}

impl Column<'_> {
    fn set(&mut self, dy: i32, state: BlockStateId) {
        let p = self.pos;
        self.chunk.set_block(
            p.x.rem_euclid(16) as u8,
            p.y + dy,
            p.z.rem_euclid(16) as u8,
            state,
        );
    }

    fn fill(&mut self, from: i32, through: i32, state: BlockStateId) {
        for dy in from..=through {
            self.set(dy, state);
        }
    }
}

impl Masonry {
    pub(in crate::nether::structures) fn load(registry: &BlockRegistry) -> Result<Self, String> {
        let block = |name| try_resolve(registry, name).map_err(|e| e.to_string());
        let state = |name, props: &[(&str, &str)]| {
            let props = props
                .iter()
                .map(|&(k, v)| (k.to_owned(), v.to_owned()))
                .collect::<Vec<_>>();
            registry
                .by_name_and_props_or_default(&id(name), &props)
                .ok_or_else(|| format!("fortress: missing {name}{props:?}"))
        };
        let facing = |name| {
            let face = |value| state(name, &[("facing", value)]);
            Ok::<_, String>([face("north")?, face("east")?, face("south")?, face("west")?])
        };
        Ok(Self {
            brick: block("minecraft:nether_bricks")?,
            red: block("minecraft:red_nether_bricks")?,
            crest: block("minecraft:chiseled_nether_bricks")?,
            lantern: block("minecraft:soul_lantern")?,
            fence: [
                state(
                    "minecraft:nether_brick_fence",
                    &[("north", "true"), ("south", "true")],
                )?,
                state(
                    "minecraft:nether_brick_fence",
                    &[("east", "true"), ("west", "true")],
                )?,
            ],
            stairs: facing("minecraft:nether_brick_stairs")?,
            chest: facing("minecraft:chest")?,
            wart: [
                block("minecraft:nether_wart")?,
                state("minecraft:nether_wart", &[("age", "3")])?,
            ],
            loot: TemplateChest {
                pos: [0; 3],
                chest: ChestBlockEntity::default(),
                loot_table: Some(id("minecraft:chests/nether_bridge")),
            },
            spawner: TemplateBlockEntity {
                pos: [0; 3],
                state: block("minecraft:spawner")?,
                nbt: vec![
                    ("id".into(), Tag::String("minecraft:mob_spawner".into())),
                    (
                        "SpawnData".into(),
                        Tag::Compound(vec![(
                            "entity".into(),
                            Tag::Compound(vec![(
                                "id".into(),
                                Tag::String("minecraft:blaze".into()),
                            )]),
                        )]),
                    ),
                    ("Delay".into(), Tag::Short(20)),
                    ("MinSpawnDelay".into(), Tag::Short(200)),
                    ("MaxSpawnDelay".into(), Tag::Short(800)),
                    ("SpawnCount".into(), Tag::Short(4)),
                    ("MaxNearbyEntities".into(), Tag::Short(6)),
                    ("RequiredPlayerRange".into(), Tag::Short(16)),
                    ("SpawnRange".into(), Tag::Short(4)),
                ],
            },
        })
    }

    pub(in crate::nether::structures) fn write(
        &self,
        g: &NetherGenerator,
        chunk: &mut Chunk,
        plan: &Plan,
    ) -> bool {
        let (x, z) = (16 * chunk.pos.x, 16 * chunk.pos.z);
        let mut written = false;
        let turn = plan.turn.quarter_turns() as usize;
        for part in plan.parts() {
            let (lo, hi) = plan.footprint(part);
            if hi.x < x || hi.z < z || lo.x > x + 15 || lo.z > z + 15 {
                continue;
            }
            written = true;
            match part {
                Part::Room(r) => {
                    for u in -r.r..=r.r {
                        for v in -r.r..=r.r {
                            let pos = plan.world([r.x + u, r.y, r.z + v]);
                            if owns(chunk, pos) {
                                let c = &mut Column { chunk, pos };
                                c.fill(1, r.height, g.air);
                                self.room(c, g, r, (u, v), turn);
                            }
                        }
                    }
                }
                Part::Run {
                    span,
                    step,
                    start,
                    end,
                } => {
                    for along in start..=end {
                        for across in -2..=2 {
                            let pos = plan.world(span.point(along, across, span.y + step));
                            if owns(chunk, pos) {
                                let c = &mut Column { chunk, pos };
                                c.fill(1, 6, g.air);
                                let stair = step > 0 && along == start;
                                self.viaduct(c, span, along, across, stair, turn);
                            }
                        }
                    }
                }
            }
        }
        written
    }

    fn viaduct(
        &self,
        c: &mut Column,
        span: Span,
        along: i32,
        across: i32,
        stair: bool,
        turn: usize,
    ) {
        let edge = across.abs() == 2;
        let end = along.min(span.length - 1 - along);
        let face = (span.facing + turn) % 4;
        // The arch springs from paired feet. The dark soffit recedes behind
        // a red voussoir line at the lip, leaving an open passage below.
        let depth = if end <= 1 && across != 0 {
            c.pos.y - FOUNDATION
        } else {
            (7 - end).max(2)
        };
        c.fill(-depth, -1, self.brick);
        if edge {
            c.set(-(7 - end).max(2), self.red);
        }
        c.set(
            0,
            if stair && !edge {
                self.stairs[face]
            } else {
                self.brick
            },
        );
        if span.covered {
            // The high course must touch the previous roof by a full face,
            // not just an edge. Return the same course over the side cornice.
            c.set(6, self.brick);
            if stair || edge {
                c.set(5, self.brick);
            }
        }
        if !edge {
            return;
        }
        let pier = end == 0 || along % 5 == 2;
        if pier {
            c.fill(1, if span.covered { 4 } else { 2 }, self.brick);
            c.set(2, self.crest);
            if !span.covered && end == 0 && span.y < HUB {
                c.set(3, self.lantern);
            }
        } else if span.covered {
            c.set(1, self.fence[face % 2]);
            c.set(4, self.red);
        } else if end > 2 && (along + across).rem_euclid(7) <= 1 {
            // Interrupted high parapets leave a fall line between cover bays.
            c.set(0, self.red);
        } else {
            c.set(1, self.brick);
        }
    }

    fn room(&self, c: &mut Column, g: &NetherGenerator, r: Room, (u, v): (i32, i32), turn: usize) {
        let (x, z) = (u.abs(), v.abs());
        let (rim, side) = (x.max(z), x.min(z));
        let pier = side >= r.r - 1;
        let depth = if pier {
            r.y - FOUNDATION
        } else {
            (rim - 1).max(2)
        };
        c.fill(-depth, 0, self.brick);
        if rim == r.r {
            c.set(-1, self.red);
            if pier {
                c.set(-4, self.crest);
                c.set(-5, self.red);
            }
        } else if rim == r.r - 2 || (side == 0 && rim == 2) {
            c.set(0, self.red);
        }
        if r.hall == Hall::Quay {
            // The two lateral openings lead onto the banks. Face the sea
            // with a parapet, not an apparent doorway over a twenty-block drop.
            if v == r.r || (x == r.r && z >= 2) || (v == -r.r && x == 2) {
                c.set(1, self.brick);
                if x == r.r && z == 2 {
                    c.set(2, self.crest);
                    c.set(3, self.lantern);
                }
            }
            return;
        }
        if rim == r.r {
            if r.doorway(u, v) {
                let lintel = if side == 0 { 6 } else { 5 };
                c.fill(lintel, 6, self.red);
                if side == 0 {
                    c.set(6, self.crest);
                }
            } else if pier || side == 2 {
                c.fill(1, 6, self.brick);
                c.set(4, self.crest);
            } else if matches!(
                r.hall,
                Hall::Gate | Hall::Cloister | Hall::Treasury | Hall::Barbican
            ) {
                c.set(1, self.brick);
                let axis = (turn + usize::from(z == r.r)) % 2;
                c.fill(2, 4, self.fence[axis]);
                c.fill(5, 6, self.brick);
            } else {
                c.set(1, self.brick);
                if side % 2 == 0 {
                    c.set(2, self.red);
                }
            }
        }
        self.crown(c, r, x, z);
        match r.hall {
            Hall::Gate if x == 3 && z == 4 => {
                c.fill(1, 2, self.red);
                c.set(3, self.lantern);
            }
            Hall::Cloister if (2..=3).contains(&x) && (2..=4).contains(&z) => {
                c.set(0, g.palette.soul_sand);
                c.set(1, self.wart[usize::from((x + z) % 3 == 0)]);
            }
            Hall::Treasury if (u, v) == (-3, -4) => self.reward(c, g, turn),
            Hall::Barbican if (u, v) == (2, -2) => self.reward(c, g, turn),
            Hall::Treasury if x == 2 && z == 2 => {
                c.fill(1, r.height - 2, self.brick);
                c.set(4, self.crest);
            }
            Hall::Furnace if x == 2 && z == 2 => c.set(0, g.lava),
            Hall::Lookout if x == 3 && z <= 1 => c.set(0, g.palette.magma),
            Hall::Lantern if rim == 0 => {
                let pos = BlockPos {
                    y: r.y + 2,
                    ..c.pos
                };
                c.set(1, self.crest);
                c.set(2, self.spawner.state);
                c.chunk
                    .block_entities
                    .insert(pos, self.spawner.at_world_position(pos));
            }
            Hall::Lantern if x == 3 && z == 3 => {
                c.fill(1, 3, self.brick);
                c.set(3, self.red);
            }
            _ => {}
        }
    }

    fn reward(&self, c: &mut Column, g: &NetherGenerator, turn: usize) {
        let pos = BlockPos {
            y: c.pos.y + 1,
            ..c.pos
        };
        c.set(1, self.chest[(2 + turn) % 4]);
        c.chunk.chests.insert(
            pos,
            self.loot
                .unopened_contents(g.hash(pos.x, pos.y, pos.z, 0x4c4f4f54)),
        );
    }

    fn crown(&self, c: &mut Column, r: Room, x: i32, z: i32) {
        let (rim, side) = (x.max(z), x.min(z));
        let corner = side >= r.r - 1;
        match r.hall {
            Hall::Lantern => {
                // Eight ribs gather into a hollow, red, stepped lantern. Keep
                // the chamber dark and leave the eye open above the spawner.
                if corner || (rim >= 6 && side == 2) {
                    c.fill(1, 10, self.brick);
                    c.set(8, self.red);
                }
                if rim >= 3 {
                    let y = 10 + (7 - rim);
                    c.fill(y, y + 1, if rim % 2 == 1 { self.red } else { self.brick });
                    if rim == 3 && side == 3 {
                        c.fill(y + 2, r.height, self.crest);
                    }
                }
            }
            Hall::Gate => {
                if x >= 3 && z >= 3 {
                    let top = r.height - (x - 4).abs() - (z - 4).abs();
                    c.fill(4, top, self.brick);
                    c.set(9, self.red);
                    c.set(top, self.crest);
                } else {
                    let roof = 7 + (r.r - x) / 2;
                    let sill = if rim == r.r { 7 } else { roof };
                    c.fill(sill, roof + 1, if z == r.r { self.red } else { self.brick });
                }
            }
            Hall::Treasury | Hall::Barbican => {
                let roof = r.height - 1 - rim / 2;
                c.fill(
                    if rim == r.r { 7 } else { roof },
                    roof + 1,
                    if rim % 2 == 0 { self.brick } else { self.red },
                );
            }
            Hall::Cloister => {
                let roof = 7 + (r.r - x) / 3;
                let spring = if x >= 4 || z >= 4 || z == 0 {
                    6
                } else {
                    roof - 1
                };
                c.fill(spring, roof, if z == 0 { self.red } else { self.brick });
            }
            Hall::Crossing | Hall::Furnace | Hall::Lookout => {
                if corner {
                    c.fill(1, r.height, self.brick);
                    c.set(r.height - 1, self.red);
                    c.set(r.height, self.crest);
                } else if rim == r.r {
                    c.set(6, self.brick);
                    if r.hall == Hall::Crossing && side <= 2 {
                        c.fill(7, 9 - side, self.red);
                    }
                }
            }
            Hall::Quay => {}
        }
    }
}
