//! Entity slots belong to the selected entity's world, not the command source's.
use super::{Target, TickState, slot_span, travel};
use crate::dimensions::Dimension;
use crate::entities::{EntityKind, EntitySlot};
use crate::plugin_inventories::{self, PreparedEntityCustody};
use mc_data::ItemStack;
use mc_domain::EntityId;
use std::ops::Range;

/// A literal name is a PlayerList lookup. Custom names participate in selectors,
/// not in the lookup of a bare player name (Java 26.3 EntitySelector).
pub(super) fn select(
    state: &TickState,
    executor: EntityId,
    target: &Target,
) -> Result<impl Iterator<Item = EntityId> + use<>, String> {
    let (single, selected) = if let Target::Player(name) = target {
        let entity = if let Ok(uuid) = uuid::Uuid::parse_str(name) {
            travel::locate_uuid(state, uuid).map(|(_, entity)| entity)
        } else if state.command_context.shared {
            state
                .dimension_globals
                .roster
                .iter()
                .find(|player| player.name.eq_ignore_ascii_case(name))
                .map(|player| player.entity)
        } else {
            state.connections.all_connections().find_map(|connection| {
                let entity = state.connections.entity_of(connection)?;
                (!state.session_locked(connection)
                    && state
                        .connections
                        .name_of(entity)?
                        .eq_ignore_ascii_case(name))
                .then_some(entity)
            })
        };
        (entity, Vec::new())
    } else if let Some(context) = state.command_context.current {
        (None, travel::context_targets(state, context, target)?)
    } else {
        (
            None,
            crate::command_execution::resolve_target(state, executor, target)?,
        )
    };
    Ok(single.into_iter().chain(selected))
}

#[derive(Default)]
struct Writes {
    players: Vec<(EntityId, Range<usize>)>,
    equipment: Vec<EquipmentWrite>,
}

struct EquipmentWrite {
    entity: EntityId,
    slot: EntitySlot,
    equipment: [Option<ItemStack>; 6],
    custody: PreparedEntityCustody,
}

impl Writes {
    fn is_empty(&self) -> bool {
        self.players.is_empty() && self.equipment.is_empty()
    }

    fn admit(&mut self, world: &TickState, stacks: &[ItemStack]) -> Result<(), String> {
        let empty = ItemStack::EMPTY;
        let mut replacements = Vec::new();
        for (entity, range) in &self.players {
            let first = [(range.start, stacks.first().unwrap_or(&empty))];
            let overlay = if range.len() == 1 {
                first.as_slice()
            } else {
                replacements.clear();
                replacements.extend(
                    range
                        .clone()
                        .enumerate()
                        .map(|(offset, index)| (index, stacks.get(offset).unwrap_or(&empty))),
                );
                &replacements
            };
            if plugin_inventories::below_player_replacement_floors(world, *entity, overlay) {
                return Err("Item is reserved by a plugin".into());
            }
        }
        for write in &mut self.equipment {
            write.custody =
                plugin_inventories::prepare_entity_custody(world, write.slot, &write.equipment)
                    .map_err(|_| "Entity inventory custody is unavailable")?;
        }
        Ok(())
    }

    fn apply(self, world: &mut TickState, stacks: &[ItemStack]) {
        for (entity, range) in self.players {
            let player = world.players.get_mut(&entity).expect("admitted player");
            for (offset, index) in range.enumerate() {
                player.inventory.slots[index] =
                    stacks.get(offset).cloned().unwrap_or(ItemStack::EMPTY);
            }
            crate::projectiles::weapons::sync(world, entity);
        }
        for write in self.equipment {
            std::sync::Arc::make_mut(&mut world.entities.row_mut(write.slot).appearance)
                .equipment = write.equipment;
            crate::entity_loot::restore(world, write.slot);
            plugin_inventories::apply_entity_custody(world, write.custody);
            world.appearance_changed.push(write.entity);
        }
    }
}

/// Reservations and NPC image revisions are global, even for a remote owner.
/// Always restore the authority before returning an admission error.
fn with_owner<R>(
    state: &mut TickState,
    dimension: Dimension,
    op: impl FnOnce(&mut TickState) -> R,
) -> R {
    if dimension == state.dimension {
        return op(state);
    }
    let mut siblings = std::mem::take(&mut state.other_dimensions);
    let world = siblings.get_mut(&dimension).expect("selected world");
    crate::dimensions::swap_globals(state, world);
    let result = op(world);
    crate::dimensions::swap_globals(state, world);
    state.other_dimensions = siblings;
    result
}

pub(super) fn replace(
    state: &mut TickState,
    executor: EntityId,
    target: &Target,
    slot: &str,
    stacks: &[ItemStack],
    length: usize,
) -> Result<i32, String> {
    // Resolve (including sort/limit) once. Only the resulting writes are grouped
    // by owner, so a refusal in the last world cannot leave a committed prefix.
    let mut owners = Dimension::ALL.map(|dimension| (dimension, Writes::default()));
    let mut count = 0;
    for entity in select(state, executor, target)? {
        let (dimension, index) = travel::locate(state, entity).expect("selected entity");
        let world = travel::world(state, dimension).expect("selected world");
        let writes = &mut owners[dimension as usize].1;
        if let Some(player) = world.players.get(&entity) {
            let selected = usize::from(player.inventory.selected.min(8));
            let Some(range) = slot_span(slot, selected, true, length)
                .filter(|range| range.end <= player.inventory.slots.len())
            else {
                continue;
            };
            count += range.len() as i32;
            writes.players.push((entity, range));
        } else if matches!(world.entities.body(index).kind, EntityKind::Mob { .. }) {
            let Some(range) = slot_span(slot, 0, false, length).filter(|range| range.end <= 6)
            else {
                continue;
            };
            count += range.len() as i32;
            let mut equipment = world.entities.row(index).appearance.equipment.clone();
            for (offset, index) in range.enumerate() {
                equipment[index] = stacks
                    .get(offset)
                    .filter(|stack| !stack.is_empty())
                    .cloned();
            }
            writes.equipment.push(EquipmentWrite {
                entity,
                slot: index,
                equipment,
                custody: PreparedEntityCustody::default(),
            });
        }
    }
    if count == 0 {
        return Err("No entity has the specified slot".into());
    }
    for (dimension, writes) in &mut owners {
        if !writes.is_empty() {
            with_owner(state, *dimension, |world| writes.admit(world, stacks))?;
        }
    }
    for (dimension, writes) in owners {
        if writes.is_empty() {
            continue;
        }
        let remote_equipment = dimension != state.dimension && !writes.equipment.is_empty();
        with_owner(state, dimension, |world| writes.apply(world, stacks));
        // The native dispatcher commits the active world. Publish equipment in
        // the other worlds to their own snapshot and WAL in this same tick.
        if remote_equipment {
            crate::dimensions::commands::commit(
                state
                    .other_dimensions
                    .get_mut(&dimension)
                    .expect("selected world"),
                state.command_context.changes.entry(dimension).or_default(),
            );
        }
    }
    Ok(count)
}
