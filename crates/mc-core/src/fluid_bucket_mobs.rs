//! The water is already in the player's bucket at capture. No terrain debit
//! occurs until the same carrier is subsequently emptied into an admitted cell.
use super::{product, vessel_active};
use crate::boundary::{BlockPos, ChangeSet};
use crate::entities::EntityKind;
use crate::tick::TickState;
use mc_data::{Identifier, ItemStack};
use mc_domain::{EntityId, Hand};
use mc_nbt::Tag;

const MOBS: [(&str, &str); 6] = [
    ("cod_bucket", "minecraft:cod"),
    ("salmon_bucket", "minecraft:salmon"),
    ("tropical_fish_bucket", "minecraft:tropical_fish"),
    ("pufferfish_bucket", "minecraft:pufferfish"),
    ("axolotl_bucket", "minecraft:axolotl"),
    ("tadpole_bucket", "minecraft:tadpole"),
];

pub(super) fn mob_name(path: &str) -> Option<&'static str> {
    MOBS.iter()
        .find_map(|&(item, name)| (path == item).then_some(name))
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Release {
    type_id: u32,
    health: f32,
    child_ticks: u32,
    cooldown: u32,
    tadpole_age: u32,
    locked: bool,
}

impl Release {
    pub(super) fn plan(
        state: &TickState,
        name: &str,
        pos: BlockPos,
        held: &ItemStack,
    ) -> Option<Self> {
        let type_id = state
            .registry
            .entity_types
            .id_of(&Identifier::parse(name).ok()?)?;
        let blueprint = state.registry.blueprint(type_id)?;
        let mut mob = Self {
            type_id,
            health: blueprint.params.max_health,
            child_ticks: 0,
            cooldown: 0,
            tadpole_age: 0,
            locked: false,
        };
        if let Some(component) = held
            .extended()
            .preserved_components
            .iter()
            .find(|component| component.name == "minecraft:bucket_entity_data")
        {
            let mut input = component.value.as_slice();
            let Tag::Compound(fields) = mc_nbt::read_network_value(&mut input).ok()? else {
                return None;
            };
            if !input.is_empty() {
                return None;
            }
            for (key, value) in fields {
                match (key.as_str(), value) {
                    ("Health", Tag::Float(h)) if h.is_finite() && h > 0.0 => {
                        mob.health = h.min(mob.health)
                    }
                    ("Health", _) => return None,
                    ("Age", Tag::Int(age)) if name == "minecraft:tadpole" => {
                        mob.tadpole_age = age.try_into().ok()?
                    }
                    ("Age", Tag::Int(age)) if name == "minecraft:axolotl" => {
                        if age < 0 {
                            mob.child_ticks = age.unsigned_abs();
                        } else {
                            mob.cooldown = age as u32;
                        }
                    }
                    ("AgeLocked", Tag::Byte(locked)) => mob.locked = locked != 0,
                    _ => {}
                }
            }
        }
        if !crate::spawn_egg::clear_body(state, origin(pos), blueprint.half_width, blueprint.height)
        {
            return None;
        }
        Some(mob)
    }

    pub(crate) fn spawn(self, state: &mut TickState, pos: BlockPos, held: &ItemStack) -> EntityId {
        let id = state.spawn_mob(self.type_id, origin(pos), self.health);
        let slot = state.entities.slot_of(id).expect("released bucket mob");
        let row = state.entities.row_mut(slot);
        row.persistent = true;
        row.entity_life.child_ticks = self.child_ticks;
        row.breed_cooldown = self.cooldown;
        row.entity_life.age_lock.tadpole_age = self.tadpole_age;
        row.entity_life.age_lock.locked = self.locked;
        let appearance = std::sync::Arc::make_mut(&mut row.appearance);
        appearance.custom_name = held.custom_name_value();
        if self.child_ticks != 0 {
            appearance.baby = true;
            crate::entity_life::resize_for_age(state, slot, true);
        }
        id
    }
}

fn origin(pos: BlockPos) -> [f64; 3] {
    [
        f64::from(pos.x) + 0.5,
        f64::from(pos.y),
        f64::from(pos.z) + 0.5,
    ]
}

pub(crate) fn capture_mob(
    state: &mut TickState,
    actor: EntityId,
    target: EntityId,
    hand: Hand,
    secondary: bool,
    changes: &mut ChangeSet,
) -> bool {
    let Some(player) = state.players.get(&actor) else {
        return false;
    };
    let held = &player.inventory.slots[crate::tick::held_slot_index(player, hand)];
    if held.is_empty()
        || state
            .registry
            .items
            .name_of(held.item_id)
            .is_none_or(|name| name.as_str() != "minecraft:water_bucket")
    {
        return false;
    }
    let Some(slot) = state.entities.slot_of(target) else {
        return false;
    };
    let body = state.entities.body(slot);
    let EntityKind::Mob { type_id } = body.kind else {
        return false;
    };
    let Some(blueprint) = state.registry.blueprint(type_id) else {
        return false;
    };
    let Some(&(item, species)) = MOBS.iter().find(|(_, mob)| blueprint.name == *mob) else {
        return false;
    };
    let row = state.entities.row(slot);
    let [x, y, z] = state.entities.pos(slot).map(|n| n.floor() as i32);
    let connection = player.connection;
    if !body.alive
        || row.health <= 0.0
        || player.spectator()
        || player.vitals.is_dead()
        || row.entity_life.leash.is_some()
        || !row.entity_life.mount.riders.is_empty()
        || row
            .appearance
            .equipment
            .iter()
            .flatten()
            .chain(row.loot.body_armor.as_deref())
            .chain(row.loot.saddle.as_deref())
            .any(|stack| !stack.is_empty())
        || !vessel_active(state, BlockPos { x, y, z })
        || crate::tick::held_debit_below_floor(state, actor, hand, 1)
        || (player.creative() && !player.inventory.slots[..36].iter().any(ItemStack::is_empty))
    {
        state.push_player(connection, player.inventory_contents());
        return true;
    }
    let Some(mut stack) = product(state, &format!("minecraft:{item}")) else {
        return true;
    };
    stack.set_custom_name(row.appearance.custom_name.as_ref());
    let life = &row.entity_life;
    let mut fields = vec![("Health".into(), Tag::Float(row.health))];
    if species == "minecraft:tadpole" || species == "minecraft:axolotl" {
        let age = if species == "minecraft:tadpole" {
            life.age_lock.tadpole_age as i32
        } else if life.child_ticks != 0 {
            -(life.child_ticks as i32)
        } else {
            row.breed_cooldown as i32
        };
        fields.push(("Age".into(), Tag::Int(age)));
        fields.push((
            "AgeLocked".into(),
            Tag::Byte(i8::from(life.age_lock.locked)),
        ));
    }
    let mut value = Vec::new();
    mc_nbt::write_network_value(&mut value, &Tag::Compound(fields)).expect("numeric bucket data");
    stack
        .extended_mut()
        .preserved_components
        .push(mc_data::item_stack::PreservedItemComponent {
            name: "minecraft:bucket_entity_data".into(),
            value,
            baseline: None,
        });
    crate::plugin::entity_interaction(state, actor, target, hand, secondary, None);
    let rules = state.registry.item_rules();
    let player = state.players.get_mut(&actor).expect("admitted mob owner");
    let effects = player.harvest_held(&rules, hand, stack, true);
    let contents = player.inventory_contents();
    state.remove_entity(slot);
    changes.entities_removed.push(target);
    crate::tick::apply_player_effects(state, connection, actor, effects, changes);
    state.push_player(connection, contents);
    true
}
