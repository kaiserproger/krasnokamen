use crate::boundary::{EntityEvent, PlayerInput};
use crate::mounts::tests::{hold, slot, spawn, use_entity};
use crate::tick::{TickState, run_tick};
use mc_domain::{ConnectionId, EntityId};

#[path = "wolf_zombie_regression_tests.rs"]
mod wolf_zombie_regression;

fn scene() -> (TickState, EntityId, [f64; 3]) {
    let (mut state, player, pos) = crate::hostile_tests::setup(0.0);
    state.day_time = 18_000;
    state.difficulty = mc_survival::Difficulty::Normal;
    state.gamerules.insert("spawn_mobs".into(), "false".into());
    state.players.get_mut(&player).unwrap().vitals.food = 17;
    (state, player, pos)
}

fn offset([x, y, z]: [f64; 3], dx: f64) -> [f64; 3] {
    [x + dx, y, z]
}

fn health(state: &TickState, id: EntityId) -> f32 {
    state.entities.row(slot(state, id)).health
}

fn stationary(state: &mut TickState, name: &str, pos: [f64; 3]) -> EntityId {
    let id = spawn(state, name, pos);
    let at = slot(state, id);
    state.entities.row_mut(at).controls.no_ai = true;
    id
}

fn dog(state: &mut TickState, player: EntityId, pos: [f64; 3], stand: bool) -> EntityId {
    let id = spawn(state, "wolf", pos);
    hold(state, player, "bone", 1);
    run_tick(state, &[use_entity(id)]);
    let life = &state.entities.row(slot(state, id)).entity_life;
    assert!(life.tamed && life.sitting);
    assert_eq!(
        life.taming.owner,
        Some(state.entities.row(slot(state, player)).uuid)
    );
    state.players.get_mut(&player).unwrap().inventory.slots[0] = mc_data::ItemStack::EMPTY;
    if stand {
        run_tick(state, &[use_entity(id)]);
        assert!(!state.entities.row(slot(state, id)).entity_life.sitting);
    }
    id
}

fn attack(target: EntityId) -> PlayerInput {
    PlayerInput::Attack {
        connection: ConnectionId(1),
        target,
    }
}

/// The first wolf hit must be the requested one, after real locomotion, and
/// both the damage broadcast and the committed health must identify a hit.
fn expect_bite(state: &mut TickState, wolf: EntityId, victim: EntityId) {
    let start = state.entities.pos(slot(state, wolf));
    let to = state.entities.pos(slot(state, victim));
    let before = health(state, victim);
    assert!(mc_target_grid::distance(start, to) > 3.0);
    let mut last = start;
    let mut closest = mc_target_grid::distance(start, to);
    for _ in 0..100 {
        let (out, _, _) = run_tick(state, &[]);
        let now = out.snapshot.entities.get(wolf).unwrap().position;
        assert!(
            mc_target_grid::distance(last, now) < 0.7,
            "wolf snapped: {last:?} -> {now:?}"
        );
        last = now;
        if let Some(view) = out.snapshot.entities.get(victim) {
            closest = closest.min(mc_target_grid::distance(now, view.position));
        }
        for event in &out.changes.entity_events {
            if let EntityEvent::Damage {
                entity,
                cause: Some(attacker),
                ..
            } = event
                && *attacker == wolf
            {
                assert_eq!(*entity, victim);
                assert!(mc_target_grid::distance(now, to) < mc_target_grid::distance(start, to));
                assert!(health(state, victim) < before);
                return;
            }
        }
    }
    panic!(
        "wolf {wolf:?} {start:?} -> {last:?} never bit {victim:?} {to:?} -> {:?}; \
         closest {closest}; target {:?}; hp {before} -> {:?}",
        state
            .entities
            .slot_of(victim)
            .map(|s| state.entities.pos(s)),
        state.hostile.targets.get(&wolf),
        state
            .entities
            .slot_of(victim)
            .map(|s| state.entities.row(s).health)
    );
}

#[test]
fn owner_attack_starts_a_chase_only_when_standing() {
    for stand in [true, false] {
        let (mut state, player, pos) = scene();
        let wolf = dog(&mut state, player, offset(pos, -2.0), stand);
        if stand {
            let w = slot(&state, wolf);
            state.entities.set_pos(w, offset(pos, -5.0));
        }
        let cow = stationary(&mut state, "cow", offset(pos, 2.0));
        let full = health(&state, cow);
        run_tick(&mut state, &[attack(cow)]);
        let punched = health(&state, cow);
        assert!(punched < full);
        if !stand {
            let seated = state.entities.pos(slot(&state, wolf));
            // LastHurtMob, unlike LastHurtByMob, has no 100-tick timeout.
            for _ in 0..110 {
                run_tick(&mut state, &[]);
            }
            assert_eq!(state.entities.pos(slot(&state, wolf)), seated);
            assert_eq!(health(&state, cow), punched);
            run_tick(&mut state, &[use_entity(wolf)]);
        }
        expect_bite(&mut state, wolf, cow);
        assert_eq!(punched - health(&state, cow), 4.0);
        let bitten = health(&state, cow);
        for _ in 0..15 {
            run_tick(&mut state, &[]);
        }
        assert_eq!(health(&state, cow), bitten, "no damage every tick");
    }
}

#[test]
fn wolf_takes_the_open_side_without_cutting_through_the_owner_or_a_wall() {
    for opening in [0, -1, 1] {
        let (mut state, player, pos @ [x, y, z]) = scene();
        let wolf = dog(&mut state, player, offset(pos, -2.0), true);
        let cow = stationary(&mut state, "cow", [x, y, z + 2.0]);
        run_tick(&mut state, &[attack(cow)]);
        let before = health(&state, cow);
        let w = slot(&state, wolf);
        let p = slot(&state, player);
        let gap = state.entities.body(w).half_width + state.entities.body(p).half_width;
        let wall_gap = 0.5 - state.entities.body(w).half_width;
        let mut last = [x, y, z - 4.0];
        state.entities.set_pos(w, last);
        let wall = |state: &mut TickState, side: i32, block| {
            for dz in -2..=2 {
                for dy in 0..2 {
                    state
                        .world
                        .set_block(x as i32 + side, y as i32 + dy, z as i32 + dz, block);
                }
            }
            state.world.fold_overlay();
        };
        if opening == 0 {
            // The same drive with the player out of the lane must stay straight.
            state.entities.set_pos(p, offset(pos, 2.0));
        } else {
            let stone = state.registry.states.stone;
            wall(&mut state, -1, stone);
            wall(&mut state, 1, stone);
        }
        let mut bitten = false;
        for tick in 0..100 {
            if opening != 0 && tick == 32 {
                assert!((z - last[2] - gap).abs() < 1e-7, "blocked at {last:?}");
                assert_eq!(health(&state, cow), before);
                let air = state.registry.states.air;
                wall(&mut state, opening, air);
            }
            let (out, _, _) = run_tick(&mut state, &[]);
            let at = out.snapshot.entities.get(wolf).unwrap().position;
            assert!(mc_target_grid::distance(last, at) < 0.7);
            assert_eq!(at[1], y);
            if opening == 0 {
                assert_eq!(at[0], x);
            } else {
                assert_eq!(out.snapshot.entities.get(player).unwrap().position, pos);
                let side = (at[0] - x) * f64::from(opening);
                assert!(side >= -wall_gap - 1e-7, "entered wall at {at:?}");
                if tick < 32 {
                    assert!(side <= wall_gap + 1e-7 && at[2] <= z - gap + 1e-7);
                } else if (at[2] - z).abs() < gap - 1e-7 {
                    assert!(side >= gap - 1e-7, "crossed owner at {at:?}");
                }
            }
            last = at;
            if out.changes.entity_events.iter().any(|event| {
                matches!(event, EntityEvent::Damage { entity, cause: Some(id), .. }
                    if *entity == cow && *id == wolf)
            }) {
                bitten = true;
                break;
            }
        }
        assert!(
            bitten && health(&state, cow) < before,
            "opening={opening} last={last:?}"
        );
    }
}

#[test]
fn wolf_rejects_an_unsupported_exit_and_resumes_direct_chase_when_the_player_moves() {
    let (mut state, player, pos @ [x, y, z]) = scene();
    let wolf = dog(&mut state, player, offset(pos, -2.0), true);
    let cow = stationary(&mut state, "cow", offset(pos, 2.0));
    run_tick(&mut state, &[attack(cow)]);
    // The nearer side has a clear first turn but a hole under the far corner.
    let w = slot(&state, wolf);
    let p = slot(&state, player);
    state.entities.set_pos(w, [x - 2.0, y, z + 0.1]);
    state.world.set_block(
        x as i32 + 1,
        y as i32 - 1,
        z as i32 + 1,
        state.registry.states.air,
    );
    state.world.fold_overlay();
    let gap = state.entities.body(w).half_width + state.entities.body(p).half_width;
    for _ in 0..40 {
        let (out, _, _) = run_tick(&mut state, &[]);
        let at = out.snapshot.entities.get(wolf).unwrap().position;
        assert_eq!(at[1], y);
        assert!(at[2] <= z + 0.1, "turned toward the drop at {at:?}");
        if at[2] < z {
            assert!((x - at[0] - gap).abs() < 1e-7);
            state.entities.set_pos(p, offset(pos, -4.0));
            let (out, _, _) = run_tick(&mut state, &[]);
            let next = out.snapshot.entities.get(wolf).unwrap().position;
            assert!(
                next[0] > at[0] && next[2] > at[2],
                "stale turn: {at:?} -> {next:?}"
            );
            return;
        }
    }
    panic!("no supported turn");
}

#[test]
fn wolf_finishes_the_chase_before_catching_up_to_a_distant_owner() {
    let (mut state, player, pos) = scene();
    let wolf = dog(&mut state, player, offset(pos, -2.0), true);
    // The chase needs a knockback-driven victim. NoAI suppresses travel,
    // whereas zero movement speed stops only the cow's own drive.
    let cow = spawn(&mut state, "cow", offset(pos, 2.0));
    let c = slot(&state, cow);
    crate::entity_loot::set_base(&mut state.entities.row_mut(c).loot, "movement_speed", 0.0);
    crate::entity_loot::restore(&mut state, c);
    let full = health(&state, cow);
    run_tick(&mut state, &[attack(cow)]);
    assert!(health(&state, cow) < full);
    let owner = slot(&state, player);
    state.entities.set_pos(owner, offset(pos, 11.0));
    expect_bite(&mut state, wolf, cow);
    assert!(
        state.entities.pos(slot(&state, cow))[0] > pos[0] + 2.0,
        "no knockback"
    );

    // Moving the owner behind the chase keeps the gap open. A live target
    // still owns MOVE, but a dead one must release it to FollowOwnerGoal.
    let far = offset(pos, -11.0);
    state.entities.set_pos(owner, far);
    let mut last = state.entities.pos(slot(&state, wolf));
    for _ in 0..100 {
        let (out, _, _) = run_tick(&mut state, &[]);
        let now = out.snapshot.entities.get(wolf).unwrap().position;
        assert!(
            mc_target_grid::distance(last, now) < 0.7,
            "abandoned the chase"
        );
        last = now;
        if state.entities.slot_of(cow).is_none() {
            break;
        }
    }
    assert!(
        state.entities.slot_of(cow).is_none(),
        "the cow survived the chase"
    );
    assert!(mc_target_grid::distance(last, far) >= 12.0);
    for _ in 0..35 {
        let (out, _, _) = run_tick(&mut state, &[]);
        let now = out.snapshot.entities.get(wolf).unwrap().position;
        let gap = (now[0] - far[0]).abs().max((now[2] - far[2]).abs());
        if (2.0..=3.0).contains(&gap) && now[1] == far[1] {
            return;
        }
    }
    panic!("wolf did not return to its owner after the kill");
}

#[test]
fn owner_hurt_preempts_assist_and_never_requires_an_owner_attack() {
    for simultaneous in [false, true] {
        let (mut state, player, pos) = scene();
        let wolf = dog(&mut state, player, offset(pos, -2.0), true);
        let w = slot(&state, wolf);
        state.entities.set_pos(w, offset(pos, -6.0));
        let cow = stationary(&mut state, "cow", offset(pos, -1.8));
        let husk = spawn(&mut state, "husk", offset(pos, 1.0));
        let player_hp = health(&state, player);
        let cow_hp = health(&state, cow);
        let swing = [attack(cow)];
        run_tick(&mut state, if simultaneous { &swing } else { &[] });
        assert!(
            health(&state, player) < player_hp,
            "real hostile attack must land"
        );
        let after = health(&state, cow);
        assert_eq!(after < cow_hp, simultaneous);
        expect_bite(&mut state, wolf, husk);
        assert_eq!(
            health(&state, cow),
            after,
            "guard the owner before assisting"
        );
    }
}

#[test]
fn wolves_hunt_skeletons_but_only_wild_wolves_choose_sheep() {
    for (tamed, sheep_only) in [(true, false), (false, false), (false, true)] {
        let (mut state, player, pos) = scene();
        let wolf = if tamed {
            dog(&mut state, player, offset(pos, -1.5), true)
        } else {
            spawn(&mut state, "wolf", offset(pos, -1.5))
        };
        let sheep = tamed.then(|| stationary(&mut state, "sheep", offset(pos, 1.0)));
        let species = if sheep_only { "sheep" } else { "skeleton" };
        let target = stationary(&mut state, species, offset(pos, 5.0));
        let player_hp = health(&state, player);
        let sheep_hp = sheep.map(|id| health(&state, id));
        expect_bite(&mut state, wolf, target);
        assert_eq!(health(&state, player), player_hp, "no generic player aggro");
        if tamed {
            assert_eq!(sheep.map(|id| health(&state, id)), sheep_hp);
        }
    }
}

#[test]
fn pending_owner_defense_expires_while_sitting() {
    for wait in [20, 110] {
        let (mut state, player, pos) = scene();
        let wolf = dog(&mut state, player, offset(pos, -1.5), false);
        let husk = spawn(&mut state, "husk", offset(pos, 1.0));
        let player_hp = health(&state, player);
        run_tick(&mut state, &[]);
        assert!(health(&state, player) < player_hp);
        let h = slot(&state, husk);
        state.entities.row_mut(h).controls.no_ai = true;
        state.entities.set_pos(h, offset(pos, 5.0));
        let hp = health(&state, husk);
        for _ in 0..wait {
            run_tick(&mut state, &[]);
        }
        assert_eq!(health(&state, husk), hp);
        assert!(state.entities.row(slot(&state, wolf)).entity_life.sitting);
        run_tick(&mut state, &[use_entity(wolf)]);
        assert!(!state.entities.row(slot(&state, wolf)).entity_life.sitting);
        if wait == 20 {
            expect_bite(&mut state, wolf, husk);
        } else {
            for _ in 0..60 {
                run_tick(&mut state, &[]);
            }
            assert_eq!(health(&state, husk), hp);
        }
    }
}

#[test]
fn hurting_a_wild_wolf_causes_retaliation_not_passive_flight() {
    let (mut state, player, pos) = scene();
    let wolf = spawn(&mut state, "wolf", offset(pos, 2.0));
    let full = health(&state, wolf);
    run_tick(&mut state, &[attack(wolf)]);
    assert!(health(&state, wolf) < full);
    let p = slot(&state, player);
    state.entities.set_pos(p, offset(pos, -4.0));
    expect_bite(&mut state, wolf, player);
}

#[test]
fn a_wild_wolf_picks_prey_before_a_nearer_skeleton_then_reacquires() {
    let (mut state, _, pos) = scene();
    let wolf = spawn(&mut state, "wolf", pos);
    let skeleton = stationary(&mut state, "skeleton", offset(pos, -4.0));
    let sheep = stationary(&mut state, "sheep", offset(pos, 5.0));
    let full = health(&state, skeleton);
    expect_bite(&mut state, wolf, sheep);
    for _ in 0..60 {
        run_tick(&mut state, &[]);
        if state.entities.slot_of(sheep).is_none() {
            break;
        }
    }
    assert!(state.entities.slot_of(sheep).is_none());
    assert_eq!(health(&state, skeleton), full);
    expect_bite(&mut state, wolf, skeleton);
}

#[test]
fn a_sit_order_stops_a_skeleton_chase_until_released() {
    let (mut state, player, pos) = scene();
    let wolf = dog(&mut state, player, pos, true);
    let stray = stationary(&mut state, "stray", offset(pos, 7.0));
    for _ in 0..12 {
        run_tick(&mut state, &[]);
        if state.hostile.targets.contains_key(&wolf) {
            break;
        }
    }
    assert_eq!(state.hostile.targets[&wolf].id, stray);
    run_tick(&mut state, &[use_entity(wolf)]);
    let at = slot(&state, wolf);
    assert!(state.entities.row(at).entity_life.sitting);
    let seated = state.entities.pos(at);
    let full = health(&state, stray);
    for _ in 0..60 {
        run_tick(&mut state, &[]);
    }
    assert_eq!(state.entities.pos(at), seated);
    assert_eq!(health(&state, stray), full);
    run_tick(&mut state, &[use_entity(wolf)]);
    expect_bite(&mut state, wolf, stray);
}

#[test]
fn own_pack_never_bites_the_owner_a_sibling_or_a_creeper() {
    let (mut state, player, pos) = scene();
    let guard = dog(&mut state, player, offset(pos, -1.5), true);
    let pet = dog(&mut state, player, offset(pos, 1.5), false);
    let full = health(&state, pet);
    let owner_hp = health(&state, player);
    run_tick(&mut state, &[attack(pet)]);
    let pet_hp = health(&state, pet);
    assert!(pet_hp < full);
    assert!(!state.entities.row(slot(&state, pet)).entity_life.sitting);
    for _ in 0..40 {
        run_tick(&mut state, &[]);
    }
    assert_eq!(health(&state, pet), pet_hp);
    assert_eq!(health(&state, player), owner_hp);
    let creeper = stationary(&mut state, "creeper", offset(pos, 2.0));
    let full = health(&state, creeper);
    run_tick(&mut state, &[attack(creeper)]);
    let hit = health(&state, creeper);
    assert!(hit < full);
    for _ in 0..60 {
        run_tick(&mut state, &[]);
        for wolf in [pet, guard] {
            assert!(!state.hostile.targets.contains_key(&wolf));
        }
    }
    assert_eq!(health(&state, creeper), hit);
}

#[test]
fn a_rejected_swing_does_not_set_an_assist_target() {
    let (mut state, player, pos) = scene();
    let wolf = dog(&mut state, player, pos, true);
    // The server includes a three-block prediction margin and measures to
    // the near face of the sheep's box, not its centre.
    let sheep = stationary(&mut state, "sheep", offset(pos, 8.0));
    let full = health(&state, sheep);
    run_tick(&mut state, &[attack(sheep)]);
    assert_eq!(health(&state, sheep), full, "the owner's swing must miss");
    for _ in 0..65 {
        run_tick(&mut state, &[]);
    }
    assert_eq!(health(&state, sheep), full);
    assert!(!state.hostile.targets.contains_key(&wolf));
    let at = slot(&state, sheep);
    state.entities.set_pos(at, offset(pos, 2.0));
    let w = slot(&state, wolf);
    state.entities.set_pos(w, offset(pos, -4.0));
    let (out, _, _) = run_tick(&mut state, &[attack(sheep)]);
    assert!(health(&state, sheep) < full);
    assert!(out.changes.entity_events.iter().any(|event| {
        matches!(event, EntityEvent::Damage { entity, cause: Some(id), .. }
            if *entity == sheep && *id == player)
    }));
    expect_bite(&mut state, wolf, sheep);
}

#[test]
fn an_alliance_formed_during_pursuit_protects_the_player() {
    let (mut state, player, pos) = scene();
    let wolf = dog(&mut state, player, offset(pos, -2.0), true);
    run_tick(
        &mut state,
        &[PlayerInput::Join {
            connection: ConnectionId(2),
            uuid: uuid::Uuid::from_u128(42),
            name: "other".into(),
            permission_level: 0,
        }],
    );
    let other = state.connections.entity_of(ConnectionId(2)).unwrap();
    let at = slot(&state, other);
    state.entities.set_pos(at, offset(pos, 2.0));
    state.entities.row_mut(at).protected_until = 0;
    state.players.get_mut(&other).unwrap().vitals.food = 17;
    let full = health(&state, other);
    run_tick(&mut state, &[attack(other)]);
    let punched = health(&state, other);
    assert!(punched < full);
    run_tick(&mut state, &[]);
    assert_eq!(state.hostile.targets[&wolf].id, other);
    for (executor, action) in [(player, "add"), (player, "join"), (other, "join")] {
        let command =
            crate::scoreboard::ScoreboardCommand::parse("team", &[action, "pack"]).unwrap();
        crate::scoreboard::execute(&mut state, executor, &command);
    }
    let allies = &state.scoreboard.teams["pack"].members;
    assert!(allies.contains("target") && allies.contains("other"));
    for _ in 0..60 {
        run_tick(&mut state, &[]);
    }
    assert!(!state.hostile.targets.contains_key(&wolf));
    assert_eq!(health(&state, other), punched);
}
