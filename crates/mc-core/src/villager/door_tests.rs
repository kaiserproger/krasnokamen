use super::*;

fn doorway(state: &mut TickState, material: &str) -> BlockPos {
    let door = BlockPos { x: 8, y: 201, z: 8 };
    for x in 0..16 {
        for y in 201..205 {
            if x != door.x {
                state.world.set_block(x, y, 8, state.registry.states.stone);
            }
        }
    }
    for (y, half) in [(201, "lower"), (202, "upper")] {
        let id = block(
            state,
            material,
            &[("half", half), ("facing", "north"), ("open", "false")],
        );
        state.world.set_block(8, y, 8, id);
    }
    state.world.fold_overlay();
    door
}

fn door_open(state: &TickState, pos: BlockPos) -> bool {
    let id = state.world.block_at(pos.x, pos.y, pos.z).unwrap();
    state
        .registry
        .blocks
        .by_id(mc_world::BlockStateId(id))
        .unwrap()
        .properties
        .iter()
        .any(|(key, value)| key == "open" && value == "true")
}

/// The doorway route from (8.5, 201, 6.5) to z = 10 exists exactly when the
/// villager profile may open `material`; generic NPC routes never assume it.
fn assert_door_route(materials: &[&str], expected: bool) {
    for material in materials {
        let mut state = test_state();
        doorway(&mut state, material);
        let mut cache = RouteScratch::default();
        let mut path = Vec::new();
        state.tick_budget.reset(state.tick);
        assert_eq!(
            find_path(
                &mut state,
                &mut cache,
                [8.5, 201.0, 6.5],
                BlockPos {
                    x: 8,
                    y: 201,
                    z: 10
                },
                0.3,
                1.95,
                &mut path
            ),
            expected,
            "{material}"
        );
        if expected {
            assert!(path.contains(&BlockPos { x: 8, y: 201, z: 8 }));
            state.tick_budget.reset(state.tick + 1);
            assert!(
                !find_path_exact(
                    &mut state,
                    &mut cache,
                    [8.5, 201.0, 6.5],
                    BlockPos {
                        x: 8,
                        y: 201,
                        z: 10
                    },
                    0.3,
                    1.95,
                    &mut path
                ),
                "generic NPC routes must not assume the villager's door interaction"
            );
        }
    }
}

// A rejected search still owes the same closest prefix and node charges as
// a fresh graph with no terrain memo at all.
fn brain_route(
    state: &TickState,
    cache: &mut RouteScratch,
    target: BlockPos,
    (width, height, doors): (f64, f64, bool),
) -> bool {
    let search = |cache: &mut RouteScratch| {
        let mut budget = crate::tick_budget::Budget::default();
        let mut ctx = navigation::RouteCtx {
            world: &state.world,
            registry: &state.registry,
            dimension: state.dimension,
            consumer: Consumer::Brain,
            budget: &mut budget,
        };
        assert!(ctx.admit());
        let mut path = Vec::new();
        let found = navigation::find_path_limited_ctx(
            &mut ctx,
            cache,
            [8.5, 201.0, 6.5],
            target,
            width,
            height,
            &mut path,
            navigation::Goal::Exact,
            48,
            16,
            doors,
            usize::MAX,
        );
        let left = ctx
            .budget
            .allowance(ctx.dimension, ctx.consumer, Kind::PathNode);
        assert!(left > 0, "an exhausted search is not a complete rejection");
        (found, path, cache.nodes.len(), left)
    };
    let actual = search(cache);
    let mut oracle = RouteScratch::default();
    oracle.disable_standing_memo = true;
    assert_eq!(actual, search(&mut oracle));
    actual.0
}

#[test]
fn brain_routes_recheck_body_door_and_unfolded_edits() {
    let mut state = test_state();
    let door = doorway(&mut state, "minecraft:oak_door");
    let target = BlockPos { z: 10, ..door };
    let mut cache = RouteScratch::default();
    cache.set_brain_floor_batch(true);
    let mut reaches = |state: &TickState, body| brain_route(state, &mut cache, target, body);
    let adult = (0.3, 1.95, true);
    let no_open = (0.3, 1.95, false);
    assert!(reaches(&state, adult));
    assert!(!reaches(&state, no_open));
    assert!(reaches(&state, adult));
    assert!(!reaches(&state, (0.51, 1.95, true)));
    assert!(reaches(&state, adult));
    assert!(!reaches(&state, no_open));
    let toggled = mc_placement::use_block(&state.registry.blocks, door, 0.0, &|p| {
        state.world.block_at(p.x, p.y, p.z)
    })
    .unwrap();
    for (p, id) in toggled {
        state.world.set_block(p.x, p.y, p.z, id);
    }
    assert!(reaches(&state, no_open));

    let (air, stone) = (state.registry.states.air, state.registry.states.stone);
    let water = block(&state, "minecraft:water", &[]);
    state.world.set_block(8, 201, 8, air);
    state.world.set_block(8, 202, 8, stone);
    state.world.fold_overlay();
    assert!(reaches(&state, (0.15, 0.975, true)));
    assert!(!reaches(&state, (0.15, 1.95, true)));
    assert!(!reaches(&state, adult));

    // The overlay stays nonempty and the committed revision stays unchanged.
    let revision = state.world.revision_now();
    state.world.set_block(8, 202, 8, air);
    assert!(reaches(&state, adult));
    state.world.set_block(8, 201, 8, water);
    assert!(reaches(&state, adult));
    state.world.set_block(8, 202, 8, water);
    assert!(!reaches(&state, adult));
    state.world.set_block(8, 202, 8, air);
    assert!(reaches(&state, adult));
    // Cancelling the writes before fold must not retain the sampled opening.
    state.world.set_block(8, 201, 8, air);
    state.world.set_block(8, 202, 8, stone);
    state.world.fold_overlay();
    assert_eq!(revision, state.world.revision_now());
    assert!(!reaches(&state, adult));

    state.world.set_block(8, 202, 8, air);
    state.world.fold_overlay();
    assert!(reaches(&state, adult));
    for y in 197..=200 {
        state.world.set_block(8, y, 8, air);
    }
    state.world.fold_overlay();
    assert!(!reaches(&state, adult));
    // Only a swimmer can stand on the surface of a two-deep ford.
    state.world.set_block(8, 200, 8, water);
    state.world.set_block(8, 201, 8, water);
    state.world.fold_overlay();
    assert!(reaches(&state, adult));
    assert!(!reaches(&state, no_open));
    assert!(reaches(&state, adult));
    let slab = block(&state, "minecraft:stone_slab", &[("type", "bottom")]);
    let stairs = block(&state, "minecraft:stone_stairs", &[("facing", "east")]);
    state.world.set_block(8, 201, 8, air);
    state.world.set_block(8, 200, 8, slab);
    state.world.set_block(8, 200, 9, stairs);
    state.world.fold_overlay();
    assert!(reaches(&state, adult));
    assert!(reaches(&state, adult));
}

#[test]
fn brain_routes_recheck_a_wide_body_crossing_a_lost_chunk_boundary() {
    // Only the origin simulates. Keep the margin's seam open to the sky,
    // just as an absent neighbour is for lighting. Otherwise the light under
    // the deck changes on eviction and masks the membership-only fence.
    let mut state = brain_benchmark_state(0, 0);
    let origin = ChunkPos { x: 0, z: 0 };
    let east = ChunkPos { x: 1, z: 0 };
    state
        .world
        .ensure_blocking(&FxHashMap::from_iter([(origin, 0), (east, 0)]));
    activate_fixture_chunks(&mut state, [origin]);
    for z in 0..16 {
        state.world.set_block(16, 200, z, state.registry.states.air);
    }
    state.world.fold_overlay();
    assert!(state.world.has_chunk(1, 0) && !state.world.is_active(1, 0));
    let mut cache = RouteScratch::default();
    cache.set_brain_floor_batch(true);
    let target = BlockPos {
        x: 15,
        y: 201,
        z: 6,
    };
    let wide = (0.51, 1.95, true);
    assert!(brain_route(&state, &mut cache, target, wide));
    let revision = state.world.revision_now();
    let active = state.world.active_revision();
    state.world.reject_resident(east, "lost neighbour".into());
    assert_eq!(state.world.revision_now(), revision);
    assert_ne!(state.world.active_revision(), active);
    assert!(!brain_route(&state, &mut cache, target, wide));
    assert!(brain_route(&state, &mut cache, target, (0.3, 1.95, true)));
}

#[test]
fn brain_routes_after_waking_do_not_escape_to_another_world() {
    let mut state = test_state();
    let mut other = test_state();
    let door = doorway(&mut state, "minecraft:oak_door");
    doorway(&mut other, "minecraft:oak_door");
    // Keep the crossing identical: a different door can reject the route
    // even with stale floors. Block only the target's headroom, folding
    // the stone with the bed and bell so both worlds have the same revision.
    other
        .world
        .set_block(8, 202, 10, other.registry.states.stone);
    for world in [&mut state, &mut other] {
        bed(world, 7, 3);
        let bell = block(world, "minecraft:bell", &[]);
        world.world.set_block(8, 201, 13, bell);
        world.world.fold_overlay();
    }
    let slot = villager(&mut state, [8.5, 201.0, 3.5]);
    let v = state.entities.row_mut(slot).villager.as_mut().unwrap();
    v.home = Some(BlockPos { x: 7, y: 201, z: 3 });
    v.meeting_point = Some(BlockPos { z: 13, ..door });
    state.day_time = 13000;
    step(&mut state);
    assert!(state.entities.row(slot).villager.as_ref().unwrap().sleeping);
    state.day_time = 9600;
    step(&mut state);
    let v = state.entities.row(slot).villager.as_ref().unwrap();
    assert!(!v.sleeping && v.navigation_path.contains(&door));
    let body = state.entities.body(slot);
    let profile = (body.half_width, body.height, true);
    assert_eq!(state.world.revision_now(), other.world.revision_now());
    assert_eq!(state.world.active_revision(), other.world.active_revision());
    let target = BlockPos { z: 10, ..door };
    let mut cache = std::mem::take(&mut state.route_scratch);
    assert!(brain_route(&state, &mut cache, target, profile));
    assert!(!brain_route(&other, &mut cache, target, profile));

    // Even an empty resident pass must end sharing before returning scratch.
    other.route_scratch.set_brain_floor_batch(true);
    tick(&mut other, &mut ChangeSet::default());
    let mut cache = std::mem::take(&mut other.route_scratch);
    assert!(!brain_route(&other, &mut cache, target, profile));
    assert!(brain_route(&state, &mut cache, target, profile));
}

#[test]
fn shared_bell_approach_preserves_admission_motion_and_node_charges() {
    let mut cached = control_state();
    let mut plain = control_state();
    plain.route_scratch.disable_standing_memo = true;
    let setup = |state: &mut TickState| {
        let door = doorway(state, "minecraft:oak_door");
        // MEET stops within six taxicab steps. Extend the right jamb so
        // neither resident can turn into that radius on the first exit cell.
        for y in 201..205 {
            state.world.set_block(9, y, 9, state.registry.states.stone);
        }
        let bell = BlockPos {
            x: 11,
            y: 201,
            z: 14,
        };
        let id = block(state, "minecraft:bell", &[]);
        state.world.set_block(bell.x, bell.y, bell.z, id);
        state.world.fold_overlay();
        state.day_time = 9600;
        state.villager_pois.execution_trace = Some(ExecutionTrace::default());
        let slots = [7.5, 9.5].map(|x| {
            let slot = villager(state, [x, 201.0, 3.5]);
            state.entities.set_ground(slot, true);
            let v = state.entities.row_mut(slot).villager.as_mut().unwrap();
            v.meeting_point = Some(bell);
            slot
        });
        (door, slots)
    };
    fn execution(state: &TickState) -> &[EntityId] {
        let trace = state.villager_pois.execution_trace.as_ref().unwrap();
        assert_eq!(trace.actual, trace.expected);
        &trace.actual
    }
    let (door, slots) = setup(&mut cached);
    assert_eq!(setup(&mut plain), (door, slots));
    let mut crossed = [false; 2];
    let mut routed_together = false;
    let mut opened = false;
    for _ in 0..100 {
        let (a, _, _) = crate::tick::run_tick(&mut cached, &[]);
        let (b, _, _) = crate::tick::run_tick(&mut plain, &[]);
        assert_eq!(a.changes.blocks, b.changes.blocks);
        assert_eq!(cached.villager_pois.selected, plain.villager_pois.selected);
        assert_eq!(execution(&cached), execution(&plain));
        for kind in [Kind::Decision, Kind::PathNode] {
            assert_eq!(
                cached.tick_budget.remaining(kind),
                plain.tick_budget.remaining(kind)
            );
        }
        opened |= door_open(&cached, door);
        let mut via_door = 0;
        for (i, slot) in slots.into_iter().enumerate() {
            let v = cached.entities.row(slot).villager.as_ref().unwrap();
            let reference = plain.entities.row(slot).villager.as_ref().unwrap();
            assert_eq!(v.activity, reference.activity);
            assert_eq!(v.navigation_target, reference.navigation_target);
            assert_eq!(v.navigation_path, reference.navigation_path);
            assert_eq!(
                v.navigation_search_failed,
                reference.navigation_search_failed
            );
            assert_eq!(cached.entities.pos(slot), plain.entities.pos(slot));
            assert_eq!(cached.entities.vel(slot), plain.entities.vel(slot));
            via_door += usize::from(v.navigation_path.contains(&door));
            crossed[i] |= cached.entities.pos(slot)[2] > 9.5;
        }
        routed_together |= via_door == slots.len();
    }
    assert!(
        routed_together,
        "both approaches must route through the door"
    );
    assert!(opened, "the closed door must be operated by a resident");
    assert_eq!(crossed, [true; 2], "both residents must pass the door");
}

/// Exercise actual A*, both door interactions, and the normal collision
/// integrator. No position writes or edits to the crossing during the walk.
fn walk_step(state: &mut TickState, cache: &mut PoiCache, slot: EntitySlot, goal: BlockPos) {
    let before = state.entities.pos(slot);
    let mut v = state.entities.row_mut(slot).villager.take().unwrap();
    let mut changes = ChangeSet::default();
    crate::villager::doors::interact(state, slot, &mut v, &mut changes);
    move_to(state, cache, slot, &mut v, Some(goal), true);
    crate::villager::doors::interact(state, slot, &mut v, &mut changes);
    state.entities.row_mut(slot).villager = Some(v);
    assert_walk(state, slot, before);
}

fn assert_walk(state: &TickState, slot: EntitySlot, before: [f64; 3]) {
    let p = state.entities.pos(slot);
    let body = state.entities.body(slot);
    assert!(
        distance(before, p) <= 0.151 * 0.151,
        "non-walk step {before:?} -> {p:?}"
    );
    assert!(
        navigation::clear_body(
            &state.world,
            &state.registry,
            p,
            body.half_width,
            body.height
        ),
        "body intersects a real block at {p:?}"
    );
}

#[test]
fn opposite_workers_share_one_door_without_piling_up_or_teleporting() {
    for initially_open in [false, true] {
        let mut state = control_state();
        state.day_time = 3000;
        let door = doorway(&mut state, "minecraft:oak_door");
        if initially_open {
            let cells = mc_placement::use_block(&state.registry.blocks, door, 0.0, &|p| {
                state.world.block_at(p.x, p.y, p.z)
            })
            .unwrap();
            for (p, id) in cells {
                state.world.set_block(p.x, p.y, p.z, id);
            }
            state.world.fold_overlay();
        }
        assert_eq!(door_open(&state, door), initially_open);
        let workers = [6.5, 10.5].map(|z| villager(&mut state, [8.5, 201.0, z]));
        let goals = [BlockPos { z: 12, ..door }, BlockPos { z: 4, ..door }];
        for slot in workers {
            state
                .entities
                .row_mut(slot)
                .villager
                .as_mut()
                .unwrap()
                .activity = Activity::Work;
        }
        let mut cache = PoiCache::default();
        let mut crossed = [false; 2];
        for _ in 0..100 {
            begin_brain_tick(&mut state);
            for (i, slot) in workers.into_iter().enumerate() {
                walk_step(&mut state, &mut cache, slot, goals[i]);
                let in_door = workers.map(|s| {
                    let p = state.entities.pos(s);
                    (p[2] - 8.5).abs() < 0.5 + state.entities.body(s).half_width
                });
                assert_ne!(
                    in_door,
                    [true, true],
                    "two bodies entered the single opening"
                );
                if in_door[i] {
                    assert!(door_open(&state, door));
                    crossed[i] = true;
                }
            }
            state.world.fold_overlay();
            state.tick += 1;
        }
        assert_eq!(crossed, [true, true]);
        for (slot, goal) in workers.into_iter().zip(goals) {
            assert!(distance(state.entities.pos(slot), centre(goal)) < 0.1);
        }
        assert!(!door_open(&state, door));
    }
}

#[test]
fn open_hinge_panel_requires_a_physical_detour_in_either_direction() {
    for hinge in ["left", "right"] {
        for (start, finish) in [(6, 10), (10, 6)] {
            let mut state = control_state();
            state.day_time = 3000;
            for (y, half) in [(201, "lower"), (202, "upper")] {
                let id = block(
                    &state,
                    "minecraft:oak_door",
                    &[
                        ("half", half),
                        ("facing", "north"),
                        ("hinge", hinge),
                        ("open", "true"),
                    ],
                );
                state.world.set_block(8, y, 8, id);
            }
            state.world.fold_overlay();
            let slot = villager(&mut state, [f64::from(start) + 0.5, 201.0, 8.5]);
            state
                .entities
                .row_mut(slot)
                .villager
                .as_mut()
                .unwrap()
                .activity = Activity::Work;
            let mut cache = PoiCache::default();
            let goal = BlockPos {
                x: finish,
                y: 201,
                z: 8,
            };
            let mut detour = false;
            for _ in 0..100 {
                begin_brain_tick(&mut state);
                walk_step(&mut state, &mut cache, slot, goal);
                detour |= (state.entities.pos(slot)[2] - 8.5).abs() > 0.6;
                state.world.fold_overlay();
                state.tick += 1;
            }
            assert!(
                detour && distance(state.entities.pos(slot), centre(goal)) < 0.1,
                "{hinge} {start}->{finish}: {:?}",
                state.entities.pos(slot)
            );
        }
    }
}

#[test]
fn failed_work_route_never_follows_the_closest_prefix_to_a_wall() {
    let mut state = control_state();
    state.day_time = 3000;
    let door = doorway(&mut state, "minecraft:oak_door");
    for y in 201..205 {
        state.world.set_block(8, y, 8, state.registry.states.stone);
    }
    state.world.fold_overlay();
    let mut cache = PoiCache::default();
    for (start, goal) in [(3.5, 12), (12.5, 3)] {
        let pos = [8.5, 201.0, start];
        let slot = villager(&mut state, pos);
        let mut v = state.entities.row_mut(slot).villager.take().unwrap();
        v.activity = Activity::Work;
        let target = BlockPos { z: goal, ..door };
        for _ in 0..50 {
            begin_brain_tick(&mut state);
            move_to(&mut state, &mut cache, slot, &mut v, Some(target), false);
            assert_eq!(state.entities.pos(slot), pos);
            state.tick += 1;
        }
        assert!(v.navigation_search_failed && v.navigation_path.is_empty());
        state.entities.row_mut(slot).villager = Some(v);
    }
}

#[test]
fn a_work_shift_stroll_cannot_adopt_a_new_bell_route_or_a_revoked_job() {
    let mut state = control_state();
    state.day_time = 3000;
    let goal = BlockPos {
        x: 8,
        y: 201,
        z: 13,
    };
    let bell = block(&state, "minecraft:bell", &[]);
    state.world.set_block(goal.x, goal.y, goal.z, bell);
    state.world.fold_overlay();
    let slot = villager(&mut state, [8.5, 201.0, 2.5]);
    let id = state.entities.body(slot).id;
    state
        .entities
        .row_mut(slot)
        .villager
        .as_mut()
        .unwrap()
        .activity = Activity::Work;
    state.villager_pois.search_at.insert(id, 0);
    step(&mut state);
    let v = state.entities.row(slot).villager.as_ref().unwrap();
    assert_eq!(v.meeting_point, Some(goal));
    assert_eq!(v.data.profession, Profession::None);
    assert_ne!(
        v.navigation_target,
        Some(goal),
        "the meeting is not during Work"
    );
    let barrel = block(&state, "minecraft:barrel", &[]);
    state.world.set_block(goal.x, goal.y, goal.z, barrel);
    state.world.fold_overlay();
    state.villager_pois.search_at.insert(id, state.tick);
    step(&mut state);
    let v = state.entities.row(slot).villager.as_ref().unwrap();
    assert_eq!(v.job_site, Some(goal));
    assert_eq!(v.navigation_target, Some(goal));
    assert!(!v.navigation_path.is_empty());
    state
        .world
        .set_block(goal.x, goal.y, goal.z, state.registry.states.air);
    state.world.fold_overlay();
    step(&mut state);
    let v = state.entities.row(slot).villager.as_ref().unwrap();
    assert_eq!(v.job_site, None);
    assert_ne!(
        v.navigation_target,
        Some(goal),
        "job disappeared during the walk"
    );
}

#[test]
fn a_claim_behind_the_blind_wall_needs_the_actual_side_entrance() {
    for (start, z) in [(7.5, 9), (9.5, 7)] {
        let mut state = control_state();
        state.day_time = 3000;
        let door = doorway(&mut state, "minecraft:oak_door");
        let job = BlockPos { x: 12, y: 201, z };
        let barrel = block(&state, "minecraft:barrel", &[]);
        state.world.set_block(job.x, job.y, job.z, barrel);
        state.world.fold_overlay();
        let slot = villager(&mut state, [12.5, 201.0, start]);
        let id = state.entities.body(slot).id;
        state.villager_pois.search_at.insert(id, 0);
        let mut passed = false;
        for _ in 0..160 {
            let before = state.entities.pos(slot);
            step(&mut state);
            assert_walk(&state, slot, before);
            let p = state.entities.pos(slot);
            passed |= at(p) == door && door_open(&state, door);
            state.world.fold_overlay();
            let v = state.entities.row(slot).villager.as_ref().unwrap();
            if v.data.profession == Profession::Fisherman {
                assert_eq!(v.job_site, Some(job));
                assert!(
                    passed && (p[2] - 8.5) * (start - 8.5) < 0.0,
                    "employed from the wall side at {p:?}"
                );
                break;
            }
        }
        assert_eq!(
            state
                .entities
                .row(slot)
                .villager
                .as_ref()
                .unwrap()
                .data
                .profession,
            Profession::Fisherman
        );
    }
}

#[test]
fn unemployed_helpers_do_not_all_chase_one_pair_of_shears() {
    let mut state = control_state();
    state.day_time = 3000;
    let door = doorway(&mut state, "minecraft:oak_door");
    let town = state
        .settlements
        .create(
            &mut state.settlement_sequence,
            "town".into(),
            "owner".into(),
            [8, 201, 8],
            16,
        )
        .unwrap();
    let workers = [4.5, 6.5, 10.5, 12.5].map(|x| villager(&mut state, [x, 201.0, 3.5]));
    for (i, slot) in workers.into_iter().enumerate() {
        let v = state.entities.row_mut(slot).villager.as_mut().unwrap();
        v.settlement = Some(town);
        v.activity = Activity::Work;
        if i == 3 {
            v.data.profession = Profession::Shepherd;
        }
    }
    let chest = BlockPos {
        x: 12,
        y: 201,
        z: 9,
    };
    let owner = state.entities.row_mut(workers[0]).villager.take().unwrap();
    crate::villager::mining_tests::storage(&mut state, &owner, [chest.x, chest.y, chest.z]);
    state.entities.row_mut(workers[0]).villager = Some(owner);
    let tool = item(&state, "minecraft:shears");
    state.block_entities.get_mut(&(12, 201, 9)).unwrap().slots[0] = ItemStack::new(tool, 1);
    let sheep_type = state
        .registry
        .entity_types
        .id_of(&mc_data::Identifier::parse("minecraft:sheep").unwrap())
        .unwrap();
    let sheep_id = state.spawn_mob(sheep_type, [12.5, 201.0, 12.5], 8.0);
    let sheep = state.entities.slot_of(sheep_id).unwrap();
    crate::tick::set_wool(
        Arc::make_mut(&mut state.entities.row_mut(sheep).appearance),
        0,
    );
    // The uncatalogued barrel beside this storage is not a certified job.
    let barrel = block(&state, "minecraft:barrel", &[]);
    state.world.set_block(5, 201, 10, barrel);
    state.world.fold_overlay();
    let mut approached = false;
    let mut passed = [false; 4];
    for _ in 0..250 {
        let before = workers.map(|slot| state.entities.pos(slot));
        step(&mut state);
        let mut headed_to_tool = 0;
        for (i, slot) in workers.into_iter().enumerate() {
            assert_walk(&state, slot, before[i]);
            let v = state.entities.row(slot).villager.as_ref().unwrap();
            assert_eq!(v.job_site, None);
            if i < 3 {
                assert_eq!(v.data.profession, Profession::None);
            }
            passed[i] |= at(state.entities.pos(slot)) == door && door_open(&state, door);
            if v.navigation_target == Some(chest) && !v.navigation_path.is_empty() {
                headed_to_tool += 1;
            }
            if v.inventory.iter().flatten().any(|s| s.item_id == tool) {
                assert!(passed[i], "took the tool through the wall");
            }
        }
        assert!(
            headed_to_tool <= 1,
            "{headed_to_tool} workers chasing one tool"
        );
        approached |= headed_to_tool == 1;
        state.world.fold_overlay();
        if crate::tick::wool_of(&state.entities.row(sheep).appearance) & 0x10 != 0 {
            break;
        }
    }
    assert!(approached);
    assert_ne!(
        crate::tick::wool_of(&state.entities.row(sheep).appearance) & 0x10,
        0,
        "the winner must actually fetch the tool and finish shearing"
    );
    assert!(state.block_entities[&(12, 201, 9)].slots[0].is_empty());
}

#[test]
fn resident_clears_wild_leaf_at_house_door_but_not_placed_leaf() {
    let mut state = test_state();
    doorway(&mut state, "minecraft:oak_door");
    let wild = block(&state, "minecraft:oak_leaves", &[("persistent", "false")]);
    let placed = block(&state, "minecraft:oak_leaves", &[("persistent", "true")]);
    state.world.set_block(8, 202, 9, wild);
    state.world.set_block(8, 203, 7, placed);
    state.world.fold_overlay();
    let settlement = state
        .settlements
        .create(
            &mut state.settlement_sequence,
            "town".into(),
            "owner".into(),
            [8, 201, 8],
            32,
        )
        .unwrap();
    let slot = villager(&mut state, [8.5, 201.0, 10.5]);
    state
        .entities
        .row_mut(slot)
        .villager
        .as_mut()
        .unwrap()
        .settlement = Some(settlement);
    let changes = step(&mut state);
    assert_eq!(
        state.world.block_at(8, 202, 9),
        Some(state.registry.states.air)
    );
    assert_eq!(state.world.block_at(8, 203, 7), Some(placed));
    assert!(
        changes
            .blocks
            .iter()
            .any(|change| change.position == BlockPos { x: 8, y: 202, z: 9 }
                && change.state == state.registry.states.air)
    );
    let mut path = Vec::new();
    state.tick_budget.reset(state.tick);
    assert!(find_path(
        &mut state,
        &mut RouteScratch::default(),
        [8.5, 201.0, 10.5],
        BlockPos { x: 8, y: 201, z: 6 },
        0.3,
        1.95,
        &mut path
    ));
}

#[test]
fn door_approach_reaches_pending_and_folded_leaves_across_chunk_and_section_edges() {
    let mut state = test_state();
    let east = ChunkPos { x: 1, z: 0 };
    state
        .world
        .ensure_blocking(&FxHashMap::from_iter([(east, 0)]));
    let town = state
        .settlements
        .create(
            &mut state.settlement_sequence,
            "town".into(),
            "owner".into(),
            [11, 205, 8],
            32,
        )
        .unwrap();
    state
        .world
        .set_block(11, 204, 8, state.registry.states.stone);
    let slot = villager(&mut state, [11.5, 205.0, 8.5]);
    let mut v = state.entities.row_mut(slot).villager.take().unwrap();
    v.settlement = Some(town);
    crate::villager::mining_tests::storage(&mut state, &v, [9, 201, 8]);
    state.entities.row_mut(slot).villager = Some(v);

    // The lower half is at (+4, +1, 0); only its far approach reaches
    // the neighbouring chunk and the section above the resident.
    state
        .world
        .set_block(15, 205, 8, state.registry.states.stone);
    for (y, half) in [(206, "lower"), (207, "upper")] {
        let id = block(
            &state,
            "minecraft:oak_door",
            &[("half", half), ("facing", "east")],
        );
        state.world.set_block(15, y, 8, id);
    }
    state.world.fold_overlay();
    let wild = block(&state, "minecraft:oak_leaves", &[("persistent", "false")]);
    let leaf = BlockPos {
        x: 16,
        y: 208,
        z: 8,
    };
    for fold in [false, true] {
        state.world.set_block(leaf.x, leaf.y, leaf.z, wild);
        if fold {
            state.world.fold_overlay();
        }
        let mut changes = ChangeSet::default();
        crate::villager::doors::clear_approaches(&mut state, slot, false, &mut changes);
        assert_eq!(
            state.world.block_at(leaf.x, leaf.y, leaf.z),
            Some(state.registry.states.air)
        );
        assert!(changes.blocks.contains(&crate::boundary::BlockChange {
            position: leaf,
            state: state.registry.states.air,
        }));
    }
}

// One-cell-wide passage. Distances are outward from the lower door half;
// a positive travel sign means the villager starts inside.
#[derive(Clone, Copy, Debug)]
enum Passage {
    Gate,
    Oak,
    Ice,
    Snow,
}

impl Passage {
    fn cell(self, out: i32, up: i32, side: i32) -> BlockPos {
        let (x, z) = match self {
            Self::Gate | Self::Snow => (8 - out, 8 + side),
            Self::Oak | Self::Ice => (8 + side, 8 - out),
        };
        BlockPos { x, y: 201 + up, z }
    }

    fn build(self, state: &mut TickState, travel: i32, open: bool, path: Option<i32>) -> BlockPos {
        let facing = match self {
            Self::Gate | Self::Snow => "west",
            Self::Oak | Self::Ice => "north",
        };
        let mut put = |p: BlockPos, name, props: &[(&str, &str)]| {
            let id = block(state, name, props);
            state.world.set_block(p.x, p.y, p.z, id);
        };
        for out in -6..=6 {
            put(self.cell(out, -1, 0), "minecraft:grass_block", &[]);
            for side in -1..=1 {
                if side != 0 || out.abs() == 6 {
                    for up in 0..=3 {
                        put(self.cell(out, up, side), "minecraft:stone", &[]);
                    }
                }
            }
        }
        let opened = if open { "true" } else { "false" };
        if matches!(self, Self::Gate) {
            for out in [-1, 0] {
                put(self.cell(out, -1, 0), "minecraft:cobblestone", &[]);
            }
            put(
                self.cell(0, 0, 0),
                "minecraft:oak_fence_gate",
                &[("facing", facing), ("open", opened)],
            );
            put(
                self.cell(0, 2, 0),
                "minecraft:lantern",
                &[("hanging", "false")],
            );
            put(self.cell(0, 3, 0), "minecraft:cobblestone", &[]);
        } else {
            let material = match self {
                Self::Oak => "minecraft:oak_door",
                _ => "minecraft:spruce_door",
            };
            for (up, half) in [(0, "lower"), (1, "upper")] {
                put(
                    self.cell(0, up, 0),
                    material,
                    &[
                        ("facing", facing),
                        ("hinge", "right"),
                        ("half", half),
                        ("open", opened),
                    ],
                );
            }
            let roof = match self {
                Self::Snow => "minecraft:snow_block",
                _ => "minecraft:packed_ice",
            };
            put(self.cell(0, 2, 0), roof, &[]);
            if let Some(y) = path {
                put(self.cell(1, y, 0), "minecraft:dirt_path", &[]);
            }
        }
        let bed_facing = match (facing, travel) {
            ("west", -1) => "east",
            ("north", -1) => "south",
            _ => facing,
        };
        for (out, part) in [(4, "foot"), (5, "head")] {
            put(
                self.cell(travel * out, 0, 0),
                "minecraft:red_bed",
                &[("facing", bed_facing), ("part", part)],
            );
        }
        state.world.fold_overlay();
        self.cell(travel * 5, 0, 0)
    }

    fn check_edges(self, state: &TickState, slot: EntitySlot, raised: bool, pass: bool) {
        let body = state.entities.body(slot);
        let (w, h) = (body.half_width, body.height);
        let world = &state.world;
        let registry = &state.registry;
        let floor = |out, up| {
            navigation::standing_for_route(world, registry, self.cell(out, up, 0), w, h, true)
        };
        let inside = floor(-1, 0).unwrap();
        let outside = floor(1, i32::from(raised)).unwrap();
        let middle = floor(0, 0);
        assert_eq!(middle.is_some(), !matches!(self, Self::Gate) || pass);
        if let Some(door) = middle {
            let edge = |a, b| navigation::walk_edge(world, registry, a, b, w, h, true);
            assert!(edge(inside, door) && edge(door, inside));
            assert_eq!(edge(door, outside), pass);
            assert_eq!(edge(outside, door), pass);
            // At the interface the adult spans both columns. Raising the feet
            // to clear the outside step puts the head inside the lintel.
            let seam = [
                (door[0] + outside[0]) * 0.5,
                door[1].max(outside[1]),
                (door[2] + outside[2]) * 0.5,
            ];
            assert_eq!(
                navigation::clear_body_for_route(world, registry, seam, w, h, true),
                pass
            );
        }
        eprintln!(
            "{self:?} body={}x{h} inside={inside:?} door={middle:?} outside={outside:?} pass={pass}",
            w * 2.0
        );
    }
}

#[test]
fn adult_bed_route_respects_gates_and_lintel_clearance_in_both_directions() {
    use Passage::{Gate, Ice, Oak, Snow};

    // A path laid into the floor is not a path stacked on the floor.
    for (lane, open, path) in [
        (Gate, false, None),
        (Gate, true, None),
        (Oak, false, Some(0)),
        (Oak, false, None),
        (Ice, false, Some(0)),
        (Ice, false, None),
        (Snow, false, Some(0)),
        (Snow, false, None),
        (Ice, true, Some(0)),
        (Ice, false, Some(-1)),
    ] {
        for travel in [1, -1] {
            let mut state = control_state();
            state.day_time = 14_000;
            let home = lane.build(&mut state, travel, open, path);
            let start = centre(lane.cell(-4 * travel, 0, 0));
            let slot = villager(&mut state, start);
            state.entities.row_mut(slot).villager.as_mut().unwrap().home = Some(home);
            let door = lane.cell(0, 0, 0);
            let axis = if home.x == door.x { 2 } else { 0 };
            let progress = |p: [f64; 3]| (centre(door)[axis] - p[axis]) * f64::from(travel);
            let gate = matches!(lane, Gate);
            let blocked = (gate && !open) || path == Some(0);
            assert_eq!(door_open(&state, door), open);
            if blocked {
                lane.check_edges(&state, slot, path == Some(0), false);
                let mut failed = false;
                let mut opened = 0;
                let mut nearest = progress(start);
                for _ in 0..240 {
                    crate::tick::run_tick(&mut state, &[]);
                    assert!(state.world.is_active(0, 0));
                    let v = state.entities.row(slot).villager.as_ref().unwrap();
                    failed |= v.navigation_target == Some(home) && v.navigation_search_failed;
                    opened += usize::from(door_open(&state, door));
                    nearest = nearest.max(progress(state.entities.pos(slot)));
                    assert!(!v.sleeping && nearest < 0.5);
                }
                assert!(failed, "{lane:?} {travel}: no completed search for the bed");
                if gate {
                    assert_eq!(opened, 0, "the villager opened the gate");
                }
                eprintln!(
                    "{lane:?} travel={travel} blocked open_ticks={opened} nearest={nearest} end={:?}",
                    state.entities.pos(slot)
                );

                // Same adult and goal. Change only the gate state or remove
                // only the raised block, never the door or its lintel.
                let (p, id) = if gate {
                    let id = block(
                        &state,
                        "minecraft:oak_fence_gate",
                        &[("facing", "west"), ("open", "true")],
                    );
                    (door, id)
                } else {
                    (lane.cell(1, 0, 0), state.registry.states.air)
                };
                state.world.set_block(p.x, p.y, p.z, id);
                state.world.fold_overlay();
            }
            lane.check_edges(&state, slot, false, true);
            let mut routed = false;
            let mut entered = false;
            let mut crossed = None;
            for _ in 0..240 {
                let before = state.entities.pos(slot);
                crate::tick::run_tick(&mut state, &[]);
                assert!(state.world.is_active(0, 0));
                let v = state.entities.row(slot).villager.as_ref().unwrap();
                routed |= v.navigation_target == Some(home) && v.navigation_path.contains(&door);
                if v.sleeping {
                    assert_eq!(v.home, Some(home));
                    break;
                }
                let p = state.entities.pos(slot);
                if distance(p, centre(door)) < 4.0 {
                    let body = state.entities.body(slot);
                    assert!(navigation::clear_body(
                        &state.world,
                        &state.registry,
                        p,
                        body.half_width,
                        body.height
                    ));
                    assert!(distance(before, p) < 0.2 * 0.2);
                }
                if at(p) == door {
                    assert!(door_open(&state, door));
                    entered = true;
                }
                if entered && progress(p) > 0.5 + state.entities.body(slot).half_width {
                    crossed.get_or_insert(state.tick);
                }
            }
            let slept = state.entities.row(slot).villager.as_ref().unwrap().sleeping;
            eprintln!(
                "{lane:?} travel={travel} open={open} path={path:?} routed={routed} crossed={crossed:?} slept={slept} tick={} end={:?}",
                state.tick,
                state.entities.pos(slot)
            );
            assert!(routed && crossed.is_some() && slept);
            if gate {
                assert!(door_open(&state, door), "the villager toggled the gate");
            }
        }
    }
}

#[test]
fn resident_releases_a_waterlogged_leaf_in_place_at_the_door() {
    use crate::fluids::{Fluid, hydro};
    let mut state = test_state();
    doorway(&mut state, "minecraft:oak_door");
    let pos = BlockPos { x: 8, y: 202, z: 9 };
    let wet = block(
        &state,
        "minecraft:oak_leaves",
        &[("persistent", "false"), ("waterlogged", "true")],
    );
    state.world.set_block(pos.x, pos.y, pos.z, wet);
    let settlement = state
        .settlements
        .create(
            &mut state.settlement_sequence,
            "town".into(),
            "owner".into(),
            [8, 201, 8],
            32,
        )
        .unwrap();
    let slot = villager(&mut state, [8.5, 201.0, 10.5]);
    let mut resident = state.entities.row_mut(slot).villager.take().unwrap();
    resident.settlement = Some(settlement);
    crate::villager::mining_tests::storage(&mut state, &resident, [5, 201, 10]);
    state.entities.row_mut(slot).villager = Some(resident);
    state.world.fold_overlay();
    let changes = step(&mut state);
    assert_eq!(hydro::free(&state, pos, Fluid::Water), Some(hydro::BUCKET));
    assert!(
        changes.blocks.iter().any(|change| change.position == pos
            && change.state == state.registry.states.water_levels[0])
    );
    assert!(state.fluid_ticks.queued_around(pos));
}

#[test]
fn wooden_door_route_reaches_other_side_but_iron_remains_blocked() {
    assert_door_route(&["minecraft:oak_door", "minecraft:crimson_door"], true);
    assert_door_route(&["minecraft:iron_door"], false);
}

/// VILLAGER-POPLAR-DOOR-NOT-WOODEN: 26.3 `poplar_door` is in `#wooden_doors`.
#[test]
fn poplar_door_route_reaches_other_side() {
    assert_door_route(&["minecraft:poplar_door"], true);
}

/// VILLAGER-COPPER-DOOR-BLOCKS-RESIDENTS: all eight copper doors are in
/// `#mob_interactable_doors`.
#[test]
fn copper_door_routes_reach_other_side() {
    assert_door_route(
        &[
            "minecraft:copper_door",
            "minecraft:exposed_copper_door",
            "minecraft:weathered_copper_door",
            "minecraft:oxidized_copper_door",
            "minecraft:waxed_copper_door",
            "minecraft:waxed_exposed_copper_door",
            "minecraft:waxed_weathered_copper_door",
            "minecraft:waxed_oxidized_copper_door",
        ],
        true,
    );
}

#[test]
fn bound_bedless_nitwit_enters_occupied_house_at_night() {
    let mut state = control_state();
    let door = doorway(&mut state, "minecraft:oak_door");
    for z in 9..=14 {
        for y in 201..=203 {
            state.world.set_block(6, y, z, state.registry.states.stone);
            state.world.set_block(10, y, z, state.registry.states.stone);
        }
    }
    for x in 6..=10 {
        for y in 201..=203 {
            state.world.set_block(x, y, 14, state.registry.states.stone);
        }
        for z in 8..=14 {
            state
                .world
                .set_block(x, 204, z, state.registry.states.stone);
        }
    }
    let home = bed(&mut state, 8, 12);
    let outdoor = bed(&mut state, 12, 5);
    state.world.fold_overlay();
    let settlement = state
        .settlements
        .create(
            &mut state.settlement_sequence,
            "town".into(),
            "owner".into(),
            [8, 201, 8],
            32,
        )
        .unwrap();
    let building_id = crate::settlements::buildings::BuildingId((settlement.0 << 32) | 1);
    let record = state.settlements.get_mut(settlement).unwrap();
    record.building_sequence = 1;
    record.buildings.insert(
        building_id,
        crate::settlements::buildings::Building {
            id: building_id,
            settlement,
            kind: crate::settlements::buildings::BuildingKind::Workshop(Profession::Farmer),
            level: 1,
            bounds: mc_script::ScriptWorldBounds::new([6, 200, 8], [10, 204, 14]).unwrap(),
            work_points: vec![],
            revision: 1,
            natural_zone: false,
        },
    );
    let outdoor_owner = villager(&mut state, [12.5, 201.0, 5.5]);
    let v = state
        .entities
        .row_mut(outdoor_owner)
        .villager
        .as_mut()
        .unwrap();
    v.settlement = Some(settlement);
    v.home = Some(outdoor);
    let owner = villager(&mut state, [8.5, 201.0, 12.5]);
    let v = state.entities.row_mut(owner).villager.as_mut().unwrap();
    v.settlement = Some(settlement);
    v.home = Some(home);
    let nitwit = villager(&mut state, [8.5, 201.0, 5.5]);
    let v = state.entities.row_mut(nitwit).villager.as_mut().unwrap();
    v.settlement = Some(settlement);
    v.data.profession = Profession::Nitwit;
    let unemployed = villager(&mut state, [7.5, 201.0, 4.5]);
    state
        .entities
        .row_mut(unemployed)
        .villager
        .as_mut()
        .unwrap()
        .settlement = Some(settlement);
    let child = villager(&mut state, [9.5, 201.0, 4.5]);
    let v = state.entities.row_mut(child).villager.as_mut().unwrap();
    v.settlement = Some(settlement);
    v.age = -10_000;
    state.day_time = 18000;
    for _ in 0..600 {
        crate::tick::run_tick(&mut state, &[]);
    }
    for resident in [nitwit, unemployed, child, outdoor_owner] {
        let v = state.entities.row(resident).villager.as_ref().unwrap();
        if resident != outdoor_owner {
            assert!(v.home.is_none(), "all beds belong to other residents");
        }
        let [x, _, z] = state.entities.pos(resident);
        assert!(
            x > 6.0 && x < 10.0 && z > 8.5 && z < 14.0,
            "resident stayed outside: {:?}",
            state.entities.pos(resident)
        );
    }
    let cells: std::collections::BTreeSet<_> = [nitwit, unemployed, child]
        .into_iter()
        .map(|slot| {
            let [x, _, z] = state.entities.pos(slot);
            (x.floor() as i32, z.floor() as i32)
        })
        .collect();
    assert_eq!(cells.len(), 3, "bedless residents must not share a cell");
    // Issue #1 (ISSUE-1-08): every resident that walked in for the night left
    // the house door shut behind it.
    assert!(
        !door_open(&state, door),
        "a sheltering resident left the house door open"
    );
}

#[test]
fn night_shelter_does_not_override_panic_or_soldier_duty() {
    let mut state = control_state();
    let settlement = state
        .settlements
        .create(
            &mut state.settlement_sequence,
            "town".into(),
            "owner".into(),
            [8, 201, 8],
            32,
        )
        .unwrap();
    let panicking = villager(&mut state, [7.5, 201.0, 5.5]);
    let v = state.entities.row_mut(panicking).villager.as_mut().unwrap();
    v.settlement = Some(settlement);
    v.panic_until = state.tick + 1_000;
    let soldier = villager(&mut state, [9.5, 201.0, 5.5]);
    let v = state.entities.row_mut(soldier).villager.as_mut().unwrap();
    v.settlement = Some(settlement);
    v.data.profession = Profession::Soldier;
    state.day_time = 18000;
    crate::tick::run_tick(&mut state, &[]);
    assert_eq!(
        state
            .entities
            .row(panicking)
            .villager
            .as_ref()
            .unwrap()
            .activity,
        Activity::Panic
    );
    assert_eq!(
        state
            .entities
            .row(soldier)
            .villager
            .as_ref()
            .unwrap()
            .activity,
        Activity::Work
    );
}

#[test]
fn resident_opens_both_door_halves_and_closes_after_entering_bed_at_night() {
    let mut state = control_state();
    let door = doorway(&mut state, "minecraft:oak_door");
    let home = bed(&mut state, 8, 12);
    state.world.fold_overlay();
    state.day_time = 13000;
    let slot = villager(&mut state, [8.5, 201.0, 5.5]);
    state.entities.row_mut(slot).villager.as_mut().unwrap().home = Some(home);
    let mut opened = false;
    let mut closed = false;
    for _ in 0..240 {
        let (output, _, _) = crate::tick::run_tick(&mut state, &[]);
        let changes = &output.changes;
        if changes.blocks.iter().any(|change| change.position == door) {
            let upper = BlockPos {
                y: door.y + 1,
                ..door
            };
            assert!(changes.blocks.iter().any(|change| change.position == upper));
            let journal = crate::core::journal_entries_for_tick(&mut state, &output).unwrap();
            for position in [door, upper] {
                assert!(journal.iter().any(|entry| matches!(entry,
                    crate::journal::JournalEntry::Block { pos, state: id }
                    if *pos == [position.x, position.y, position.z]
                        && Some(*id) == state.world.block_at(position.x, position.y, position.z))));
            }
            if door_open(&state, door) {
                opened = true;
                assert!(door_open(&state, upper));
            } else if opened {
                closed = true;
                assert!(!door_open(&state, upper));
            }
        }
        if state.entities.row(slot).villager.as_ref().unwrap().sleeping {
            break;
        }
    }
    assert!(opened, "villager never opened the door");
    assert!(closed, "villager left its door open");
    assert!(!door_open(&state, door));
    assert!(
        state.entities.row(slot).villager.as_ref().unwrap().sleeping,
        "resident never reached its bed: {:?}",
        state.entities.pos(slot)
    );
}

#[test]
fn interrupted_route_closes_only_the_door_the_resident_opened() {
    let mut state = test_state();
    let door = doorway(&mut state, "minecraft:oak_door");
    let slot = villager(&mut state, [8.5, 201.0, 7.5]);
    let mut v = VillagerState::default();
    v.navigation_path.push(door);
    let mut changes = ChangeSet::default();
    crate::villager::doors::interact(&mut state, slot, &mut v, &mut changes);
    assert!(door_open(&state, door));
    assert_eq!(v.opened_doors, [door]);
    v.navigation_path.clear();
    v.activity = Activity::Rest;
    v.sleeping = true;
    state.entities.set_pos(slot, [8.5, 201.0, 10.5]);
    crate::villager::doors::interact(&mut state, slot, &mut v, &mut changes);
    assert!(!door_open(&state, door));
    assert!(v.opened_doors.is_empty());

    // A door a player left open is not toggled on the way in, but the villager
    // remembers it like vanilla `InteractWithDoor` and closes it after passing.
    let cells = mc_placement::use_block(&state.registry.blocks, door, 0.0, &|p| {
        state.world.block_at(p.x, p.y, p.z)
    })
    .unwrap();
    for (p, id) in cells {
        state.world.set_block(p.x, p.y, p.z, id);
    }
    state.entities.set_pos(slot, [8.5, 201.0, 7.5]);
    v.sleeping = false;
    v.navigation_path.push(door);
    changes.blocks.clear();
    crate::villager::doors::interact(&mut state, slot, &mut v, &mut changes);
    assert_eq!(v.opened_doors, [door]);
    assert!(changes.blocks.is_empty());
    assert!(door_open(&state, door));
    v.navigation_path.clear();
    v.sleeping = true;
    state.entities.set_pos(slot, [8.5, 201.0, 10.5]);
    crate::villager::doors::interact(&mut state, slot, &mut v, &mut changes);
    assert!(!door_open(&state, door), "the player-opened door is closed");
    assert!(v.opened_doors.is_empty());
}

#[test]
fn opening_door_preserves_own_and_neighbour_routes_before_and_after_fold() {
    let mut state = test_state();
    let door = doorway(&mut state, "minecraft:oak_door");
    let slot = villager(&mut state, [8.5, 201.0, 7.5]);
    let target = BlockPos { z: 10, ..door };
    let mut opener = VillagerState {
        navigation_path: vec![target, BlockPos { z: 9, ..door }, door],
        navigation_target: Some(target),
        activity: Activity::Work,
        ..Default::default()
    };
    let mut neighbour = opener.clone();
    capture_route(&state, &mut opener, state.entities.pos(slot), true);
    capture_route(&state, &mut neighbour, [8.5, 201.0, 6.5], true);
    let mut generic = neighbour.clone();
    capture_route(&state, &mut generic, [8.5, 201.0, 6.5], false);
    // Sample the closed panel through real skipped-motion collision before opening.
    state.entities.row_mut(slot).villager = Some(Box::new(opener));
    for _ in 0..2 {
        move_skipped(&mut state, slot, false, false, Activity::Work);
    }
    opener = *state
        .entities
        .row_mut_unmarked(slot)
        .villager
        .take()
        .unwrap();
    assert!(!door_open(&state, door));
    assert!(
        opener
            .motion_geometry
            .blocks
            .iter()
            .any(|&id| navigation::interactable_door(&state.registry, id))
    );
    let mut geometry = MotionGeometryCache::default();
    assert!(geometry.begin(&state, &opener, 0.3, 1.95));
    assert!(geometry.standing(&state, &opener, door, true).is_some());
    assert!(geometry.standing.is_some());
    let mut changes = ChangeSet::default();
    crate::villager::doors::interact(&mut state, slot, &mut opener, &mut changes);
    assert!(door_open(&state, door));
    assert!(
        !route_changed(&state, &opener),
        "own door opening must not cancel the route"
    );
    assert!(
        !route_changed(&state, &neighbour),
        "a neighbour's route must remain usable"
    );
    assert!(
        route_changed(&state, &generic),
        "physical NPC routes must observe the door flip"
    );
    assert!(geometry.begin(&state, &opener, 0.3, 1.95));
    assert!(
        geometry.standing.is_none(),
        "physical door shapes must still invalidate cached collision"
    );
    state.entities.row_mut(slot).villager = Some(Box::new(opener));
    for _ in 0..20 {
        move_skipped(&mut state, slot, false, false, Activity::Work);
        if state.entities.pos(slot)[2] > 9.3 {
            break;
        }
    }
    assert!(
        state.entities.pos(slot)[2] > 9.3,
        "skipped movement must cross an opened door"
    );
    state.world.fold_overlay();
    assert!(!route_changed(
        &state,
        state.entities.row(slot).villager.as_ref().unwrap()
    ));
    assert!(!route_changed(&state, &neighbour));
    assert!(route_changed(&state, &generic));
    state
        .world
        .set_block(8, 201, 9, state.registry.states.stone);
    assert!(
        route_changed(&state, &neighbour),
        "a real pending obstacle must still invalidate"
    );
    let cells = mc_placement::use_block(&state.registry.blocks, door, 0.0, &|p| {
        state.world.block_at(p.x, p.y, p.z)
    })
    .unwrap();
    for (p, id) in cells {
        state.world.set_block(p.x, p.y, p.z, id);
    }
    assert!(
        route_changed(&state, &neighbour),
        "a door flip must not mask a pending obstacle"
    );
    state.world.fold_overlay();
    assert!(
        route_changed(&state, &neighbour),
        "folding must not hide the obstacle edit"
    );
}

#[test]
fn opener_waits_for_other_villager_body_and_next_path_cells_before_closing() {
    let mut state = test_state();
    let door = doorway(&mut state, "minecraft:oak_door");
    let opener = villager(&mut state, [8.5, 201.0, 7.5]);
    let follower = villager(&mut state, [8.5, 201.0, 6.5]);
    let mut v = VillagerState {
        navigation_path: vec![door],
        ..Default::default()
    };
    let mut changes = ChangeSet::default();
    crate::villager::doors::interact(&mut state, opener, &mut v, &mut changes);
    assert!(door_open(&state, door));
    v.navigation_path.clear();
    state.entities.set_pos(opener, [8.5, 201.0, 10.5]);
    state.entities.set_pos(follower, [8.5, 201.0, 8.5]);
    crate::villager::doors::interact(&mut state, opener, &mut v, &mut changes);
    assert!(
        door_open(&state, door),
        "do not close onto another villager's body"
    );
    state.entities.set_pos(follower, [8.5, 201.0, 7.0]);
    state
        .entities
        .row_mut(follower)
        .villager
        .as_mut()
        .unwrap()
        .navigation_path = vec![door, BlockPos { z: 7, ..door }];
    crate::villager::doors::interact(&mut state, opener, &mut v, &mut changes);
    assert!(
        door_open(&state, door),
        "keep open for another villager's next two path cells"
    );
    state
        .entities
        .row_mut(follower)
        .villager
        .as_mut()
        .unwrap()
        .navigation_path
        .clear();
    state.entities.set_pos(follower, [8.5, 201.0, 5.5]);
    crate::villager::doors::interact(&mut state, opener, &mut v, &mut changes);
    assert!(!door_open(&state, door), "close after everyone has passed");
}

#[test]
fn overlay_sampled_shapes_expire_even_when_door_toggles_cancel_before_fold() {
    let mut state = test_state();
    let door = doorway(&mut state, "minecraft:oak_door");
    let slot = villager(&mut state, [8.5, 201.0, 7.5]);
    let mut v = VillagerState {
        navigation_path: vec![door],
        ..Default::default()
    };
    capture_route(&state, &mut v, state.entities.pos(slot), true);
    let before = state.world.chunk_revision(0, 0);
    let mut changes = ChangeSet::default();
    crate::villager::doors::interact(&mut state, slot, &mut v, &mut changes);
    let mut geometry = MotionGeometryCache::default();
    assert!(geometry.begin(&state, &v, 0.3, 1.95));
    assert!(geometry.standing(&state, &v, door, true).is_some());
    let cells = mc_placement::use_block(&state.registry.blocks, door, 0.0, &|p| {
        state.world.block_at(p.x, p.y, p.z)
    })
    .unwrap();
    for (p, id) in cells {
        state.world.set_block(p.x, p.y, p.z, id);
    }
    state.world.fold_overlay();
    assert_eq!(
        state.world.chunk_revision(0, 0),
        before,
        "net-zero overlay has no wire revision"
    );
    assert!(!route_changed(&state, &v));
    assert!(geometry.begin(&state, &v, 0.3, 1.95));
    assert!(
        geometry.standing.is_none(),
        "never reuse a shape sampled from a folded overlay"
    );
}
