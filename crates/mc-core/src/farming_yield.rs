//! One paid bone-meal application entitles this planting to one extra food
//! item at maturity. Growth rolls, seed drops and future plantings are separate.
use super::{BlockPos, BlockRegistry, BlockStateId, ItemStack, TickState, age_of};
use mc_world::BlockState;

/// Share the farmer's food/produce mapping, not the planting item (often seeds).
pub(crate) fn produce(block: &BlockState) -> Option<&'static str> {
    let id = &block.block.id;
    if id.namespace() != "minecraft" {
        return None;
    }
    let (produce, _) = crate::villager::harvest::crop_yield(id.path(), true)?;
    produce.map(|(item, _)| item)
}

/// A farmer replants by resetting age directly, without an intervening air block.
pub(crate) fn ends_planting(blocks: &BlockRegistry, old: &BlockState, next: u32) -> bool {
    !old.properties.is_empty()
        && produce(old).is_some()
        && (!super::same_block(blocks, old.id.0, next)
            || age_of(blocks, old.id.0)
                .zip(age_of(blocks, next))
                .is_some_and(|((was, _), (now, _))| now < was))
}

/// Only called on a committed debit, including a beetroot roll of zero growth.
/// A plugin item using a vanilla carrier is not a second fertilizer recipe.
pub(crate) fn paid_meal(state: &mut TickState, pos: BlockPos, held: &ItemStack) {
    let registry = &state.registry;
    if registry
        .items
        .name_of(held.item_id)
        .is_some_and(|id| id.as_str() == "minecraft:bone_meal")
        && registry
            .item_facts
            .custom_for_stack(held, &registry.items)
            .is_none()
        && let Some(block) = state
            .world
            .block_at(pos.x, pos.y, pos.z)
            .and_then(|id| registry.blocks.by_id(BlockStateId(id)))
        && produce(block).is_some()
        && !registry.carrier_blocks.reserves(&block.block.id)
    {
        state.world.set_fertilized(pos, true);
    }
}

/// Augment an actual vanilla roll. Never reroll fortune, mint a missing drop,
/// or consume credit on a mere preview (the committed block write owns that).
pub(crate) fn bonus(state: &TickState, pos: BlockPos, block: u32, drops: &mut Vec<ItemStack>) {
    let registry = &state.registry;
    if registry.farming.kind(block) != super::Kind::Crop
        || !state.world.fertilized(pos)
        || !age_of(&registry.blocks, block).is_some_and(|(age, max)| age == max)
    {
        return;
    }
    let Some(produce) = registry.blocks.by_id(BlockStateId(block)).and_then(produce) else {
        return;
    };
    let Some(item_id) = crate::villager::harvest::item_id(state, produce) else {
        return;
    };
    let Some(stack) = drops.iter_mut().find(|stack| {
        !stack.is_empty()
            && stack.item_id == item_id
            && registry
                .item_facts
                .custom_for_stack(stack, &registry.items)
                .is_none()
    }) else {
        return;
    };
    if stack.count < registry.item_rules().max_stack(stack) {
        stack.count += 1;
    } else {
        let item = stack.item_id;
        drops.push(ItemStack::new(item, 1));
    }
}
