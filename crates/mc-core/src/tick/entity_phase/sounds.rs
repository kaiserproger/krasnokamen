//! Positional cues from mob movement, vocalizations and accepted hits.
use std::sync::LazyLock;

use mc_physics::mth;
use rustc_hash::FxHashMap;

use crate::boundary::EntityEvent;
use crate::entities::{EntityKind, EntitySlot};
use crate::tick::TickState;

#[derive(Default)]
struct Sounds {
    hurt: Option<&'static str>,
    death: Option<&'static str>,
    step: Option<&'static str>,
    // Thin references into the immutable registry keep both variants in one slot.
    ambient: Option<&'static String>,
    alternate: Option<&'static String>,
}

static SOUNDS: LazyLock<FxHashMap<&'static str, Sounds>> = LazyLock::new(|| {
    let mut sounds = FxHashMap::<_, Sounds>::default();
    for name in mc_data::builtin_sounds_26_3::names() {
        let Some((species, cue)) = name
            .strip_prefix("minecraft:entity.")
            .and_then(|name| name.rsplit_once('.'))
        else {
            continue;
        };
        match cue {
            "hurt" => sounds.entry(species).or_default().hurt = Some(name),
            "death" => sounds.entry(species).or_default().death = Some(name),
            "step" | "shamble" => sounds.entry(species).or_default().step = Some(name),
            "ambient" | "idle_air" | "ambient_without_item" => {
                sounds.entry(species).or_default().ambient = Some(name)
            }
            "ambient_land" if species == "turtle" => {
                sounds.entry(species).or_default().ambient = Some(name)
            }
            "ambient_water" | "ambient_land" | "idle_water" | "idle_ground"
            | "ambient_with_item" => sounds.entry(species).or_default().alternate = Some(name),
            _ => {}
        }
    }
    // These inherit both methods, but not the parent's hurt or death sounds.
    for (species, parent) in [
        ("cave_spider", "spider"),
        ("mooshroom", "cow"),
        ("trader_llama", "llama"),
    ] {
        let Sounds { step, ambient, .. } = sounds[parent];
        let child = sounds.entry(species).or_default();
        child.step = step;
        child.ambient = ambient;
    }
    sounds
});

#[derive(Clone, Copy)]
enum Cue {
    Hurt,
    Death,
}

fn cue(state: &TickState, slot: EntitySlot, kind: Cue) -> Option<EntityEvent> {
    let body = state.entities.body(slot);
    let EntityKind::Mob { type_id } = body.kind else {
        return None;
    };
    let blueprint = state.registry.blueprint(type_id)?;
    let species = blueprint.name.strip_prefix("minecraft:")?;
    let profiles = SOUNDS.get(species)?;
    let sound = match kind {
        Cue::Hurt => profiles.hurt,
        Cue::Death => profiles.death,
    }?;
    let volume = if species == "cow" { 0.4 } else { 1.0 };
    event(
        state,
        slot,
        blueprint.category.is_friendly(),
        (sound, volume, 1.0),
    )
}

fn event(
    state: &TickState,
    slot: EntitySlot,
    friendly: bool,
    (sound, volume, pitch): (&'static str, f32, f32),
) -> Option<EntityEvent> {
    if state.entities.sound_suppressed(slot) {
        return None;
    }
    let entity = state.entities.body(slot).id;
    Some(EntityEvent::Sound {
        entity,
        sound,
        position: state.entities.pos(slot),
        source: if friendly { 6 } else { 5 },
        volume,
        pitch,
        seed: (state.tick.rotate_left(32) ^ u64::from(entity.0 as u32)) as i64,
    })
}

fn block_step(state: &TickState, [x, y, z]: [f64; 3]) -> Option<(&'static str, f32, f32)> {
    // The default Entity.playStepSound uses the block at getOnPosLegacy.
    let raw = state.world.block_at(
        x.floor() as i32,
        (y - f64::from(0.2_f32)).floor() as i32,
        z.floor() as i32,
    )?;
    let block = state.registry.blocks.by_id(mc_world::BlockStateId(raw))?;
    if matches!(block.block.id.path(), "air" | "cave_air" | "void_air") {
        return None;
    }
    let (sound, volume, pitch) = mc_data::block_sounds_26_3::step(block.block.id.as_str())?;
    Some((sound, volume * 0.15, pitch))
}

pub(in crate::tick) fn hurt(state: &TickState, slot: EntitySlot) -> Option<EntityEvent> {
    cue(state, slot, Cue::Hurt)
}

pub(in crate::tick) fn death(state: &TickState, slot: EntitySlot) -> Option<EntityEvent> {
    cue(state, slot, Cue::Death)
}

/// The block sound is an inherited method, not a fallback for an absent asset.
/// E.g. Bee and AbstractFish override it with a no-op; Silverfish and
/// Endermite declare step sounds but movement only emits game events.
fn inherited_block_step(species: &str) -> bool {
    matches!(
        species,
        "axolotl"
            | "blaze"
            | "cat"
            | "creeper"
            | "enderman"
            | "evoker"
            | "fox"
            | "illusioner"
            | "ocelot"
            | "pillager"
            | "rabbit"
            | "snow_golem"
            | "villager"
            | "vindicator"
            | "wandering_trader"
            | "witch"
    )
}

fn species_step(species: &str) -> Option<(&'static str, f32, f32)> {
    let family = match species {
        "endermite" | "silverfish" => return None,
        "donkey" | "mule" | "skeleton_horse" | "zombie_horse" => "horse",
        "zombified_piglin" => "zombie",
        species => species,
    };
    let sound = SOUNDS.get(family)?.step?;
    let volume = if species == "warden" { 10.0 } else { 0.15 };
    Some((sound, volume, 1.0))
}

pub(super) fn after_step(state: &mut TickState, slot: EntitySlot, old: [f64; 3], pos: [f64; 3]) {
    if old[0] == pos[0] && old[2] == pos[2] {
        return;
    }
    let body = state.entities.body(slot);
    let EntityKind::Mob { type_id } = body.kind else {
        return;
    };
    if !body.alive {
        return;
    }
    let Some(blueprint) = state.registry.blueprint(type_id) else {
        return;
    };
    let friendly = blueprint.category.is_friendly();
    let Some(species) = blueprint.name.strip_prefix("minecraft:") else {
        return;
    };
    let cue = species_step(species);
    if cue.is_none() && !inherited_block_step(species) {
        return;
    }
    // Entity's vanilla walk distance advances at 0.6 times horizontal travel.
    let travel = mth::length2(pos[0] - old[0], pos[2] - old[2]) as f32;
    if state.entities.crossed_step_sound(slot, travel * 0.6)
        && state.entities.row(slot).entity_life.mount.vehicle.is_none()
        && let Some(cue) = cue.or_else(|| block_step(state, pos))
    {
        state
            .hostile
            .events
            .extend(event(state, slot, friendly, cue));
    }
}

pub(super) fn tick_ambient(state: &mut TickState, slot: EntitySlot) {
    let body = state.entities.body(slot);
    let EntityKind::Mob { type_id } = body.kind else {
        return;
    };
    // Stagger audio checks independently of movement and expensive AI work.
    if !body.alive || !state.tick.wrapping_add(body.id.0 as u64).is_multiple_of(4) {
        return;
    }
    let Some(blueprint) = state.registry.blueprint(type_id) else {
        return;
    };
    let Some(species) = blueprint.name.strip_prefix("minecraft:") else {
        return;
    };
    let friendly = blueprint.category.is_friendly();
    let interval = match species {
        // These use activity sounds in Java, not Mob.baseTick's idle cue.
        "hoglin" | "piglin" => return,
        "donkey" | "horse" | "llama" | "mule" | "skeleton_horse" | "trader_llama"
        | "zombie_horse" => 400,
        "ocelot" => 900,
        "elder_guardian" | "guardian" => 160,
        "turtle" => 200,
        "allay" | "bat" | "breeze" | "cave_spider" => 80,
        "mooshroom" => 120,
        _ if friendly => 120,
        _ => 80,
    };
    let Some(Sounds {
        ambient: Some(base),
        alternate,
        ..
    }) = SOUNDS.get(species)
    else {
        return;
    };
    if !state.entities.ambient_sound_due(slot, state.tick, interval) {
        return;
    }
    if let Some((sound, volume)) =
        ambient_cue(state, slot, species, base, alternate.map(String::as_str))
    {
        state
            .hostile
            .events
            .extend(event(state, slot, friendly, (sound, volume, 1.0)));
    }
}

fn ambient_cue(
    state: &TickState,
    slot: EntitySlot,
    species: &str,
    base: &'static str,
    alternate: Option<&'static str>,
) -> Option<(&'static str, f32)> {
    use crate::special_mobs::Retained;

    let row = state.entities.row(slot);
    let in_water = || crate::fluids::water_at_point(state, state.entities.pos(slot));
    let sound = match species {
        "allay"
            if row
                .allay
                .as_ref()
                .is_some_and(|allay| !allay.held.is_empty()) =>
        {
            alternate?
        }
        "axolotl" if crate::axolotl::playing_dead(row) => return None,
        "axolotl" | "dolphin" | "drowned" | "skeleton_horse" if in_water() => alternate?,
        "breeze" if state.entities.ground(slot) => alternate?,
        "cat" => match (row.entity_life.tamed, row.appearance.baby) {
            (false, false) => "minecraft:entity.cat.stray_ambient",
            (false, true) => "minecraft:entity.baby_cat.stray_ambient",
            (true, true) => "minecraft:entity.baby_cat.ambient",
            (true, false) => base,
        },
        "elder_guardian" | "guardian" if !in_water() => alternate?,
        "turtle" if in_water() => return None,
        "warden" => {
            let Some(Retained::Warden(warden)) = row.special_mob.as_deref() else {
                return None;
            };
            if matches!(warden.pose, 11 | 13 | 14) {
                return None;
            }
            let sound = match warden.anger.values().copied().max().unwrap_or(0) {
                80.. => "minecraft:entity.warden.angry",
                40..=79 => "minecraft:entity.warden.agitated",
                _ => base,
            };
            return Some((sound, 4.0));
        }
        _ => base,
    };
    let volume = if matches!(species, "cow" | "mooshroom") {
        0.4
    } else {
        1.0
    };
    Some((sound, volume))
}

pub(crate) fn warden_roar(state: &mut TickState, slot: EntitySlot) {
    state.hostile.events.extend(event(
        state,
        slot,
        false,
        ("minecraft:entity.warden.roar", 3.0, 1.0),
    ));
}
