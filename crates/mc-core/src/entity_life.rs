//! Native ageable-animal lifecycle and merge-owned harvesting.
//!
//! Age is separate from an entity's lifetime/item despawn clock. The retained
//! image travels with the existing entity journal and checkpoint records.
use std::sync::Arc;

use mc_data::builtin_sounds_26_3::{
    BLOCK_SNIFFER_EGG_PLOP, ENTITY_ARMADILLO_EAT, ENTITY_BABY_CAT_EAT, ENTITY_BABY_NAUTILUS_EAT,
    ENTITY_BABY_PIG_EAT, ENTITY_CAMEL_EAT, ENTITY_CAMEL_HUSK_EAT, ENTITY_CAT_EAT, ENTITY_FOX_EAT,
    ENTITY_FROG_EAT, ENTITY_GOAT_EAT, ENTITY_GOAT_SCREAMING_EAT, ENTITY_NAUTILUS_EAT,
    ENTITY_PIG_EAT, ENTITY_SNIFFER_EAT, ENTITY_STRIDER_EAT, ENTITY_ZOMBIE_NAUTILUS_EAT,
};
use mc_data::{Identifier, ItemStack};
use serde::{Deserialize, Serialize};

use crate::entities::{ColdRow, EntityKind, EntitySlot};
use crate::intent::{Footprint, Intent, IntentKind, InvClaim};
use crate::tick::{TickState, spawn_item_entity};
use mc_domain::{EntityId, Hand};

#[path = "entity_life_breeding.rs"]
pub(crate) mod breeding;

#[path = "entity_life_drowning.rs"]
pub(crate) mod drowning;

#[cfg(test)]
#[path = "entity_life_conversion_regression.rs"]
mod conversion_regression;

pub const CHILD_TICKS: u32 = 24_000;
pub const LOVE_TICKS: u32 = 600;
pub const PARENT_COOLDOWN: u32 = 6_000;

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct EntityLifeState {
    pub child_ticks: u32,
    pub age_lock: crate::golden_dandelion::AgeLock,
    /// Zero seeds a timer without producing an item.
    pub harvest_ticks: u32,
    pub time_in_overworld: u32,
    pub immune_to_zombification: bool,
    pub tamed: bool,
    pub sitting: bool,
    pub taming: crate::taming::TamingState,
    pub mount: crate::mounts::MountState,
    pub leash: Option<crate::leash::Holder>,
    pub vehicle: Option<Box<crate::vehicles::VehicleState>>,
    pub brown_mooshroom: bool,
    pub charged_lightning: bool,
    pub stew_effects: Vec<mc_data::item_stack::StewEffect>,
    pub portal: crate::portals::PortalState,
    pub dolphin: Option<crate::dolphin::DolphinState>,
    pub armadillo: Option<crate::armadillo::ArmadilloState>,
    pub turtle: Option<crate::turtle::TurtleState>,
    pub(crate) sniffer: Option<Box<crate::sniffer::Sniffer>>,
    pub frog_pregnant: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) drowning: Option<Box<drowning::Drowning>>,
    #[serde(skip)]
    pub frog_spawn_target: Option<[i32; 3]>,
    #[serde(skip)]
    pub(crate) cat_relax: Option<crate::cat::Relax>,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Harvest {
    Milk,
    Stew,
    Flower(mc_data::item_stack::StewEffect),
    ShearWool,
    ShearMooshroom,
    ShearSnowGolem,
    Dye(u8),
}

/// The exact held stack is revalidated at merge, including tool damage and
/// components: two predictions cannot spend the same last durability point.
#[derive(Debug, Clone, PartialEq)]
pub struct HarvestPlan {
    pub target: EntityId,
    pub slot: usize,
    pub held: ItemStack,
    pub action: Harvest,
}

fn item(state: &TickState, name: &str) -> Option<u32> {
    state.registry.items.id_of(&Identifier::parse(name).ok()?)
}

/// Snow golem metadata defaults to a pumpkin when the accessor is absent.
pub(crate) const SNOW_GOLEM_PUMPKIN_INDEX: u8 = 16;
const SNOW_GOLEM_PUMPKIN_BIT: u8 = 0x10;

pub(crate) fn snow_golem_pumpkin_flags(appearance: &crate::boundary::EntityAppearance) -> u8 {
    appearance
        .extra
        .iter()
        .find_map(|(index, value)| match value {
            mc_data::entity_data_value::EntityDataValue::Byte(flags)
                if *index == SNOW_GOLEM_PUMPKIN_INDEX =>
            {
                Some(*flags as u8)
            }
            _ => None,
        })
        .unwrap_or(SNOW_GOLEM_PUMPKIN_BIT)
}

pub(crate) fn set_snow_golem_pumpkin(
    appearance: &mut crate::boundary::EntityAppearance,
    present: bool,
) {
    let flags = snow_golem_pumpkin_flags(appearance);
    let flags = if present {
        flags | SNOW_GOLEM_PUMPKIN_BIT
    } else {
        flags & !SNOW_GOLEM_PUMPKIN_BIT
    };
    let value = mc_data::entity_data_value::EntityDataValue::Byte(flags as i8);
    match appearance
        .extra
        .iter_mut()
        .find(|(index, _)| *index == SNOW_GOLEM_PUMPKIN_INDEX)
    {
        Some(entry) => entry.1 = value,
        None => appearance.extra.push((SNOW_GOLEM_PUMPKIN_INDEX, value)),
    }
}

pub fn adult(row: &ColdRow) -> bool {
    row.entity_life.child_ticks == 0 && !row.appearance.baby
}

pub fn can_feed(body: &crate::entities::Body, row: &ColdRow) -> bool {
    body.alive
        && (row.entity_life.child_ticks > 0
            || (adult(row)
                && row.love == 0
                && row.breed_cooldown == 0
                && !row
                    .entity_life
                    .turtle
                    .as_ref()
                    .is_some_and(|turtle| turtle.has_egg)
                && !row.entity_life.frog_pregnant))
}

pub fn breed_ready(body: &crate::entities::Body, row: &ColdRow) -> bool {
    body.alive
        && adult(row)
        && row.breed_cooldown == 0
        && !row
            .entity_life
            .turtle
            .as_ref()
            .is_some_and(|turtle| turtle.has_egg)
        && !row.entity_life.frog_pregnant
        && row.love > 0
        && row.love <= LOVE_TICKS - 60
}

/// Species prerequisites from OLD passive_mobs authority; no session state.
/// Pandas feed into love on this rule alone (Java `Panda.mobInteract` has
/// no bamboo check); bamboo gates the birth itself, for the breeding panda
/// only — see [`breeding::valid`].
pub fn can_breed(state: &TickState, body: &crate::entities::Body, row: &ColdRow) -> bool {
    can_breed_in(&state.registry, &state.entities, body, row)
}

/// Java PandaBreedGoal searches the square shells of radius 0..=7
/// from the initiating panda's block upwards; the first bamboo suffices.
fn panda_bamboo_nearby(state: &TickState, pos: [f64; 3]) -> bool {
    let cx = pos[0].floor() as i32;
    let cy = pos[1].floor() as i32;
    let cz = pos[2].floor() as i32;
    for dx in -7..=7 {
        for dy in 0..=2 {
            for dz in -7..=7 {
                let Some(current) = state.world.block_at(cx + dx, cy + dy, cz + dz) else {
                    continue;
                };
                let Some(block) = state.registry.blocks.by_id(mc_world::BlockStateId(current))
                else {
                    continue;
                };
                if block.block.id.path() == "bamboo" {
                    return true;
                }
            }
        }
    }
    false
}

/// [`can_breed`] over immutable registry/entity reads for workers without a `TickState`.
pub(crate) fn can_breed_in(
    registry: &crate::registry::CoreRegistry,
    entities: &crate::entities::EntityStore,
    body: &crate::entities::Body,
    row: &ColdRow,
) -> bool {
    let EntityKind::Mob { type_id } = body.kind else {
        return false;
    };
    let Some(blueprint) = registry.blueprint(type_id) else {
        return false;
    };
    match blueprint.capabilities.breeding {
        mc_blueprint::BreedingRule::TamedStanding => {
            row.entity_life.tamed && !row.entity_life.sitting
        }
        mc_blueprint::BreedingRule::TamedOneStanding => {
            // Vanilla feeds a sitting cat into love; only a both-sitting
            // pair refuses the birth (checked in `breeding::valid`).
            row.entity_life.tamed
        }
        mc_blueprint::BreedingRule::TamedHealthyUnmounted => {
            row.entity_life.tamed
                && !crate::mounts::occupied(entities, &row.entity_life.mount)
                && row.health
                    >= crate::entity_loot::effective_attribute(
                        &registry.item_rules(),
                        row,
                        "max_health",
                        f64::from(blueprint.params.max_health),
                    ) as f32
        }
        mc_blueprint::BreedingRule::Sterile => false,
        mc_blueprint::BreedingRule::Unrestricted => true,
    }
}

/// [`can_breed_in`] for a row with no retained tamed state (the derived-column
/// path): every `Tamed*` rule needs `tamed` (and `TamedHealthyUnmounted` also
/// reads health and seat occupancy), so only `Unrestricted` can breed there.
/// `HotRow::needs_cold` routes every tamed row to the cold path, and
/// `read_row`'s row-equivalence checks assert the two agree.
pub(crate) fn can_breed_untamed(
    registry: &crate::registry::CoreRegistry,
    body: &crate::entities::Body,
) -> bool {
    let EntityKind::Mob { type_id } = body.kind else {
        return false;
    };
    let Some(blueprint) = registry.blueprint(type_id) else {
        return false;
    };
    matches!(
        blueprint.capabilities.breeding,
        mc_blueprint::BreedingRule::Unrestricted
    )
}

/// Species sounds for vanilla `Animal.playEatingSound` overrides and direct
/// feed cues. Species without an override stay silent.
fn eating_sound(species: &str, baby: bool, screaming_goat: bool) -> Option<(&'static str, f32)> {
    match species.strip_prefix("minecraft:").unwrap_or(species) {
        "pig" => Some((
            if baby {
                ENTITY_BABY_PIG_EAT
            } else {
                ENTITY_PIG_EAT
            },
            1.0,
        )),
        "cat" => Some((
            if baby {
                ENTITY_BABY_CAT_EAT
            } else {
                ENTITY_CAT_EAT
            },
            1.0,
        )),
        "fox" => Some((ENTITY_FOX_EAT, 1.0)),
        "frog" => Some((ENTITY_FROG_EAT, 2.0)),
        "goat" => Some((
            if screaming_goat {
                ENTITY_GOAT_SCREAMING_EAT
            } else {
                ENTITY_GOAT_EAT
            },
            1.0,
        )),
        "armadillo" => Some((ENTITY_ARMADILLO_EAT, 1.0)),
        "sniffer" => Some((ENTITY_SNIFFER_EAT, 1.0)),
        "nautilus" => Some((
            if baby {
                ENTITY_BABY_NAUTILUS_EAT
            } else {
                ENTITY_NAUTILUS_EAT
            },
            1.0,
        )),
        "zombie_nautilus" => Some((ENTITY_ZOMBIE_NAUTILUS_EAT, 1.0)),
        "camel" => Some((ENTITY_CAMEL_EAT, 1.0)),
        "camel_husk" => Some((ENTITY_CAMEL_HUSK_EAT, 1.0)),
        "strider" => Some((ENTITY_STRIDER_EAT, 1.0)),
        _ => None,
    }
}

pub fn feed(state: &mut TickState, target: EntityId) {
    let Some(slot) = state.entities.slot_of(target) else {
        return;
    };
    let row = state.entities.row(slot);
    if row.entity_life.age_lock.locked {
        return;
    }
    let child = row.entity_life.child_ticks > 0;
    let baby = row.appearance.baby;
    let screaming_goat = matches!(
        row.special_mob.as_deref(),
        Some(crate::special_mobs::Retained::Goat(goat)) if goat.screaming
    );
    let species = crate::mounts::name(state, slot);
    if child {
        let row = state.entities.row_mut(slot);
        let growth = (row.entity_life.child_ticks / 20 / 10) * 20;
        row.entity_life.child_ticks = row.entity_life.child_ticks.saturating_sub(growth);
    } else {
        state.entities.row_mut(slot).love = LOVE_TICKS;
        crate::special_mobs::event(state, target, 18);
    }
    if let Some((sound, volume)) = eating_sound(species, baby, screaming_goat) {
        crate::tick::queue_entity_sound(state, slot, sound, volume, 1.0);
    }
}

/// Apply one age boundary. A hoglin's baby box cannot be doubled to grow
/// back into the adult. Other bodies keep their live size modifiers.
pub(crate) fn resize_for_age(state: &mut TickState, slot: EntitySlot, baby: bool) {
    let body = state.entities.body(slot);
    let (half_width, height) = match body.kind {
        EntityKind::Mob { type_id } if crate::piglin::is_hoglin_type(type_id) => {
            let blueprint = state.registry.blueprint(type_id).expect("hoglin blueprint");
            mc_blueprint::blueprint_dimensions(blueprint, baby, false)
        }
        _ => {
            let scale = if baby { 0.5 } else { 2.0 };
            (body.half_width * scale, body.height * scale)
        }
    };
    state.entities.set_half_width(slot, half_width);
    state.entities.body_mut(slot).height = height;
}

pub fn make_child(state: &mut TickState, id: EntityId) {
    let Some(slot) = state.entities.slot_of(id) else {
        return;
    };
    let row = state.entities.row_mut(slot);
    row.entity_life.child_ticks = CHILD_TICKS;
    row.breed_cooldown = 0;
    row.love = 0;
    if !row.appearance.baby {
        Arc::make_mut(&mut row.appearance).baby = true;
        resize_for_age(state, slot, true);
    }
    state.appearance_changed.push(id);
}

/// Rebuild retained species appearance when a checkpoint/replay row is restored.
pub fn restore_appearance(body: &crate::entities::Body, row: &mut ColdRow) {
    let EntityKind::Mob { type_id } = body.kind else {
        return;
    };
    let Some(contract) = mc_data::entity_types::entity_type_contract_26_1_2_by_protocol_id(
        mc_blueprint::wire_type_id(type_id),
    ) else {
        return;
    };
    if row.entity_life.drowning.is_some() {
        drowning::sync_appearance(row);
    }
    if mc_blueprint::ageable(contract.name) || contract.name == "minecraft:tadpole" {
        crate::golden_dandelion::sync(row);
    }
    // Custom tame-health attributes were captured natively; presentation alone
    // must never grant a wolf's gameplay health to a custom blueprint.
    crate::taming::restore(
        row,
        contract.name,
        type_id & mc_blueprint::CUSTOM_TYPE_FLAG == 0 && contract.name == "minecraft:wolf",
    );
    if contract.name == "minecraft:frog" {
        let appearance = Arc::make_mut(&mut row.appearance);
        if appearance.pose == 9 {
            appearance.pose = 0;
        }
        appearance.extra.retain(|(index, _)| *index != 19);
    }
    if contract.name == "minecraft:cat" {
        let appearance = Arc::make_mut(&mut row.appearance);
        appearance
            .extra
            .retain(|(index, _)| *index != 21 && *index != 22);
    }
    if contract.name == "minecraft:sniffer" {
        crate::sniffer::restore_appearance(row);
    }
    if contract.name == "minecraft:camel" {
        let appearance = Arc::make_mut(&mut row.appearance);
        appearance.extra.retain(|(index, _)| *index != 19);
    }
    if contract.behavior.metadata_schema.as_str() == "MushroomCow" {
        let appearance = Arc::make_mut(&mut row.appearance);
        appearance.extra.retain(|(index, _)| *index != 18);
        appearance.extra.push((
            18,
            mc_data::entity_data_value::EntityDataValue::VarInt(i32::from(
                row.entity_life.brown_mooshroom,
            )),
        ));
    }
    if contract.name == "minecraft:creeper" {
        let appearance = Arc::make_mut(&mut row.appearance);
        appearance.extra.retain(|(index, _)| *index != 17);
        appearance.extra.push((
            17,
            mc_data::entity_data_value::EntityDataValue::Boolean(row.entity_life.charged_lightning),
        ));
    }
}

/// The variant a calf of `type_id` inherits from `actor` or `partner`, if the
/// parent the coin picks has one; a parent on the species default passes none.
fn inherited_variant(
    state: &TickState,
    actor: EntityId,
    partner: EntityId,
    type_id: u32,
) -> Option<(u8, mc_data::entity_data_value::EntityDataValue)> {
    let name = &state.registry.blueprint(type_id)?.name;
    let (index, _) = mc_blueprint::variant_data(name, 0)?;
    let (low, high) = if actor < partner {
        (actor, partner)
    } else {
        (partner, actor)
    };
    let seed = (low.0 as i64 as u64).wrapping_mul(0x9E37_79B9_7F4A_7C15)
        ^ (high.0 as i64 as u64).wrapping_mul(0xC2B2_AE3D_27D4_EB4F)
        ^ state.tick.wrapping_mul(0x1656_67B1_9E37_79F9);
    let from = if seed.rotate_left(41) & 1 == 0 {
        low
    } else {
        high
    };
    let slot = state.entities.slot_of(from)?;
    state
        .entities
        .row(slot)
        .appearance
        .extra
        .iter()
        .find(|(at, _)| *at == index)
        .cloned()
}

pub fn breed(
    state: &mut TickState,
    actor: EntityId,
    partner: EntityId,
    pos: [f64; 3],
    type_id: u32,
) {
    // Vanilla credits the first parent's online love cause, falling back to
    // the partner's. Unattributed births do not invent a nearby beneficiary.
    let breeder = [actor, partner].into_iter().find_map(|id| {
        let parent = state.entities.row(state.entities.slot_of(id)?);
        let uuid = parent.entity_life.taming.love_cause?;
        let slot = state.entities.slot_of_uuid(uuid)?;
        let id = state.entities.body(slot).id;
        state.players.contains_key(&id).then_some(id)
    });
    let wool = state
        .registry
        .blueprint(type_id)
        .filter(|blueprint| blueprint.wool)
        .and_then(|_| {
            let first = state.entities.row(state.entities.slot_of(actor)?);
            let second = state.entities.row(state.entities.slot_of(partner)?);
            let a = crate::tick::wool_of(&first.appearance) & 15;
            let b = crate::tick::wool_of(&second.appearance) & 15;
            let pair = (a.min(b), a.max(b));
            Some(match pair {
                (4, 14) => 1,
                (6, 10) => 2,
                (0, 11) => 3,
                (0, 13) => 5,
                (0, 14) => 6,
                (0, 15) => 7,
                (0, 7) => 8,
                (11, 13) => 9,
                (11, 14) => 10,
                _ => {
                    let (low, high) = if actor < partner {
                        (actor, partner)
                    } else {
                        (partner, actor)
                    };
                    let seed = (low.0 as i64 as u64).wrapping_mul(0x9E37_79B9_7F4A_7C15)
                        ^ (high.0 as i64 as u64).wrapping_mul(0xC2B2_AE3D_27D4_EB4F)
                        ^ state.tick.wrapping_mul(0x1656_67B1_9E37_79F9);
                    if (seed.rotate_left(23) & 1 == 0) == (actor < partner) {
                        a
                    } else {
                        b
                    }
                }
            })
        });
    // Vanilla getBreedOffspring: the calf takes this parent's or the partner's
    // variant, chosen by a fair coin (cow, pig and chicken alike).
    let variant = inherited_variant(state, actor, partner, type_id);
    // Only a retained love cause credits the player; the breeding actors are mobs.
    let advancement_breeding = breeder.map(|player| {
        (
            player,
            serde_json::json!({
                "parent": crate::advancements::entity_snapshot(state, actor),
                "partner": crate::advancements::entity_snapshot(state, partner),
            }),
        )
    });
    for id in [actor, partner] {
        if let Some(slot) = state.entities.slot_of(id) {
            let row = state.entities.row_mut(slot);
            row.love = 0;
            row.breed_cooldown = PARENT_COOLDOWN;
        }
    }
    // Egg-laying species never spawn a live child.
    let (Some(a), Some(b)) = (
        state.entities.slot_of(actor),
        state.entities.slot_of(partner),
    ) else {
        return;
    };
    let (EntityKind::Mob { type_id: first }, EntityKind::Mob { type_id: second }) =
        (state.entities.body(a).kind, state.entities.body(b).kind)
    else {
        return;
    };
    crate::special_mobs::event(state, actor, 18);
    if let Some(player) = breeder.and_then(|id| state.players.get_mut(&id)) {
        player
            .statistics
            .increment_custom(mc_data::statistics::CustomStat::AnimalsBred, 1);
    }
    if crate::command_rules::boolean(state, crate::command_rules::BoolRule::MOB_DROPS) {
        state.merge_breed_xp.push(state.entities.pos(a));
    }
    if let Some(birth) = breeding::egg_birth(&state.registry, first, second) {
        stage_egg_birth(state, actor, pos, birth);
        // Vanilla finalizes breeding now, with no child in the criterion.
        // Laying and hatching only consume egg custody; neither is a new mating.
        if let Some((player, evidence)) = advancement_breeding {
            crate::advancements::trigger(state, player, "minecraft:bred_animals", evidence);
        }
        return;
    }
    let taming = crate::taming::inherit(state, actor, partner, type_id);
    // Birth sets current health once. Loading a damaged pet must not heal it.
    let health = state.registry.blueprint(type_id).map_or(10.0, |blueprint| {
        if type_id & mc_blueprint::CUSTOM_TYPE_FLAG == 0
            && blueprint.name == "minecraft:wolf"
            && taming.as_ref().is_some_and(|t| t.owner.is_some())
        {
            crate::taming::TAMED_WOLF_MAX_HEALTH
        } else {
            blueprint.params.max_health
        }
    });
    state.merge_spawns.push(crate::tick::MergeSpawn {
        pos,
        type_id,
        health,
        taming,
        wool,
        variant,
        advancement_breeding,
    });
}

/// Stage an egg-laying birth at merge. Parents already paid love/cooldown.
fn stage_egg_birth(
    state: &mut TickState,
    actor: EntityId,
    pos: [f64; 3],
    birth: breeding::EggBirth,
) {
    match birth {
        breeding::EggBirth::SnifferEgg => {
            if let Some(slot) = state.entities.slot_of(actor) {
                crate::tick::queue_entity_sound(state, slot, BLOCK_SNIFFER_EGG_PLOP, 1.0, 0.5);
            }
            if let Some(id) = item(state, "minecraft:sniffer_egg") {
                state.merge_life_drops.push((pos, ItemStack::new(id, 1)));
            }
        }
        breeding::EggBirth::TurtleEgg => {
            crate::turtle::set_egg(state, actor);
        }
        breeding::EggBirth::Frogspawn => {
            if let Some(slot) = state.entities.slot_of(actor) {
                state.entities.row_mut(slot).entity_life.frog_pregnant = true;
            }
        }
    }
}

fn flower_effect(name: &str) -> Option<mc_data::item_stack::StewEffect> {
    let (effect, duration) = match name.strip_prefix("minecraft:")? {
        "allium" => ("fire_resistance", 60),
        "azure_bluet" | "open_eyeblossom" => ("blindness", 220),
        "blue_orchid" | "dandelion" | "golden_dandelion" => ("saturation", 7),
        "closed_eyeblossom" => ("nausea", 140),
        "cornflower" => ("jump_boost", 100),
        "lily_of_the_valley" => ("poison", 220),
        "oxeye_daisy" => ("regeneration", 140),
        "poppy" | "torchflower" => ("night_vision", 100),
        "red_tulip" | "orange_tulip" | "white_tulip" | "pink_tulip" => ("weakness", 140),
        "wither_rose" => ("wither", 140),
        _ => return None,
    };
    Some(mc_data::item_stack::StewEffect {
        id: Identifier::parse(format!("minecraft:{effect}")).ok()?,
        duration,
    })
}

fn harvest(
    state: &TickState,
    body: &crate::entities::Body,
    row: &ColdRow,
    held: &ItemStack,
) -> Option<Harvest> {
    if !body.alive || held.is_empty() {
        return None;
    }
    let EntityKind::Mob { type_id } = body.kind else {
        return None;
    };
    let blueprint = state.registry.blueprint(type_id)?;
    let name = state.registry.items.name_of(held.item_id)?.as_str();
    if name == "minecraft:bucket"
        && adult(row)
        && blueprint.capabilities.milkable
        && item(state, "minecraft:milk_bucket").is_some()
    {
        return Some(Harvest::Milk);
    }
    if blueprint.name == "minecraft:mooshroom" {
        if name == "minecraft:bowl" && adult(row) {
            let soup = if row.entity_life.stew_effects.is_empty() {
                "minecraft:mushroom_stew"
            } else {
                "minecraft:suspicious_stew"
            };
            return item(state, soup).map(|_| Harvest::Stew);
        }
        if row.entity_life.brown_mooshroom
            && row.entity_life.stew_effects.is_empty()
            && let Some(effect) = flower_effect(name)
        {
            return Some(Harvest::Flower(effect));
        }
        if name == "minecraft:shears" && adult(row) {
            let mushroom = if row.entity_life.brown_mooshroom {
                "minecraft:brown_mushroom"
            } else {
                "minecraft:red_mushroom"
            };
            if item(state, mushroom).is_some()
                && state
                    .registry
                    .entity_types
                    .id_of(&Identifier::parse("minecraft:cow").ok()?)
                    .is_some()
            {
                return Some(Harvest::ShearMooshroom);
            }
        }
    }
    if blueprint.name == "minecraft:snow_golem"
        && name == "minecraft:shears"
        && snow_golem_pumpkin_flags(&row.appearance) & SNOW_GOLEM_PUMPKIN_BIT != 0
        && item(state, "minecraft:carved_pumpkin").is_some()
    {
        return Some(Harvest::ShearSnowGolem);
    }
    if blueprint.wool {
        let wool = crate::tick::wool_of(&row.appearance);
        if name == "minecraft:shears" && adult(row) && wool & 0x10 == 0 {
            return Some(Harvest::ShearWool);
        }
        if wool & 0x10 == 0 {
            for (color, dye) in mc_blueprint::DYE_COLORS.iter().enumerate() {
                if name
                    .strip_prefix("minecraft:")
                    .and_then(|name| name.strip_suffix("_dye"))
                    == Some(*dye)
                    && wool & 15 != color as u8
                {
                    return Some(Harvest::Dye(color as u8));
                }
            }
        }
    }
    None
}

pub fn valid(state: &TickState, actor: EntityId, plan: &HarvestPlan) -> bool {
    let Some(player) = state.players.get(&actor) else {
        return false;
    };
    let Some(slot) = state.entities.slot_of(plan.target) else {
        return false;
    };
    !player.spectator()
        && !player.vitals.is_dead()
        && player.inventory.slots.get(plan.slot) == Some(&plan.held)
        && harvest(
            state,
            state.entities.body(slot),
            state.entities.row(slot),
            &plan.held,
        )
        .as_ref()
            == Some(&plan.action)
        && !below_harvest_cost_floors(state, actor, plan)
}

fn below_harvest_cost_floors(state: &TickState, actor: EntityId, plan: &HarvestPlan) -> bool {
    let Some(player) = state.players.get(&actor) else {
        return false;
    };
    if player.creative() {
        return false;
    }
    let wear = matches!(
        plan.action,
        Harvest::ShearWool | Harvest::ShearMooshroom | Harvest::ShearSnowGolem
    );
    let rules = state.registry.item_rules();
    let breaks = wear
        && rules
            .facts
            .facts_for_stack(&plan.held, rules.items)
            .and_then(|facts| facts.max_damage)
            .is_some_and(|max| {
                u32::try_from(plan.held.damage.unwrap_or(0).saturating_add(1))
                    .is_ok_and(|damage| damage >= max)
            });
    let debit = [(plan.slot, 1)];
    crate::plugin_inventories::below_player_debit_floors(
        state,
        actor,
        if wear { &[] } else { &debit },
        breaks.then_some(plan.slot),
    )
}

/// Called from the existing InteractEntity path, after its geometry check.
pub fn interact(
    state: &mut TickState,
    actor: EntityId,
    target: EntityId,
    hand: Hand,
    intents: &mut Vec<Intent>,
) {
    let Some(slot) = state.entities.slot_of(target) else {
        return;
    };
    let body = state.entities.body(slot);
    let row = state.entities.row(slot);
    let EntityKind::Mob { type_id } = body.kind else {
        return;
    };
    let Some(blueprint) = state.registry.blueprint(type_id) else {
        return;
    };
    let Some(player) = state.players.get(&actor) else {
        return;
    };
    if player.spectator() || player.vitals.is_dead() {
        return;
    }
    let held_slot = match hand {
        Hand::Main => usize::from(player.inventory.selected.min(8)),
        Hand::Off => mc_inventory::OFF_HAND,
    };
    let held = player.inventory.slots[held_slot].clone();
    let creative = player.creative();
    let kind = if let Some(action) = harvest(state, body, row, &held) {
        IntentKind::HarvestAnimal {
            plan: HarvestPlan {
                target,
                slot: held_slot,
                held: held.clone(),
                action,
            },
        }
    } else if can_feed(body, row)
        && can_breed(state, body, row)
        && blueprint.has_goal(mc_blueprint::GoalKind::Breed)
        && !held.is_empty()
        && blueprint.breed_food.contains(&held.item_id)
    {
        IntentKind::FeedAnimal { target }
    } else {
        return;
    };
    // Vanilla returns a water bucket after an axolotl eats a tropical fish
    // bucket: the food is consumed but its bucket is not destroyed. A single
    // bucket is swapped in hand; a stacked remainder rides merge_gives at
    // merge (see the FeedAnimal arm) so it never overwrites the survivors.
    let remainder =
        axolotl_bucket_remainder(state, body, row, &held).filter(|_| !creative && held.count == 1);
    let take = if matches!(kind, IntentKind::FeedAnimal { .. }) {
        i32::from(!creative)
    } else {
        0
    };
    let seq = state.next_seq(actor);
    intents.push(Intent {
        actor,
        seq,
        kind,
        footprint: Footprint {
            entity_reads: vec![actor],
            entity_writes: vec![target],
            inv: vec![InvClaim {
                owner: actor,
                slot: held_slot as u16,
                expect_item: held.item_id,
                expect_count: held.count,
                take,
                put_item: remainder,
                put_count: i32::from(remainder.is_some()),
            }],
            ..Default::default()
        },
    });
}

/// Water bucket remainder when an adult axolotl eats a tropical fish bucket.
fn axolotl_bucket_remainder(
    state: &TickState,
    body: &crate::entities::Body,
    row: &ColdRow,
    held: &ItemStack,
) -> Option<u32> {
    let EntityKind::Mob { type_id } = body.kind else {
        return None;
    };
    let blueprint = state.registry.blueprint(type_id)?;
    if blueprint.name != "minecraft:axolotl" || !adult(row) {
        return None;
    }
    let fish = state
        .registry
        .items
        .id_of(&Identifier::parse("minecraft:tropical_fish_bucket").ok()?)?;
    if held.item_id != fish {
        return None;
    }
    state
        .registry
        .items
        .id_of(&Identifier::parse("minecraft:water_bucket").ok()?)
}

pub fn apply(state: &mut TickState, actor: EntityId, plan: &HarvestPlan) {
    let Some(slot) = state.entities.slot_of(plan.target) else {
        return;
    };
    let pos = state.entities.pos(slot);
    let mut output = None;
    let mut wear = false;
    let mut consume = true;
    match &plan.action {
        Harvest::Milk => {
            output = item(state, "minecraft:milk_bucket").map(|id| ItemStack::new(id, 1))
        }
        Harvest::Stew => {
            let life = &state.entities.row(slot).entity_life;
            let name = if life.stew_effects.is_empty() {
                "minecraft:mushroom_stew"
            } else {
                "minecraft:suspicious_stew"
            };
            output = item(state, name).map(|id| ItemStack::new(id, 1));
            if let Some(soup) = &mut output {
                soup.stew_effects =
                    std::mem::take(&mut state.entities.row_mut(slot).entity_life.stew_effects);
            }
        }
        Harvest::Flower(effect) => state
            .entities
            .row_mut(slot)
            .entity_life
            .stew_effects
            .push(effect.clone()),
        Harvest::ShearWool => {
            let wool = crate::tick::wool_of(&state.entities.row(slot).appearance);
            let name = format!(
                "minecraft:{}_wool",
                mc_blueprint::DYE_COLORS[usize::from(wool & 15)]
            );
            if let Some(id) = item(state, &name) {
                let count =
                    1 + ((actor.0 as u64) ^ state.tick).wrapping_mul(0x9E37_79B9_7F4A_7C15) % 3;
                state.merge_life_drops.push((
                    [pos[0], pos[1] + 1.0, pos[2]],
                    ItemStack::new(id, count as i32),
                ));
            }
            crate::tick::set_wool(
                Arc::make_mut(&mut state.entities.row_mut(slot).appearance),
                wool | 0x10,
            );
            state.appearance_changed.push(plan.target);
            wear = true;
            consume = false;
        }
        Harvest::ShearSnowGolem => {
            let id = item(state, "minecraft:carved_pumpkin").expect("validated pumpkin");
            let height = state.entities.body(slot).height;
            state.merge_life_drops.push((
                [pos[0], pos[1] + height * 0.85, pos[2]],
                ItemStack::new(id, 1),
            ));
            set_snow_golem_pumpkin(
                Arc::make_mut(&mut state.entities.row_mut(slot).appearance),
                false,
            );
            state.appearance_changed.push(plan.target);
            wear = true;
            consume = false;
        }
        Harvest::ShearMooshroom => {
            let brown = state.entities.row(slot).entity_life.brown_mooshroom;
            if let Some(id) = item(
                state,
                if brown {
                    "minecraft:brown_mushroom"
                } else {
                    "minecraft:red_mushroom"
                },
            ) {
                state.merge_life_drops.push((pos, ItemStack::new(id, 5)));
            }
            let cow = state
                .registry
                .entity_types
                .id_of(&Identifier::parse("minecraft:cow").expect("static identifier"))
                .expect("validated cow");
            let blueprint = state.registry.blueprint(cow).expect("cow blueprint");
            state.entities.set_half_width(slot, blueprint.half_width);
            state
                .entities
                .set_kind(slot, EntityKind::Mob { type_id: cow });
            let (body, row) = state.entities.parts_mut(slot);
            row.entity_life.brown_mooshroom = false;
            row.entity_life.stew_effects.clear();
            let appearance = Arc::make_mut(&mut row.appearance);
            appearance.extra.retain(|(index, _)| *index != 18);
            body.height = blueprint.height;
            row.speed = blueprint.params.speed;
            state.appearance_changed.push(plan.target);
            wear = true;
            consume = false;
        }
        Harvest::Dye(color) => {
            crate::tick::set_wool(
                Arc::make_mut(&mut state.entities.row_mut(slot).appearance),
                *color,
            );
            state.appearance_changed.push(plan.target);
        }
    }
    let rules = state.registry.item_rules();
    let player = state.players.get_mut(&actor).expect("validated actor");
    let creative = player.creative();
    if wear && !creative {
        let held = &mut player.inventory.slots[plan.slot];
        if let Some(max) = rules
            .facts
            .facts_for_stack(held, rules.items)
            .and_then(|facts| facts.max_damage)
        {
            let damage = held.damage.unwrap_or(0).saturating_add(1);
            if u32::try_from(damage).is_ok_and(|damage| damage >= max) {
                *held = ItemStack::EMPTY;
            } else {
                held.damage = Some(damage);
            }
        }
    }
    if consume && !creative {
        let held = &mut player.inventory.slots[plan.slot];
        held.count -= 1;
        if held.count <= 0 {
            *held = output.take().unwrap_or(ItemStack::EMPTY);
        }
    }
    if let Some(mut stack) = output {
        // Creative retains the input and only adds a missing result.
        if !creative
            || !player.inventory.slots.iter().any(|held| {
                !held.is_empty()
                    && held.item_id == stack.item_id
                    && held.stew_effects == stack.stew_effects
            })
        {
            player.inventory.add(&rules, &mut stack);
            if !stack.is_empty() {
                state.merge_life_drops.push((pos, stack));
            }
        }
    }
    let contents = player.inventory_contents();
    if let Some(connection) = state.connections.entity_connection(actor) {
        state.push_player(connection, contents);
    }
}

/// Vanilla `Chicken.eggTime = random.nextInt(6000) + 6000`. The roll is mixed
/// through SplitMix: a bare multiplicative hash of sequential ids is an
/// arithmetic progression mod 6001 that clusters the first layings early.
fn egg_interval(id: EntityId, tick: u64) -> u32 {
    6000 + (mc_plants::roll::hash(&[id.0 as i64 as u64, tick, 0xE66_1A71]) % 6000) as u32
}

/// Every living animal advances even when its AI decision cadence is thinned.
pub fn advance(state: &mut TickState) {
    static IDS: std::sync::LazyLock<(Identifier, Identifier)> = std::sync::LazyLock::new(|| {
        (
            Identifier::parse("minecraft:chicken").expect("static identifier"),
            Identifier::parse("minecraft:egg").expect("static identifier"),
        )
    });
    let chicken = state.registry.entity_types.id_of(&IDS.0);
    let egg = state.registry.items.id_of(&IDS.1);
    static TADPOLE: std::sync::LazyLock<Identifier> = std::sync::LazyLock::new(|| {
        Identifier::parse("minecraft:tadpole").expect("static identifier")
    });
    let tadpole = state.registry.entity_types.id_of(&TADPOLE);
    state.entities.prepare_motion_hints(&state.registry);
    let mut slots = std::mem::take(&mut state.serial_entity_slots);
    slots.clear();
    slots.extend(state.entities.motion_slots(crate::entities::MOTION_LIFE));
    let mut active_column = None;
    for &slot in &slots {
        let pos = state.entities.pos(slot);
        let column = (
            mc_physics::mth::floor_i32(pos[0]).div_euclid(16),
            mc_physics::mth::floor_i32(pos[2]).div_euclid(16),
        );
        let active = match active_column {
            Some((previous, active)) if previous == column => active,
            _ => {
                let active = state.world.is_active(column.0, column.1);
                active_column = Some((column, active));
                active
            }
        };
        if !active {
            continue;
        }
        let body = state.entities.body(slot);
        let row = state.entities.row(slot);
        let living_mob = body.alive && matches!(body.kind, EntityKind::Mob { .. });
        let life_clock = living_mob
            && (row.breed_cooldown > 0
                || row.love > 0
                || (!row.entity_life.age_lock.locked
                    && (row.entity_life.child_ticks > 0
                        || matches!(body.kind, EntityKind::Mob { type_id }
                            if Some(type_id) == tadpole))));
        if !life_clock && row.appearance.arrow_count <= 0 && row.appearance.stinger_count <= 0 {
            continue;
        }
        // Deterministic lifecycle clocks are replay projections, not dirty
        // state. Only events that differ from that projection need custody.
        if row.appearance.arrow_count > 0 || row.appearance.stinger_count > 0 {
            let id = state.entities.body(slot).id;
            let row = state.entities.row_mut_projected(slot);
            if crate::projectiles::embedded_projectiles::advance(row) {
                state.appearance_changed.push(id);
                let _ = state.entities.row_mut(slot);
            }
        }
        let body = state.entities.body(slot);
        let row = state.entities.row(slot);
        if !body.alive || !matches!(body.kind, EntityKind::Mob { .. }) {
            continue;
        }
        let tadpole_clock = matches!(body.kind, EntityKind::Mob { type_id }
            if Some(type_id) == tadpole)
            && !row.entity_life.age_lock.locked;
        if row.breed_cooldown > 0
            || row.love > 0
            || (row.entity_life.child_ticks > 0 && !row.entity_life.age_lock.locked)
            || tadpole_clock
        {
            let row = state.entities.row_mut_projected(slot);
            if tadpole_clock {
                row.entity_life.age_lock.tadpole_age =
                    row.entity_life.age_lock.tadpole_age.saturating_add(1);
            }
            row.breed_cooldown = row.breed_cooldown.saturating_sub(1);
            row.love = row.love.saturating_sub(1);
            if row.entity_life.child_ticks > 0 && !row.entity_life.age_lock.locked {
                row.entity_life.child_ticks -= 1;
                row.love = 0;
                if row.entity_life.child_ticks == 0 && row.appearance.baby {
                    Arc::make_mut(&mut row.appearance).baby = false;
                    resize_for_age(state, slot, false);
                    state.appearance_changed.push(state.entities.body(slot).id);
                }
            }
        }
    }
    slots.clear();
    state.serial_entity_slots = slots;
    // Egg clocks (PerfEntity2). Bottleneck: 13,000 adult chickens at native-100
    // each cost a serial body, cold-row and appearance read per tick (0.67 ms).
    // Boundary: only the egg countdown, laying and reset. Fence: rows are
    // independent, the pass runs after the loop over the same flag snapshot and
    // applies the same tests (alive adult chicken in an active column, a baby
    // that grew up in the loop counts), the cold row is written exactly as
    // `set_harvest_ticks` did, and laid eggs are queued in slot order. Removal
    // path: restore the chicken term of `life_clock` and the egg block here.
    if let (Some(chicken), Some(egg)) = (chicken, egg)
        && state.entities.mob_slots(chicken).next().is_some()
    {
        let tick = state.tick;
        let world = &state.world;
        let laid = state.entities.advance_egg_clocks(
            chicken,
            crate::contact_hazards::MIN_PARALLEL_ROWS,
            |x, z| world.is_active(x, z),
            |id| egg_interval(id, tick),
        );
        for (slot, lays) in laid {
            if lays {
                let pos = state.entities.pos(slot);
                state.merge_life_drops.push((pos, ItemStack::new(egg, 1)));
            }
            let _ = state.entities.row_mut(slot);
        }
    }
}

pub fn commit_drops(state: &mut TickState, spawned: &mut Vec<EntityId>) {
    for (pos, stack) in std::mem::take(&mut state.merge_life_drops) {
        spawned.push(spawn_item_entity(state, pos, stack));
    }
}

/// Vanilla retained keys established by the old animal state and item codec.
pub fn to_fields(life: &EntityLifeState, love: u32) -> Vec<(String, mc_nbt::Tag)> {
    use mc_nbt::Tag;
    let mut fields = vec![
        ("InLove".into(), Tag::Int(love as i32)),
        ("EggLayTime".into(), Tag::Int(life.harvest_ticks as i32)),
        ("Tame".into(), Tag::Byte(i8::from(life.tamed))),
        ("Sitting".into(), Tag::Byte(i8::from(life.sitting))),
        (
            "AgeLocked".into(),
            Tag::Byte(i8::from(life.age_lock.locked)),
        ),
        (
            "krasnokamen:AgeLockCooldownUntil".into(),
            Tag::Long(life.age_lock.cooldown_until.min(i64::MAX as u64) as i64),
        ),
    ];
    if let Some(value) = &life.drowning {
        fields.extend(drowning::fields(value));
    }
    if let Some(turtle) = &life.turtle {
        fields.push(("home_pos".into(), Tag::IntArray(turtle.home.to_vec())));
        fields.push(("has_egg".into(), Tag::Byte(i8::from(turtle.has_egg))));
    }
    if life.frog_pregnant {
        fields.push(("krasnokamen:FrogPregnant".into(), Tag::Byte(1)));
    }
    if life.time_in_overworld != 0 || life.immune_to_zombification {
        fields.push((
            "TimeInOverworld".into(),
            Tag::Int(life.time_in_overworld.min(i32::MAX as u32) as i32),
        ));
        fields.push((
            "IsImmuneToZombification".into(),
            Tag::Byte(i8::from(life.immune_to_zombification)),
        ));
    }
    if life.charged_lightning {
        fields.push(("powered".into(), Tag::Byte(1)));
    }
    if life.brown_mooshroom {
        fields.push(("Type".into(), Tag::String("brown".into())));
    }
    if !life.stew_effects.is_empty() {
        fields.push((
            "stew_effects".into(),
            mc_data::item_stack::encode_stew_effects(&life.stew_effects),
        ));
    }
    if let Some(sniffer) = &life.sniffer {
        fields.extend(crate::sniffer::to_fields(sniffer));
    }
    fields.extend(crate::mounts::persistence::to_fields(life));
    fields.extend(crate::portals::fields(life.portal));
    fields
}

/// These AgeableMob subclasses override vanilla `isBaby` to always return
/// false (pinned 26.1.2 server-26.1.2.jar SHA256
/// 4723380bd2a0a0206719b50f2e390383afdaf82b0a76a0d573baf788e6aa3e86:
/// Frog, Parrot, CamelHusk and ZombieNautilus each carry
/// `public boolean isBaby() { iconst_0; ireturn; }`).
pub(crate) fn age_has_baby_model(name: &str) -> bool {
    !matches!(
        name,
        "minecraft:camel_husk"
            | "minecraft:frog"
            | "minecraft:parrot"
            | "minecraft:zombie_nautilus"
    )
}

/// Boolean baby state, not the growing AgeableMob clock.
pub(crate) fn uses_is_baby(name: &str) -> bool {
    matches!(
        name,
        "minecraft:zombie"
            | "minecraft:husk"
            | "minecraft:drowned"
            | "minecraft:zombie_villager"
            | "minecraft:zombified_piglin"
            | "minecraft:piglin"
            | "minecraft:zoglin"
    )
}

pub fn from_record(
    record: &mc_data::entity_nbt::VanillaEntity,
    ageable: bool,
) -> (EntityLifeState, u32) {
    use mc_nbt::Tag;
    let mut life = EntityLifeState::default();
    if ageable && record.age < 0 {
        life.child_ticks = record.age.unsigned_abs();
    }
    if record.id == "minecraft:turtle" {
        life.turtle = Some(crate::turtle::TurtleState::new(record.pos));
    }
    let mut love = 0;
    for (key, tag) in &record.extra_fields {
        match (key.as_str(), tag) {
            ("InLove", Tag::Int(ticks)) => love = (*ticks).max(0) as u32,
            ("EggLayTime", Tag::Int(ticks)) => life.harvest_ticks = (*ticks).max(0) as u32,
            ("TimeInOverworld", Tag::Int(ticks)) => life.time_in_overworld = (*ticks).max(0) as u32,
            ("IsImmuneToZombification", Tag::Byte(value)) => {
                life.immune_to_zombification = *value != 0
            }
            ("home_pos", Tag::IntArray(pos)) if pos.len() == 3 => {
                if let Some(turtle) = &mut life.turtle {
                    turtle.home.copy_from_slice(pos);
                }
            }
            ("has_egg", Tag::Byte(has_egg)) => {
                if let Some(turtle) = &mut life.turtle {
                    turtle.has_egg = *has_egg != 0;
                }
            }
            ("krasnokamen:FrogPregnant", Tag::Byte(value)) if record.id == "minecraft:frog" => {
                life.frog_pregnant = *value != 0;
            }
            ("Type", Tag::String(kind)) => life.brown_mooshroom = kind == "brown",
            ("powered", Tag::Byte(value)) => life.charged_lightning = *value != 0,
            ("Tame", Tag::Byte(tamed)) => life.tamed = *tamed != 0,
            ("Sitting", Tag::Byte(sitting)) => life.sitting = *sitting != 0,
            ("stew_effects", tag) => {
                if let Ok(effects) = mc_data::item_stack::decode_stew_effects(tag) {
                    life.stew_effects = effects;
                }
            }
            _ => {}
        }
    }
    (life, love)
}
