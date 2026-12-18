//! Additional type clearance for natural spawns, not the newborn's hitbox.
use super::{EntityKind, EntitySlot, TickState};
use mc_data::entity_types::{
    PhysicalSimulationClass, canonical_dimensions, entity_type_contract_26_1_2_by_protocol_id,
};

pub(super) fn allows(state: &TickState, type_id: u32, pos: [f64; 3]) -> bool {
    let Some(contract) = entity_type_contract_26_1_2_by_protocol_id(type_id) else {
        // Custom blueprints do not inherit their presentation's spawn rules.
        return true;
    };
    let dims = canonical_dimensions(contract);
    let scale = dims.spawn_dimensions_scale as f32;
    if scale <= 1.0 {
        return true;
    }
    // 26.3 EntityType.getSpawnAABB scales in float before positioning in double.
    let half = f64::from(scale * dims.width as f32 / 2.0);
    let height = f64::from(scale * dims.height as f32);
    let [x, y, z] = pos;
    let bounds = [x - half, y, z - half, x + half, y + height, z + half];
    if !blocks_clear(state, bounds) {
        return false;
    }

    // EntityGetter inflates only the hard-entity query. The ordinary body
    // overlap check (including other mobs) remains at the instance size.
    const MARGIN: f64 = 1e-7;
    let census = &state.spawn_census;
    !census
        .nearby_entities(pos, half + MARGIN + census.max_half_width)
        // Like the body query, only still-present obstacles count.
        .filter_map(|id| state.entities.slot_of(id))
        .any(|slot| {
            let body = state.entities.body(slot);
            let [ox, oy, oz] = state.entities.pos(slot);
            body.alive
                && ox + body.half_width > bounds[0] - MARGIN
                && ox - body.half_width < bounds[3] + MARGIN
                && oz + body.half_width > bounds[2] - MARGIN
                && oz - body.half_width < bounds[5] + MARGIN
                && oy + body.height > bounds[1] - MARGIN
                && oy < bounds[4] + MARGIN
                && hard_obstacle(state, slot)
        })
}

/// 26.3 canBeCollidedWith(null) with no candidate entity yet. In particular
/// minecarts, players and ordinary living entities are not hard collisions.
fn hard_obstacle(state: &TickState, slot: EntitySlot) -> bool {
    let EntityKind::Mob { type_id } = state.entities.body(slot).kind else {
        return false;
    };
    let Some(contract) = entity_type_contract_26_1_2_by_protocol_id(type_id) else {
        return false;
    };
    match contract.name {
        "minecraft:shulker" => true,
        "minecraft:happy_ghast" => {
            // HappyGhast.syncStayStillFlag mirrors the server timeout.
            const STAYS_STILL: u8 = 19;
            let row = state.entities.row(slot);
            crate::entity_life::adult(row)
                && row.appearance.extra.contains(&(
                    STAYS_STILL,
                    mc_data::entity_data_value::EntityDataValue::Boolean(true),
                ))
        }
        _ => contract.behavior.physical_simulation == PhysicalSimulationClass::Boat,
    }
}

fn blocks_clear(state: &TickState, bounds: [f64; 6]) -> bool {
    let [x0, y0, z0, x1, y1, z1] = bounds;
    // Include protruding supports (fences/walls), but not a floor merely
    // touching the box. Liquids alone have no collision shape in this query.
    let bottom = (y0 - f64::from(state.registry.max_collision_box_y) / 16.0).floor() as i32 + 1;
    let reader = state.world.physics_reader();
    let overlay = !state.world.overlay_is_empty();
    for x in x0.floor() as i32..x1.ceil() as i32 {
        for z in z0.floor() as i32..z1.ceil() as i32 {
            // Overlay edits alone do not establish that a column is resident.
            if overlay && !state.world.has_chunk(x.div_euclid(16), z.div_euclid(16)) {
                return false;
            }
            for y in bottom..y1.ceil() as i32 {
                let Some(id) = reader.block_at(x, y, z) else {
                    return false;
                };
                let Some(shapes) = state.registry.collision_boxes.get(id as usize) else {
                    return false;
                };
                if shapes.is_empty() {
                    continue;
                }
                let [x, y, z] = [x, y, z].map(f64::from);
                let local = [x0 - x, y0 - y, z0 - z, x1 - x, y1 - y, z1 - z];
                if shapes.iter().any(|shape| {
                    mc_physics::aabb_intersects_deflated_obstacle(local, shape.as_blocks(), 0.0)
                }) {
                    return false;
                }
            }
        }
    }
    true
}
