use super::*;

const OWNER: ConnectionId = ConnectionId(1);
const UUID: uuid::Uuid = uuid::Uuid::from_u128(1);

fn join(connection: ConnectionId) -> PlayerInput {
    PlayerInput::Join {
        connection,
        uuid: UUID,
        name: "Portal".into(),
        permission_level: 0,
    }
}

#[test]
fn exact_ack_in_cold_gate_is_not_a_hover_but_ordinary_hover_still_kicks() {
    for active in [true, false] {
        let (mut state, id) = entry([8.5, 71.0, 8.5], false);
        state.max_airtime_ticks = 1;
        let slot = state.entities.slot_of(id).unwrap();
        let mut inputs = Vec::new();
        if active {
            run_tick(&mut state, &[movement([8.5, 69.1, 8.5])]);
            inputs.push(confirm(&state, id));
        }
        let at = state.entities.pos(slot);
        inputs.push(movement(at));
        let (_, drains, _) = run_tick(&mut state, &inputs);
        let kicked = drains.iter().flat_map(|(_, q)| q).any(|c| {
            matches!(c,
            PlayerChange::Disconnect { reason } if reason == "Flying is not enabled on this server")
        });
        assert_eq!(kicked, !active, "active={active}, pose={at:?}");
        if active {
            assert_eq!(state.entities.pos(slot), at);
            assert_eq!(health_and_fire(&state, id), (20.0, 0, 0));
        }
    }
}

#[test]
fn lateral_boundary_is_open_on_both_axes_in_motion_and_at_rest() {
    let registry = Arc::new(crate::registry::CoreRegistry::load(None).unwrap());
    for axis in [0, 2] {
        for low in [true, false] {
            for inside in [false, true] {
                let (mut state, id) = worlds_with_registry(Arc::clone(&registry));
                let slot = state.entities.slot_of(id).unwrap();
                let w = state.entities.body(slot).half_width - 0.0001;
                let edge = if low { 8.0 - w } else { 9.0 + w };
                let mut at = [8.5, 70.5, 8.5];
                at[axis] = edge;
                state.entities.set_pos(slot, at);
                block(&mut state, [8, 70, 8], "minecraft:end_portal");
                let ack = confirm(&state, id);
                run_tick(&mut state, &[ack, movement(at)]);
                assert_eq!(
                    state.entities.row(slot).entity_life.portal.elapsed,
                    0,
                    "tangent {at:?}"
                );
                at[axis] = if low == inside {
                    edge.next_up()
                } else {
                    edge.next_down()
                };
                run_tick(&mut state, &[movement(at)]);
                assert_eq!(
                    state.entities.row(slot).entity_life.portal.elapsed,
                    u32::from(inside),
                    "adjacent {at:?}, inside={inside}"
                );
                run_tick(&mut state, &[]);
                assert_eq!(
                    state.entities.row(slot).entity_life.portal.elapsed,
                    2 * u32::from(inside),
                    "rest {at:?}"
                );
            }
        }
    }
}

#[test]
fn upward_entry_survives_sneak_then_ack_and_wait_or_real_removal() {
    for remove in [false, true] {
        let (mut state, id) = entry([8.5, 68.0, 8.5], false);
        block(&mut state, [8, 69, 8], "minecraft:air");
        run_tick(
            &mut state,
            &[
                movement([8.5, 71.0, 8.5]),
                PlayerInput::Sneak {
                    connection: OWNER,
                    sneaking: true,
                },
            ],
        );
        let slot = state.entities.slot_of(id).unwrap();
        let pos = state.entities.pos(slot);
        assert!(
            pos[1] + state.entities.body(slot).height < 70.375,
            "the crouch must clear the slab"
        );
        assert!(
            state.entities.row(slot).entity_life.portal.elapsed > 0,
            "accepted standing head contact"
        );
        if remove {
            block(&mut state, [8, 70, 8], "minecraft:air");
        }
        let ack = confirm(&state, id);
        run_tick(&mut state, &[ack, movement([8.5, 67.0, 8.5])]);
        if remove {
            assert_eq!(state.entities.pos(slot)[1], 67.0);
            assert_eq!(state.entities.row(slot).entity_life.portal.elapsed, 0);
        } else {
            assert_eq!(state.entities.pos(slot), pos);
            let end = state.other_dimensions.get_mut(&Dimension::End).unwrap();
            let want = end.desired_chunks();
            assert!(want.contains_key(&mc_world::ChunkPos { x: 6, z: 0 }));
            end.world.ensure_blocking(&want);
            run_tick(&mut state, &[]);
            assert_eq!(health_and_fire(arrived(&state, id), id), (20.0, 0, 0));
        }
    }
}

#[test]
fn combined_step_and_body_reprobe_only_exposes_the_accepted_slide() {
    for cow in [false, true] {
        for high in [false, true] {
            let (mut state, id) = entry([6.5, 70.25, 8.5], true);
            block(&mut state, [8, 70, 8], "minecraft:air");
            block(&mut state, [9, 70, 8], "minecraft:stone_slab");
            if cow {
                let other = crate::mounts::tests::spawn(&mut state, "cow", [11.5, 70.25, 8.5]);
                let slot = state.entities.slot_of(other).unwrap();
                state.entities.row_mut(slot).controls.no_ai = true;
            }
            let portal_y = if high { 72 } else { 70 };
            block(&mut state, [7, portal_y, 8], "minecraft:end_portal");
            // At Y=70.25 only the low gate is reached. The raised terrain
            // candidate at 70.85 instead reaches the high gate. Lava is
            // placed after either possible entry, not on a refused leg.
            if cow && !high {
                block(&mut state, [8, 70, 8], "minecraft:lava");
            }
            if !cow && high {
                block(&mut state, [8, 72, 8], "minecraft:lava");
            }
            let step = PlayerInput::Move {
                connection: OWNER,
                position: [12.5, 70.25, 8.5],
                yaw: 0.0,
                pitch: 0.0,
                on_ground: true,
            };
            run_tick(&mut state, &[step]);
            if high != cow {
                assert_eq!(health_and_fire(arrived(&state, id), id), (20.0, 0, 0));
            } else {
                let slot = state.entities.slot_of(id).unwrap();
                let pos = state.entities.pos(slot);
                let x = if cow {
                    9.0 - state.entities.body(slot).half_width
                } else {
                    12.5
                };
                assert!(
                    (pos[0] - x).abs() < 1e-7 && pos[1] == 70.25,
                    "cow={cow}, high={high}: {pos:?}"
                );
                eprintln!("combined terrain and body, cow={cow}, high={high}, accepted={pos:?}");
            }
        }
    }
}

#[test]
fn body_resweep_uses_only_the_low_legs_heat_before_the_gate() {
    let (mut state, id) = entry([6.5, 70.25, 8.5], true);
    block(&mut state, [7, 70, 8], "minecraft:lava");
    block(&mut state, [9, 70, 8], "minecraft:stone_slab");
    let cow = crate::mounts::tests::spawn(&mut state, "cow", [11.5, 70.25, 8.5]);
    let slot = state.entities.slot_of(cow).unwrap();
    state.entities.row_mut(slot).controls.no_ai = true;
    run_tick(
        &mut state,
        &[PlayerInput::Move {
            connection: OWNER,
            position: [12.5, 70.25, 8.5],
            yaw: 0.0,
            pitch: 0.0,
            on_ground: true,
        }],
    );
    assert_eq!(health_and_fire(arrived(&state, id), id), (16.0, 300, 1));
}

fn hot_entry(hp: f32) -> (TickState, EntityId) {
    let (mut state, id) = entry([8.5, 74.0, 8.5], false);
    held(&mut state, id, "minecraft:diamond", 13);
    state.players.get_mut(&id).unwrap().vitals.health = hp;
    block(&mut state, [8, 73, 8], "minecraft:lava");
    (state, id)
}

#[test]
fn lethal_entry_before_leave_or_duplicate_login_survives_same_tick_rejoin() {
    for duplicate in [false, true] {
        let (mut state, id) = hot_entry(3.0);
        let next = ConnectionId(2);
        let leave = if duplicate {
            PlayerInput::ProfileLogin {
                connection: next,
                uuid: UUID,
            }
        } else {
            PlayerInput::Leave { connection: OWNER }
        };
        let (output, drains, _) =
            run_tick(&mut state, &[movement([8.5, 69.4, 8.5]), leave, join(next)]);
        assert_eq!(identity_count(&state, id), 0);
        let rejoined = state.connections.entity_of(next).unwrap();
        assert!(state.players[&rejoined].vitals.is_dead());
        assert!(state.players[&rejoined].inventory.slots[0].is_empty());
        assert!(
            !drains
                .iter()
                .flat_map(|(_, q)| q)
                .any(|c| matches!(c, PlayerChange::DimensionChanged { .. }))
        );
        let entries = crate::core::journal_entries_for_tick(&mut state, &output).unwrap();
        let replay = crate::journal::replay_batches(
            Default::default(),
            &[(output.tick, output.tick, entries)],
        );
        assert_eq!(replay.players[&UUID.to_string()].health, 0.0);
        assert_eq!(
            replay
                .entities
                .values()
                .filter_map(|e| e.item.as_ref())
                .map(|s| s.count)
                .sum::<i32>(),
            13
        );
    }
}

#[test]
fn lethal_departure_applies_the_pearl_rule_before_removing_the_owner() {
    use crate::projectiles::{self, ProjectileKind, ProjectileState};
    for (duplicate, vanish) in [(false, true), (true, true), (false, false), (true, false)] {
        let (mut state, id) = hot_entry(3.0);
        state
            .gamerules
            .insert("ender_pearls_vanish_on_death".into(), vanish.to_string());
        let stack = crate::crafter::tests::stack(&state, "ender_pearl", 1);
        let flight = ProjectileState::new(ProjectileKind::EnderPearl, Some(UUID), stack);
        let pearl =
            projectiles::launch(&mut state, flight, [8.5, 82.0, 8.5], [0.1, 0.0, 0.0]).unwrap();
        let next = ConnectionId(2);
        let leave = if duplicate {
            PlayerInput::ProfileLogin {
                connection: next,
                uuid: UUID,
            }
        } else {
            PlayerInput::Leave { connection: OWNER }
        };
        let (output, _, _) = run_tick(&mut state, &[movement([8.5, 69.4, 8.5]), leave, join(next)]);
        assert_eq!(identity_count(&state, id), 0);
        assert!(
            state.players[&state.connections.entity_of(next).unwrap()]
                .vitals
                .is_dead()
        );
        assert_eq!(state.entities.slot_of_any(pearl).is_none(), vanish);
        assert_eq!(
            output
                .changes
                .entities_removed
                .iter()
                .filter(|&&gone| gone == pearl)
                .count(),
            usize::from(vanish)
        );
    }
}

#[test]
fn nonlethal_heat_is_committed_before_leave_without_transferring_the_leaver() {
    let (mut state, id) = hot_entry(20.0);
    let (output, _, _) = run_tick(
        &mut state,
        &[
            movement([8.5, 69.4, 8.5]),
            PlayerInput::Leave { connection: OWNER },
        ],
    );
    assert_eq!(identity_count(&state, id), 0);
    let record = &state.offline_players[&UUID];
    assert_eq!(
        (record.health, record.burn_ticks, record.dimension),
        (16.0, 300, Dimension::Overworld)
    );
    assert_eq!(record.inventory[0].count, 13);
    let entries = crate::core::journal_entries_for_tick(&mut state, &output).unwrap();
    let replay =
        crate::journal::replay_batches(Default::default(), &[(output.tick, output.tick, entries)]);
    let saved = &replay.players[&UUID.to_string()];
    assert_eq!(
        (saved.health, saved.burn_ticks, saved.inventory[0].count),
        (16.0, 300, 13)
    );
}

#[test]
fn leave_settles_prior_fall_and_preserves_a_second_players_damage_and_custody() {
    let (mut state, id) = entry([6.5, 74.0, 8.5], false);
    let other = ConnectionId(7);
    run_tick(
        &mut state,
        &[PlayerInput::Join {
            connection: other,
            uuid: uuid::Uuid::from_u128(7),
            name: "Other".into(),
            permission_level: 0,
        }],
    );
    let second = state.connections.entity_of(other).unwrap();
    let second_slot = state.entities.slot_of(second).unwrap();
    state.tick = state.entities.row(second_slot).protected_until + 1;
    state.entities.set_pos(second_slot, [4.5, 70.0, 4.5]);
    held(&mut state, second, "minecraft:diamond", 8);
    let carried = state.players[&second].inventory.slots[0].clone();
    state.players.get_mut(&id).unwrap().inventory_menu.carried = carried;
    block(&mut state, [4, 70, 4], "minecraft:cactus");
    block(&mut state, [6, 69, 8], "minecraft:stone");
    let (output, _, _) = run_tick(
        &mut state,
        &[
            movement([10.5, 69.5, 8.5]),
            PlayerInput::Leave { connection: OWNER },
        ],
    );
    assert_eq!(health_and_fire(&state, second), (19.0, 0, 0));
    assert_eq!(state.players[&second].inventory.slots[0].count, 8);
    assert_eq!(identity_count(&state, id), 0);
    let entries = crate::core::journal_entries_for_tick(&mut state, &output).unwrap();
    let replay =
        crate::journal::replay_batches(Default::default(), &[(output.tick, output.tick, entries)]);
    let left = &replay.players[&UUID.to_string()];
    assert_eq!(left.health, 19.0);
    assert!(left.carried.is_empty());
    assert_eq!(left.inventory.iter().map(|s| s.count).sum::<i32>(), 8);
}

#[test]
fn actual_world_reopens_from_source_wal_then_checkpoint_without_recreating_portal() {
    for lethal in [true, false] {
        let directory = tempfile::tempdir().unwrap();
        let mut config = crate::CoreConfig::new(directory.path().to_owned(), 42);
        config.view_distance = 0;
        config.simulation_distance = 0;
        drop(crate::native_checkpoint::tests::fixture_store(&config).unwrap());
        let (mut state, id) = entry([8.5, 204.0, 8.5], false);
        held(&mut state, id, "minecraft:diamond", 13);
        let mut inputs = vec![movement([8.5, 199.4, 8.5])];
        if lethal {
            state.players.get_mut(&id).unwrap().vitals.health = 3.0;
            inputs.push(PlayerInput::Leave { connection: OWNER });
        }
        for (y, name) in [
            (199, "minecraft:lava"),
            (200, "minecraft:end_portal"),
            (
                203,
                if lethal {
                    "minecraft:lava"
                } else {
                    "minecraft:air"
                },
            ),
        ] {
            let block = state_id(&state, name, &[]);
            state.write_block(BlockPos { x: 8, y, z: 8 }, block);
        }
        let (output, _, _) = run_tick(&mut state, &inputs);
        let entries = crate::core::journal_entries_for_tick(&mut state, &output).unwrap();
        let mut writer = crate::journal::JournalWriter::open_test(directory.path(), 1).unwrap();
        writer.append(1, output.tick, &entries).unwrap();
        writer.flush().unwrap();
        drop(writer);
        drop(state);
        let wal = crate::native_checkpoint::recover_offline(&config).unwrap();
        let source = &wal.dimensions[&Dimension::Overworld];
        let record = &source.players[&UUID.to_string()];
        assert_eq!(record.dimension, Dimension::Overworld);
        assert_eq!(record.health, if lethal { 0.0 } else { 20.0 });
        assert!(record.pos[1] > 200.0 && record.pos[1] < 200.75);
        assert_eq!(record.inventory[0].count, if lethal { 0 } else { 13 });
        if lethal {
            assert_eq!(
                source
                    .entities
                    .values()
                    .filter_map(|e| e.item.as_ref())
                    .map(|s| s.count)
                    .sum::<i32>(),
                13
            );
        }
        drop(wal);
        let core = crate::Core::open(config.clone()).unwrap();
        assert!(core.checkpoint());
        core.shutdown();
        drop(core);
        let store = crate::native_checkpoint::tests::fixture_store(&config).unwrap();
        let registry = Arc::new(crate::native_checkpoint::recovery_registry(&config).unwrap());
        let (mut restored, manifest, _) =
            crate::core::recover_tick_state(&config, &registry, &store, false, None, None).unwrap();
        assert!(manifest.tick >= output.tick);
        load(&mut restored, [8.5, 200.0, 8.5], 1);
        assert!(named(
            &restored,
            BlockPos { x: 8, y: 200, z: 8 },
            "end_portal"
        ));
        run_tick(&mut restored, &[join(OWNER)]);
        let id = restored.connections.entity_of(OWNER).unwrap();
        if lethal {
            assert!(restored.players[&id].vitals.is_dead());
            assert!(restored.players[&id].inventory.slots[0].is_empty());
        } else {
            let end = restored.other_dimensions.get_mut(&Dimension::End).unwrap();
            let want = end.desired_chunks();
            assert!(want.contains_key(&mc_world::ChunkPos { x: 6, z: 0 }));
            end.world.ensure_blocking(&want);
            run_tick(&mut restored, &[]);
            let end = arrived(&restored, id);
            assert_eq!(health_and_fire(end, id), (20.0, 0, 0));
            assert_eq!(end.players[&id].inventory.slots[0].count, 13);
        }
    }
}

#[test]
fn growing_out_of_a_dry_crawl_keeps_lava_before_the_portal() {
    for (health, leave) in [(3.0, false), (20.0, false), (3.0, true), (20.0, true)] {
        let (mut state, id) = entry([6.5, 69.0, 8.5], true);
        for x in 6..=8 {
            block(&mut state, [x, 68, 8], "minecraft:stone");
        }
        block(&mut state, [7, 70, 8], "minecraft:stone");
        block(&mut state, [8, 69, 8], "minecraft:air");
        let trapdoor = state_id(
            &state,
            "minecraft:oak_trapdoor",
            &[
                ("facing", "east"),
                ("half", "bottom"),
                ("open", "true"),
                ("powered", "false"),
                ("waterlogged", "false"),
            ],
        );
        state.world.set_block(6, 70, 8, trapdoor);
        state.world.fold_overlay();
        run_tick(
            &mut state,
            &[PlayerInput::UseItemOn {
                connection: OWNER,
                position: BlockPos { x: 6, y: 70, z: 8 },
                hand: Hand::Main,
                face: 1,
                cursor: [0.5; 3],
                sequence: 1,
            }],
        );
        let slot = state.entities.slot_of(id).unwrap();
        assert_eq!(state.entities.body(slot).height, f64::from(0.6_f32));
        state.players.get_mut(&id).unwrap().vitals.health = health;
        block(&mut state, [7, 69, 8], "minecraft:lava");
        let mut inputs = vec![movement([8.5, 69.0, 8.5])];
        if leave {
            inputs.push(PlayerInput::Leave { connection: OWNER });
        }
        let (output, drains, _) = run_tick(&mut state, &inputs);
        if leave || health == 3.0 {
            assert!(
                !drains
                    .iter()
                    .flat_map(|(_, q)| q)
                    .any(|c| matches!(c, PlayerChange::DimensionChanged { .. }))
            );
            assert!(
                !state.other_dimensions[&Dimension::End]
                    .tickets
                    .contains_key(&format!("krasnokamen:portal:{}", id.0))
            );
        }
        if leave {
            let entries = crate::core::journal_entries_for_tick(&mut state, &output).unwrap();
            let replay = crate::journal::replay_batches(
                Default::default(),
                &[(output.tick, output.tick, entries)],
            );
            let expected = if health == 3.0 { 0.0 } else { 16.0 };
            assert_eq!(state.offline_players[&UUID].health, expected);
            assert_eq!(replay.players[&UUID.to_string()].health, expected);
        } else if health == 3.0 {
            assert!(
                state.players.get(&id).is_some_and(|p| p.vitals.is_dead()),
                "earlier lava must be lethal before standing up into the gate"
            );
        } else {
            assert_eq!(health_and_fire(arrived(&state, id), id), (16.0, 300, 1));
        }
    }
}

#[test]
fn exact_vertical_landing_before_the_gate_uses_support_not_the_client_bit() {
    for on_ground in [true, false] {
        let (mut state, id) = entry([6.5, 74.0, 8.5], true);
        block(&mut state, [6, 69, 8], "minecraft:stone");
        run_tick(
            &mut state,
            &[PlayerInput::Move {
                connection: OWNER,
                position: [10.5, 70.0, 8.5],
                yaw: 0.0,
                pitch: 0.0,
                on_ground,
            }],
        );
        assert_eq!(
            health_and_fire(arrived(&state, id), id),
            (19.0, 0, 0),
            "on_ground={on_ground}"
        );
    }
}
