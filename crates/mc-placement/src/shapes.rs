use super::{BlockPos, Face, dripstone, set, step};
use mc_data::block_facts::{SturdyFace, has_full_sturdy_face};
use mc_data::block_placement_26_1_2::{
    StairCell, StairNeighborState, StairProperties, resolve_stair_shape,
};
use mc_domain::Direction;
use mc_world::{BlockRegistry, BlockState, BlockStateId};
use rustc_hash::{FxHashMap, FxHashSet};
use std::sync::{Arc, Weak};

enum ShapeKind {
    Dripstone(Face),
    Connect(u8),
    Stair,
}

fn is_stair(state: &BlockState) -> bool {
    state.block.id.path().ends_with("_stairs")
}

// Keep the batch exclusion table and the actual resolver on one dispatch.
fn shape_kind(state: &BlockState, upper_only: bool) -> Option<ShapeKind> {
    if let Some(tip) = dripstone::direction(state) {
        return Some(ShapeKind::Dripstone(tip));
    }
    if upper_only {
        return None;
    }
    if let Some(kind) = connection_kind(state.block.id.path()) {
        return Some(ShapeKind::Connect(kind));
    }
    is_stair(state).then_some(ShapeKind::Stair)
}

/// Dense, registry-specific exclusion table for callers that already read
/// the complete candidate neighborhood of [`shape_updates`].
pub struct ShapeRelevance {
    registry: Weak<BlockRegistry>,
    inert: Box<[bool]>,
}

impl ShapeRelevance {
    #[must_use]
    pub fn new(blocks: &Arc<BlockRegistry>) -> Self {
        Self {
            registry: Arc::downgrade(blocks),
            inert: blocks
                .states()
                .map(|state| shape_kind(state, false).is_none())
                .collect(),
        }
    }

    #[must_use]
    pub fn matches(&self, blocks: &Arc<BlockRegistry>) -> bool {
        self.registry.as_ptr() == Arc::as_ptr(blocks)
    }

    /// Unknown IDs never justify omitting the resolver.
    #[must_use]
    #[inline]
    pub fn is_inert(&self, id: u32) -> bool {
        self.inert.get(id as usize) == Some(&true)
    }
}

fn cell(blocks: &BlockRegistry, id: u32) -> StairCell {
    let Some(state) = blocks.by_id(BlockStateId(id)) else {
        return StairCell::Malformed;
    };
    if !is_stair(state) {
        return StairCell::NotStair;
    }
    stair_cell(state)
}

fn stair_cell(state: &BlockState) -> StairCell {
    let prop = |key: &str| {
        state
            .properties
            .iter()
            .find(|(name, _)| name == key)
            .map(|(_, value)| value.as_str())
    };
    let facing = match prop("facing") {
        Some("north") => Direction::North,
        Some("south") => Direction::South,
        Some("west") => Direction::West,
        Some("east") => Direction::East,
        _ => return StairCell::Malformed,
    };
    let top = match prop("half") {
        Some("top") => true,
        Some("bottom") => false,
        _ => return StairCell::Malformed,
    };
    StairCell::Stair(StairProperties { facing, top })
}

fn connection_kind(path: &str) -> Option<u8> {
    if path.ends_with("_fence") {
        Some(0)
    } else if path.ends_with("_wall") {
        Some(1)
    } else if path.ends_with("_pane") || path == "glass_pane" || path == "iron_bars" {
        Some(2)
    } else if path.ends_with("_fence_gate") {
        Some(3)
    } else {
        None
    }
}

fn is_exception_for_connection(path: &str) -> bool {
    path.ends_with("_leaves")
        || path.ends_with("shulker_box")
        || matches!(
            path,
            "barrier" | "carved_pumpkin" | "jack_o_lantern" | "melon" | "pumpkin"
        )
}

/// `BlockState.isFaceSturdy` reads support shapes: mud and soul sand expose a
/// full cube even though their collision is 14 pixels high, and chorus
/// flowers expose a 14-pixel column instead of their full collision cube.
fn has_full_support_face(
    state_id: u32,
    block: &mc_data::Identifier,
    properties: &[(String, String)],
    face: SturdyFace,
) -> bool {
    let path = block.path();
    if matches!(path, "mud" | "soul_sand") {
        return true;
    }
    if path == "chorus_flower" {
        return false;
    }
    has_full_sturdy_face(state_id, block, properties, face)
}

fn connected_state(
    blocks: &BlockRegistry,
    pos: BlockPos,
    id: u32,
    kind: u8,
    read: &dyn Fn(BlockPos) -> Option<u32>,
) -> Option<u32> {
    let entry = blocks.by_id(BlockStateId(id))?;
    let mut props = entry.properties.clone();
    if kind == 3 {
        let facing = entry
            .properties
            .iter()
            .find(|(key, _)| key == "facing")
            .map(|(_, value)| value.as_str())?;
        let sides = match facing {
            "north" | "south" => [Face::East, Face::West],
            "east" | "west" => [Face::North, Face::South],
            _ => return None,
        };
        let mut in_wall = false;
        for direction in sides {
            let neighbor_id = read(step(pos, direction))?;
            let neighbor = blocks.by_id(BlockStateId(neighbor_id))?;
            in_wall |= neighbor.block.id.path().ends_with("_wall");
        }
        set(
            &mut props,
            "in_wall",
            if in_wall { "true" } else { "false" },
        );
        return blocks
            .by_name_and_props(&entry.block.id, &props)
            .map(|state| state.0);
    }
    let mut connected = [false; 4];
    let directions = [Face::North, Face::South, Face::West, Face::East];
    let above = if kind == 1 {
        let id = read(step(pos, Face::Up))?;
        Some((id, blocks.by_id(BlockStateId(id))?))
    } else {
        None
    };
    let covered = above.is_some_and(|(id, block)| {
        has_full_sturdy_face(id, &block.block.id, &block.properties, SturdyFace::Down)
    });
    for (index, direction) in directions.into_iter().enumerate() {
        let neighbor_id = read(step(pos, direction))?;
        let neighbor = blocks.by_id(BlockStateId(neighbor_id))?;
        let neighbor_path = neighbor.block.id.path();
        let neighbor_kind = connection_kind(neighbor_path);
        let same = match kind {
            0 => {
                neighbor_kind == Some(0)
                    && (entry.block.id.path() == "nether_brick_fence")
                        == (neighbor_path == "nether_brick_fence")
            }
            1 => neighbor_kind == Some(1),
            _ => neighbor_kind == Some(2),
        };
        let gate = kind < 2
            && neighbor_path.ends_with("_fence_gate")
            && neighbor
                .properties
                .iter()
                .find(|(key, _)| key == "facing")
                .is_some_and(|(_, value)| {
                    if direction.axis() == "x" {
                        matches!(value.as_str(), "north" | "south")
                    } else {
                        matches!(value.as_str(), "east" | "west")
                    }
                });
        let face = match direction {
            Face::North => SturdyFace::South,
            Face::South => SturdyFace::North,
            Face::West => SturdyFace::East,
            _ => SturdyFace::West,
        };
        let sturdy = !is_exception_for_connection(neighbor_path)
            && has_full_support_face(neighbor_id, &neighbor.block.id, &neighbor.properties, face);
        connected[index] = match kind {
            0 => same || gate || sturdy,
            1 => same || neighbor_kind == Some(2) || gate || sturdy,
            _ => same || neighbor_kind == Some(1) || sturdy,
        };
        set(
            &mut props,
            direction.name(),
            if kind == 1 {
                if !connected[index] {
                    "none"
                } else if covered {
                    "tall"
                } else {
                    "low"
                }
            } else if connected[index] {
                "true"
            } else {
                "false"
            },
        );
    }
    if kind == 1 {
        let straight =
            connected == [true, true, false, false] || connected == [false, false, true, true];
        let post_above = above.is_some_and(|(_, block)| {
            block.block.id.path().ends_with("_wall")
                && block
                    .properties
                    .iter()
                    .any(|(key, value)| key == "up" && value == "true")
        });
        set(
            &mut props,
            "up",
            if !straight || covered || post_above {
                "true"
            } else {
                "false"
            },
        );
    }
    blocks
        .by_name_and_props(&entry.block.id, &props)
        .map(|state| state.0)
}
/// Recompute affected corners from the complete after-image. Reads are
/// collected by the caller into the same intent footprint as occupancy.
///
/// Large command batches formerly searched the entire write list for every
/// neighbor (26.85% of tick-thread samples in the 2026-10-15 fill profile).
/// Index only batches larger than one placement, retaining last-write reads,
/// first-write replacement and first-seen neighbor order. All updates remain
/// staged until every required read succeeds; callers need no defensive clone.
pub fn shape_updates(
    blocks: &BlockRegistry,
    writes: &mut Vec<(BlockPos, u32)>,
    block_at: &dyn Fn(BlockPos) -> Option<u32>,
) -> Option<()> {
    let indexed = (writes.len() > 8).then(|| {
        let mut index = FxHashMap::default();
        index.reserve(writes.len());
        for (offset, &(pos, id)) in writes.iter().enumerate() {
            index
                .entry(pos)
                .and_modify(|entry: &mut (usize, u32)| entry.1 = id)
                .or_insert((offset, id));
        }
        index
    });
    let pending = |pos| {
        if let Some(index) = &indexed {
            index.get(&pos).map(|(_, id)| *id)
        } else {
            writes
                .iter()
                .rev()
                .find(|(cell, _)| *cell == pos)
                .map(|(_, id)| *id)
        }
    };
    let read = |pos| pending(pos).or_else(|| block_at(pos));
    let regular = writes.iter().flat_map(|(pos, _)| {
        [
            *pos,
            step(*pos, Face::North),
            step(*pos, Face::South),
            step(*pos, Face::West),
            step(*pos, Face::East),
            step(*pos, Face::Down),
        ]
    });
    // Only pointed dripstone reacts from above. Keep the regular candidates
    // first so a shared neighbor still receives its wall or stair update.
    let above = writes.iter().map(|(pos, _)| step(*pos, Face::Up));
    let mut seen = FxHashSet::default();
    if indexed.is_some() {
        seen.reserve(writes.len() * 7);
    }
    let mut updates = Vec::new();
    let mut column = Vec::new();
    for (pos, upper_only) in regular.map(|p| (p, false)).chain(above.map(|p| (p, true))) {
        if indexed.is_some() && !seen.insert(pos) {
            continue;
        }
        let Some(id) = read(pos) else {
            continue;
        };
        let Some(entry) = blocks.by_id(BlockStateId(id)) else {
            continue;
        };
        let stair = match shape_kind(entry, upper_only) {
            None => continue,
            Some(ShapeKind::Dripstone(tip)) => {
                let back = step(pos, tip.opposite());
                if pending(step(pos, tip)).is_some() {
                    // Extending or breaking the tip also shifts the frustum.
                    column.push(back);
                } else if pending(pos).is_none() && pending(back).is_none() {
                    continue;
                }
                column.push(pos);
                continue;
            }
            Some(ShapeKind::Connect(kind)) => {
                let new = connected_state(blocks, pos, id, kind, &read)?;
                if new != id {
                    updates.push((pos, new));
                }
                continue;
            }
            Some(ShapeKind::Stair) => stair_cell(entry),
        };
        let StairCell::Stair(current) = stair else {
            continue;
        };
        let neighbors = StairNeighborState {
            north: cell(blocks, read(step(pos, Face::North))?),
            south: cell(blocks, read(step(pos, Face::South))?),
            west: cell(blocks, read(step(pos, Face::West))?),
            east: cell(blocks, read(step(pos, Face::East))?),
        };
        let shape = resolve_stair_shape(current, neighbors)?;
        if entry
            .properties
            .iter()
            .any(|(key, value)| key == "shape" && value == shape.property_value())
        {
            continue;
        }
        let mut props = entry.properties.clone();
        set(&mut props, "shape", shape.property_value());
        let new = blocks.by_name_and_props(&entry.block.id, &props)?.0;
        if new != id {
            updates.push((pos, new));
        }
    }
    if !column.is_empty() {
        seen.clear();
        for pos in column {
            // Small batches coalesce repeated positions at writeback.
            if indexed.is_some() && !seen.insert(pos) {
                continue;
            }
            let Some(entry) = read(pos).and_then(|id| blocks.by_id(BlockStateId(id))) else {
                continue;
            };
            if let Some(tip) = dripstone::direction(entry) {
                let new = dripstone::update(blocks, pos, entry, tip, &read)?;
                if new != entry.id.0 {
                    updates.push((pos, new));
                }
            }
        }
    }
    for (pos, id) in updates {
        if let Some(index) = &indexed {
            if let Some((offset, _)) = index.get(&pos) {
                writes[*offset].1 = id;
            } else {
                // Large-batch candidates were deduplicated before resolution.
                writes.push((pos, id));
            }
        } else if let Some((_, current)) = writes.iter_mut().find(|(cell, _)| *cell == pos) {
            *current = id;
        } else {
            writes.push((pos, id));
        }
    }
    Some(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tests::TestRegistry;
    use std::cell::RefCell;

    #[test]
    fn indexed_batch_matches_small_placement_after_image() {
        let registry = TestRegistry::load();
        let blocks = &registry.blocks;
        let stair = blocks
            .block(&mc_data::Identifier::parse("oak_stairs").unwrap())
            .unwrap();
        let default = blocks.by_id(stair.default).unwrap();
        let state = |facing| {
            let mut props = default.properties.clone();
            set(&mut props, "facing", facing);
            set(&mut props, "half", "bottom");
            set(&mut props, "shape", "straight");
            blocks.by_name_and_props(&stair.id, &props).unwrap().0
        };
        let centre = BlockPos { x: 0, y: 1, z: 0 };
        let north = step(centre, Face::North);
        // Duplicate writes must retain the same last-read/first-replace rule.
        let original = vec![
            (centre, registry.states.stone),
            (centre, state("north")),
            (north, state("west")),
        ];
        let mut small = original.clone();
        let mut large = original;
        large.extend((0..64).map(|x| {
            (
                BlockPos {
                    x: 100 + x,
                    y: 1,
                    z: 100,
                },
                registry.states.stone,
            )
        }));
        let read = |_| Some(registry.states.air);
        assert_eq!(shape_updates(blocks, &mut small, &read), Some(()));
        assert_eq!(shape_updates(blocks, &mut large, &read), Some(()));
        large.retain(|(pos, _)| pos.x < 100);
        assert_eq!(large, small);
        assert_ne!(small[0].1, registry.states.stone, "corner must change");
    }

    #[test]
    fn indexed_batch_reads_each_distinct_neighbor_once() {
        let registry = TestRegistry::load();
        let stone = registry.states.stone;
        let mut writes: Vec<_> = (0..16)
            .flat_map(|x| (0..16).map(move |z| (BlockPos { x, y: 1, z }, stone)))
            .collect();
        let reads = RefCell::new(FxHashSet::default());
        let read = |pos| {
            assert!(reads.borrow_mut().insert(pos), "repeated read at {pos:?}");
            Some(registry.states.air)
        };
        assert_eq!(
            shape_updates(&registry.blocks, &mut writes, &read),
            Some(())
        );
        assert_eq!(writes.len(), 256);
        // The four perimeter strips and both vertical layers reach the world.
        // In-batch cells and overlapping candidates are read from the index.
        let reads = reads.into_inner();
        let mut expected = FxHashSet::default();
        for i in 0..16 {
            for edge in [-1, 16] {
                expected.insert(BlockPos {
                    x: i,
                    y: 1,
                    z: edge,
                });
                expected.insert(BlockPos {
                    x: edge,
                    y: 1,
                    z: i,
                });
            }
            for z in 0..16 {
                for y in [0, 2] {
                    expected.insert(BlockPos { x: i, y, z });
                }
            }
        }
        assert_eq!(reads, expected);
    }

    #[test]
    fn missing_required_neighbor_leaves_writes_untouched() {
        let registry = TestRegistry::load();
        let blocks = &registry.blocks;
        let stair = blocks
            .block(&mc_data::Identifier::parse("oak_stairs").unwrap())
            .unwrap()
            .default
            .0;
        for count in [1, 16] {
            let mut writes: Vec<_> = (0..count)
                .map(|x| {
                    (
                        BlockPos {
                            x: x * 4,
                            y: 1,
                            z: 0,
                        },
                        stair,
                    )
                })
                .collect();
            let original = writes.clone();
            assert_eq!(shape_updates(blocks, &mut writes, &|_| None), None);
            assert_eq!(writes, original);
        }
    }
}
