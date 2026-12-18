use super::*;
use crate::projectiles::ProjectileKind;
use crate::tick::run_tick;

const GATE: BlockPos = BlockPos {
    x: -96,
    y: 75,
    z: -1,
};
const THROWER: [f64; 3] = [-91.11171172949537, 74.0, -0.6034103989202955];

const EXIT: BlockPos = BlockPos {
    x: -1024,
    y: 66,
    z: -11,
};

fn launch(linked: bool, warm: bool) -> (TickState, EntityId, EntityId) {
    let (mut state, owner) = worlds();
    state.tick = state
        .entities
        .row(state.entities.slot_of(owner).unwrap())
        .protected_until
        + 1;
    let end = state.other_dimensions.get_mut(&Dimension::End).unwrap();
    load(end, THROWER, 1);
    crate::end_portals::create_gateway(end, &mut ChangeSet::default(), 10);
    let stone = state_id(end, "minecraft:end_stone", &[]);
    end.world.set_block(-92, 73, -1, stone);
    if linked {
        let mut image = crate::end_portals::gateway(end, GATE).unwrap();
        image.exit = Some(EXIT);
        image.exact = true;
        crate::end_portals::save_gateway(end, GATE, image);
        if warm {
            load(end, [-1024.0, 66.0, -11.0], 1);
            end.tickets.insert(
                "test:exit".into(),
                (mc_world::ChunkPos { x: -64, z: -1 }, 1),
            );
            end.world.set_block(EXIT.x, 57, EXIT.z, stone);
        }
    }
    end.world.fold_overlay();
    dimensions_travel::change_dimension(
        &mut state,
        owner,
        Dimension::End,
        THROWER,
        crate::boundary::TravelRotation::Absolute([89.0, 1.0]),
        &mut BTreeMap::new(),
    )
    .unwrap();
    let end = state.other_dimensions.get_mut(&Dimension::End).unwrap();
    held(end, owner, "minecraft:ender_pearl", 2);
    let connection = ConnectionId(1);
    let teleport_id = end.players[&owner].awaiting_teleport.unwrap();
    run_tick(
        &mut state,
        &[
            PlayerInput::ConfirmTeleport {
                connection,
                teleport_id,
            },
            PlayerInput::UseItem {
                connection,
                hand: Hand::Main,
                yaw: 89.0,
                pitch: 1.0,
                sequence: 1,
            },
        ],
    );
    let end = &state.other_dimensions[&Dimension::End];
    assert_eq!(end.players[&owner].inventory.slots[0].count, 1);
    let pearl = end
        .entities
        .slots()
        .find(|&s| {
            end.entities
                .row(s)
                .projectile
                .as_deref()
                .is_some_and(|p| p.kind == ProjectileKind::EnderPearl)
        })
        .unwrap();
    let id = end.entities.body(pearl).id;
    (state, owner, id)
}

fn throw_at_gate() -> (TickState, EntityId, EntityId) {
    let (mut state, owner, id) = launch(false, false);
    for _ in 0..4 {
        let end = &state.other_dimensions[&Dimension::End];
        let slot = end.entities.slot_of(id).unwrap();
        if end.entities.row(slot).entity_life.portal.elapsed != 0 {
            let [x, y, z] = end.entities.pos(slot).map(|v| v.floor() as i32);
            assert_eq!(BlockPos { x, y, z }, GATE);
            assert!(
                crate::end_portals::gateway(end, GATE)
                    .unwrap()
                    .exit
                    .is_none()
            );
            assert!(
                end.tickets
                    .contains_key(&format!("krasnokamen:portal:{}", id.0))
            );
            return (state, owner, id);
        }
        run_tick(&mut state, &[]);
    }
    panic!("the throw did not enter the unlinked gateway");
}

#[test]
fn direct_pearl_activates_its_first_gateway_after_admission() {
    let (mut state, owner, id) = throw_at_gate();
    let end = state.other_dimensions.get_mut(&Dimension::End).unwrap();
    let want = end.desired_chunks();
    end.world.ensure_blocking(&want);
    run_tick(&mut state, &[]);
    let end = &state.other_dimensions[&Dimension::End];
    let image = crate::end_portals::gateway(end, GATE).unwrap();
    assert!(
        image.exit.is_some(),
        "the entering pearl flew past while its gateway was loading"
    );
    assert_eq!(
        crate::end_portals::gateway(end, image.exit.unwrap())
            .unwrap()
            .exit,
        Some(GATE)
    );
    assert!(image.cooldown_until > end.tick);
    assert_eq!(end.players[&owner].inventory.slots[0].count, 1);
    let slot = end
        .entities
        .slot_of(id)
        .expect("only a landing consumes the pearl");
    assert!(end.entities.pos(slot)[0] < -1000.0);
    assert_eq!(end.entities.vel(slot), [0.0; 3]);
    assert_eq!(
        end.entities.pos(end.entities.slot_of(owner).unwrap()),
        THROWER
    );
    for _ in 0..3 {
        run_tick(&mut state, &[]);
    }
    let end = &state.other_dimensions[&Dimension::End];
    assert!(end.entities.slot_of(id).is_none());
    assert!(end.entities.pos(end.entities.slot_of(owner).unwrap())[0] < -1000.0);
    assert_eq!(end.players[&owner].vitals.health, 15.0);
}

#[test]
fn removal_of_waiting_gateway_releases_the_pearl_in_flight() {
    let (mut state, owner, id) = throw_at_gate();
    let end = state.other_dimensions.get_mut(&Dimension::End).unwrap();
    let slot = end.entities.slot_of(id).unwrap();
    let before = end.entities.pos(slot);
    let speed = end.entities.vel(slot);
    end.world
        .set_block(GATE.x, GATE.y, GATE.z, end.registry.states.air);
    end.world.fold_overlay();
    run_tick(&mut state, &[]);
    let end = &state.other_dimensions[&Dimension::End];
    let pos = end.entities.pos(end.entities.slot_of(id).unwrap());
    assert!((pos[0] - before[0] - speed[0] / 20.0 * f64::from(0.99_f32)).abs() < 1e-7);
    assert!(
        !end.tickets
            .contains_key(&format!("krasnokamen:portal:{}", id.0))
    );
    assert_eq!(
        end.entities.pos(end.entities.slot_of(owner).unwrap()),
        THROWER
    );
}

// Java 26.3 Survival, exact exit over a floor with its top at Y58. Both
// cold and preloaded exits reset the projectile, not the thrower. The clock
// below starts at actual admission; it is not a deadline for chunk I/O.
#[test]
fn exact_gateway_drops_the_same_pearl_before_moving_its_owner() {
    for warm in [false, true] {
        let (mut state, owner, id) = launch(true, warm);
        let end = &state.other_dimensions[&Dimension::End];
        let uuid = end.entities.row(end.entities.slot_of(id).unwrap()).uuid;
        let actor = end.entities.row(end.entities.slot_of(owner).unwrap()).uuid;
        let mut admitted = false;
        let mut requested = false;
        for _ in 0..6 {
            let end = state.other_dimensions.get_mut(&Dimension::End).unwrap();
            let shot = end.entities.slot_of(id).unwrap();
            if end.entities.pos(shot)[0] < -1000.0 {
                admitted = true;
                break;
            }
            if end.entities.row(shot).entity_life.portal.elapsed > 0 {
                assert!(!warm && !requested);
                requested = true;
                let want = end.desired_chunks();
                assert!(want.contains_key(&mc_world::ChunkPos { x: -64, z: -1 }));
                end.world.ensure_blocking(&want);
                let stone = state_id(end, "minecraft:end_stone", &[]);
                end.world.set_block(EXIT.x, 57, EXIT.z, stone);
                end.world.fold_overlay();
            }
            run_tick(&mut state, &[]);
        }
        assert!(admitted, "first throw did not cross; warm={warm}");
        assert_eq!(requested, !warm);
        for fall in 0..24u16 {
            let end = &state.other_dimensions[&Dimension::End];
            let slot = end
                .entities
                .slot_of_uuid(uuid)
                .expect("same pearl must remain until impact");
            let row = end.entities.row(slot);
            assert_eq!(row.projectile.as_ref().unwrap().owner, Some(actor));
            assert_eq!(row.entity_life.portal.cooldown, 2u16.saturating_sub(fall));
            let [x, y, z] = end.entities.pos(slot);
            assert_eq!([x, z], [-1023.5, -10.5]);
            if fall == 0 {
                assert_eq!(y, 66.0);
                assert_eq!(end.entities.vel(slot), [0.0; 3]);
            }
            if fall == 23 {
                assert!((y - 58.37359159024035).abs() < 1e-8, "last free height {y}");
            }
            assert_eq!(
                end.entities.pos(end.entities.slot_of(owner).unwrap()),
                THROWER
            );
            assert_eq!(end.players[&owner].vitals.health, 20.0);
            run_tick(&mut state, &[]);
        }
        let end = &state.other_dimensions[&Dimension::End];
        assert!(end.entities.slot_of_uuid(uuid).is_none());
        let [x, y, z] = end.entities.pos(end.entities.slot_of(owner).unwrap());
        assert_eq!([x, z], [-1023.5, -10.5]);
        assert!((y - 58.37359159024035).abs() < 1e-8, "landing height {y}");
        assert_eq!(end.players[&owner].vitals.health, 15.0);
        assert_eq!(end.players[&owner].inventory.slots[0].count, 1);
    }
}

fn just_transferred() -> (TickState, EntityId, EntityId) {
    let (mut state, owner, shot) = launch(true, true);
    for _ in 0..5 {
        let end = &state.other_dimensions[&Dimension::End];
        let slot = end.entities.slot_of(shot).unwrap();
        if end.entities.pos(slot) == [-1023.5, 66.0, -10.5] {
            return (state, owner, shot);
        }
        run_tick(&mut state, &[]);
    }
    panic!("missing exact exit");
}

#[test]
fn repeated_gateway_contact_does_not_skip_the_next_fall_exit() {
    let (mut state, owner, shot) = just_transferred();
    let end = state.other_dimensions.get_mut(&Dimension::End).unwrap();
    let uuid = end.entities.row(end.entities.slot_of(shot).unwrap()).uuid;
    let gateway = state_id(end, "minecraft:end_gateway", &[]);
    let destination = BlockPos {
        x: -1018,
        y: 80,
        z: -11,
    };
    // The pearl touches the first aperture during its two protected ticks,
    // then has several air ticks before entering a distinct lower aperture.
    for (y, exit) in [(65, GATE), (60, destination)] {
        let cell = BlockPos { y, ..EXIT };
        end.world.set_block(cell.x, y, cell.z, gateway);
        crate::end_portals::save_gateway(
            end,
            cell,
            crate::end_portals::Gateway {
                exit: Some(exit),
                exact: true,
                age: 0,
                cooldown_until: 0,
            },
        );
    }
    end.world.fold_overlay();
    for _ in 0..24 {
        run_tick(&mut state, &[]);
        let end = &state.other_dimensions[&Dimension::End];
        let Some(slot) = end.entities.slot_of_uuid(uuid) else {
            break;
        };
        if end.entities.pos(slot) == [-1017.5, 80.0, -10.5] {
            assert_eq!(
                end.entities.pos(end.entities.slot_of(owner).unwrap()),
                THROWER
            );
            assert_eq!(end.entities.vel(slot), [0.0; 3]);
            assert_eq!(end.players[&owner].inventory.slots[0].count, 1);
            return;
        }
    }
    panic!("the same pearl never crossed the lower aperture");
}

#[test]
fn a_parked_pearl_keeps_its_remaining_gateway_protection() {
    let (mut state, owner, shot) = just_transferred();
    let end = &state.other_dimensions[&Dimension::End];
    let uuid = end.entities.row(end.entities.slot_of(owner).unwrap()).uuid;
    run_tick(
        &mut state,
        &[PlayerInput::Leave {
            connection: ConnectionId(1),
        }],
    );
    let snapshot = |s: &TickState| {
        let end = &s.other_dimensions[&Dimension::End];
        let slot = end.entities.slot_of(shot).unwrap();
        let row = end.entities.row(slot);
        (
            end.entities.pos(slot),
            row.entity_life.portal,
            row.projectile.as_ref().unwrap().age,
        )
    };
    let stopped = snapshot(&state);
    assert!(stopped.1.cooldown > 0);
    for _ in 0..3 {
        run_tick(&mut state, &[]);
    }
    assert_eq!(
        snapshot(&state),
        stopped,
        "offline pearl spent portal time without flying"
    );
    run_tick(
        &mut state,
        &[PlayerInput::Join {
            connection: ConnectionId(1),
            uuid,
            name: "Portal".into(),
            permission_level: 0,
        }],
    );
    run_tick(&mut state, &[]);
    let resumed = snapshot(&state);
    assert!(resumed.0[1] < stopped.0[1]);
    assert!(resumed.1.cooldown < stopped.1.cooldown);
}
