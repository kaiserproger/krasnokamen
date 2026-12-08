//! Positional cues from accepted mob hits and committed world movement.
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
            "step" => sounds.entry(species).or_default().step = Some(name),
            _ => {}
        }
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
    Some(event(
        state,
        slot,
        blueprint.category.is_friendly(),
        (sound, volume, 1.0),
    ))
}

fn event(
    state: &TickState,
    slot: EntitySlot,
    friendly: bool,
    (sound, volume, pitch): (&'static str, f32, f32),
) -> EntityEvent {
    let entity = state.entities.body(slot).id;
    EntityEvent::Sound {
        entity,
        sound,
        position: state.entities.pos(slot),
        source: if friendly { 6 } else { 5 },
        volume,
        pitch,
        seed: (state.tick.rotate_left(32) ^ u64::from(entity.0 as u32)) as i64,
    }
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

pub(super) fn after_step(state: &mut TickState, slot: EntitySlot, old: [f64; 3], pos: [f64; 3]) {
    if old[0] == pos[0] && old[2] == pos[2] {
        return;
    }
    let EntityKind::Mob { type_id } = state.entities.body(slot).kind else {
        return;
    };
    let Some(blueprint) = state.registry.blueprint(type_id) else {
        return;
    };
    let friendly = blueprint.category.is_friendly();
    let Some(species) = blueprint.name.strip_prefix("minecraft:") else {
        return;
    };
    // Only the creeper uses this inherited block cue. CaveSpider inherits
    // Spider.playStepSound; its hurt and death cues still use its own species.
    let cue = match species {
        "creeper" => None,
        species => {
            let species = if species == "cave_spider" {
                "spider"
            } else {
                species
            };
            let Some(sound) = SOUNDS.get(species).and_then(|profile| profile.step) else {
                return;
            };
            Some((sound, 0.15, 1.0))
        }
    };
    // Entity's vanilla walk distance advances at 0.6 times horizontal travel.
    let travel = mth::length2(pos[0] - old[0], pos[2] - old[2]) as f32;
    if state.entities.crossed_step_sound(slot, travel * 0.6)
        && let Some(cue) = cue.or_else(|| block_step(state, pos))
    {
        state.hostile.events.push(event(state, slot, friendly, cue));
    }
}
