//! Java 26.3 soil cover. PathBlock uses legacy solidity on an UP update;
//! SpreadingSnowyBlock tests fluid and light occlusion on a random tick.

use super::Kind;
use crate::boundary::BlockPos;
use crate::fluids::{Fluid, fluid_at};
use crate::registry::CoreRegistry;
use crate::tick::TickState;
use mc_data::collision_shapes::vanilla_collision_shapes;
use mc_world::{BlockStateId, ScheduledBlockTick};

/// PathBlock explicitly allows fence gates. For everything else use
/// BlockStateBase.calculateSolid, not light opacity or entity passability.
fn covers_path(registry: &CoreRegistry, above: u32) -> bool {
    let Some(state) = registry.blocks.by_id(BlockStateId(above)) else {
        return false;
    };
    let name = state.block.id.path();
    if name.ends_with("_fence_gate") {
        return false;
    }
    // Blocks' forceSolidOff and dynamicShape (no cached collision shape).
    if matches!(
        name,
        "ladder"
            | "snow"
            | "end_rod"
            | "chorus_plant"
            | "chorus_flower"
            | "azalea"
            | "flowering_azalea"
            | "big_dripleaf"
            | "moving_piston"
            | "bamboo"
            | "scaffolding"
            | "powder_snow"
            | "pointed_dripstone"
            | "sulfur_spike"
    ) {
        return false;
    }
    // forceSolidOn also applies to empty shapes and dynamic shulker boxes.
    if matches!(
        name,
        "cobweb"
            | "cake"
            | "candle_cake"
            | "turtle_egg"
            | "dried_ghast"
            | "conduit"
            | "bamboo_sapling"
            | "bell"
            | "lantern"
            | "amethyst_cluster"
            | "sculk_vein"
            | "shulker_box"
    ) || name.ends_with("_sign")
        || name.ends_with("_banner")
        || name.ends_with("_pressure_plate")
        || name.ends_with("_chain")
        || name.ends_with("_lantern")
        || name.ends_with("_shulker_box")
        || name.ends_with("_amethyst_bud")
        || name.ends_with("_candle_cake")
        || name.ends_with("lightning_rod")
        || (name.starts_with("dead_") && name.contains("_coral"))
    {
        return true;
    }
    vanilla_collision_shapes()
        .get_for_state(above, &state.block.id, &state.properties)
        .is_some_and(|shape| shape.meets_solid_bounds())
}

/// Use the placement reader so the accepted footprint also fences the roof.
pub(crate) fn placement(
    registry: &CoreRegistry,
    cell: &mut (BlockPos, u32),
    read: &dyn Fn(BlockPos) -> Option<u32>,
) {
    let (at, id) = *cell;
    let kind = registry.farming.kind(id);
    if !matches!(kind, Kind::DirtPath | Kind::Grass | Kind::Mycelium) {
        return;
    }
    if let Some(above) = read(BlockPos { y: at.y + 1, ..at }) {
        cell.1 = match kind {
            Kind::DirtPath if covers_path(registry, above) => registry.states.dirt,
            Kind::Grass | Kind::Mycelium => snowy_state(registry, id, above),
            _ => id,
        };
    }
}

/// An UP shape update never kills grass. Only its snowy appearance changes.
pub(crate) fn cover_changed(
    state: &mut TickState,
    at: BlockPos,
    id: u32,
    changed: BlockPos,
    writes: &mut Vec<(BlockPos, u32)>,
) {
    let kind = state.registry.farming.kind(id);
    if !matches!(kind, Kind::DirtPath | Kind::Grass | Kind::Mycelium) {
        return;
    }
    let Some(above) = state.world.block_at(changed.x, changed.y, changed.z) else {
        return;
    };
    if kind != Kind::DirtPath {
        let next = snowy_state(&state.registry, id, above);
        if next != id {
            state.world.set_block(at.x, at.y, at.z, next);
            writes.push((at, next));
        }
        return;
    }
    if !covers_path(&state.registry, above) {
        return;
    }
    let path = &state
        .registry
        .blocks
        .by_id(BlockStateId(id))
        .expect("resolved dirt path")
        .block
        .id;
    if !state.block_ticks.contains(at, path, 0) {
        state.block_ticks.schedule(ScheduledBlockTick::new(
            at,
            path.clone(),
            crate::command_context::execution_tick(state).saturating_add(1),
            0,
        ));
    }
}

pub(super) fn snowy_state(registry: &CoreRegistry, id: u32, above: u32) -> u32 {
    if above != registry.states.air
        && let Some(cover) = registry.blocks.by_id(BlockStateId(above))
        && registry.tags.contains_raw_id(
            mc_data::tags::BLOCK_REGISTRY,
            "minecraft:snow",
            cover.block.raw_id,
        )
    {
        return super::with_prop(&registry.blocks, id, "snowy", "true")
            .expect("spreading soil has a snowy state");
    }
    registry
        .blocks
        .by_id(BlockStateId(id))
        .expect("resolved spreading soil")
        .block
        .default
        .0
}

#[derive(PartialEq, Eq)]
pub(super) enum GrassCover {
    Open,
    /// Existing grass lives, but vanilla canPropagate excludes all water.
    ShallowWater,
    Buried,
}

pub(super) fn grass_cover(registry: &CoreRegistry, above: u32) -> GrassCover {
    use GrassCover::*;
    if above == registry.states.air {
        return Open;
    }
    let cover = registry.blocks.by_id(BlockStateId(above)).expect("cover");
    if cover.block.id.path() == "snow" {
        return if super::prop(&registry.blocks, above, "layers") == Some("1") {
            Open
        } else {
            Buried
        };
    }
    if cover.has_fluid() {
        // LiquidBlock levels 1..7 are shallow. Sources, falling fluid,
        // waterlogged states and submerged plants all have amount 8.
        match fluid_at(&registry.states, above) {
            Some((Fluid::Water, 1..=7)) => return ShallowWater,
            Some((Fluid::Lava, 1..=7)) => {}
            _ => return Buried,
        }
    }
    // LightEngine.getLightDampeningInto(UP). The light table has the
    // directional masks for slabs/stairs; the remaining shape-light blocks
    // with a complete lower face have one in every state (snow handled above).
    if registry.light.opacity(above) == Some(15)
        || registry
            .light
            .face_occludes(registry.states.grass_block, above, 1, true)
        || matches!(
            cover.block.id.path(),
            "dirt_path"
                | "farmland"
                | "daylight_detector"
                | "enchanting_table"
                | "end_portal_frame"
                | "lectern"
                | "sculk_sensor"
                | "calibrated_sculk_sensor"
                | "sculk_shrieker"
                | "stonecutter"
        )
    {
        Buried
    } else {
        Open
    }
}
