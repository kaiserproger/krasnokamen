use crate::mounts::tests::{hold, slot, spawn, use_entity};
use crate::tick::{TickState, run_tick};
use mc_domain::EntityId;
use mc_target_grid::distance;

fn scene(range: f64) -> (TickState, EntityId, [f64; 3]) {
    let (mut state, player, centre) = crate::hostile_tests::setup(range);
    state.day_time = 18_000;
    state.difficulty = mc_survival::Difficulty::Normal;
    state.gamerules.insert("spawn_mobs".into(), "false".into());
    (state, player, centre)
}

fn west([x, y, z]: [f64; 3], blocks: f64) -> [f64; 3] {
    [x - blocks, y, z]
}

fn stationary(state: &mut TickState, name: &str, pos: [f64; 3]) -> EntityId {
    let mob = spawn(state, name, pos);
    let at = slot(state, mob);
    state.entities.row_mut(at).controls.no_ai = true;
    mob
}

fn step(state: &mut TickState, mob: EntityId) -> [f64; 3] {
    let (out, _, _) = run_tick(state, &[]);
    out.snapshot.entities.get(mob).unwrap().position
}

#[test]
fn sitting_cat_turns_a_chasing_creeper_away_without_becoming_its_victim() {
    let (mut state, player, start) = scene(7.0);
    let creeper = spawn(&mut state, "creeper", start);
    let mut before = start;
    for _ in 0..5 {
        before = step(&mut state, creeper);
    }
    assert!(before[0] < start[0] - 0.4, "unopposed pursuit: {before:?}");
    let cat = spawn(&mut state, "cat", west(start, 5.0));
    hold(&mut state, player, "cod", 1);
    run_tick(&mut state, &[use_entity(cat)]);
    let life = &state.entities.row(slot(&state, cat)).entity_life;
    assert!(life.tamed && life.sitting);
    let pet = state.entities.pos(slot(&state, cat));
    let owner = state.entities.pos(slot(&state, player));
    let mut after = before;
    for _ in 0..18 {
        after = step(&mut state, creeper);
    }
    assert!(
        distance(after, pet) > distance(before, pet) + 1.0
            && distance(after, owner) > distance(before, owner),
        "creeper {before:?} -> {after:?}, sitting cat {pet:?}, owner {owner:?}"
    );
    assert_eq!(state.hostile.targets[&creeper].id, player);
}

#[test]
fn both_felines_start_at_six_not_beyond_and_escape_continues_out_of_range() {
    for species in ["cat", "ocelot"] {
        let (mut state, _, start) = scene(10.0);
        let creeper = spawn(&mut state, "creeper", start);
        let cat = stationary(&mut state, species, west(start, 6.01));
        let first = step(&mut state, creeper);
        assert!(first[0] < start[0], "{species} outside six: {first:?}");
        let at = slot(&state, creeper);
        state.entities.set_vel(at, [0.0; 3]);
        let edge = west(first, 6.0);
        let pet = slot(&state, cat);
        state.entities.set_pos(pet, edge);
        let away = step(&mut state, creeper);
        assert!(
            distance(away, edge) > 6.0 && (distance(away, first) - 0.09).abs() < 1e-6,
            "{species} at six should start a sprint: {first:?} -> {away:?}"
        );
        let mut end = away;
        for _ in 0..12 {
            end = step(&mut state, creeper);
        }
        assert!(distance(end, edge) > 7.0, "{species} turned back: {end:?}");
    }
}

#[test]
fn occluded_cat_does_not_interrupt_pursuit_until_the_wall_opens() {
    let (mut state, _, [x, y, z]) = scene(10.0);
    let start = [x, y, z];
    let cat = [x - 4.0, y, z + 3.0];
    let creeper = spawn(&mut state, "creeper", start);
    stationary(&mut state, "cat", cat);
    let wall = |state: &mut TickState, block| {
        for dx in -5..=0 {
            for dy in 0..=2 {
                state.world.set_block(
                    x.floor() as i32 + dx,
                    y.floor() as i32 + dy,
                    z.floor() as i32 + 1,
                    block,
                );
            }
        }
        state.world.fold_overlay();
    };
    let stone = state.registry.states.stone;
    let air = state.registry.states.air;
    wall(&mut state, stone);
    let mut before = start;
    for _ in 0..6 {
        before = step(&mut state, creeper);
    }
    assert!(before[0] < x - 0.5 && before[2] == z, "wall: {before:?}");
    wall(&mut state, air);
    let mut after = before;
    for _ in 0..14 {
        after = step(&mut state, creeper);
    }
    assert!(
        distance(after, cat) > distance(before, cat) + 1.0,
        "wall opened: {before:?} -> {after:?}, cat {cat:?}"
    );
}

#[test]
fn ocelot_wakes_a_resting_creeper_without_an_attackable_player() {
    let (mut state, player, start) = scene(10.0);
    state.players.get_mut(&player).unwrap().game_mode = crate::commands::GameMode::Creative;
    let creeper = spawn(&mut state, "creeper", start);
    let at = slot(&state, creeper);
    let cat = west(start, 3.0);
    stationary(&mut state, "ocelot", cat);
    let first = step(&mut state, creeper);
    assert!(
        distance(first, cat) > 3.0 && (distance(start, first) - 0.09).abs() < 1e-6,
        "ocelot did not trigger flight from rest: {start:?} -> {first:?}"
    );
    assert!(!state.hostile.targets.contains_key(&creeper));
    state.entities.row_mut(at).controls.no_ai = true;
    assert_eq!(step(&mut state, creeper), first, "NoAI must stop flight");
}

#[test]
fn invisible_cat_only_breaks_a_creepers_idle_dwell_within_two_blocks() {
    use crate::effects::{ActiveEffect, EffectId};
    let (mut state, player, start) = scene(10.0);
    state.players.get_mut(&player).unwrap().game_mode = crate::commands::GameMode::Creative;
    let creeper = spawn(&mut state, "creeper", start);
    // Wait for a natural stop; a targetless stroll must not mask the rest gate.
    let mut resting = start;
    for _ in 0..60 {
        let now = step(&mut state, creeper);
        if now == resting {
            break;
        }
        resting = now;
    }
    assert_eq!(step(&mut state, creeper), resting);
    let cat = stationary(&mut state, "cat", west(resting, 3.0));
    let pet = slot(&state, cat);
    state
        .entities
        .row_mut(pet)
        .active_effects
        .add(ActiveEffect::new(EffectId::Invisibility, 60, 0));
    assert_eq!(step(&mut state, creeper), resting, "invisible at three");
    let close = west(resting, 1.9);
    state.entities.set_pos(pet, close);
    let after = step(&mut state, creeper);
    assert!(
        distance(after, close) > distance(resting, close),
        "a resting creeper should flee: {resting:?} -> {after:?}"
    );
}

#[test]
fn swell_preempts_flight_at_start_and_through_the_existing_fuse() {
    let (mut state, player, start) = scene(2.99);
    let creeper = spawn(&mut state, "creeper", start);
    stationary(&mut state, "cat", west(start, 4.0));
    assert_eq!(step(&mut state, creeper), start);
    assert_eq!(state.hostile.fuse(creeper), 1);
    let owner = slot(&state, player);
    state.entities.set_pos(owner, west(start, 5.0));
    for tick in 2..mc_blueprint::FUSE_TICKS {
        assert_eq!(step(&mut state, creeper), start, "fuse tick {tick}");
        assert_eq!(state.hostile.fuse(creeper), tick);
    }
    let (out, _, _) = run_tick(&mut state, &[]);
    assert!(out.snapshot.entities.get(creeper).is_none());
    assert_eq!(out.changes.explosions.len(), 1);
}

fn interrupted_fuse() -> (TickState, EntityId, EntityId, [f64; 3]) {
    let (mut state, player, start) = scene(2.5);
    let creeper = spawn(&mut state, "creeper", start);
    for _ in 0..12 {
        step(&mut state, creeper);
    }
    assert_eq!(state.hostile.fuse(creeper), 12);
    let owner = slot(&state, player);
    state.entities.set_pos(owner, west(start, 8.0));
    for _ in 0..4 {
        step(&mut state, creeper);
    }
    assert_eq!(state.hostile.fuse(creeper), 8);
    (state, player, creeper, start)
}

#[test]
fn reentry_at_five_cannot_reverse_a_decaying_fuse() {
    let (mut state, player, creeper, start) = interrupted_fuse();
    let owner = slot(&state, player);
    state.entities.set_pos(owner, west(start, 5.0));
    let mut end = start;
    for _ in 0..8 {
        end = step(&mut state, creeper);
    }
    assert_eq!(state.hostile.fuse(creeper), 0, "reentry outside three");
    assert!(end[0] < start[0] - 1.0, "chase should resume: {end:?}");
}

#[test]
fn cat_can_interrupt_decay_motion_but_close_reentry_resumes_the_remaining_fuse() {
    let (mut state, player, creeper, start) = interrupted_fuse();
    let owner = slot(&state, player);
    state.entities.set_pos(owner, west(start, 5.0));
    let pos = state.entities.pos(slot(&state, creeper));
    let cat = west(pos, 3.5);
    stationary(&mut state, "cat", cat);
    let mut end = pos;
    for _ in 0..5 {
        end = step(&mut state, creeper);
    }
    assert!(
        distance(end, cat) > distance(pos, cat),
        "fading fuse held MOVE: {pos:?} -> {end:?}"
    );
    assert_eq!(state.hostile.fuse(creeper), 3);
    state.entities.set_pos(owner, west(end, 2.5));
    assert_eq!(step(&mut state, creeper), end);
    assert_eq!(state.hostile.fuse(creeper), 4);
}

#[test]
fn other_species_and_invulnerable_felines_do_not_replace_pursuit() {
    for (actor, other, invulnerable) in [
        ("zombie", "cat", false),
        ("creeper", "wolf", false),
        ("creeper", "fox", false),
        ("creeper", "ocelot", true),
    ] {
        let (mut state, _, start) = scene(10.0);
        let mob = spawn(&mut state, actor, start);
        let animal = stationary(&mut state, other, west(start, 4.0));
        let at = slot(&state, animal);
        state.entities.row_mut(at).controls.invulnerable = invulnerable;
        let mut end = start;
        for _ in 0..8 {
            end = step(&mut state, mob);
        }
        assert!(
            end[0] < start[0] - 0.5 && end[2] == start[2],
            "{actor} should keep chasing past {other}: {start:?} -> {end:?}"
        );
    }
}
