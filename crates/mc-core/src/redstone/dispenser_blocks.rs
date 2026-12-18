//! Item-specific dispenser plans; inventory debit stays with the container owner.
use crate::boundary::BlockPos;
use crate::tick::TickState;
use mc_data::ItemStack;

pub(super) fn shulker(
    state: &mut TickState,
    source: BlockPos,
    target: BlockPos,
    held: &ItemStack,
    writes: &mut Vec<(BlockPos, u32)>,
) -> bool {
    let Some(current) = super::at(state, target) else {
        return false;
    };
    if !crate::tick::replaceable(state, current.id.0)
        || crate::plugin_player::protects_cell(state, target)
        || crate::tick::obstructed(state, target)
    {
        return false;
    }
    let Some(item) = state.registry.items.name_of(held.item_id) else {
        return false;
    };
    let Some(block) = state.registry.blocks.block(item) else {
        return false;
    };
    let Some(default) = state.registry.blocks.by_id(block.default) else {
        return false;
    };
    let Some(source_block) = super::at(state, source) else {
        return false;
    };
    let facing = super::offset(target, (0, -1, 0))
        .and_then(|below| super::at(state, below))
        .filter(|below| !super::blocks::is_air(below))
        .map_or_else(
            || super::prop(source_block, "facing").unwrap_or("north"),
            |_| "up",
        );
    let Some(new) = super::sibling(&state.registry.blocks, default, "facing", facing) else {
        return false;
    };
    let placement = match crate::shulker::placement_from_stack(state, target, Some(held)) {
        Ok(placement) => placement,
        Err(error) => {
            tracing::error!(%error, "refusing invalid dispensed shulker contents");
            return false;
        }
    };
    super::set(state, writes, target, new.0);
    crate::shulker::commit_placement(state, placement);
    true
}

/// A refused liquid action keeps the item in custody. Only unrelated items
/// fall through to ordinary ejection.
pub(super) fn bucket(
    state: &TickState,
    source: BlockPos,
    target: BlockPos,
    held: &ItemStack,
) -> Result<Option<(crate::fluids::Transfer, crate::intent::BucketAction)>, ()> {
    let item = state.registry.items.name_of(held.item_id).ok_or(())?;
    let vessel = crate::fluids::vessel_item(state, held);
    let snow = item.as_str() == "minecraft:powder_snow_bucket";
    if vessel.is_none() && !snow && !crate::bottles::water(state, held) {
        return Ok(None);
    }
    if !crate::fluids::vessel_active(state, source) || !crate::fluids::vessel_active(state, target)
    {
        return Err(());
    }
    let plan = if crate::fluids::cauldron_click(state, target, held) {
        crate::fluids::cauldron(state, target, held)
    } else if snow
        || (item.as_str() == "minecraft:bucket"
            && super::at(state, target).is_some_and(|block| block.block.id.path() == "powder_snow"))
    {
        powder_snow_bucket(state, target, snow)
    } else if let Some(vessel) = vessel {
        vessel.plan(state, held, target, None)
    } else {
        return Ok(None);
    };
    plan.filter(|(_, action)| !action.consumed_only())
        .map(Some)
        .ok_or(())
}

fn powder_snow_bucket(
    state: &TickState,
    target: BlockPos,
    placing: bool,
) -> Option<(crate::fluids::Transfer, crate::intent::BucketAction)> {
    use crate::fluids::{BucketChange, Transfer};
    use crate::intent::BucketAction;

    let (new, name, action) = if placing {
        let current = state.world.block_at(target.x, target.y, target.z)?;
        if state.world.hydro.cells.get(target).is_some() || current != state.registry.states.air {
            return None;
        }
        let snow = state
            .registry
            .blocks
            .block(&mc_data::Identifier::parse("minecraft:powder_snow").ok()?)?;
        (snow.default.0, "minecraft:bucket", BucketAction::Pour)
    } else {
        (
            state.registry.states.air,
            "minecraft:powder_snow_bucket",
            BucketAction::Pickup,
        )
    };
    let id = state
        .registry
        .items
        .id_of(&mc_data::Identifier::parse(name).ok()?)?;
    Some((
        Transfer {
            change: BucketChange::fixed(target, new),
            product: ItemStack::new(id, 1),
            release: None,
        },
        action,
    ))
}
