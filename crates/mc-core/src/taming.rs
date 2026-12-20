//! Tick-owned pet ownership, trust and horse temperament.
use crate::entities::{ColdRow, EntitySlot};
use crate::entity_loot::max_health;
use crate::tick::TickState;
use mc_blueprint::TamingProfile;
use mc_data::builtin_sounds_26_3::{
    ENTITY_BABY_CAT_EAT, ENTITY_BABY_HORSE_EAT, ENTITY_CAT_EAT, ENTITY_DONKEY_EAT,
    ENTITY_HORSE_EAT, ENTITY_LLAMA_EAT, ENTITY_MULE_EAT, ENTITY_PARROT_EAT,
    ENTITY_ZOMBIE_HORSE_EAT,
};
use mc_data::entity_data_value::EntityDataValue;
use mc_domain::EntityId;
use serde::{Deserialize, Serialize};
use uuid::Uuid;

const TAMABLE_FLAGS: u8 = 18;
const SITTING_FLAG: i8 = 1;

/// Maximum health of a tamed (vanilla) wolf. The wild blueprint maximum is
/// 8; taming raises both the attribute and current health.
pub(crate) const TAMED_WOLF_MAX_HEALTH: f32 = 40.0;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct TamingState {
    pub owner: Option<Uuid>,
    #[serde(deserialize_with = "temper_image")]
    pub temper: u8,
    #[serde(deserialize_with = "collar_image")]
    pub collar: u8,
    pub trusting: bool,
    #[serde(deserialize_with = "trusted_image")]
    pub trusted: Vec<Uuid>,
    pub love_cause: Option<Uuid>,
    pub rolls: u64,
}
impl Default for TamingState {
    fn default() -> Self {
        Self {
            owner: None,
            temper: 0,
            collar: 14,
            trusting: false,
            trusted: Vec::new(),
            love_cause: None,
            rolls: 0,
        }
    }
}
#[derive(Debug, Clone, PartialEq)]
pub enum Action {
    Tame(u32),
    Trust,
    Sit,
    Collar(u8),
    HorseFeed {
        heal: f32,
        growth: u32,
        temper: u8,
        breed: bool,
    },
    Heal {
        maximum: f32,
        amount: f32,
    },
}

pub fn horse(name: &str) -> bool {
    TamingProfile::vanilla(name).equine()
        || matches!(
            name,
            "minecraft:zombie_horse" | crate::mounts::SKELETON_HORSE_ID
        )
}

pub(crate) fn food(state: &TickState, food: Option<mc_blueprint::MobFood>, item: u32) -> bool {
    static TAGS: std::sync::LazyLock<(mc_data::Identifier, [mc_data::Identifier; 8])> =
        std::sync::LazyLock::new(|| {
            (
                mc_data::Identifier::parse(mc_data::tags::ITEM_REGISTRY).expect("static registry"),
                [
                    "wolf", "cat", "parrot", "horse", "llama", "pig", "strider", "camel",
                ]
                .map(|name| {
                    mc_data::Identifier::parse(format!("minecraft:{name}_food"))
                        .expect("static food tag")
                }),
            )
        });
    let Some(food) = food else {
        return false;
    };
    let index = food as usize;
    let Ok(item) = i32::try_from(item) else {
        return false;
    };
    state
        .registry
        .tags
        .registries
        .get(&TAGS.0)
        .and_then(|tags| tags.get(&TAGS.1[index]))
        .is_some_and(|items| items.contains(&item))
}
pub(crate) fn action(
    state: &TickState,
    actor: Uuid,
    body: &crate::entities::Body,
    row: &ColdRow,
    profile: TamingProfile,
    held: &str,
    food: bool,
) -> Option<Action> {
    let pet = &row.entity_life.taming;
    if pet.owner.is_none()
        && ((profile == TamingProfile::BonePet && held == "minecraft:bone")
            || (profile == TamingProfile::FishPet
                && matches!(held, "minecraft:cod" | "minecraft:salmon"))
            || (profile == TamingProfile::SeedPet && food))
    {
        return Some(Action::Tame(if profile == TamingProfile::SeedPet {
            10
        } else {
            3
        }));
    }
    if profile == TamingProfile::TrustFish
        && !pet.trusting
        && matches!(held, "minecraft:cod" | "minecraft:salmon")
    {
        return Some(Action::Trust);
    }
    if profile.collared()
        && pet.owner == Some(actor)
        && let Some(color) = mc_blueprint::DYE_COLORS.iter().position(|color| {
            held.strip_prefix("minecraft:")
                .and_then(|h| h.strip_suffix("_dye"))
                == Some(*color)
        })
    {
        return (color as u8 != pet.collar).then_some(Action::Collar(color as u8));
    }
    if profile.collared() && row.entity_life.tamed && food {
        let maximum = if profile == TamingProfile::BonePet {
            TAMED_WOLF_MAX_HEALTH
        } else {
            max_health(state, body, row)
        };
        if row.health < maximum {
            let food = state
                .registry
                .item_facts
                .get(&mc_data::Identifier::parse(held).ok()?)?
                .food
                .as_ref()?
                .food;
            return Some(Action::Heal {
                maximum,
                amount: food as f32
                    * if profile == TamingProfile::FishPet {
                        2.0
                    } else {
                        1.0
                    },
            });
        }
    }
    if profile.pet() && pet.owner == Some(actor) && !food {
        return Some(Action::Sit);
    }
    if profile.equine() {
        let llama = profile == TamingProfile::PackEquine;
        let (heal, growth, temper, breed) = match (llama, held) {
            (true, "minecraft:wheat") => (2.0, 200, 3, false),
            (true, "minecraft:hay_block") => (10.0, 1800, 6, true),
            (false, "minecraft:wheat") => (2.0, 400, 3, false),
            (false, "minecraft:sugar") => (1.0, 600, 3, false),
            (false, "minecraft:apple") => (3.0, 1200, 3, false),
            (false, "minecraft:hay_block") => (20.0, 3600, 0, false),
            (false, "minecraft:golden_carrot") => (4.0, 1200, 5, true),
            (false, "minecraft:golden_apple" | "minecraft:enchanted_golden_apple") => {
                (10.0, 4800, 10, true)
            }
            _ => return None,
        };
        let maximum = max_health(state, body, row);
        if row.health < maximum
            || row.entity_life.child_ticks > 0
            || (!row.entity_life.tamed && pet.temper < 100)
            || (breed
                && profile != TamingProfile::SterileEquine
                && row.entity_life.tamed
                && crate::entity_life::can_feed(body, row))
        {
            return Some(Action::HorseFeed {
                heal,
                growth,
                temper,
                breed: breed && profile != TamingProfile::SterileEquine,
            });
        }
    }
    None
}
fn mix(uuid: u128, counter: u64, bound: u32) -> u32 {
    let mut seed = uuid as u64 ^ counter.wrapping_mul(0x9E3779B97F4A7C15);
    seed = (seed ^ (seed >> 30)).wrapping_mul(0xBF58476D1CE4E5B9);
    seed = (seed ^ (seed >> 27)).wrapping_mul(0x94D049BB133111EB);
    ((seed ^ (seed >> 31)) % u64::from(bound)) as u32
}
/// Persisted roll: advances `taming.rolls`, so it is a durable entity change.
pub(crate) fn roll(row: &mut ColdRow, bound: u32) -> u32 {
    row.entity_life.taming.rolls = row.entity_life.taming.rolls.wrapping_add(1);
    mix(row.uuid.as_u128(), row.entity_life.taming.rolls, bound)
}
/// Per-tick ambient roll keyed by the world tick; reads the row, writes nothing.
pub(crate) fn roll_at(row: &ColdRow, tick: u64, bound: u32) -> u32 {
    mix(row.uuid.as_u128(), tick, bound)
}
fn horse_eating_sound(species: &str, baby: bool) -> Option<&'static str> {
    match species.strip_prefix("minecraft:").unwrap_or(species) {
        "horse" => Some(if baby {
            ENTITY_BABY_HORSE_EAT
        } else {
            ENTITY_HORSE_EAT
        }),
        "donkey" => Some(ENTITY_DONKEY_EAT),
        "mule" => Some(ENTITY_MULE_EAT),
        "llama" | "trader_llama" => Some(ENTITY_LLAMA_EAT),
        "zombie_horse" => Some(ENTITY_ZOMBIE_HORSE_EAT),
        _ => None,
    }
}
pub(crate) fn apply(state: &mut TickState, slot: EntitySlot, actor: Uuid, action: &Action) {
    let maximum = max_health(state, state.entities.body(slot), state.entities.row(slot));
    let wolf = crate::mounts::type_id(state.entities.body(slot))
        .and_then(|key| state.registry.blueprint(key))
        .is_some_and(|bp| bp.capabilities.taming == TamingProfile::BonePet);
    let species = crate::mounts::name(state, slot);
    let profile = TamingProfile::vanilla(species);
    let before_health = state.entities.row(slot).health;
    let before_child_ticks = state.entities.row(slot).entity_life.child_ticks;
    let before_baby = state.entities.row(slot).appearance.baby;
    let before_temper = state.entities.row(slot).entity_life.taming.temper;
    let before_love = state.entities.row(slot).love;
    let mut half_width = None;
    let (body, row) = state.entities.parts_mut(slot);
    let event = match *action {
        Action::Tame(bound) => {
            let success = roll(row, bound) == 0;
            if success {
                row.entity_life.taming.owner = Some(actor);
                row.entity_life.tamed = true;
                row.entity_life.sitting = true;
                row.persistent = true;
                if wolf {
                    row.health = TAMED_WOLF_MAX_HEALTH;
                    crate::entity_loot::set_base(
                        &mut row.loot,
                        "max_health",
                        f64::from(TAMED_WOLF_MAX_HEALTH),
                    );
                }
            }
            Some(if success { 7 } else { 6 })
        }
        Action::Trust => {
            row.entity_life.taming.trusting = roll(row, 3) == 0;
            Some(if row.entity_life.taming.trusting {
                41
            } else {
                40
            })
        }
        Action::Sit => {
            row.entity_life.sitting = !row.entity_life.sitting;
            None
        }
        Action::Collar(color) => {
            row.entity_life.taming.collar = color;
            None
        }
        Action::Heal { maximum, amount } => {
            row.health = (row.health + amount).min(maximum);
            None
        }
        Action::HorseFeed {
            heal,
            growth,
            temper,
            breed,
        } => {
            row.health = (row.health + heal).min(maximum);
            if !row.entity_life.age_lock.locked {
                row.entity_life.child_ticks = row.entity_life.child_ticks.saturating_sub(growth);
            }
            if row.entity_life.child_ticks == 0 && row.appearance.baby {
                std::sync::Arc::make_mut(&mut row.appearance).baby = false;
                half_width = Some(body.half_width * 2.0);
                body.height *= 2.0;
            }
            row.entity_life.taming.temper = row
                .entity_life
                .taming
                .temper
                .saturating_add(temper)
                .min(100);
            if breed && row.entity_life.tamed && crate::entity_life::can_feed(body, row) {
                row.love = crate::entity_life::LOVE_TICKS;
                row.entity_life.taming.love_cause = Some(actor);
                Some(18)
            } else {
                None
            }
        }
    };
    if let Some(half_width) = half_width {
        state.entities.set_half_width(slot, half_width);
    }
    sync(state, slot);
    if let Some(event) = event {
        crate::mounts::status(state, state.entities.body(slot).id, event);
    }
    let baby = state.entities.row(slot).appearance.baby;
    let sound: Option<(&'static str, f32)> = match action {
        Action::Tame(_) => match profile {
            TamingProfile::FishPet => Some((
                if baby {
                    ENTITY_BABY_CAT_EAT
                } else {
                    ENTITY_CAT_EAT
                },
                1.0,
            )),
            TamingProfile::SeedPet => Some((ENTITY_PARROT_EAT, 1.0)),
            _ => None,
        },
        Action::Heal { .. } => (profile == TamingProfile::FishPet).then_some({
            if baby {
                (ENTITY_BABY_CAT_EAT, 1.0)
            } else {
                (ENTITY_CAT_EAT, 1.0)
            }
        }),
        Action::HorseFeed { .. } => {
            let changed = state.entities.row(slot).health != before_health
                || state.entities.row(slot).entity_life.child_ticks != before_child_ticks
                || state.entities.row(slot).appearance.baby != before_baby
                || state.entities.row(slot).entity_life.taming.temper != before_temper
                || state.entities.row(slot).love != before_love;
            changed
                .then(|| horse_eating_sound(species, baby))
                .flatten()
                .map(|sound| (sound, 1.0))
        }
        _ => None,
    };
    if let Some((sound, volume)) = sound {
        crate::tick::queue_entity_sound(state, slot, sound, volume, 1.0);
    }
    if matches!(action, Action::Tame(_))
        && event == Some(7)
        && let Some(player_slot) = state.entities.slot_of_uuid(actor)
    {
        let player = state.entities.body(player_slot).id;
        let entity = crate::advancements::entity_snapshot(state, state.entities.body(slot).id);
        crate::advancements::trigger(
            state,
            player,
            "minecraft:tame_animal",
            serde_json::json!({ "entity": entity }),
        );
    }
}
pub(crate) fn sync(state: &mut TickState, slot: EntitySlot) {
    let key = crate::mounts::type_id(state.entities.body(slot));
    let name = key
        .map(mc_blueprint::wire_type_id)
        .and_then(mc_data::entity_types::entity_type_contract_26_1_2_by_protocol_id)
        .map_or("", |contract| contract.name);
    let bone_pet = key
        .and_then(|key| state.registry.blueprint(key))
        .is_some_and(|bp| bp.capabilities.taming == TamingProfile::BonePet);
    let row = state.entities.row_mut(slot);
    restore(row, name, bone_pet);
    state.appearance_changed.push(state.entities.body(slot).id);
}
pub(crate) fn restore(row: &mut ColdRow, name: &str, bone_pet: bool) {
    if bone_pet && row.entity_life.tamed {
        // Inherited and older pets may not have a retained maximum yet.
        // Neither sitting nor reopening should reset an authored base or heal.
        let maximum = f64::from(TAMED_WOLF_MAX_HEALTH);
        if !row
            .loot
            .attributes
            .iter()
            .any(|a| a.id == "minecraft:max_health")
        {
            crate::entity_loot::set_base(&mut row.loot, "max_health", maximum);
        }
        // Java derives tail pitch from current / maximum health. The tame
        // flag alone does not replace the client's wild maximum.
        crate::entity_loot::publish_attributes(row, [("max_health", maximum)]);
    }
    let life = &row.entity_life;
    let appearance = std::sync::Arc::make_mut(&mut row.appearance);
    let presentation = TamingProfile::vanilla(name);
    if presentation.pet() {
        let collar = if presentation == TamingProfile::FishPet {
            23
        } else {
            21
        };
        appearance.extra.retain(|(i, _)| {
            *i != TAMABLE_FLAGS && *i != 19 && (!presentation.collared() || *i != collar)
        });
        let sitting = if life.sitting { SITTING_FLAG } else { 0 };
        let tame = if life.tamed { 4 } else { 0 };
        appearance
            .extra
            .push((TAMABLE_FLAGS, EntityDataValue::Byte(sitting | tame)));
        appearance.extra.push((
            19,
            EntityDataValue::OptionalLivingEntityReference(life.taming.owner),
        ));
        if presentation.collared() {
            appearance.extra.push((
                collar,
                EntityDataValue::VarInt(i32::from(life.taming.collar)),
            ));
        }
    } else if horse(name) {
        appearance.extra.retain(|(i, _)| *i != 18);
        appearance
            .extra
            .push((18, EntityDataValue::Byte(if life.tamed { 2 } else { 0 })));
        if crate::mounts::chest_kind(name) == Some(crate::mounts::ChestKind::Equine) {
            appearance.extra.retain(|(i, _)| *i != 19);
            appearance
                .extra
                .push((19, EntityDataValue::Boolean(life.mount.chested)));
        }
    }
}

/// Re-evaluate after movement and dimension transfers. Only the pose is
/// projected here; `Sitting` remains the owner's order, including in water.
pub(crate) fn reconcile_companion_sitting(state: &mut TickState, changed: &mut Vec<EntityId>) {
    let updates: Vec<_> = state
        .entities
        .mob_slots(*crate::cat::TYPE)
        .chain(state.entities.mob_slots(*crate::hostile::wolves::TYPE))
        .filter_map(|slot| sit_update(state, slot))
        .collect();
    for (slot, index, flags) in updates {
        let row = state.entities.row_mut(slot);
        std::sync::Arc::make_mut(&mut row.appearance).extra[index].1 = EntityDataValue::Byte(flags);
        changed.push(state.entities.body(slot).id);
    }
}

fn sit_update(state: &TickState, slot: EntitySlot) -> Option<(EntitySlot, usize, i8)> {
    let body = state.entities.body(slot);
    let row = state.entities.row(slot);
    let life = &row.entity_life;
    if !body.alive || !life.tamed {
        return None;
    }
    let (index, &(_, EntityDataValue::Byte(current))) = row
        .appearance
        .extra
        .iter()
        .enumerate()
        .find(|(_, (index, _))| *index == TAMABLE_FLAGS)?
    else {
        return None;
    };
    let sitting = if life.sitting {
        !in_water(state, slot)
    } else {
        life.taming
            .owner
            .and_then(|id| state.entities.slot_of_uuid(id))
            .is_none()
            && can_wait_for_owner(state, slot)
    };
    let flags = if sitting {
        current | SITTING_FLAG
    } else {
        current & !SITTING_FLAG
    };
    (flags != current).then_some((slot, index, flags))
}

/// SitWhenOrderedToGoal also owns MOVE on dry ground when the owner
/// cannot be resolved in this level. A local spectator is still present.
pub(crate) fn can_wait_for_owner(state: &TickState, slot: EntitySlot) -> bool {
    let body = state.entities.body(slot);
    let row = state.entities.row(slot);
    state.entities.ground(slot)
        && !row.controls.no_ai
        && !crate::battle::battle_row(body.faction)
        && !suppress_ai(&state.entities, row)
        && crate::mounts::vehicle(state, body.id).is_none()
        && !in_water(state, slot)
}

fn in_water(state: &TickState, slot: EntitySlot) -> bool {
    let body = state.entities.body(slot);
    let [x, y, z] = state.entities.pos(slot);
    crate::fluids::body_overlaps_water(
        state,
        mc_physics::EntityBody {
            position: mc_physics::Vec3::new(x, y, z),
            velocity: mc_physics::Vec3::ZERO,
            aabb: mc_physics::Aabb {
                half_width: body.half_width,
                height: body.height,
            },
            on_ground: false,
        },
    )
}

pub(crate) fn inherit(
    state: &TickState,
    first: EntityId,
    second: EntityId,
    type_id: u32,
) -> Option<TamingState> {
    let first = &state
        .entities
        .row(state.entities.slot_of(first)?)
        .entity_life
        .taming;
    let second = &state
        .entities
        .row(state.entities.slot_of(second)?)
        .entity_life
        .taming;
    let blueprint = state.registry.blueprint(type_id)?;
    if blueprint.capabilities.taming.collared() {
        return Some(TamingState {
            owner: first.owner,
            collar: first.collar,
            ..Default::default()
        });
    }
    if blueprint.name == "minecraft:fox" {
        let mut trusted: Vec<_> = [first.love_cause, second.love_cause]
            .into_iter()
            .flatten()
            .collect();
        trusted.dedup();
        return Some(TamingState {
            trusting: !trusted.is_empty(),
            trusted,
            ..Default::default()
        });
    }
    None
}
fn temper_image<'de, D: serde::Deserializer<'de>>(deserializer: D) -> Result<u8, D::Error> {
    let value = u8::deserialize(deserializer)?;
    if value > 100 {
        return Err(serde::de::Error::custom("invalid animal image: Temper"));
    }
    Ok(value)
}
fn collar_image<'de, D: serde::Deserializer<'de>>(deserializer: D) -> Result<u8, D::Error> {
    let value = u8::deserialize(deserializer)?;
    if value > 15 {
        return Err(serde::de::Error::custom(
            "invalid animal image: CollarColor",
        ));
    }
    Ok(value)
}
fn trusted_image<'de, D: serde::Deserializer<'de>>(deserializer: D) -> Result<Vec<Uuid>, D::Error> {
    let value = Vec::<Uuid>::deserialize(deserializer)?;
    if value.len() > 2 {
        return Err(serde::de::Error::custom("invalid animal image: Trusted"));
    }
    Ok(value)
}
pub(crate) fn suppress_ai(entities: &crate::entities::EntityStore, row: &ColdRow) -> bool {
    row.entity_life.sitting
        || crate::mounts::occupied(entities, &row.entity_life.mount)
        || row.entity_life.leash.is_some()
}
pub(crate) fn excluded_sweep(row: &ColdRow) -> bool {
    row.entity_life.tamed
}

#[cfg(test)]
#[path = "taming_tests.rs"]
mod tests;
