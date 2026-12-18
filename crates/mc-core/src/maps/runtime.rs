use super::{SavedMap, decoration_id};
use crate::boundary::PlayerChange;
use crate::tick::TickState;
use mc_domain::ConnectionId;
use mc_inventory::cartography::map_id;
use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

/// One pending map-marker row: (x, z, rotation, tracked, selected, owner).
type MarkerRow = (f64, f64, f32, bool, bool, ConnectionId);

#[derive(Debug, Clone, PartialEq)]
pub struct Marker {
    pub kind: i32,
    pub x: i8,
    pub z: i8,
    pub rotation: u8,
    pub name: Option<String>,
}
#[derive(Debug, Clone, PartialEq)]
pub struct MapUpdate {
    pub id: i32,
    pub scale: u8,
    pub locked: bool,
    pub markers: Vec<Marker>,
    pub rectangle: [u8; 4], // x, z, width, height; width=0 means no patch
    pub colors: Vec<u8>,
}

pub(super) fn difference(id: i32, map: &SavedMap, old: Option<&SavedMap>) -> MapUpdate {
    let mut update = MapUpdate {
        id,
        scale: map.scale,
        locked: map.locked,
        markers: Vec::new(),
        rectangle: [0; 4],
        colors: Vec::new(),
    };
    // An unchanged snapshot can still have new viewer-specific markers.
    if old.is_none_or(|old| !std::ptr::eq(map, old)) {
        let mut min = [128; 2];
        let mut max = [0; 2];
        for (i, &color) in map.colors.iter().enumerate() {
            if old.is_some_and(|old| old.colors[i] == color) {
                continue;
            }
            let p = [i % 128, i / 128];
            for axis in 0..2 {
                min[axis] = min[axis].min(p[axis]);
                max[axis] = max[axis].max(p[axis]);
            }
        }
        if min[0] != 128 {
            let width = max[0] - min[0] + 1;
            let height = max[1] - min[1] + 1;
            update.rectangle = [min[0] as u8, min[1] as u8, width as u8, height as u8];
            update.colors.reserve(width * height);
            for z in min[1]..=max[1] {
                update
                    .colors
                    .extend_from_slice(&map.colors[z * 128 + min[0]..=z * 128 + max[0]]);
            }
        }
    }
    for d in map.decorations.values() {
        if let Some(kind) = decoration_id(&d.kind) {
            let [x, z] = map.project(d.x, d.z);
            update.markers.push(Marker {
                kind,
                x,
                z,
                rotation: ((d.rotation.rem_euclid(360.0) / 22.5) as u8) & 15,
                name: d.name.clone(),
            });
        }
    }
    for banner in &map.banners {
        let Some(kind) = decoration_id(&format!("banner_{}", banner.color)) else {
            continue;
        };
        let [x, z] = map.project(f64::from(banner.pos[0]), f64::from(banner.pos[2]));
        update.markers.push(Marker {
            kind,
            x,
            z,
            rotation: 8,
            name: banner.name.clone(),
        });
    }
    update
}

// At most 1024 surface columns per dimension tick and 8 maps per cadence.
// Missing columns remain unexplored: map use never generates or loads chunks.
fn sample(state: &TickState, map: &SavedMap, index: usize) -> Option<u8> {
    // Vanilla ceiling dimensions (Nether) map a generated dirt/stone noise
    // pattern, not the physical roof terrain.
    if map.dimension == crate::dimensions::Dimension::Nether {
        return Some(nether_sample(state, map, index));
    }
    let step = 1_i32 << map.scale;
    let x = map.center[0] + (index as i32 % 128 - 64) * step;
    let z = map.center[1] + (index as i32 / 128 - 64) * step;
    let geometry = state.world.geometry();
    // Per-column surface color + height + water depth for brightness.
    let mut cells: Vec<(u8, i32, u32)> = Vec::new();
    for dx in 0..step {
        for dz in 0..step {
            let mut water_depth = 0_u32;
            let mut water_surface = None;
            for y in (geometry.min_y()..geometry.max_y()).rev() {
                let raw = state.world.block_at(x + dx, y, z + dz)?;
                let color = *state.registry.map_colors.get(raw as usize)?;
                if color == 0 {
                    continue;
                }
                let water =
                    state.registry.materials.classify(raw) == mc_physics::BlockMaterial::Water;
                if water {
                    water_surface.get_or_insert((color, y));
                    water_depth += 1;
                    continue;
                }
                let (color, height) = water_surface.take().unwrap_or((color, y));
                cells.push((color, height, water_depth));
                break;
            }
            if let Some((color, height)) = water_surface {
                cells.push((color, height, water_depth));
            }
        }
    }
    if cells.is_empty() {
        return Some(0);
    }
    // Majority color wins (vanilla multiset); average height/depth decide
    // the brightness of the winning color.
    let mut counts = [0_u16; 64];
    for (color, _, _) in &cells {
        counts[*color as usize] += 1;
    }
    let color = counts
        .iter()
        .enumerate()
        .filter(|(_, count)| **count != 0)
        .max_by_key(|(_, count)| **count)
        .map_or(0, |(color, _)| color as u8);
    let (height_sum, depth_sum, n) = cells
        .iter()
        .filter(|(c, _, _)| *c == color)
        .fold((0_i64, 0_u64, 0_u64), |(h, d, n), (_, y, depth)| {
            (h + i64::from(*y), d + u64::from(*depth), n + 1)
        });
    let height = height_sum / n.max(1) as i64;
    let depth = (depth_sum / n.max(1)).min(8) as i32;
    // Vanilla brightness: water depth darkens (depth>0), north height
    // difference shades slopes, flat dry land stays base+1.
    let north = north_height(state, map, index, step);
    let shade = if depth > 0 {
        // Water-depth shading approximation (wiki: deeper water darker):
        // deep (>=3) renders darkest, shallow keeps mid brightness. The
        // row requires distinct classes, not per-depth multiplication.
        if depth >= 3 { 0 } else { 1 }
    } else if height > north {
        2
    } else if height < north {
        0
    } else {
        1
    };
    Some(if color == 0 {
        0
    } else {
        color * 4 + shade as u8
    })
}

/// Average surface height of the pixel row north of this pixel (for slope
/// shading). Missing columns reuse the pixel's own height (flat).
fn north_height(state: &TickState, map: &SavedMap, index: usize, step: i32) -> i64 {
    let col = index % 128;
    let row = index / 128;
    if row == 0 {
        return 0;
    }
    let geometry = state.world.geometry();
    let nx = map.center[0] + (col as i32 - 64) * step;
    let nz = map.center[1] + ((row - 1) as i32 - 64) * step;
    let mut sum = 0_i64;
    let mut n = 0_i64;
    for dx in 0..step {
        for dz in 0..step {
            for y in (geometry.min_y()..geometry.max_y()).rev() {
                let Some(raw) = state.world.block_at(nx + dx, y, nz + dz) else {
                    continue;
                };
                let Some(color) = state.registry.map_colors.get(raw as usize) else {
                    continue;
                };
                if *color == 0 {
                    continue;
                }
                if state.registry.materials.classify(raw) == mc_physics::BlockMaterial::Water {
                    continue;
                }
                sum += i64::from(y);
                n += 1;
                break;
            }
        }
    }
    if n == 0 { 0 } else { sum / n }
}

/// Vanilla ceiling-dimension pattern: pseudo-random dirt/stone map colors
/// from the world seed and pixel position, not physical blocks.
fn nether_sample(state: &TickState, map: &SavedMap, index: usize) -> u8 {
    let step = 1_i32 << map.scale;
    let x = map.center[0] + (index as i32 % 128 - 64) * step;
    let z = map.center[1] + (index as i32 / 128 - 64) * step;
    let mut seed = (state.world.seed() as u64)
        .wrapping_add((x as u64) << 32 | (z as u32 as u64))
        .wrapping_add(index as u64);
    seed ^= seed >> 30;
    seed = seed.wrapping_mul(0xBF58_476D_1CE4_E5B9);
    seed ^= seed >> 27;
    seed = seed.wrapping_mul(0x94D0_49BB_1331_11EB);
    seed ^= seed >> 31;
    let block = if seed & 1 == 0 {
        state.registry.states.stone
    } else {
        state.registry.states.dirt
    };
    let base = state.registry.map_colors[block as usize];
    base * 4 + ((seed >> 7) % 3) as u8
}

#[cfg(test)]
thread_local! {
    static FRAME_CANDIDATE_VISITS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

fn nearby_frames(
    entities: &crate::entities::EntityStore,
    position: [f64; 3],
    radius: f64,
    types: [Option<u32>; 2],
) -> Vec<crate::entities::EntitySlot> {
    use crate::boundary::ChunkPos;
    use crate::entities::EntityKind;
    if types
        .into_iter()
        .flatten()
        .all(|id| entities.mob_slots(id).next().is_none())
    {
        return Vec::new();
    }

    let chunk = |v: f64| mc_physics::mth::floor_i32(v).div_euclid(16);
    let mut frames = Vec::new();
    for x in chunk(position[0] - radius)..=chunk(position[0] + radius) {
        for z in chunk(position[2] - radius)..=chunk(position[2] + radius) {
            entities.for_each_slot_in_chunk(ChunkPos { x, z }, |slot| {
                #[cfg(test)]
                FRAME_CANDIDATE_VISITS.with(|count| count.set(count.get() + 1));
                let EntityKind::Mob { type_id } = entities.body(slot).kind else {
                    return;
                };
                if types.contains(&Some(type_id)) {
                    frames.push(slot);
                }
            });
        }
    }
    // Match the old type-major, dense-slot order and discard stale index duplicates.
    frames.sort_unstable_by_key(|&slot| {
        let crate::entities::EntityKind::Mob { type_id } = entities.body(slot).kind else {
            unreachable!("only frame slots are collected");
        };
        (types.iter().position(|id| *id == Some(type_id)), slot)
    });
    frames.dedup();
    frames
}

pub(crate) fn tick(state: &mut TickState) {
    if !state.tick.is_multiple_of(5) {
        return;
    }
    let mut views: BTreeMap<i32, BTreeSet<ConnectionId>> = BTreeMap::new();
    // Marker: x, z, rotation, frame flag, carrier-hidden, owner connection.
    let mut markers: BTreeMap<i32, Vec<MarkerRow>> = BTreeMap::new();
    let mut explorers: BTreeMap<i32, Vec<(f64, f64)>> = BTreeMap::new();
    let frame_types = super::FRAME_TYPES.map(Some);
    for (&entity, player) in &state.players {
        if player.spectator() {
            continue;
        }
        let Some(slot) = state.entities.slot_of(entity) else {
            continue;
        };
        let pos = state.entities.pos(slot);
        // Vanilla pumpkin hiding: a carrier wearing a carved pumpkin is
        // hidden from other players' maps (but keeps their own marker).
        let hidden = player.inventory.slots.get(39).is_some_and(|stack| {
            !stack.is_empty()
                && state
                    .registry
                    .items
                    .name_of(stack.item_id)
                    .is_some_and(|id| id.as_str() == "minecraft:carved_pumpkin")
        });
        // Vanilla multiplayer markers: a cloned map anywhere in the
        // inventory (not only held) makes its carrier visible.
        let mut seen = std::collections::BTreeSet::new();
        for (index, held) in player.inventory.slots.iter().enumerate() {
            if let Some(id) = map_id(held) {
                if index == usize::from(player.inventory.selected)
                    || index == mc_inventory::OFF_HAND
                {
                    explorers.entry(id).or_default().push((pos[0], pos[2]));
                }
                if !seen.insert(id) {
                    continue;
                }
                super::adopt_item_decorations(&mut state.maps, id, held);
                views.entry(id).or_default().insert(player.connection);
                markers.entry(id).or_default().push((
                    pos[0],
                    pos[2],
                    state.entities.rot(slot)[0],
                    false,
                    hidden,
                    player.connection,
                ));
            }
        }
        let radius = f64::from(state.config_view_distance.clamp(0, 16) * 16);
        for frame in nearby_frames(&state.entities, pos, radius, frame_types) {
            if !state.entities.body(frame).alive {
                continue;
            }
            let frame_pos = state.entities.pos(frame);
            if (frame_pos[0] - pos[0]).abs() > radius || (frame_pos[2] - pos[2]).abs() > radius {
                continue;
            }
            let Some(stack) = crate::item_frame::displayed(&state.entities, frame) else {
                continue;
            };
            let Some(id) = map_id(stack) else {
                continue;
            };
            super::adopt_item_decorations(&mut state.maps, id, stack);
            views.entry(id).or_default().insert(player.connection);
            let retained =
                super::frame_marker(frame_pos, state.entities.row(frame).appearance.spawn_data);
            let marker = (
                f64::from(retained.0),
                f64::from(retained.1),
                retained.2 as f32,
                true,
                false,
                player.connection,
            );
            let entries = markers.entry(id).or_default();
            if !entries.contains(&marker) {
                entries.push(marker);
            }
            // Retain the framed waypoint on the map itself so distant
            // held clones keep the green pointer after everyone leaves
            // the frame-view radius (vanilla frameMarkers). Only frames
            // in the map's own dimension place pointers on it.
            if let Some(map) = state.maps.records.get_mut(&id)
                && map.dimension == state.dimension
                && map.frame_markers.len() < super::MAX_FRAME_MARKERS
                && !map.frame_markers.contains(&retained)
            {
                Arc::make_mut(map).frame_markers.push(retained);
                state.maps.dirty.insert(id);
            }
        }
    }
    let start = (state.tick / 5) as usize;
    let ids: Vec<_> = views.keys().copied().collect();
    let mut budget = 1024;
    for offset in 0..ids.len().min(8) {
        let id = ids[(start + offset) % ids.len()];
        let Some(mut map) = state.maps.records.remove(&id) else {
            continue;
        };
        // Vanilla checkBanners: destroyed/changed banners lose their markers
        // when the area remaps. Validate stored banners against loaded world
        // state before sampling.
        if !map.locked && map.dimension == state.dimension {
            let stale: Vec<usize> = map
                .banners
                .iter()
                .enumerate()
                .filter(|(_, banner)| {
                    let [x, y, z] = banner.pos;
                    // Only loaded cells can evict; distant/unloaded markers persist.
                    let Some(current) = state.world.block_at(x, y, z) else {
                        return false;
                    };
                    let Some(block) = state.registry.blocks.by_id(mc_world::BlockStateId(current))
                    else {
                        return true;
                    };
                    let path = block.block.id.path();
                    let color = path
                        .strip_suffix("_wall_banner")
                        .or_else(|| path.strip_suffix("_banner"));
                    !matches!(color, Some(color) if color == banner.color)
                })
                .map(|(index, _)| index)
                .collect();
            if !stale.is_empty() {
                let kept = Arc::make_mut(&mut map);
                for index in stale.into_iter().rev() {
                    kept.banners.remove(index);
                }
                state.maps.dirty.insert(id);
            }
        }
        // Reconcile a bounded slice: imported saves may contain arbitrarily
        // many retained markers. Unloaded chunks keep their waypoints.
        if map.dimension == state.dimension && !map.frame_markers.is_empty() {
            let count = map.frame_markers.len().min(64);
            let cursor = state.maps.frame_cursors.entry(id).or_default();
            for _ in 0..count {
                if map.frame_markers.is_empty() {
                    break;
                }
                *cursor %= map.frame_markers.len();
                let marker = map.frame_markers[*cursor];
                if state
                    .world
                    .has_chunk(marker.0.div_euclid(16), marker.1.div_euclid(16))
                    && !super::has_frame_marker(&state.entities, id, marker, None)
                {
                    Arc::make_mut(&mut map).frame_markers.swap_remove(*cursor);
                    state.maps.dirty.insert(id);
                } else {
                    *cursor += 1;
                }
            }
        }
        // Vanilla mapping requires the map (or a clone) in a player's hand:
        // framed copies alone never sample terrain (they still deliver
        // pixels/markers to viewers). A held clone revisiting updates both.
        if !map.locked
            && map.dimension == state.dimension
            && let Some(holders) = explorers.get(&id)
        {
            let cost = 1_usize << (2 * map.scale);
            let count = (budget / cost).min(128);
            let (x, z) = holders[start % holders.len()];
            let step = f64::from(1_u32 << map.scale);
            let radius = (128.0 / step).ceil() as i32;
            let px = ((x - f64::from(map.center[0])) / step).floor() as i32 + 64;
            let pz = ((z - f64::from(map.center[1])) / step).floor() as i32 + 64;
            let min_x = (px - radius).clamp(0, 128) as usize;
            let max_x = (px + radius + 1).clamp(0, 128) as usize;
            let min_z = (pz - radius).clamp(0, 128) as usize;
            let max_z = (pz + radius + 1).clamp(0, 128) as usize;
            let width = max_x - min_x;
            let area = width * (max_z - min_z);
            let count = count.min(area);
            let cursor = state.maps.cursors.get(&id).copied().unwrap_or(0);
            for i in cursor..cursor + count {
                let offset = i % area;
                let index = (min_z + offset / width) * 128 + min_x + offset % width;
                if let Some(color) = sample(state, &map, index)
                    && map.colors[index] != color
                {
                    Arc::make_mut(&mut map).colors[index] = color;
                    state.maps.dirty.insert(id);
                }
            }
            state.maps.cursors.insert(
                id,
                if area == 0 {
                    0
                } else {
                    (cursor + count) % area
                },
            );
            budget -= count * cost;
        }
        for &connection in &views[&id] {
            let old = state
                .maps
                .viewers
                .insert((connection, id), (Arc::clone(&map), state.tick));
            let mut update = difference(id, &map, old.as_ref().map(|(map, _)| map.as_ref()));
            if map.tracking && map.dimension == state.dimension {
                // Live markers first (frame + carriers), then retained framed
                // waypoints not currently visible (distant home waypoints).
                let live: std::collections::BTreeSet<(i64, i64)> = markers[&id]
                    .iter()
                    .map(|&(x, z, _, _, _, _)| (x as i64, z as i64))
                    .collect();
                let mut all = markers[&id].clone();
                for &(fx, fz, angle) in &map.frame_markers {
                    let (fx, fz) = (fx as f64, fz as f64);
                    if live.contains(&(fx as i64, fz as i64)) {
                        continue;
                    }
                    all.push((fx, fz, angle as f32, true, false, connection));
                }
                for &(x, z, angle, frame, hidden, owner) in &all {
                    // Pumpkin hiding is recipient-dependent: hidden carriers
                    // stay visible on their own map, not on others'.
                    if hidden && owner != connection {
                        continue;
                    }
                    let distance = (x - f64::from(map.center[0]))
                        .abs()
                        .max((z - f64::from(map.center[1])).abs())
                        / f64::from(1_u32 << map.scale);
                    let kind = if frame {
                        1
                    } else if distance < 63.0 {
                        0
                    } else if distance < 320.0 {
                        6
                    } else if map.unlimited_tracking {
                        7
                    } else {
                        continue;
                    };
                    let [x, z] = map.project(x, z);
                    update.markers.push(Marker {
                        kind,
                        x,
                        z,
                        rotation: ((angle.rem_euclid(360.0) / 22.5) as u8) & 15,
                        name: None,
                    });
                }
            }
            state.push_player(connection, PlayerChange::Map { update });
        }
        state.maps.records.insert(id, map);
    }
    // Expiry is global across dimension swaps, including disconnected viewers.
    state
        .maps
        .viewers
        .retain(|_, (_, seen)| state.tick.saturating_sub(*seen) <= 20);
}

#[cfg(test)]
#[path = "runtime_top100_h11_tests.rs"]
mod top100_h11_tests;

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn saved_maps_initial_full_and_incremental_rectangle() {
        let mut map = SavedMap::new([0, 0], 0, crate::dimensions::Dimension::Overworld).unwrap();
        let full = difference(3, &map, None);
        assert_eq!(full.rectangle, [0, 0, 128, 128]);
        assert_eq!(full.colors.len(), 16384);
        let previous = map.clone();
        map.colors[7 * 128 + 3] = 21;
        let changed = difference(3, &map, Some(&previous));
        assert_eq!(changed.rectangle, [3, 7, 1, 1]);
        assert_eq!(changed.colors, [21]);
        assert_eq!(difference(3, &map, Some(&map)).rectangle, [0; 4]);
    }
}
