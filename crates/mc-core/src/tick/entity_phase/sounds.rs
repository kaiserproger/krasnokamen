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
    Step,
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
        Cue::Step => profiles.step,
    }?;
    let volume = if matches!(kind, Cue::Step) {
        0.15
    } else if species == "cow" {
        0.4
    } else {
        1.0
    };
    Some(EntityEvent::Sound {
        entity: body.id,
        sound,
        position: state.entities.pos(slot),
        source: if blueprint.category.is_friendly() {
            6
        } else {
            5
        },
        volume,
        seed: (state.tick.rotate_left(32) ^ u64::from(body.id.0 as u32)) as i64,
    })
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
    let Some(event) = cue(state, slot, Cue::Step) else {
        return;
    };
    // Entity's vanilla walk distance advances at 0.6 times horizontal travel.
    let travel = mth::length2(pos[0] - old[0], pos[2] - old[2]) as f32;
    if state.entities.crossed_step_sound(slot, travel * 0.6) {
        state.hostile.events.push(event);
    }
}
