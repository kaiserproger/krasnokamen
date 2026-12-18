use super::reactions::nether;
use super::*;
use crate::boundary::PlayerInput;
use crate::crafter::tests::block;
use mc_domain::ConnectionId;

// The 26.3 Java course translated to one active chunk. The player stays protected
// until the end of the observation, then takes real damage if the stop was legal.
fn chase(lane: &str, rise: f64) {
    let (mut state, player) = nether();
    let brick = block(&state, "nether_bricks", &[]);
    let blocked = matches!(lane, "narrow" | "low");
    let floor = if rise == 0.5 {
        block(&state, "nether_brick_slab", &[("type", "bottom")])
    } else {
        brick
    };
    for x in 0..16 {
        for z in 6..=10 {
            state.world.set_block(x, 200, z, brick);
            state.world.set_block(x, 205, z, brick);
            if x == 0
                || x == 15
                || z == 6
                || z == 10
                || (lane == "narrow" && (7..=8).contains(&x) && z != 8)
            {
                for y in 201..205 {
                    state.world.set_block(x, y, z, brick);
                }
            } else if lane == "low" && (7..=8).contains(&x) {
                for y in 202..205 {
                    state.world.set_block(x, y, z, brick);
                }
            } else if rise > 0.0 && x >= 7 {
                state.world.set_block(x, 201, z, floor);
            }
        }
    }
    state.world.fold_overlay();
    let target = state.entities.slot_of(player).unwrap();
    let goal = [14.5, 201.0 + rise, 8.5];
    state.entities.set_pos(target, goal);
    state.entities.row_mut(target).protected_until = state.tick + 145;
    let mob = spawn(&mut state, "hoglin", [2.5, 201.0, 8.5]);
    let slot = state.entities.slot_of(mob).unwrap();
    let health = state.players[&player].vitals.health;
    let mut tail = None;
    for tick in 1..=144 {
        run_tick(&mut state, &[]);
        let pos = state.entities.pos(slot);
        if blocked {
            assert!(pos[0] + state.entities.body(slot).half_width <= 7.000001);
        }
        if tick >= 108 && lane != "low" {
            assert_eq!(pos, *tail.get_or_insert(pos), "unstable stop on {lane}");
        }
    }
    assert_eq!(state.entities.pos(target), goal);
    let [x, y, z] = state.entities.pos(slot);
    let dx = goal[0] - x;
    eprintln!("hoglin {lane}: stop={x},{y},{z} gap={dx}");
    assert_eq!(y, goal[1]);
    if lane == "narrow" {
        assert!(x > 4.5, "no approach to the opening");
    } else if !blocked {
        let gap =
            dx - state.entities.body(slot).half_width - state.entities.body(target).half_width;
        assert!(
            (0.0..mc_melee_range::DEFAULT_ATTACK_REACH).contains(&gap),
            "{lane}: distance between faces {gap}"
        );
    }
    state.entities.row_mut(target).protected_until = 0;
    for _ in 0..41 {
        run_tick(&mut state, &[]);
        if state.players[&player].vitals.health < health {
            break;
        }
    }
    assert_eq!(state.players[&player].vitals.health < health, !blocked);
}

#[test]
fn wide() {
    chase("wide", 0.0);
}

#[test]
fn step() {
    chase("step", 1.0);
}

#[test]
fn slab() {
    chase("slab", 0.5);
}

#[test]
fn narrow() {
    chase("narrow", 0.0);
}

#[test]
fn low_ceiling() {
    chase("low", 0.0);
}

#[test]
fn first_hit_uses_both_horizontal_axes_and_the_current_player_pose() {
    for ([dx, dy, dz], crouch, hit) in [
        ([1.82, 0.0, 1.82], false, true),
        ([1.83, 0.0, 0.0], false, false),
        ([1.2, 1.5, 0.0], false, true),
        ([1.2, 1.5, 0.0], true, false),
    ] {
        let (mut state, player) = nether();
        if crouch {
            run_tick(
                &mut state,
                &[PlayerInput::Sneak {
                    connection: ConnectionId(1),
                    sneaking: true,
                }],
            );
        }
        let health = state.players[&player].vitals.health;
        spawn(&mut state, "hoglin", [8.5 + dx, 201.0 + dy, 10.5 + dz]);
        run_tick(&mut state, &[]);
        assert_eq!(
            state.players[&player].vitals.health < health,
            hit,
            "{dx} {dy} {dz} crouch={crouch}"
        );
    }
}

fn trace_hoglin_hits(baby: bool, player_target: bool, interval: u32) -> Vec<(u32, f32)> {
    let (mut state, player) = nether();
    state.difficulty = if baby {
        mc_survival::Difficulty::Hard
    } else {
        mc_survival::Difficulty::Easy
    };
    state
        .gamerules
        .insert("natural_health_regeneration".into(), "false".into());
    let target_at = [8.5, 201.0, 10.5];
    let hoglin_at = [7.2, 201.0, 10.5];
    let target = if player_target {
        player
    } else {
        let player_slot = state.entities.slot_of(player).unwrap();
        state.entities.set_pos(player_slot, [14.5, 201.0, 14.5]);
        let villager = spawn(&mut state, "villager", target_at);
        let slot = state.entities.slot_of(villager).unwrap();
        state.entities.row_mut(slot).controls.no_ai = true;
        villager
    };
    let hoglin = spawn(&mut state, "hoglin", hoglin_at);
    if baby {
        crate::entity_life::make_child(&mut state, hoglin);
    }
    let attacker = state.entities.slot_of(hoglin).unwrap();
    let victim = state.entities.slot_of(target).unwrap();
    if !player_target {
        // Exercise the same swing on an already acquired living target.
        crate::hostile::retaliate(&mut state, attacker, target);
    }
    let health = |state: &TickState| {
        if player_target {
            state.players[&target].vitals.health
        } else {
            state.entities.row(victim).health
        }
    };
    let mut previous = health(&state);
    let mut hits = Vec::new();
    for tick in 1..=1 + interval {
        // Hold contact constant to measure recovery, not knockback and reapproach.
        for (slot, at) in [(attacker, hoglin_at), (victim, target_at)] {
            state.entities.set_pos(slot, at);
            state.entities.set_vel(slot, [0.0; 3]);
            state.entities.set_ground(slot, true);
        }
        run_tick(&mut state, &[]);
        let current = health(&state);
        if current < previous {
            hits.push((tick, previous - current));
        }
        previous = current;
    }
    hits
}

#[test]
fn swings_use_stock_age_timing_and_damage() {
    // Java 26.3 combat memories last 40/15 ticks; the next brain tick
    // clears the memory. Health changes are therefore 41/16 ticks apart.
    let cases = [
        (false, true, 41),
        (false, false, 41),
        (true, true, 16),
        (true, false, 16),
    ];
    let traces = cases.map(|(baby, player, interval)| trace_hoglin_hits(baby, player, interval));
    eprintln!("hoglin hits (adult player, adult mob, baby player, baby mob): {traces:?}");
    for ((baby, player, interval), hits) in cases.into_iter().zip(traces) {
        assert_eq!(
            hits.iter().map(|&(tick, _)| tick).collect::<Vec<_>>(),
            [1, 1 + interval],
            "baby={baby}, player={player}, hits={hits:?}"
        );
        for (_, amount) in hits {
            let legal = match (baby, player) {
                (true, true) => amount == 0.75,
                (true, false) => amount == 0.5,
                (false, true) => (2.5..=5.0).contains(&amount) && (amount * 2.0).fract() == 0.0,
                (false, false) => (3.0..=8.0).contains(&amount) && amount.fract() == 0.0,
            };
            assert!(legal, "baby={baby}, player={player}, amount={amount}");
        }
    }
}

#[test]
fn corner_occludes_a_target_inside_the_attack_box() {
    let (mut state, player) = nether();
    let mob = spawn(&mut state, "hoglin", [7.25, 201.0, 9.0]);
    let slot = state.entities.slot_of(mob).unwrap();
    state
        .world
        .set_block(8, 202, 9, state.registry.states.stone);
    crate::hostile::retaliate(&mut state, slot, player);
    let health = state.players[&player].vitals.health;
    run_tick(&mut state, &[]);
    assert_eq!(state.players[&player].vitals.health, health);
    state.world.set_block(8, 202, 9, state.registry.states.air);
    run_tick(&mut state, &[]);
    assert!(state.players[&player].vitals.health < health);
}
