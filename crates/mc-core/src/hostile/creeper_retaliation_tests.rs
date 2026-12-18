use super::CREEPER_SWELL_DIR_INDEX;
use crate::boundary::{ChangeSet, EntityEvent};
use crate::mounts::tests::{slot, spawn};
use crate::tick::{TickState, run_tick};
use mc_data::entity_data_value::EntityDataValue;
use mc_domain::EntityId;
use std::fmt::Write;

fn direction(state: &TickState, creeper: EntityId, value: i32) -> bool {
    state
        .entities
        .row(slot(state, creeper))
        .appearance
        .extra
        .contains(&(CREEPER_SWELL_DIR_INDEX, EntityDataValue::VarInt(value)))
}

fn primed() -> (TickState, EntityId, EntityId, [f64; 3]) {
    let (mut state, player, start) = crate::hostile_tests::setup(2.2);
    state.day_time = 18_000;
    state.difficulty = mc_survival::Difficulty::Normal;
    for rule in ["spawn_mobs", "mob_griefing"] {
        state.gamerules.insert(rule.into(), "false".into());
    }
    let creeper = spawn(&mut state, "creeper", start);
    for _ in 0..4 {
        run_tick(&mut state, &[]);
    }
    assert_eq!(state.hostile.targets[&creeper].id, player);
    assert!(direction(&state, creeper, 1));
    assert_eq!(state.hostile.fuse(creeper), 4);
    (state, player, creeper, start)
}

fn after_reset() -> (TickState, EntityId, EntityId, [f64; 3]) {
    let (mut state, player, creeper, [x, y, z]) = primed();
    state.players.get_mut(&player).unwrap().game_mode = crate::commands::GameMode::Spectator;
    let owner = slot(&state, player);
    state.entities.set_pos(owner, [x + 15.0, y, z + 15.0]);
    for _ in 0..32 {
        run_tick(&mut state, &[]);
    }
    let at = state.entities.pos(slot(&state, creeper));
    assert!(mc_target_grid::distance(at, state.entities.pos(owner)) > 12.0);
    assert!(!state.hostile.targets.contains_key(&creeper));
    assert!(direction(&state, creeper, -1));
    assert_eq!(state.hostile.fuse(creeper), 0);
    (state, player, creeper, at)
}

// Commit the actual /damage command between simulation ticks. A nearby
// villager's presence or a later blast hit is not proof of attribution.
fn damage(state: &mut TickState, player: EntityId, creeper: EntityId, by: Option<EntityId>) {
    let victim = slot(state, creeper);
    let uuid = state.entities.row(victim).uuid;
    let mut text = format!("damage {uuid} 2 minecraft:mob_attack");
    if let Some(id) = by {
        write!(text, " by {}", state.entities.row(slot(state, id)).uuid).unwrap();
    }
    let command = crate::commands::parse(&text, true).unwrap();
    let mut changes = ChangeSet::default();
    let connection = state.players[&player].connection;
    assert_eq!(state.entities.row(victim).health, 20.0);
    crate::command_execution::execute(state, connection, player, &command, &mut changes);
    assert_eq!(state.entities.row(victim).health, 18.0);
    assert!(changes.entity_events.iter().any(|event| matches!(event,
        EntityEvent::Damage { entity, cause, direct, .. }
            if *entity == creeper && *cause == by && *direct == by)));
}

#[test]
fn attributed_hit_after_full_reset_starts_a_new_fuse_on_the_attacker() {
    let (mut state, player, creeper, [x, y, z]) = after_reset();
    let villager = spawn(&mut state, "villager", [x - 1.5, y, z + 0.5]);
    damage(&mut state, player, creeper, Some(villager));
    let mut primed_at = None;
    let mut blast_at = None;
    for tick in 1..=160 {
        let (out, _, _) = run_tick(&mut state, &[]);
        if !out.changes.explosions.is_empty() {
            assert!(out.snapshot.entities.get(creeper).is_none());
            assert!(out.changes.entity_events.iter().any(|event| matches!(event,
                EntityEvent::Damage { entity, cause: Some(cause), .. }
                    if *entity == villager && *cause == creeper)));
            blast_at = Some(tick);
            break;
        }
        if direction(&state, creeper, 1) {
            assert_eq!(state.hostile.targets[&creeper].id, villager);
            primed_at.get_or_insert(tick);
        }
    }
    eprintln!("ticks from attributed hit: swell={primed_at:?}, blast={blast_at:?}");
    assert!(
        matches!(primed_at, Some(1..=2)),
        "new swell in 160 ticks: {primed_at:?}"
    );
    assert!(matches!(blast_at, Some(29..=32)), "blast: {blast_at:?}");
}

#[test]
fn nearby_villager_does_not_start_a_fuse_without_attribution() {
    let (mut state, player, creeper, [x, y, z]) = after_reset();
    spawn(&mut state, "villager", [x - 1.5, y, z + 0.5]);
    damage(&mut state, player, creeper, None);
    for _ in 0..32 {
        run_tick(&mut state, &[]);
        assert!(!state.hostile.targets.contains_key(&creeper));
        assert!(direction(&state, creeper, -1));
    }
}

#[test]
fn creeper_rejects_an_attributed_goat_hit() {
    let (mut state, player, creeper, [x, y, z]) = after_reset();
    let goat = spawn(&mut state, "goat", [x - 1.5, y, z + 0.5]);
    damage(&mut state, player, creeper, Some(goat));
    for _ in 0..4 {
        run_tick(&mut state, &[]);
        assert!(!state.hostile.targets.contains_key(&creeper));
        assert!(direction(&state, creeper, -1));
    }
}

#[test]
fn attributed_hit_cannot_steal_a_running_player_goal() {
    let (mut state, player, creeper, [x, y, z]) = primed();
    let owner = slot(&state, player);
    state.entities.set_pos(owner, [x, y, z - 6.0]);
    let villager = spawn(&mut state, "villager", [x - 1.5, y, z + 0.5]);
    damage(&mut state, player, creeper, Some(villager));
    for tick in 5..=6 {
        run_tick(&mut state, &[]);
        assert_eq!(state.hostile.targets[&creeper].id, player);
        assert_eq!(state.hostile.fuse(creeper), tick);
    }
    state.entities.set_pos(owner, [x, y, z - 9.0]);
    run_tick(&mut state, &[]);
    assert_eq!(state.hostile.targets[&creeper].id, player);
    assert!(direction(&state, creeper, -1));
    assert_eq!(state.hostile.fuse(creeper), 5);
}

#[test]
fn retaliation_requires_sight_to_light_the_fuse() {
    let (mut state, player, creeper, [x, y, z]) = after_reset();
    let villager = spawn(&mut state, "villager", [x - 2.0, y, z]);
    let wall = |state: &mut TickState, block| {
        for dy in 0..3 {
            state
                .world
                .set_block(x.floor() as i32 - 1, y as i32 + dy, z.floor() as i32, block);
        }
        state.world.fold_overlay();
    };
    let (stone, air) = (state.registry.states.stone, state.registry.states.air);
    wall(&mut state, stone);
    damage(&mut state, player, creeper, Some(villager));
    for _ in 0..2 {
        run_tick(&mut state, &[]);
        let target = state.hostile.targets[&creeper];
        assert_eq!(target.id, villager);
        assert!(!target.visible());
        assert!(direction(&state, creeper, -1));
    }
    wall(&mut state, air);
    for _ in 0..2 {
        run_tick(&mut state, &[]);
    }
    assert!(direction(&state, creeper, 1));
    assert_eq!(state.hostile.targets[&creeper].id, villager);
}
