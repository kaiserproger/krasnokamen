//! Preserve live-only entity state and preflight inventory custody for data edits.
use super::Image;
use crate::entities::EntitySlot;
use crate::tick::TickState;

pub(crate) fn prepare_edit(
    state: &TickState,
    slot: EntitySlot,
    image: &mut Image,
    equipment_touched: bool,
) -> Result<crate::plugin_inventories::PreparedEntityCustody, String> {
    let current = &state.entities.row(slot).entity_life;
    let next = &mut image.state.entity_life;
    next.frog_spawn_target = current.frog_spawn_target;
    next.cat_relax = current.cat_relax.clone();
    next.mount.input = current.mount.input;
    next.mount.vehicle = current.mount.vehicle;
    if !image.lethal && !crate::vehicles::carriage::permits_edit(state, slot, next) {
        return Err("Unload or unhitch the animal before changing its wagon eligibility".into());
    }
    if let (Some(bee), Some(live)) = (&mut image.state.bee, &state.entities.row(slot).bee) {
        bee.search_cooldown_until = live.search_cooldown_until;
        if bee.flower != live.flower {
            bee.pollination = 0;
        }
    }

    if equipment_touched {
        let equipment = image.equipment.get_or_insert_with(Default::default);
        crate::plugin_inventories::prepare_entity_custody(state, slot, equipment)
            .map_err(|_| "Entity inventory custody is unavailable".into())
    } else {
        Ok(Default::default())
    }
}

pub(crate) fn prepare_tags(
    state: &TickState,
    slot: EntitySlot,
    image: Option<&Image>,
    tags: Option<&mc_nbt::Tag>,
) -> Result<Vec<u8>, String> {
    let bytes = image
        .filter(|image| image.native.id == "minecraft:armor_stand")
        .map_or(&state.entities.row(slot).opaque_entity_fields, |image| {
            &image.state.opaque_entity_fields
        });
    let mut fields = if bytes.is_empty() {
        Vec::new()
    } else {
        let (_, mc_nbt::Tag::Compound(fields)) =
            mc_nbt::read_named(&mut bytes.as_slice()).map_err(|error| error.to_string())?
        else {
            return Err("Invalid retained entity fields".into());
        };
        fields
    };
    fields.retain(|(key, _)| key != "Tags");
    if let Some(tags) = tags {
        fields.push(("Tags".into(), crate::command_tag::normalized(tags)?));
    }
    let mut bytes = Vec::new();
    mc_nbt::write_named(&mut bytes, "", &mc_nbt::Tag::Compound(fields))
        .map_err(|error| error.to_string())?;
    Ok(bytes)
}
