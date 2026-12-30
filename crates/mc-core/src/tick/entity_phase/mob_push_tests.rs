//! Compare actual tick output with the 26.3 dedicated-server contact cases.
use super::*;

fn spawn(state: &mut TickState, name: &str, x: f64, z: f64) -> EntityId {
    let kind = state
        .registry
        .entity_types
        .id_of(&mc_data::Identifier::parse(name).unwrap())
        .unwrap();
    let id = state.spawn_mob(kind, [x, 144.0, z], 10.0);
    state
        .entities
        .set_ground(state.entities.slot_of(id).unwrap(), true);
    id
}

// The stock controls use movement_speed=0, not NoAI: travel still integrates
// the push but a random stroll cannot masquerade as separation.
fn quiet(state: &mut TickState, ids: &[EntityId]) {
    for &id in ids {
        let slot = state.entities.slot_of(id).unwrap();
        state.entities.row_mut(slot).speed = 0.0;
    }
}

fn frame<const N: usize>(state: &mut TickState, ids: [EntityId; N], t: i32) -> [[f64; 3]; N] {
    let (out, _, _) = run_tick(state, &[]);
    ids.map(|id| {
        let view = out.snapshot.entities.get(id).unwrap();
        let body = state.entities.body(state.entities.slot_of(id).unwrap());
        if matches!(t, -40 | 0..=6 | 8 | 12 | 20 | 40) {
            let [x, y, z] = view.position;
            let w = body.half_width;
            let bbox = [x - w, y, z - w, x + w, y + body.height, z + w];
            let vel = view.velocity.map(|v| v * mc_physics::TICK_SECONDS);
            eprintln!("t={t} id={} bbox={bbox:?} vel_tick={vel:?}", id.0);
        }
        view.position
    })
}

#[test]
fn cows_follow_wheat_then_disperse_on_open_ground() {
    let (mut state, first, actor) = field(false);
    let ids = [
        state.entities.body(first).id,
        spawn(&mut state, "minecraft:cow", 9.53, 8.5),
        spawn(&mut state, "minecraft:cow", 10.56, 8.5),
    ];
    let width = state.entities.body(first).half_width * 2.0;
    hold(&mut state, actor, "minecraft:wheat");
    // Release during contact, not at an arbitrary tick when the push may
    // already have separated the herd.
    let release = (1..=60)
        .find_map(|step| {
            let p = frame(&mut state, ids, -step);
            (p.iter().all(|at| at[0] > 11.0)
                && p.windows(2).any(|w| (w[0][0] - w[1][0]).abs() < width))
            .then_some(p)
        })
        .expect("wheat must draw the cows together");
    eprintln!("t=0 release={release:?}");
    hold(&mut state, actor, "minecraft:carrot");
    for t in 1..=20 {
        let p = frame(&mut state, ids, t);
        if t >= 12 {
            assert!(
                p.windows(2).all(|w| w[1][0] - w[0][0] >= width),
                "t={t}: {p:?}"
            );
        }
    }
}

#[test]
fn open_contact_pushes_gradually_but_has_no_axis_at_coincidence() {
    let (mut state, first, _) = field(false);
    let ids = [
        state.entities.body(first).id,
        spawn(&mut state, "minecraft:cow", 8.75, 8.5),
        spawn(&mut state, "minecraft:cow", 8.5, 4.5),
        spawn(&mut state, "minecraft:cow", 8.5, 4.5),
        spawn(&mut state, "minecraft:cow", 8.5, 12.5),
        spawn(&mut state, "minecraft:cow", 8.505, 12.5),
    ];
    quiet(&mut state, &ids);
    let width = state.entities.body(first).half_width * 2.0;
    for t in 1..=40 {
        let [a, b, c, d, e, f] = frame(&mut state, ids, t);
        assert_eq!(c, [8.5, 144.0, 4.5]);
        assert_eq!(c, d);
        assert_eq!(e, [8.5, 144.0, 12.5]);
        assert_eq!(f, [8.505, 144.0, 12.5]);
        if t == 1 {
            assert!(b[0] - a[0] < width, "not an instant depenetration");
            // /data get Pos and Motion after one frozen-world step on 26.3.
            // Missing the later call, or counting either contact twice, changes
            // both the outgoing speeds and which cow moved on that first tick.
            let [va, vb] = [ids[0], ids[1]].map(|id| {
                state.entities.vel(state.entities.slot_of(id).unwrap())[0]
                    * mc_physics::TICK_SECONDS
            });
            assert!((a[0] - 8.5).abs() < 1e-6 && (b[0] - 8.775).abs() < 1e-6);
            assert!((va + 0.05122022).abs() < 1e-6 && (vb - 0.03987022).abs() < 1e-6);
        }
        if t == 4 {
            // Settled on stone: stock stores a downward -0.0784 even at rest.
            assert!((a[0] - 8.23982054).abs() < 1e-5 && (b[0] - 9.08377215).abs() < 1e-5);
        }
        if t == 12 {
            assert!((a[0] - 7.90539471).abs() < 1e-5 && (b[0] - 9.34566988).abs() < 1e-5);
        }
        if t == 40 {
            assert!(
                a[0] < 8.5 && b[0] > 8.75 && b[0] - a[0] >= width,
                "{a:?} {b:?}"
            );
            assert_eq!(state.entities.vel(first), [0.0; 3]);
        }
    }
}

#[test]
fn distant_range_deactivation_preserves_open_pair_order_and_pickup_delay() {
    let (mut state, first, _) = field(false);
    let item = spawn_item_entity(
        &mut state,
        [21.5, 130.0, 6.5],
        mc_data::ItemStack::new(1, 1),
    );
    let item = state.entities.slot_of(item).unwrap();
    state.entities.body_mut(item).pickup_delay = 20;
    // The first range contains a player and an item. The second goes idle
    // altogether. The last cow must still find its own write in either mode.
    for i in 0..PARALLEL_PREP_MIN {
        let x = 16.5 + (i % 16) as f64;
        let z = 0.5 + (i / 16 % 16) as f64;
        let y = 64.0 + 3.0 * (i / 256) as f64;
        let id = state.spawn_mob(state.registry.cow_type_id, [x, y, z], 10.0);
        let slot = state.entities.slot_of(id).unwrap();
        state.entities.row_mut(slot).controls.no_ai = true;
    }
    let last = spawn(&mut state, "minecraft:cow", 8.75, 8.5);
    let pair = [state.entities.body(first).id, last];
    quiet(&mut state, &pair);
    let last = state.entities.slot_of(last).unwrap();
    state.entities.set_vel(last, [0.0, -0.08, 0.0]);
    let frames = [(true, 19), (false, 19), (true, 18), (false, 18)];
    for (t, (wide, delay)) in frames.into_iter().enumerate() {
        let chunks = (0..=i32::from(wide))
            .map(|x| ChunkPos { x, z: 0 })
            .collect();
        state.world.set_active_chunks(chunks, state.tick + 1);
        run_entity_phase(&mut state, true);
        state.tick += 1;
        assert_eq!(state.entities.body(item).pickup_delay, delay);
        let [a, b] = [first, last].map(|slot| state.entities.pos(slot)[0]);
        if t == 0 {
            assert!((a - 8.5).abs() < 1e-6 && (b - 8.775).abs() < 1e-6);
            let [va, vb] =
                [first, last].map(|s| state.entities.vel(s)[0] * mc_physics::TICK_SECONDS);
            assert!((va + 0.05122022).abs() < 1e-6 && (vb - 0.03987022).abs() < 1e-6);
        } else if t == 3 {
            assert!((a - 8.23982054).abs() < 1e-5 && (b - 9.08377215).abs() < 1e-5);
        }
    }
}

#[test]
fn narrow_queue_spreads_but_lateral_pressure_does_not_choose_a_new_axis() {
    let (mut state, first, _) = field(false);
    for x in [7, 9, 11, 13] {
        for y in 144..147 {
            for z in 2..15 {
                state.world.set_block(x, y, z, state.registry.states.stone);
            }
        }
    }
    state.world.fold_overlay();
    state.entities.set_pos(first, [8.5, 144.0, 8.25]);
    let ids = [
        state.entities.body(first).id,
        spawn(&mut state, "minecraft:cow", 8.5, 8.5),
        spawn(&mut state, "minecraft:cow", 8.5, 8.75),
        spawn(&mut state, "minecraft:cow", 12.48, 8.5),
        spawn(&mut state, "minecraft:cow", 12.52, 8.5),
    ];
    quiet(&mut state, &ids);
    let w = state.entities.body(first).half_width;
    for t in 1..=40 {
        let [a, b, c, left, right] = frame(&mut state, ids, t);
        for [x, y, z] in [left, right] {
            assert!(x - w >= 12.0 && x + w <= 13.0);
            assert_eq!([y, z], [144.0, 8.5]);
        }
        if t == 40 {
            assert!(b[2] - a[2] >= 2.0 * w && c[2] - b[2] >= 2.0 * w);
            assert!(left[0] < 12.48 && right[0] > 12.52);
        }
    }
}

#[test]
fn occupied_mount_holds_its_passenger_and_pushes_an_unrelated_cow() {
    let (mut state, mount, _) = field(false);
    let rider = spawn(&mut state, "minecraft:pig", 8.5, 8.5);
    let passenger = state.entities.slot_of(rider).unwrap();
    let uuid = state.entities.row(passenger).uuid;
    state.entities.set_riders(mount, vec![uuid]);
    crate::mounts::sync_rider(&mut state, mount);
    let seat = state.entities.pos(passenger);
    let ids = [
        state.entities.body(mount).id,
        rider,
        spawn(&mut state, "minecraft:cow", 8.75, 8.5),
    ];
    quiet(&mut state, &ids);
    for t in 1..=20 {
        let [at, seated, free] = frame(&mut state, ids, t);
        assert_eq!(at, [8.5, 144.0, 8.5]);
        assert_eq!(seated, seat);
        assert_eq!(crate::mounts::vehicle(&state, rider), Some(mount));
        if t == 1 {
            // The occupied vehicle contributes once before the free cow
            // moves. The seated pig is not a second independent mover.
            assert!((free[0] - 8.775).abs() < 1e-6);
        }
        if t == 20 {
            assert!(free[0] - at[0] >= state.entities.body(mount).half_width * 2.0);
        }
    }
}

#[test]
fn team_rule_release_allows_a_pig_and_cow_to_separate_across_a_chunk_edge() {
    let (mut state, first, actor) = field(false);
    state.entities.set_pos(first, [15.875, 144.0, 4.5]);
    let ids = [
        state.entities.body(first).id,
        spawn(&mut state, "minecraft:pig", 16.125, 4.5),
    ];
    quiet(&mut state, &ids);
    let team = |state: &mut TickState, args: &[&str]| {
        let cmd = crate::scoreboard::ScoreboardCommand::parse("team", args).unwrap();
        let (message, result) = crate::scoreboard::execute(state, actor, &cmd);
        assert_ne!(
            result,
            crate::command_execution::CommandResult::Failed,
            "{message}"
        );
    };
    let member = state.entities.row(first).uuid.to_string();
    team(&mut state, &["add", "ghost"]);
    team(&mut state, &["join", "ghost", &member]);
    team(&mut state, &["modify", "ghost", "collisionRule", "never"]);
    for t in -4..=0 {
        let [a, b] = frame(&mut state, ids, t);
        assert_eq!([a[0], b[0]], [15.875, 16.125]);
    }
    team(&mut state, &["modify", "ghost", "collisionRule", "always"]);
    for t in 1..=12 {
        let [a, b] = frame(&mut state, ids, t);
        if t == 12 {
            assert!(a[0] < 15.875 && b[0] > 16.125 && b[0] - a[0] >= 0.9);
        }
    }
}

#[test]
fn fast_crossings_push_only_at_the_visited_endpoint_in_slot_order() {
    let (mut state, first, _) = field(false);
    state.entities.set_pos(first, [4.5, 144.0, 4.5]);
    let ids = [
        state.entities.body(first).id,
        spawn(&mut state, "minecraft:cow", 4.75, 4.5),
        spawn(&mut state, "minecraft:cow", 8.75, 4.5),
        spawn(&mut state, "minecraft:cow", 8.5, 12.5),
        spawn(&mut state, "minecraft:cow", 12.75, 12.5),
        spawn(&mut state, "minecraft:cow", 4.5, 8.5),
        spawn(&mut state, "minecraft:cow", 4.75, 8.5),
    ];
    quiet(&mut state, &ids);
    let [_, _, _, earlier, last, fixed, _] = ids.map(|id| state.entities.slot_of(id).unwrap());
    state.entities.row_mut(fixed).controls.no_ai = true;
    state.entities.set_horizontal_impulse(first, [80.0, 0.0]);
    state.entities.set_horizontal_impulse(last, [-80.0, 0.0]);

    let [a, old, later, b, arrived, still, free] = frame(&mut state, ids, 1);
    assert_eq!([a[0], old[0], b[0], arrived[0]], [8.5, 4.75, 8.5, 8.75]);
    assert!((later[0] - 8.775).abs() < 1e-6);
    // At the new endpoint both calls contribute, as in the open pair.
    let speed = state.entities.vel(first)[0] * mc_physics::TICK_SECONDS;
    assert!((speed - (4.0 * 0.546 - 0.05122022)).abs() < 1e-6);
    assert_eq!(still[0], 4.5);
    assert!(state.entities.vel(fixed)[0] < 0.0 && free[0] > 4.75);
    // The returning body was not at the endpoint on the earlier body's turn.
    // Its sole push remains in the published velocity until the next tick.
    let impulse = state.entities.horizontal_impulse(earlier)[0];
    assert!((impulse * mc_physics::TICK_SECONDS + 0.025).abs() < 1e-6);
    assert_eq!(state.entities.vel(earlier)[0], impulse);
    let next = frame(&mut state, ids, 2);
    assert!((next[3][0] - 8.475).abs() < 1e-6);
    assert_eq!(next[5], still);
}

#[test]
fn wake_between_worker_rows_keeps_first_drop_tick_and_dry_route() {
    let (mut state, first, actor) = field(false);
    state.day_time = 14_000;
    state.entities.set_pos(first, [4.5, 144.0, 4.5]);
    let second = spawn(&mut state, "minecraft:cow", 4.75, 4.5);
    let woken = state.entities.slot_of(second).unwrap();
    let pair = [state.entities.body(first).id, second];
    quiet(&mut state, &pair);
    state.entities.body_mut(woken).attack_cooldown = 9;

    // The next worker row must commit a search on this very tick. The
    // zombie can reach its target dry only via the bridge to its left.
    let zombie = spawn(&mut state, "minecraft:zombie", 6.75, 8.5);
    for x in 7..11 {
        for z in 1..=15 {
            if z != 6 {
                state
                    .world
                    .set_block(x, 143, z, state.registry.states.water);
            }
        }
    }
    state.world.fold_overlay();
    hold(&mut state, actor, "minecraft:stone");
    state.tick = (1..=160)
        .find(|&tick| !livestock::awake(second, tick, state.entities.rot(woken)))
        .unwrap();
    state.entities.prepare_motion_hints(&state.registry);
    let view = PrepView::of(&state);
    let mut fluid = crate::world::SectionMatchCache::default();
    fluid.reset(view.world);
    assert!(early_entity_rest(
        &view,
        woken,
        1,
        state.entity_phase_revision,
        true,
        false,
        &mut fluid,
    ));
    let connection = state.players[&actor].connection;
    let (out, _, _) = run_tick(
        &mut state,
        &[PlayerInput::DropSelected {
            connection,
            whole_stack: false,
        }],
    );
    let cow = out.snapshot.entities.get(second).unwrap();
    assert!((cow.position[0] - 4.775).abs() < 1e-6 && cow.velocity[0] > 0.0);
    assert_eq!(state.entities.body(woken).attack_cooldown, 8);
    let &[item] = out.changes.entities_spawned.as_slice() else {
        panic!("expected one Q drop");
    };
    let slot = state.entities.slot_of(item).unwrap();
    assert_eq!(state.entities.row(slot).age, 1);
    assert_eq!(state.entities.body(slot).pickup_delay, 39);
    assert_eq!(
        out.snapshot.entities.get(zombie).unwrap().position,
        [6.75, 144.0, 8.5]
    );
    for t in 2..=90 {
        let [pos] = frame(&mut state, [zombie], t);
        if t == 2 {
            assert!(pos[2] < 8.5, "missing first search: {pos:?}");
        }
        assert_eq!(pos[1], 144.0);
        if pos[0] >= 7.0 {
            assert_eq!(pos[2].floor(), 6.0, "wrong crossing: {pos:?}");
            return;
        }
    }
    panic!("zombie never reached the bridge");
}

#[test]
fn wide_slime_overhead_does_not_multiply_contacts_on_the_ground() {
    let (mut state, first, _) = field(false);
    let pair = [
        state.entities.body(first).id,
        spawn(&mut state, "minecraft:cow", 8.75, 8.5),
    ];
    quiet(&mut state, &pair);
    // All centres share a cell, but the search extends several cells in
    // every direction. Aliases must not make either cow push twice per call.
    let slime = spawn(&mut state, "minecraft:slime", 8.5, 8.5);
    let above = state.entities.slot_of(slime).unwrap();
    state.entities.set_pos(above, [8.5, 164.0, 8.5]);
    crate::entity_loot::set_size(&mut state, above, 32, true);
    let [a, b] = frame(&mut state, pair, 1);
    assert!(state.entities.body(above).half_width > 6.0);
    assert_eq!(a[0], 8.5);
    assert!((b[0] - 8.775).abs() < 1e-6);
    let speed = state.entities.vel(first)[0] * mc_physics::TICK_SECONDS;
    assert!((speed + 0.05122022).abs() < 1e-6);
}

#[test]
fn overhead_width_does_not_expand_ground_queries_but_still_pushes_at_ground_level() {
    let probe = |size, y| {
        let (mut state, first, _) = field(false);
        let ids = [
            state.entities.body(first).id,
            spawn(&mut state, "minecraft:cow", 8.75, 8.5),
        ];
        quiet(&mut state, &ids);
        let slime = spawn(&mut state, "minecraft:slime", 13.5, 8.5);
        let wide = state.entities.slot_of(slime).unwrap();
        state.entities.set_pos(wide, [13.5, y, 8.5]);
        crate::entity_loot::set_size(&mut state, wide, size, true);
        let positions = frame(&mut state, ids, 1);
        let velocity = state.entities.vel(first);
        (
            positions,
            velocity,
            state.entity_phase_scratch.pushes.candidates,
        )
    };
    let (pair, speed, small) = probe(1, 180.0);
    let (high_pair, high_speed, wide) = probe(32, 180.0);
    assert_eq!((high_pair, high_speed), (pair, speed));
    assert!(wide <= small, "overhead work: {small} -> {wide}");
    let (_, beside, _) = probe(32, 144.0);
    assert!(beside[0] < speed[0], "missing distant wide contact");
}

#[test]
fn distant_active_herd_has_local_work_and_does_not_wake_an_inactive_neighbour() {
    let (mut state, first, actor) = field(false);
    let force = crate::forceload::parse(&["add", "1024", "1024", "1055", "1055"]).unwrap();
    crate::forceload::execute(&mut state, actor, &force);
    let want = state.desired_chunks();
    state.world.ensure_blocking(&want);
    let cow = state.registry.cow_type_id;
    let mut add = |x, z| {
        let id = state.spawn_mob(cow, [x, 64.0, z], 10.0);
        let slot = state.entities.slot_of(id).unwrap();
        state.entities.set_ground(slot, true);
        state.entities.row_mut(slot).speed = 0.0;
        id
    };
    for x in 1024..1054 {
        for z in 1024..1056 {
            add(f64::from(x) + 0.5, f64::from(z) + 0.5);
        }
    }
    let far = [add(1055.2, 1026.5), add(1055.45, 1026.5)];
    let edge = [add(1055.875, 1040.5), add(1056.125, 1040.5)];
    let ids = [
        state.entities.body(first).id,
        spawn(&mut state, "minecraft:cow", 8.75, 8.5),
        far[0],
        far[1],
        edge[0],
        edge[1],
    ];
    quiet(&mut state, &ids[..2]);
    for t in 1..=5 {
        let [a, b, c, d, edge, frozen] = frame(&mut state, ids, t);
        assert!(state.world.is_active(65, 65) && !state.world.is_active(66, 65));
        assert_eq!([edge[0], frozen[0]], [1055.875, 1056.125]);
        let work = state.entity_phase_scratch.pushes.candidates;
        eprintln!("t={t} local candidates={work}");
        assert!(work < 32 * 1024, "nonlocal pair work: {work}");
        if t == 5 {
            assert!(b[0] - a[0] >= 0.9 && d[0] - c[0] >= 0.9);
        }
    }
}
