//! Mushroom fields use chunk-owned attempts, not the grassland tree/plant rolls.
//! Replay overlapping owners against the same terrain halo in either chunk order.

use super::height::HeightContext;
use super::*;
use crate::vanilla_features::{RandomSource, WorldgenRandom};
use mc_world::BlockPos;

pub(super) const FIELDS: &str = "minecraft:mushroom_fields";
const HUGE: u64 = 0x4855_4745;
const BROWN: u64 = 0x4252_4F57;
const RED: u64 = 0x5245_445F;

const WEST: usize = 1;
const EAST: usize = 2;
const NORTH: usize = 4;
const SOUTH: usize = 8;
const UP: usize = 16;

#[derive(Clone)]
pub(super) struct MushroomBlocks {
    pub(super) mycelium: Option<BlockStateId>,
    small: [Option<BlockStateId>; 2],
    stem: Option<BlockStateId>,
    caps: [Option<Vec<CapCell>>; 2],
}

#[derive(Clone)]
struct CapCell {
    dx: i32,
    dz: i32,
    depth: i32,
    state: BlockStateId,
}

impl MushroomBlocks {
    pub(super) fn new(registry: &BlockRegistry) -> Self {
        Self {
            mycelium: optional_block(registry, "minecraft:mycelium"),
            small: ["minecraft:brown_mushroom", "minecraft:red_mushroom"]
                .map(|name| optional_block(registry, name)),
            stem: faces(registry, "minecraft:mushroom_stem")[WEST | EAST | NORTH | SOUTH],
            caps: [cap(registry, false), cap(registry, true)],
        }
    }
}

// Only the outside of a mushroom carries skin. Neither provider has a
// textured underside. Resolve once by properties, never by numeric ID order.
fn faces(registry: &BlockRegistry, name: &str) -> [Option<BlockStateId>; 32] {
    let mut palette = [None; 32];
    let Some(block) = registry.block(&Identifier::parse(name).expect("static mushroom ID")) else {
        return palette;
    };
    'states: for &id in &block.states {
        let state = registry.by_id(id).expect("registered mushroom state");
        let mut mask = 0;
        for (face, value) in &state.properties {
            if value == "true" {
                mask |= match face.as_str() {
                    "west" => WEST,
                    "east" => EAST,
                    "north" => NORTH,
                    "south" => SOUTH,
                    "up" => UP,
                    _ => continue 'states,
                };
            }
        }
        palette[mask] = Some(id);
    }
    palette
}

fn cap(registry: &BlockRegistry, red: bool) -> Option<Vec<CapCell>> {
    let name = if red {
        "minecraft:red_mushroom_block"
    } else {
        "minecraft:brown_mushroom_block"
    };
    let skin = faces(registry, name);
    let mut cells = Vec::with_capacity(45);
    // Brown: one 7x7 disk without corners. Red: a solid 3x3 roof over
    // three hollow 5x5 rims. The shoulder, but not the lower rims, faces up.
    let layers: &[i32] = if red { &[1, 2, 2, 2] } else { &[3] };
    for (depth, &radius) in layers.iter().enumerate() {
        let edge = |corner| if red { 1 } else { radius - i32::from(corner) };
        for dz in -radius..=radius {
            for dx in -radius..=radius {
                let edge_x = dx.abs() == radius;
                let edge_z = dz.abs() == radius;
                if (depth > 0 && edge_x == edge_z) || (!red && edge_x && edge_z) {
                    continue;
                }
                let mut mask = if depth < 2 { UP } else { 0 };
                if dx.abs() >= edge(edge_z) {
                    mask |= if dx < 0 { WEST } else { EAST };
                }
                if dz.abs() >= edge(edge_x) {
                    mask |= if dz < 0 { NORTH } else { SOUTH };
                }
                cells.push(CapCell {
                    dx,
                    dz,
                    depth: depth as i32,
                    state: skin[mask]?,
                });
            }
        }
    }
    Some(cells)
}

struct Field<'a, 'h> {
    seed: i64,
    pos: ChunkPos,
    columns: &'a [ColumnPlan; 256],
    heights: &'a mut HeightContext<'h>,
    soil: BlockStateId,
}

fn local(x: i32, z: i32) -> bool {
    (0..16).contains(&x) && (0..16).contains(&z)
}

impl Field<'_, '_> {
    // Subtracting the chunk origin first keeps offset arithmetic safe even
    // for the outermost representable chunks. The low byte rolls rarity.
    fn attempt(&self, dx: i32, dz: i32, salt: u64) -> (i32, i32, u64) {
        let hash = feature_hash(self.seed, self.pos.x + dx, 0, self.pos.z + dz, salt);
        let x = dx * 16 + ((hash >> 8) & 15) as i32;
        let z = dz * 16 + ((hash >> 12) & 15) as i32;
        (x, z, hash)
    }

    fn floor(&mut self, x: i32, z: i32) -> Option<i32> {
        let halo;
        let plan = if local(x, z) {
            &self.columns[(16 * z + x) as usize]
        } else {
            halo = self.heights.halo_column(
                self.columns[0].wx.checked_add(x)?,
                self.columns[0].wz.checked_add(z)?,
            );
            &halo
        };
        (plan.biome.as_str() == FIELDS
            && plan.surface == self.soil
            && plan.height == plan.top_non_air)
            .then_some(plan.height)
    }

    // Give intersecting footprints a stable owner before writing any cells.
    // At most six blocks separate competing centres; even from the far side
    // of a seam this is within the existing nine-block terrain halo.
    fn overlaps_earlier(&mut self, dx: i32, dz: i32, x: i32, z: i32, radius: i32) -> bool {
        for (ox, oz) in [(-1, -1), (0, -1), (1, -1), (-1, 0)] {
            let (px, pz, hash) = self.attempt(dx + ox, dz + oz, HUGE);
            let distance = radius + 3 - ((hash >> 16) & 1) as i32;
            if (x - px).abs().max((z - pz).abs()) <= distance && self.floor(px, pz).is_some() {
                return true;
            }
        }
        false
    }
}

impl TerrainGenerator {
    pub(super) fn place_mushrooms(
        &self,
        chunk: &mut Chunk,
        columns: &[ColumnPlan; 256],
        heights: &mut HeightContext<'_>,
        touched: &mut [Option<i32>; 256],
        village: Option<&VillagePlanSet>,
    ) {
        let blocks = &self.decorations.mushrooms;
        let Some(soil) = blocks.mycelium else { return };
        let mut field = Field {
            seed: self.seed,
            pos: chunk.pos,
            columns,
            heights,
            soil,
        };
        let owners = (-1..=1).flat_map(|dz| (-1..=1).map(move |dx| (dx, dz)));
        for owner in owners.clone() {
            self.place_huge_mushroom(chunk, &mut field, owner, touched, village);
        }
        // 26.3 brown_mushroom_taiga / red_mushroom_taiga: independent
        // rarity filters, then 96 triangular offsets around a surface site.
        for (state, salt, rarity) in [(blocks.small[0], BROWN, 4), (blocks.small[1], RED, 256)] {
            let Some(state) = state else { continue };
            for (dx, dz) in owners.clone() {
                let (x, z, hash) = field.attempt(dx, dz, salt);
                if !hash.is_multiple_of(rarity)
                    || !(-7..=22).contains(&x)
                    || !(-7..=22).contains(&z)
                {
                    continue;
                }
                let Some(floor) = field.floor(x, z) else {
                    continue;
                };
                let mut random = WorldgenRandom::over_xoroshiro(hash as i64);
                let mut offset =
                    |bound| random.next_int_bounded(bound) - random.next_int_bounded(bound);
                for _ in 0..96 {
                    let (px, dy, pz) = (x + offset(8), offset(4), z + offset(8));
                    if !local(px, pz) {
                        continue;
                    }
                    let plan = &columns[(16 * pz + px) as usize];
                    if floor.checked_add(dy) == Some(plan.height) && field.floor(px, pz).is_some() {
                        self.place_small_mushroom(chunk, plan, state, village);
                    }
                }
            }
        }
    }

    fn place_small_mushroom(
        &self,
        chunk: &mut Chunk,
        plan: &ColumnPlan,
        state: BlockStateId,
        village: Option<&VillagePlanSet>,
    ) {
        let (x, z) = (plan.lx, plan.lz);
        let y = plan.height + 1;
        if chunk.get_block(x, plan.height, z) != Some(plan.surface)
            || chunk.get_block(x, y, z) != Some(self.air)
            || village.is_some_and(|v| {
                v.entrance_headroom(BlockPos {
                    x: plan.wx,
                    y,
                    z: plan.wz,
                })
            })
        {
            return;
        }
        chunk.set_block(x, y, z, state);
        // Small mushrooms extend WORLD_SURFACE only: they neither block
        // motion nor occlude the sky like caps and stems.
        if let Some(map) = chunk.heightmaps.get_mut("WORLD_SURFACE") {
            let height = heightmap_value_for_top(self.geometry, y).expect("in-bounds mushroom");
            map.set(x, z, map.get(x, z).max(height));
        }
    }

    fn place_huge_mushroom(
        &self,
        chunk: &mut Chunk,
        field: &mut Field<'_, '_>,
        (dx, dz): (i32, i32),
        touched: &mut [Option<i32>; 256],
        village: Option<&VillagePlanSet>,
    ) {
        let (x, z, hash) = field.attempt(dx, dz, HUGE);
        let red = ((hash >> 16) & 1) as usize;
        let radius = 3 - red as i32;
        let reach = -radius..=15 + radius;
        if !reach.contains(&x) || !reach.contains(&z) {
            return;
        }
        let blocks = &self.decorations.mushrooms;
        let (Some(stem), Some(cap), Some(floor)) =
            (blocks.stem, &blocks.caps[red], field.floor(x, z))
        else {
            return;
        };
        let mut height = 4 + (((hash >> 17) & 0x7fff) % 3) as i32;
        if (hash >> 32).is_multiple_of(12) {
            height *= 2;
        }
        let Some(top) = checked_y_offset(floor, height + 1) else {
            return;
        };
        if floor <= self.geometry.min_y()
            || top >= self.geometry.max_y()
            || field.overlaps_earlier(dx, dz, x, z, radius)
            || (local(x, z) && chunk.get_block(x as u8, floor, z as u8) != Some(field.soil))
        {
            return;
        }
        // Check the entire silhouette, including terrain across a seam. Never
        // cut a cap at the biome edge or replace structure blocks to fit it.
        let cells = || {
            (floor + 1..top).map(|y| (x, y, z, stem)).chain(
                cap.iter()
                    .map(|cell| (x + cell.dx, top - cell.depth, z + cell.dz, cell.state)),
            )
        };
        for (px, y, pz, state) in cells() {
            if state != stem && field.floor(px, pz).is_none_or(|ground| ground >= y) {
                return;
            }
            if local(px, pz) {
                let plan = &field.columns[(16 * pz + px) as usize];
                if chunk.get_block(plan.lx, y, plan.lz) != Some(self.air)
                    || village.is_some_and(|v| {
                        v.entrance_headroom(BlockPos {
                            x: plan.wx,
                            y,
                            z: plan.wz,
                        })
                    })
                {
                    return;
                }
            }
        }
        for (px, y, pz, state) in cells() {
            if local(px, pz) {
                self.place_single(chunk, px as u8, y, pz as u8, state, touched);
            }
        }
    }
}
