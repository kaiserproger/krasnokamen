use super::*;
use crate::boundary::EntityEvent;
use crate::effects::EffectId;
use mc_survival::Difficulty;
use std::collections::HashSet;

fn scene(name: &str, distance: f64, difficulty: Difficulty) -> (TickState, EntityId, EntityId) {
    let (mut state, player, centre) = setup(distance);
    state.day_time = 18_000;
    state.difficulty = difficulty;
    state.gamerules.insert("spawn_mobs".into(), "false".into());
    state.players.get_mut(&player).unwrap().vitals.food = 17;
    let kind = type_id(&state, &format!("minecraft:{name}"));
    let hp = state.registry.blueprint(kind).unwrap().params.max_health;
    let archer = state.spawn_mob(kind, centre, hp);
    let slot = state.entities.slot_of(archer).unwrap();
    state.entities.set_ground(slot, true);
    let bow = state
        .registry
        .items
        .id_of(&mc_data::Identifier::parse("minecraft:bow").unwrap())
        .unwrap();
    assert_eq!(
        state.entities.row(slot).appearance.equipment[0]
            .as_ref()
            .map(|stack| stack.item_id),
        Some(bow),
        "{name} must spawn holding a bow"
    );
    assert_eq!(
        state.entities.row(slot).health,
        if name == "parched" { 16.0 } else { 20.0 }
    );
    (state, player, archer)
}

#[test]
fn parched_shot_gameplay_hit_miss_disarmed_and_skeleton_control() {
    for name in ["skeleton", "parched"] {
        let (mut state, player, archer) = scene(name, 5.0, Difficulty::Hard);
        let arrow_type = type_id(&state, "minecraft:arrow");
        let mut arrows = HashSet::new();
        let mut hit = None;
        for tick in 1..=300 {
            let (out, _, _) = run_tick(&mut state, &[]);
            for entity in out
                .snapshot
                .entities
                .iter()
                .filter(|e| e.type_id == arrow_type)
            {
                arrows.insert(entity.id);
            }
            for event in &out.changes.entity_events {
                if let EntityEvent::Damage {
                    entity,
                    cause: Some(cause),
                    direct: Some(direct),
                    ..
                } = *event
                    && entity == player
                    && cause == archer
                    && arrows.contains(&direct)
                {
                    hit = Some((tick, direct));
                }
            }
            if hit.is_some() {
                break;
            }
            assert!(
                !state.players[&player]
                    .active_effects
                    .has(EffectId::Weakness),
                "effect before an arrow hit"
            );
        }
        let hit = hit.expect("real projectile must hit the player");
        let effect = state.players[&player]
            .active_effects
            .get(EffectId::Weakness);
        if name == "parched" {
            let effect = effect.expect("parched hit gives weakness");
            assert_eq!(effect.amplifier, 0);
            assert!(
                (599..=600).contains(&effect.duration),
                "duration {}",
                effect.duration
            );
        } else {
            assert!(
                effect.is_none(),
                "ordinary skeleton has no weakness payload"
            );
        }
        println!(
            "{name} hit={hit:?} weakness={:?}",
            effect.map(|e| (e.duration, e.amplifier))
        );
    }

    for disarm in [false, true] {
        let (mut state, player, archer) = scene("parched", 8.0, Difficulty::Hard);
        let arrow_type = type_id(&state, "minecraft:arrow");
        if disarm {
            let slot = state.entities.slot_of(archer).unwrap();
            Arc::make_mut(&mut state.entities.row_mut(slot).appearance).equipment[0] = None;
        }
        let mut shots = 0;
        for tick in 1..=35 {
            let (out, _, _) = run_tick(&mut state, &[]);
            if !disarm && tick == 21 {
                move_player(&mut state, player, [1000.0, f64::from(Y + 1), 1000.0]);
            }
            shots += out
                .snapshot
                .entities
                .iter()
                .filter(|e| e.type_id == arrow_type)
                .count();
            assert!(
                !state.players[&player]
                    .active_effects
                    .has(EffectId::Weakness)
            );
        }
        if disarm {
            assert_eq!(shots, 0);
        } else {
            assert!(shots > 0, "miss control must actually shoot");
        }
        println!("parched disarm={disarm} arrow_observations={shots}");
    }
}

#[test]
fn parched_shot_cadence_matches_java_goal_order() {
    for (name, difficulty, expected) in [
        ("skeleton", Difficulty::Normal, 81),
        ("skeleton", Difficulty::Hard, 61),
        ("parched", Difficulty::Normal, 111),
        ("parched", Difficulty::Hard, 91),
    ] {
        let (mut state, player, _) = scene(name, 8.0, difficulty);
        state.players.get_mut(&player).unwrap().vitals.health = 1000.0;
        let arrow = type_id(&state, "minecraft:arrow");
        let mut seen = HashSet::new();
        let mut shots = Vec::new();
        for tick in 1..=expected {
            let (out, _, _) = run_tick(&mut state, &[]);
            for entity in out.snapshot.entities.iter().filter(|e| e.type_id == arrow) {
                if seen.insert(entity.id) {
                    shots.push(tick);
                }
            }
        }
        assert_eq!(shots, [21, expected], "{name} {difficulty:?}");
        println!("{name} {difficulty:?} shots={shots:?}");
    }
}

#[test]
fn parched_shot_weakness_immunity_does_not_extend_to_skeleton() {
    for name in ["skeleton", "parched"] {
        let (mut state, _, archer) = scene(name, 8.0, Difficulty::Normal);
        crate::projectiles::payloads::give_effect(
            &mut state,
            archer,
            crate::effects::ActiveEffect::new(EffectId::Weakness, 600, 0),
        );
        run_tick(&mut state, &[]);
        let slot = state.entities.slot_of(archer).unwrap();
        assert_eq!(
            state
                .entities
                .row(slot)
                .active_effects
                .has(EffectId::Weakness),
            name == "skeleton",
            "{name} weakness admission"
        );
    }
}
