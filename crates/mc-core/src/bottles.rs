//! Water potions are physical thirds of a bucket. The shared vessel intent
//! owns inventory, block writes, client feedback and the exact liquid debit.
use crate::boundary::BlockPos;
use crate::fluids::{BucketChange, hydro};
use crate::intent::BucketAction;
use crate::tick::TickState;
use mc_data::{Identifier, ItemStack};

pub(crate) fn water(state: &TickState, held: &ItemStack) -> bool {
    state
        .registry
        .items
        .name_of(held.item_id)
        .is_some_and(|item| item.as_str() == "minecraft:potion")
        && held
            .extended()
            .potion
            .as_ref()
            .is_some_and(|id| id.as_str() == "minecraft:water")
        && held.extended().potion_custom_effects.is_empty()
}

pub(crate) fn product(state: &TickState, filled: bool) -> Option<ItemStack> {
    let name = if filled {
        "minecraft:potion"
    } else {
        "minecraft:glass_bottle"
    };
    let id = state.registry.items.id_of(&Identifier::parse(name).ok()?)?;
    let mut stack = ItemStack::new(id, 1);
    if filled {
        stack.extended_mut().potion = Some(Identifier::parse("minecraft:water").ok()?);
    }
    Some(stack)
}

pub(crate) fn cauldron(
    state: &TickState,
    pos: BlockPos,
    fill_bottle: bool,
) -> Option<(BucketChange, BucketAction, ItemStack)> {
    let block = state.registry.blocks.by_id(mc_world::BlockStateId(
        state.world.block_at(pos.x, pos.y, pos.z)?,
    ))?;
    let level = match block.block.id.as_str() {
        "minecraft:cauldron" => 0,
        "minecraft:water_cauldron" => block
            .properties
            .iter()
            .find(|(key, _)| key == "level")?
            .1
            .parse::<u16>()
            .ok()?,
        _ => return None,
    };
    let (next, action) = if fill_bottle {
        (
            level.checked_sub(1)?,
            BucketAction::FillBottle { cauldron: true },
        )
    } else if level < hydro::BUCKET / hydro::BOTTLE {
        (level + 1, BucketAction::EmptyBottle)
    } else {
        return None;
    };
    let blocks = &state.registry.blocks;
    let new = if next == 0 {
        blocks
            .block(&Identifier::parse("minecraft:cauldron").ok()?)?
            .default
            .0
    } else {
        blocks
            .by_name_and_props(
                &Identifier::parse("minecraft:water_cauldron").ok()?,
                &[("level".into(), next.to_string())],
            )?
            .0
    };
    Some((
        BucketChange::fixed(pos, new),
        action,
        product(state, fill_bottle)?,
    ))
}
