use super::*;
use crate::boundary::{PlayerInput, TickOutput};
use crate::commands::GameMode;
use crate::dimensions::Dimension;
use crate::mounts::tests::{hold, slot, spawn, use_entity};
use crate::tick::run_tick;
use mc_data::entity_data_value::EntityDataValue;
use mc_domain::{ConnectionId, Hand};
use std::sync::{Arc, LazyLock};

const HOME: [f64; 3] = [1.5, 64.0, 8.5];
const FAR: [f64; 3] = [13.5, 64.0, 8.5];

fn make_state() -> TickState {
    static REGISTRY: LazyLock<Arc<crate::registry::CoreRegistry>> =
        LazyLock::new(|| Arc::new(crate::registry::CoreRegistry::load(None).unwrap()));
    let registry = Arc::clone(&REGISTRY);
    let world = crate::horde_bench::flat_world(&registry);
    let mut state = TickState::new(registry, world, 2, 512);
    state.gamerules.insert("spawn_mobs".into(), "false".into());
    state
}

fn join(state: &mut TickState, n: u64, name: &str) -> EntityId {
    let connection = ConnectionId(n);
    run_tick(
        state,
        &[PlayerInput::Join {
            connection,
            uuid: uuid::Uuid::from_u128(u128::from(n)),
            name: name.into(),
            permission_level: 0,
        }],
    );
    state.world.ensure_blocking(&state.desired_chunks());
    state.connections.entity_of(connection).unwrap()
}

fn place(state: &mut TickState, id: EntityId, at: [f64; 3]) {
    let slot = slot(state, id);
    state.entities.set_pos(slot, at);
    state.entities.set_ground(slot, true);
    state.entities.set_vel(slot, [0.0; 3]);
}

fn tame(state: &mut TickState, owner: EntityId, species: &str, food: &str) -> EntityId {
    place(state, owner, HOME);
    let pet = spawn(state, species, HOME);
    hold(state, owner, food, 32);
    run_tick(state, &[use_entity(pet)]);
    let life = &state.entities.row(slot(state, pet)).entity_life;
    assert!(life.tamed && life.sitting, "taming fixture for {species}");
    state.players.get_mut(&owner).unwrap().inventory.slots[0] = mc_data::ItemStack::EMPTY;
    pet
}

fn stand(state: &mut TickState, owner: EntityId, pet: EntityId) {
    place(state, owner, HOME);
    place(state, pet, HOME);
    run_tick(state, &[use_entity(pet)]);
    assert!(!state.entities.row(slot(state, pet)).entity_life.sitting);
}

fn position(state: &TickState, id: EntityId) -> [f64; 3] {
    state.entities.pos(slot(state, id))
}

fn assert_pose(output: &TickOutput, pet: EntityId, flags: i8) {
    let extra = &output.snapshot.entities.get(pet).unwrap().appearance.extra;
    assert_eq!(
        extra.iter().find(|(index, _)| *index == 18),
        Some(&(18, EntityDataValue::Byte(flags))),
        "wrong visible pose for {pet:?}"
    );
    assert!(extra.contains(&(
        19,
        EntityDataValue::OptionalLivingEntityReference(Some(uuid::Uuid::from_u128(1))),
    )));
}

fn assert_order(state: &TickState, pet: EntityId, ordered: bool) {
    let row = state.entities.row(slot(state, pet));
    let fields = crate::entity_life::to_fields(&row.entity_life, row.love);
    assert!(fields.contains(&("Sitting".into(), mc_nbt::Tag::Byte(i8::from(ordered)))));
}

fn landing_offset(at: [f64; 3], owner: [f64; 3]) -> bool {
    let horizontal = (at[0] - owner[0]).abs().max((at[2] - owner[2]).abs());
    (2.0..=3.0).contains(&horizontal) && at[1] == owner[1]
}

#[test]
fn companion_travel_sitting_ownership_walk_and_species_stop() {
    for (species, food, stop) in [("wolf", "bone", 2.0_f64), ("cat", "cod", 5.0)] {
        let mut state = make_state();
        let owner = join(&mut state, 1, "Owner");
        let pet = tame(&mut state, owner, species, food);
        // The order commits at merge, after the last wild motion step.
        let seated = position(&state, pet);
        let stranger = join(&mut state, 2, "Stranger");
        place(&mut state, stranger, HOME);
        place(&mut state, owner, FAR);
        let (output, _, _) = run_tick(
            &mut state,
            &[PlayerInput::InteractEntity {
                connection: ConnectionId(2),
                target: pet,
                hand: Hand::Main,
                location: [0.0; 3],
            }],
        );
        assert!(state.entities.row(slot(&state, pet)).entity_life.sitting);
        assert_eq!(output.snapshot.entities.get(pet).unwrap().position, seated);
        for _ in 0..12 {
            run_tick(&mut state, &[]);
            assert_eq!(position(&state, pet), seated, "seated {species} caught up");
        }

        // Move the stranger away so only the retained owner can affect this path.
        place(&mut state, stranger, [5.5, 64.0, 2.5]);
        stand(&mut state, owner, pet);
        // Choose an ordinary dwell tick so a below-threshold pet has no
        // unrelated stroll to make a positional assertion ambiguous.
        let pet_slot = slot(&state, pet);
        let movement = state.entities.body(pet_slot).movement;
        let speed = state.entities.row(pet_slot).speed;
        let mut idle = false;
        for _ in 0..128 {
            if mc_entity_motion::wander(movement, pet.0, state.tick, speed) == [0.0; 3] {
                idle = true;
                break;
            }
            run_tick(&mut state, &[]);
        }
        assert!(
            idle,
            "a real dwell tick is required for the boundary fixture"
        );
        place(&mut state, pet, HOME);
        place(&mut state, owner, [11.375, 64.0, 8.5]);
        run_tick(&mut state, &[]);
        assert_eq!(
            position(&state, pet),
            HOME,
            "{species} started below ten blocks"
        );

        let goal = [11.5, 64.0, 8.5];
        place(&mut state, owner, goal);
        let (output, _, _) = run_tick(&mut state, &[]);
        let first = output.snapshot.entities.get(pet).unwrap().position;
        assert!(
            (HOME[0]..HOME[0] + 0.7).contains(&first[0]) && first[0] > HOME[0],
            "{species} did not start walking (without a snap) at ten blocks: {first:?}"
        );
        let mut at = first;
        for _ in 0..120 {
            if squared_distance(at, goal) <= stop * stop {
                break;
            }
            run_tick(&mut state, &[]);
            let next = position(&state, pet);
            assert!(
                squared_distance(next, at) < 0.7_f64.powi(2),
                "{species} skipped a step: {at:?} -> {next:?}"
            );
            at = next;
        }
        let distance = squared_distance(at, goal).sqrt();
        assert!(
            (stop - 0.7..=stop).contains(&distance),
            "{species}: {distance}"
        );
        run_tick(&mut state, &[]);
        assert_eq!(
            position(&state, pet),
            at,
            "{species} did not yield MOVE at its stop radius"
        );
    }
}

fn expect_reunion(state: &mut TickState, pet: EntityId, target: [f64; 3]) {
    for _ in 0..35 {
        let (output, _, _) = run_tick(state, &[]);
        assert_pose(&output, pet, 4);
        if landing_offset(output.snapshot.entities.get(pet).unwrap().position, target) {
            assert_order(state, pet, false);
            return;
        }
    }
    panic!("pet did not catch up to the returning owner at {target:?}");
}

#[test]
fn companion_travel_does_not_replace_missing_or_spectator_owner_with_stranger() {
    for (species, food) in [("wolf", "bone"), ("cat", "cod")] {
        let mut state = make_state();
        let owner = join(&mut state, 1, "Owner");
        let stranger = join(&mut state, 2, "Stranger");
        let pet = tame(&mut state, owner, species, food);
        stand(&mut state, owner, pet);
        place(&mut state, stranger, [1.5, 64.0, -3.5]);
        place(&mut state, owner, FAR);
        state.players.get_mut(&owner).unwrap().game_mode = GameMode::Spectator;
        for _ in 0..16 {
            let (output, _, _) = run_tick(&mut state, &[]);
            assert_pose(&output, pet, 4);
            assert!(
                position(&state, pet)[0] < 6.5,
                "{species} followed a spectator"
            );
        }
        // Start a real path and disconnect before the next waypoint.
        state.players.get_mut(&owner).unwrap().game_mode = GameMode::Survival;
        place(&mut state, pet, HOME);
        place(&mut state, owner, [11.5, 64.0, 8.5]);
        run_tick(&mut state, &[]);
        let waiting = position(&state, pet);
        assert!(waiting[0] > HOME[0] && waiting[0] < HOME[0] + 0.7);
        let (left, _, _) = run_tick(
            &mut state,
            &[PlayerInput::Leave {
                connection: ConnectionId(1),
            }],
        );
        assert!(
            state
                .entities
                .slot_of_uuid(uuid::Uuid::from_u128(1))
                .is_none()
        );
        assert_pose(&left, pet, 5);
        assert!(left.changes.entities_appearance_changed.contains(&pet));
        assert_order(&state, pet, false);
        place(&mut state, stranger, FAR);
        for _ in 0..16 {
            let (output, _, _) = run_tick(&mut state, &[]);
            assert_pose(&output, pet, 5);
            assert_eq!(
                position(&state, pet),
                waiting,
                "{species} followed a stranger"
            );
        }
        assert_eq!(
            state
                .entities
                .row(slot(&state, pet))
                .entity_life
                .taming
                .owner,
            Some(uuid::Uuid::from_u128(1))
        );
        let owner = join(&mut state, 1, "Owner");
        let target = [15.5, 64.0, 8.5];
        place(&mut state, owner, target);
        expect_reunion(&mut state, pet, target);
    }
}

#[test]
fn companion_travel_respects_passenger_and_lead_movement_owners() {
    for (species, food) in [("wolf", "bone"), ("cat", "cod")] {
        let mut state = make_state();
        let owner = join(&mut state, 1, "Owner");
        let anchor = join(&mut state, 2, "Anchor");
        let pet = tame(&mut state, owner, species, food);
        stand(&mut state, owner, pet);
        let pet_slot = slot(&state, pet);
        let boat = spawn(&mut state, "oak_boat", HOME);
        let seat = slot(&state, boat);
        let uuid = state.entities.row(pet_slot).uuid;
        state.entities.set_riders(seat, vec![uuid]);
        state.refresh_active_chunks(state.tick + 1);
        crate::mounts::sync_rider(&mut state, seat);
        assert_eq!(crate::mounts::vehicle(&state, pet), Some(seat));
        place(&mut state, owner, [22.5, 64.0, 8.5]);
        for _ in 0..16 {
            run_tick(&mut state, &[]);
            assert!((position(&state, pet)[0] - position(&state, boat)[0]).abs() < 1.0);
            assert!(
                position(&state, pet)[0] < 6.5,
                "{species} caught up while mounted"
            );
        }
        crate::mounts::dismount(&mut state, pet);
        let anchor_uuid = state.entities.row(slot(&state, anchor)).uuid;
        place(&mut state, anchor, [1.5, 64.0, 4.5]);
        place(&mut state, pet, HOME);
        state
            .entities
            .set_leash(pet_slot, Some(crate::leash::Holder::Entity(anchor_uuid)));
        let (output, _, _) = run_tick(&mut state, &[]);
        assert_eq!(
            output
                .snapshot
                .entities
                .get(pet)
                .unwrap()
                .appearance
                .leash_holder,
            Some(anchor)
        );
        for _ in 0..16 {
            run_tick(&mut state, &[]);
            assert!(
                position(&state, pet)[0] < 6.5,
                "{species} caught up while leashed"
            );
            assert!(state.entities.row(pet_slot).entity_life.leash.is_some());
        }
        assert!(
            position(&state, pet)[2] < HOME[2] - 0.2,
            "the lead still steers the pet"
        );
    }
}

fn pad(state: &mut TickState, surface: &str, above: &str) {
    let id = |name: &str| {
        state
            .registry
            .blocks
            .block(&mc_data::Identifier::parse(format!("minecraft:{name}")).unwrap())
            .unwrap()
            .default
            .0
    };
    let surface = id(surface);
    let above = id(above);
    for dx in -3_i32..=3 {
        for dz in -3_i32..=3 {
            if dx.abs().max(dz.abs()) < 2 {
                continue;
            }
            // Remove the otherwise safe lower floor when testing a hole, and
            // close the upper candidate as well when testing filled cells.
            for (y, block) in [(62, surface), (63, surface), (64, above), (65, above)] {
                state.world.set_block(13 + dx, y, 8 + dz, block);
            }
        }
    }
    state.world.fold_overlay();
}

#[test]
fn companion_travel_catches_up_at_twelve_only_to_a_safe_landing() {
    for (species, food) in [("wolf", "bone"), ("cat", "cod")] {
        let mut state = make_state();
        let owner = join(&mut state, 1, "Owner");
        let pet = tame(&mut state, owner, species, food);
        stand(&mut state, owner, pet);
        place(&mut state, owner, FAR);
        for (floor, above) in [
            ("air", "air"),
            ("oak_leaves", "air"),
            ("magma_block", "air"),
            ("stone", "water"),
            ("stone", "stone"),
        ] {
            pad(&mut state, floor, above);
            place(&mut state, pet, HOME);
            for _ in 0..12 {
                run_tick(&mut state, &[]);
                assert_eq!(
                    position(&state, pet),
                    HOME,
                    "{species} moved to {floor}/{above}"
                );
            }
        }
        pad(&mut state, "stone", "air");
        let mut seen = None;
        for _ in 0..35 {
            let (output, _, _) = run_tick(&mut state, &[]);
            let view = output.snapshot.entities.get(pet).unwrap();
            if view.position != HOME {
                seen = Some(view.clone());
                break;
            }
        }
        let seen = seen.expect("safe pad must allow catch-up at exactly twelve blocks");
        assert!(landing_offset(seen.position, FAR), "{species}: {seen:?}");
        assert!(seen.on_ground);
        assert_eq!(seen.velocity, [0.0; 3]);
        assert_eq!(seen.uuid, state.entities.row(slot(&state, pet)).uuid);
        let (out, _, _) = run_tick(&mut state, &[]);
        let next = out.snapshot.entities.get(pet).unwrap();
        assert!(
            squared_distance(seen.position, next.position) < 0.7_f64.powi(2),
            "second snap"
        );
    }
}

#[test]
fn companion_travel_downward_snap_is_not_a_fall() {
    for (species, food) in [("wolf", "bone"), ("cat", "cod")] {
        let mut state = make_state();
        let owner = join(&mut state, 1, "Owner");
        let pet = tame(&mut state, owner, species, food);
        stand(&mut state, owner, pet);
        // Release the pet high above the floor with the owner alongside.
        // Once the fall has begun the owner returns to the ground below.
        let above = [HOME[0], 95.0, HOME[2]];
        place(&mut state, owner, above);
        place(&mut state, pet, above);
        let s = slot(&state, pet);
        let health = state.entities.row(s).health;
        for _ in 0..10 {
            run_tick(&mut state, &[]);
        }
        assert!(above[1] - position(&state, pet)[1] > 3.0);
        // Cats are in #fall_damage_immune: only the wolf accrues fall debt.
        if species == "wolf" {
            assert!(state.entities.row(s).controls.fall_distance > 3.0);
        }
        place(&mut state, owner, HOME);
        for _ in 0..20 {
            let (out, _, _) = run_tick(&mut state, &[]);
            let view = out.snapshot.entities.get(pet).unwrap();
            if view.on_ground {
                assert!(landing_offset(view.position, HOME), "{species}: {view:?}");
                assert_eq!(view.velocity, [0.0; 3]);
                break;
            }
        }
        assert!(state.entities.ground(s), "{species} did not catch up");
        assert_eq!(state.entities.row(s).controls.fall_distance, 0.0);
        assert_eq!(
            state.entities.row(s).health,
            health,
            "{species} paid for a teleport"
        );
    }
}

#[test]
fn companion_travel_walk_routes_around_a_wall_instead_of_snapping() {
    for (species, food, x) in [("wolf", "bone", 11.5), ("cat", "cod", 12.5)] {
        walk_around_wall(species, food, x);
    }
}

fn walk_around_wall(species: &str, food: &str, x: f64) {
    let mut state = make_state();
    let owner = join(&mut state, 1, "Owner");
    let pet = tame(&mut state, owner, species, food);
    stand(&mut state, owner, pet);
    for z in 7..=9 {
        for y in 64..67 {
            state.world.set_block(6, y, z, state.registry.states.stone);
        }
    }
    state.world.fold_overlay();
    place(&mut state, owner, [x, 64.0, 8.5]);
    let mut at = HOME;
    let mut detoured = false;
    for _ in 0..120 {
        let (output, _, _) = run_tick(&mut state, &[]);
        let next = output.snapshot.entities.get(pet).unwrap().position;
        assert!(squared_distance(next, at) < 0.7_f64.powi(2));
        detoured |= (next[2] - HOME[2]).abs() > 1.75;
        at = next;
        if at[0] > 7.2 {
            break;
        }
    }
    assert!(
        detoured && at[0] > 7.2,
        "{species} did not get around the wall: {at:?}"
    );
}

#[test]
fn companion_travel_jumps_onto_a_one_block_ledge_without_snapping() {
    for (species, food) in [("wolf", "bone"), ("cat", "cod")] {
        let mut state = make_state();
        let owner = join(&mut state, 1, "Owner");
        let pet = tame(&mut state, owner, species, food);
        stand(&mut state, owner, pet);
        for x in 5..=14 {
            for z in 1..=15 {
                state.world.set_block(x, 64, z, state.registry.states.stone);
            }
        }
        state.world.fold_overlay();
        let goal = [12.5, 65.0, 8.5];
        place(&mut state, owner, goal);
        let mut at = HOME;
        let mut airborne = false;
        let mut arrived = false;
        for _ in 0..100 {
            let (output, _, _) = run_tick(&mut state, &[]);
            let view = output.snapshot.entities.get(pet).unwrap();
            assert!(squared_distance(view.position, at) < 0.7_f64.powi(2));
            at = view.position;
            airborne |= !view.on_ground && at[1] > HOME[1];
            if view.on_ground && at[1] == goal[1] && at[0] > 7.2 {
                arrived = true;
                break;
            }
        }
        assert!(airborne && arrived, "{species} did not climb: {at:?}");
    }
}

#[test]
fn companion_travel_waits_in_place_for_remote_owner_and_resumes_only_if_unordered() {
    for (species, food) in [("wolf", "bone"), ("cat", "cod")] {
        wait_across_dimensions(species, food);
    }
}

fn transfer_owner(state: &mut TickState, dimension: &str) -> TickOutput {
    let (command, mut reply) = crate::command_console::ConsoleCommand::new(format!(
        "execute in minecraft:{dimension} run tp Owner 15.5 64 8.5"
    ));
    let (output, _, _) = run_tick(state, &[PlayerInput::ConsoleCommand(command)]);
    assert!(reply.try_recv().is_ok());
    output
}

fn wait_across_dimensions(species: &str, food: &str) {
    let mut state = make_state();
    let mut nether = make_state();
    nether.dimension = Dimension::Nether;
    state
        .other_dimensions
        .insert(Dimension::Nether, Box::new(nether));
    let owner = join(&mut state, 1, "Owner");
    let witness = join(&mut state, 2, "Witness");
    place(&mut state, witness, [1.5, 64.0, 3.5]);
    let pet = tame(&mut state, owner, species, food);
    let uuid = state.entities.row(slot(&state, pet)).uuid;
    let remote = [15.5, 64.0, 8.5];
    for ordered in [true, false] {
        if !ordered {
            let near = position(&state, pet);
            place(&mut state, owner, near);
            run_tick(&mut state, &[use_entity(pet)]);
            assert_order(&state, pet, false);
        }
        // The transfer commits after this tick's local motion step.
        let departure = transfer_owner(&mut state, "the_nether");
        let waiting = position(&state, pet);
        assert!(squared_distance(waiting, remote) >= 144.0);
        assert_pose(&departure, pet, 5);
        if !ordered {
            assert!(departure.changes.entities_appearance_changed.contains(&pet));
        }
        assert_order(&state, pet, ordered);
        for _ in 0..48 {
            let (output, _, _) = run_tick(&mut state, &[]);
            let other = &output.snapshot.dimensions[&Dimension::Nether].snapshot;
            assert!(other.entities.get(pet).is_none());
            let owner_view = other.entities.get(owner).expect("owner in Nether");
            assert_eq!(owner_view.position, remote);
            assert!(output.snapshot.entities.get(owner).is_none());
            let pet_view = output
                .snapshot
                .entities
                .get(pet)
                .expect("pet stays in Overworld");
            assert_eq!(output.snapshot.dimension, Dimension::Overworld);
            assert_eq!(pet_view.uuid, uuid);
            assert_eq!(
                pet_view.position, waiting,
                "{species} followed remote coordinates"
            );
            assert_pose(&output, pet, 5);
        }
        assert_order(&state, pet, ordered);

        // Same coordinates, now a real local target with a safe landing.
        let arrival = transfer_owner(&mut state, "overworld");
        assert_eq!(
            arrival.snapshot.entities.get(owner).unwrap().position,
            remote
        );
        assert_eq!(
            arrival.snapshot.entities.get(pet).unwrap().position,
            waiting
        );
        assert_order(&state, pet, ordered);
        if ordered {
            for _ in 0..35 {
                let (output, _, _) = run_tick(&mut state, &[]);
                assert_pose(&output, pet, 5);
                assert_eq!(
                    position(&state, pet),
                    waiting,
                    "{species} lost its sit order"
                );
            }
            assert_order(&state, pet, true);
        } else {
            assert_pose(&arrival, pet, 4);
            assert!(arrival.changes.entities_appearance_changed.contains(&pet));
            expect_reunion(&mut state, pet, remote);
        }
    }
}
