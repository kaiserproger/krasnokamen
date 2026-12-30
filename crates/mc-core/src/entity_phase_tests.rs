use super::*;

fn resting_mob(name: &str) -> (TickState, EntitySlot) {
    let registry = Arc::new(CoreRegistry::load(None).expect("registry"));
    let world = crate::horde_bench::flat_world(&registry);
    let mut state = TickState::new(registry, world, 2, 512);
    let chunks = [ChunkPos { x: 0, z: 0 }, ChunkPos { x: 1, z: 0 }];
    state
        .world
        .ensure_blocking(&chunks.into_iter().map(|pos| (pos, 0)).collect());
    state
        .world
        .set_active_chunks(chunks.into_iter().collect(), 1);
    let stone = state
        .registry
        .blocks
        .block(&mc_data::Identifier::parse("minecraft:stone").unwrap())
        .unwrap()
        .default
        .0;
    for x in 8..=16 {
        state.world.set_block(x, 100, 8, stone);
    }
    state.world.fold_overlay();
    let type_id = state
        .registry
        .entity_types
        .id_of(&mc_data::Identifier::parse(name).unwrap())
        .unwrap();
    let entity = state.spawn_mob(type_id, [8.5, 101.0, 8.5], 10.0);
    let slot = state.entities.slot_of(entity).unwrap();
    state.entities.set_vel(slot, [0.0; 3]);
    state.entities.set_ground(slot, true);
    state.tick = 1;
    if state
        .tick
        .wrapping_add(entity.0 as u64)
        .is_multiple_of(MOB_FAR_PERIOD)
    {
        state.tick += 1;
    }
    state.entity_phase_revision = state.world.revision_now();
    (state, slot)
}

fn resting_cow() -> (TickState, EntitySlot) {
    resting_mob("minecraft:cow")
}

fn fresh_fluid_cache(view: &PrepView<'_>) -> crate::world::SectionMatchCache {
    let mut cache = crate::world::SectionMatchCache::default();
    cache.reset(view.world);
    cache
}

#[path = "horse_look_tests.rs"]
mod horse_look_tests;

#[path = "tick/entity_phase/livestock_tests.rs"]
mod livestock_tests;

#[path = "tick/entity_phase/preparation_tests.rs"]
mod preparation_tests;

#[path = "tick/entity_phase/land_route_tests.rs"]
mod land_route_tests;

#[test]
fn grounded_steps_use_the_species_method_and_current_footing() {
    let (mut state, _, centre) = crate::hostile_tests::setup(4.0);
    let [x, y, z] = centre;
    let planks = state
        .registry
        .blocks
        .block(&mc_data::Identifier::parse("minecraft:oak_planks").unwrap())
        .unwrap()
        .default
        .0;
    state
        .world
        .set_block(x as i32 + 4, y as i32 - 1, z as i32, planks);
    state.world.fold_overlay();

    for (species, expected) in [
        (
            "cat",
            &[
                ("minecraft:block.stone.step", 6),
                ("minecraft:block.wood.step", 6),
            ][..],
        ),
        ("cow", &[("minecraft:entity.cow.step", 6); 2][..]),
        ("cave_spider", &[("minecraft:entity.spider.step", 5); 2][..]),
        (
            "zombified_piglin",
            &[("minecraft:entity.zombie.step", 5); 2][..],
        ),
        ("bee", &[][..]),
        ("silverfish", &[][..]),
    ] {
        let id = audio_test_mob(&mut state, species, centre);
        let slot = state.entities.slot_of(id).unwrap();
        sounds::after_step(&mut state, slot, centre, centre);
        assert!(state.hostile.events.is_empty(), "stationary {species}");
        let mut old = centre;
        for offset in [2.0, 4.0] {
            let next = [x + offset, y, z];
            state.entities.set_pos(slot, next);
            sounds::after_step(&mut state, slot, old, next);
            old = next;
        }
        let cues = state
            .hostile
            .events
            .drain(..)
            .filter_map(|event| match event {
                EntityEvent::Sound {
                    entity,
                    sound,
                    source,
                    ..
                } if entity == id => Some((sound, source)),
                _ => None,
            })
            .collect::<Vec<_>>();
        assert_eq!(cues, expected, "{species}");
    }
}

fn audio_test_mob(state: &mut TickState, species: &str, pos: [f64; 3]) -> EntityId {
    let name = mc_data::Identifier::parse(format!("minecraft:{species}")).unwrap();
    let type_id = state.registry.entity_types.id_of(&name).unwrap();
    state.spawn_mob(type_id, pos, 20.0)
}

#[test]
fn stationary_mobs_vocalize_with_a_cooldown_and_silent_mobs_do_not() {
    let (mut state, _, centre) = crate::hostile_tests::setup(4.0);
    let cat = audio_test_mob(&mut state, "cat", centre);
    let zombie = audio_test_mob(&mut state, "zombie", centre);
    let silent = audio_test_mob(&mut state, "cow", centre);
    let creeper = audio_test_mob(&mut state, "creeper", centre);
    let listening = [cat, zombie, silent, creeper].map(|id| state.entities.slot_of(id).unwrap());
    mc_nbt::write_named(
        &mut state.entities.row_mut(listening[2]).opaque_entity_fields,
        "",
        &mc_nbt::Tag::Compound(vec![("Silent".into(), mc_nbt::Tag::Byte(1))]),
    )
    .unwrap();
    let mut last = [None; 2];
    for tick in 0..800 {
        state.tick = tick;
        for slot in listening {
            sounds::tick_ambient(&mut state, slot);
        }
        for event in state.hostile.events.drain(..) {
            let EntityEvent::Sound {
                entity,
                sound,
                position,
                source,
                ..
            } = event
            else {
                continue;
            };
            let (index, expected, category, cooldown) = if entity == cat {
                (0, "minecraft:entity.cat.stray_ambient", 6, 120)
            } else {
                assert_eq!(
                    entity, zombie,
                    "silent or non-vocalizing mob emitted {sound}"
                );
                (1, "minecraft:entity.zombie.ambient", 5, 80)
            };
            assert_eq!((sound, source, position), (expected, category, centre));
            assert!(tick - last[index].unwrap_or(0) >= cooldown - 3);
            last[index] = Some(tick);
        }
    }
    assert!(last[0].is_some(), "a stationary cat never vocalized");
    assert!(last[1].is_some(), "a stationary zombie never vocalized");
}

#[test]
fn pickup_lanes_use_current_liveness_delay_and_post_move_slot_order() {
    let (mut state, player_slot) = resting_cow();
    let player = state.entities.body(player_slot).id;
    state.entities.set_kind(
        player_slot,
        EntityKind::Player {
            connection: mc_domain::ConnectionId(1),
        },
    );
    let collect = |state: &TickState, intents: &mut Vec<Intent>| {
        collect_pickup_intents_from(
            state.entities.bodies(),
            state.entities.positions(),
            state.entities.player_slots(),
            state.entities.item_slots(),
            |_, _| true,
            &state.seq_counter,
            intents,
        );
    };
    let pos = state.entities.pos(player_slot);
    let mut ids = Vec::new();
    for _ in 0..4 {
        ids.push(spawn_item_entity(
            &mut state,
            pos,
            mc_data::ItemStack::new(1, 1),
        ));
    }
    let dead = state.entities.slot_of(ids[0]).unwrap();
    state.entities.body_mut(dead).alive = false;
    state.entities.body_mut(dead).pickup_delay = 0;
    let delayed = state.entities.slot_of(ids[1]).unwrap();
    state.entities.body_mut(delayed).pickup_delay = 2;
    let first = state.entities.slot_of(ids[2]).unwrap();
    state.entities.body_mut(first).pickup_delay = 1;
    let last = state.entities.slot_of(ids[3]).unwrap();
    state.entities.body_mut(last).pickup_delay = 0;
    // Fresh rows have zero motion flags. Admission still sees both kinds.
    let mut intents = Vec::new();
    collect(&state, &mut intents);
    assert_eq!(intents.len(), 1);
    assert!(matches!(intents[0].kind, IntentKind::PickupItem { item, .. } if item == ids[3]));
    // Motion writeback makes the earlier item eligible in this very tick.
    state.entities.apply_motion_result(
        first,
        &crate::entities::MotionResult {
            pos,
            vel: [0.0; 3],
            yaw: 0.0,
            pitch: 0.0,
            head_yaw: 0.0,
            ground: true,
            horizontal_impulse: [0.0; 2],
            air_supply: 300,
            attack_cooldown: None,
        },
    );
    intents.clear();
    collect(&state, &mut intents);
    assert_eq!(intents.len(), 1);
    assert_eq!(intents[0].actor, player);
    assert!(matches!(intents[0].kind, IntentKind::PickupItem { item, .. } if item == ids[2]));
    // Removing the dead item compacts the last item ahead of the earlier one.
    state.entities.remove(dead);
    intents.clear();
    collect(&state, &mut intents);
    assert_eq!(intents.len(), 1);
    assert!(matches!(intents[0].kind, IntentKind::PickupItem { item, .. } if item == ids[3]));
    state.entities.body_mut(player_slot).alive = false;
    intents.clear();
    collect(&state, &mut intents);
    assert!(intents.is_empty());
}

#[test]
fn pickup_rechecks_capacity_at_merge_and_commit_after_player_compaction() {
    use crate::crafter::tests::stack;

    for compact in [false, true] {
        for fill_after_merge in [false, true] {
            let (mut state, anchor) = resting_cow();
            let pos = state.entities.pos(anchor);
            let stone = stack(&state, "stone", 64);
            let named = |count| mc_data::ItemStack::new(stone.item_id, count).with_custom_name("A");
            let [first, second] = [2, 1].map(|n| {
                let connection = ConnectionId(n);
                input::session::join(
                    &mut state,
                    (
                        &connection,
                        &uuid::Uuid::from_u128(n.into()),
                        &format!("p{n}"),
                        &0,
                    ),
                    &mut ChangeSet::default(),
                );
                let id = state.connections.entity_of(connection).unwrap();
                let slot = state.entities.slot_of(id).unwrap();
                state.entities.set_pos(slot, pos);
                let slots = &mut state.players.get_mut(&id).unwrap().inventory.slots;
                slots[..36].fill(stone.clone());
                slots[0] = named(54);
                id
            });
            assert!(first < second);
            if compact {
                // Move the later actor into the earliest slot without changing IDs.
                state.remove_entity(anchor);
            }
            let item = spawn_item_entity(&mut state, pos, named(10));
            let slot = state.entities.slot_of(item).unwrap();
            state.entities.body_mut(slot).pickup_delay = 0;
            state.outbox.clear();
            let mut intents = Vec::new();
            collect_pickup_intents(&state, &mut intents);
            let mut order = [first, second];
            if compact {
                order.reverse();
            }
            assert_eq!(intents.iter().map(|i| i.actor).collect::<Vec<_>>(), order);
            assert!(intents.iter().all(|i| i.footprint.item_take == Some(item)));

            let fill = |state: &mut TickState| {
                let mut incoming = named(10);
                state
                    .players
                    .get_mut(&first)
                    .unwrap()
                    .inventory
                    .add(&state.registry.item_rules(), &mut incoming);
                assert!(incoming.is_empty());
            };
            if !fill_after_merge {
                fill(&mut state);
            }
            assert_eq!(state.merge(&mut intents), 1);
            let winner = if fill_after_merge { first } else { second };
            assert_eq!(
                state.merge_pickups,
                [(slot, state.entities.slot_of(winner).unwrap(), i32::MAX)]
            );
            if fill_after_merge {
                fill(&mut state);
            }
            let (_, events, _, removed) = state.commit_merge_effects();
            assert!(state.merge_pickups.is_empty());
            assert!(!state.appearance_changed.contains(&item));
            assert_eq!(state.players[&first].inventory.slots[0], named(64));
            let taken = if fill_after_merge { 0 } else { 10 };
            assert_eq!(state.players[&second].inventory.slots[0], named(54 + taken));
            for (actor, amount) in [(first, 0), (second, taken)] {
                assert_eq!(
                    state.players[&actor]
                        .statistics
                        .get(StatType::PickedUp, stone.item_id),
                    amount
                );
            }
            if fill_after_merge {
                // Commit cannot award a rejected contender the reservation retroactively.
                assert!(events.is_empty() && removed.is_empty());
                let row = state.entities.row(state.entities.slot_of(item).unwrap());
                assert_eq!(row.item.as_ref().unwrap().full_stack(), named(10));
                assert_eq!(row.appearance.item, Some(named(10)));
                assert!(!state.outbox.values().flatten().any(|change| matches!(
                    change,
                    PlayerChange::MenuSlot { .. } | PlayerChange::PlayerInventorySlot { .. }
                )));
            } else {
                assert_eq!(removed, [item]);
                assert!(state.entities.slot_of_any(item).is_none());
                assert_eq!(
                    events,
                    [EntityEvent::Pickup {
                        item,
                        collector: second,
                        count: 10
                    }]
                );
            }
        }
    }
}

/// Vanilla `ItemEntity.tick` counts `pickupDelay` down only while it is above
/// zero and not 32767 (`INFINITE_PICKUP_DELAY`): such an item is never pickable and
/// its row is never rewritten for a countdown.
#[test]
fn item_pickup_delay_32767_never_counts_down_or_marks_the_row_changed() {
    let (mut state, anchor) = resting_cow();
    let pos = state.entities.pos(anchor);
    let mut item = |delay: u32| {
        let id = spawn_item_entity(&mut state, pos, mc_data::ItemStack::new(1, 1));
        let slot = state.entities.slot_of(id).unwrap();
        crate::entity_controls::set_no_gravity(&mut state, slot, true);
        state.entities.set_vel(slot, [0.0; 3]);
        state.entities.body_mut(slot).pickup_delay = delay;
        slot
    };
    let never = item(crate::entities::PICKUP_DELAY_NEVER);
    let finite = item(3);
    for _ in 0..3 {
        run_entity_phase(&mut state, true);
        state.tick += 1;
    }
    // The control item ran its countdown to zero: items do step in this phase.
    assert_eq!(state.entities.body(finite).pickup_delay, 0);
    state.entities.checkpoint_captured(state.tick);
    state.entities.checkpoint_acknowledged(state.tick);
    for _ in 0..5 {
        run_entity_phase(&mut state, true);
        state.tick += 1;
    }
    assert_eq!(
        state.entities.body(never).pickup_delay,
        crate::entities::PICKUP_DELAY_NEVER
    );
    assert!(
        !state
            .entities
            .checkpoint_changed_slots()
            .any(|slot| slot == never),
        "an item with an infinite pickup delay was rewritten every tick"
    );
}

fn can_early_rest(state: &mut TickState, slot: EntitySlot) -> bool {
    !phase_admitted(state, slot, MOB_FAR_PERIOD as u8)
}

#[test]
fn early_rest_avoids_wide_rows_but_advances_motion_clocks() {
    let (mut state, slot) = resting_cow();
    state.entities.body_mut(slot).pickup_delay = 3;
    state.entities.body_mut(slot).attack_cooldown = 4;
    let pos = state.entities.pos(slot);
    assert!(can_early_rest(&mut state, slot));
    assert!(run_entity_phase(&mut state, true).is_empty());
    assert_eq!(state.entities.pos(slot), pos);
    assert_eq!(state.entities.vel(slot), [0.0; 3]);
    assert!(state.entities.ground(slot));
    assert_eq!(state.entities.body(slot).pickup_delay, 2);
    assert_eq!(state.entities.body(slot).attack_cooldown, 3);
    assert!(state.entity_phase_scratch.rows.is_empty());
    assert_eq!(
        state.entity_phase_scratch.writes.capacity(),
        0,
        "no worker row was materialized"
    );
    let capacity = state.entity_phase_scratch.resting.capacity();
    assert!(capacity > 0);
    let _ = run_entity_phase(&mut state, true);
    assert_eq!(state.entity_phase_scratch.resting.capacity(), capacity);
    assert_eq!(state.entities.body(slot).pickup_delay, 1);
    assert_eq!(state.entities.body(slot).attack_cooldown, 2);
}

#[test]
fn early_rest_wakes_for_an_edit_in_the_neighboring_footprint_chunk() {
    let (mut state, slot) = resting_cow();
    state.entities.set_pos(slot, [15.9, 101.0, 8.5]);
    assert!(can_early_rest(&mut state, slot));
    state.world.set_block(16, 100, 8, state.registry.states.air);
    state.world.fold_overlay();
    assert!(!can_early_rest(&mut state, slot));
    let _ = run_entity_phase(&mut state, true);
    assert!(
        state.entity_phase_scratch.writes.capacity() > 0,
        "the changed footprint ran its normal worker"
    );
}

#[test]
fn resting_cow_falls_when_only_a_sub_epsilon_rim_remains() {
    let (mut state, slot) = resting_cow();
    let body = state.entities.body(slot);
    let start = [9.0 + body.half_width - 5e-8, 101.0, 8.5];
    state.entities.set_pos(slot, start);
    assert!(can_early_rest(&mut state, slot));

    // Removing x=9 leaves a sliver of x=8 under the cow's west face.
    state.world.set_block(9, 100, 8, state.registry.states.air);
    state.world.fold_overlay();
    let _ = run_entity_phase(&mut state, true);
    let pos = state.entities.pos(slot);
    let vel = state.entities.vel(slot);
    let ground = state.entities.ground(slot);
    assert!(
        pos[1] < start[1] && vel[1] < 0.0 && !ground,
        "expected to fall this tick: {start:?} -> {pos:?}, {vel:?}, ground={ground}"
    );
}

#[test]
fn early_rest_retains_breeding_partners_and_suppressed_ai_in_the_snapshot() {
    let (mut state, slot) = resting_cow();
    state.entities.row_mut(slot).love = 100;
    assert!(!can_early_rest(&mut state, slot));
    let _ = run_entity_phase(&mut state, true);
    assert!(state.entity_phase_scratch.writes.capacity() > 0);
    state.entities.row_mut(slot).love = 0;
    state.entities.row_mut(slot).controls.no_ai = true;
    assert!(!can_early_rest(&mut state, slot));
    state.entities.row_mut(slot).controls.no_ai = false;
    state.entities.body_mut(slot).set_hurt_at(Some(state.tick));
    assert!(!can_early_rest(&mut state, slot));
}

#[test]
fn column_cache_does_not_keep_inactive_clocks_frozen_after_reactivation() {
    let (mut state, slot) = resting_cow();
    state.entities.body_mut(slot).attack_cooldown = 4;
    state
        .world
        .set_active_chunks(HashSet::default(), state.tick);
    let _ = run_entity_phase(&mut state, true);
    assert_eq!(state.entities.body(slot).attack_cooldown, 4);
    state
        .world
        .set_active_chunks([ChunkPos { x: 0, z: 0 }].into_iter().collect(), state.tick);
    let _ = run_entity_phase(&mut state, true);
    assert_eq!(state.entities.body(slot).attack_cooldown, 3);
}

#[test]
fn targetless_idle_ranged_and_swell_skip_worker_and_serial_special_rows() {
    for name in ["minecraft:skeleton", "minecraft:creeper"] {
        let (mut state, slot) = resting_mob(name);
        // Relative walking consumes the movement input even between sensor
        // decisions. Exercise a real dwell, not the middle of a stroll.
        let body = state.entities.body(slot);
        state.tick = (1_u64..=120)
            .find(|&tick| {
                !tick
                    .wrapping_add(body.id.0 as u64)
                    .is_multiple_of(MOB_FAR_PERIOD)
                    && mc_entity_motion::wander(body.movement, body.id.0, tick, 1.0) == [0.0; 3]
            })
            .unwrap();
        let pos = state.entities.pos(slot);
        assert!(run_entity_phase(&mut state, true).is_empty(), "{name}");
        assert_eq!(state.entities.pos(slot), pos, "{name}");
        assert_eq!(state.entity_phase_scratch.writes.capacity(), 0, "{name}");
        assert_eq!(state.entity_phase_scratch.specials.capacity(), 0, "{name}");
    }
}

#[test]
fn retained_swell_metadata_still_reaches_the_serial_special_pass() {
    let (mut state, slot) = resting_mob("minecraft:creeper");
    let appearance = Arc::make_mut(&mut state.entities.row_mut(slot).appearance);
    appearance
        .extra
        .retain(|(index, _)| *index != crate::hostile::CREEPER_SWELL_DIR_INDEX);
    appearance.extra.push((
        crate::hostile::CREEPER_SWELL_DIR_INDEX,
        mc_data::entity_data_value::EntityDataValue::VarInt(1),
    ));
    assert!(!crate::hostile::swell_metadata_neutral(
        state.entities.row(slot)
    ));
    let _ = run_entity_phase(&mut state, true);
    assert!(state.entity_phase_scratch.writes.capacity() > 0);
    assert!(state.entity_phase_scratch.specials.capacity() > 0);
    assert!(crate::hostile::swell_metadata_neutral(
        state.entities.row(slot)
    ));
}

#[test]
fn synthetic_player_body_keeps_global_motion_admission_without_player_state() {
    let (mut state, slot) = resting_cow();
    state.entities.set_kind(
        slot,
        EntityKind::Player {
            connection: mc_domain::ConnectionId(991),
        },
    );
    let body = state.entities.body_mut(slot);
    body.pickup_delay = 3;
    state
        .world
        .set_active_chunks(HashSet::default(), state.tick);
    let _ = run_entity_phase(&mut state, true);
    assert_eq!(state.entities.body(slot).pickup_delay, 2);
    assert!(state.entity_phase_scratch.players.capacity() > 0);
    assert!(state.entity_phase_scratch.writes.capacity() > 0);
}

#[test]
fn cached_id_phase_matches_wrapping_decisions_at_tick_and_id_boundaries() {
    for id in [i32::MIN, -1, 0, 1, 2, i32::MAX] {
        let flags = ((id as u64 & 3) as u16) << MOTION_PHASE_SHIFT;
        for tick in [0, 1, 2, 3, 254, 255, 256, u64::MAX - 1, u64::MAX] {
            for period in [1, 2, 4] {
                assert_eq!(
                    motion_thinks(tick, flags, period),
                    tick.wrapping_add(id as u64)
                        .is_multiple_of(u64::from(period)),
                    "id={id} tick={tick} period={period}",
                );
            }
        }
    }
}

fn admission_oracle(state: &TickState, global_players: bool) -> Vec<EntitySlot> {
    state
        .entities
        .slots()
        .filter(|&slot| {
            let pos = state.entities.pos(slot);
            state.world.is_active(
                mc_physics::mth::floor_i32(pos[0]).div_euclid(16),
                mc_physics::mth::floor_i32(pos[2]).div_euclid(16),
            ) || global_players && state.players.contains_key(&state.entities.body(slot).id)
        })
        .collect()
}

#[test]
fn active_admission_dense_range_survives_compaction_and_reuses_capacity() {
    let (mut state, first) = resting_cow();
    let middle = state.spawn_mob(state.registry.cow_type_id, [24.5, 101.0, 8.5], 10.0);
    let tail = state.spawn_mob(state.registry.cow_type_id, [8.5, 101.0, 8.5], 10.0);
    state.entities.body_mut(first).alive = false;
    state.remove_entity(state.entities.slot_of(middle).unwrap());
    let slots = active_entity_slots(&mut state, false);
    assert_eq!(slots, vec![EntitySlot(0), EntitySlot(1)]);
    let capacity = slots.capacity();
    state.serial_entity_slots = slots;
    let slots = active_entity_slots(&mut state, true);
    assert_eq!(slots, vec![EntitySlot(0), EntitySlot(1)]);
    assert_eq!(slots.capacity(), capacity);
    state.serial_entity_slots = slots;
    state
        .entities
        .set_pos(state.entities.slot_of(tail).unwrap(), [64.5, 101.0, 8.5]);
    let expected = admission_oracle(&state, false);
    assert_eq!(active_entity_slots(&mut state, false), expected);
    assert_eq!(
        state.serial_entity_marks.capacity(),
        0,
        "mixed activity still uses dense admission without a mark buffer"
    );
}

#[test]
fn active_admission_rebuilds_after_removal_and_keeps_player_modes_distinct() {
    let (mut state, cow_slot) = resting_cow();
    let cow = state.entities.body(cow_slot).id;
    let connection = ConnectionId(992);
    let _ = run_tick(
        &mut state,
        &[PlayerInput::Join {
            connection,
            uuid: uuid::Uuid::from_u128(992),
            name: "admission".to_owned(),
            permission_level: 0,
        }],
    );
    let player = state.connections.entity_of(connection).unwrap();
    state.entities.set_pos(
        state.entities.slot_of(player).unwrap(),
        [128.5, 101.0, 128.5],
    );
    state
        .world
        .set_active_chunks([ChunkPos { x: 0, z: 0 }].into_iter().collect(), state.tick);
    for global_players in [false, true] {
        let expected = admission_oracle(&state, global_players);
        let slots = active_entity_slots(&mut state, global_players);
        assert_eq!(slots, expected);
        state.serial_entity_slots = slots;
    }
    // The previous player-inclusive marks must not survive dense compaction.
    state.remove_entity(state.entities.slot_of(cow).unwrap());
    let expected = admission_oracle(&state, false);
    assert_eq!(active_entity_slots(&mut state, false), expected);
}

#[test]
fn dense_motion_admission_freezes_only_the_inactive_column() {
    let (mut state, active) = resting_cow();
    let inactive = state.spawn_mob(state.registry.cow_type_id, [24.5, 101.0, 8.5], 10.0);
    let inactive = state.entities.slot_of(inactive).unwrap();
    state.entities.body_mut(active).pickup_delay = 3;
    state.entities.body_mut(inactive).pickup_delay = 3;
    state
        .world
        .set_active_chunks([ChunkPos { x: 0, z: 0 }].into_iter().collect(), state.tick);
    assert!(state.entities.has_exact_chunk_membership());
    let expected = admission_oracle(&state, false);
    assert_eq!(active_entity_slots(&mut state, false), expected);
    let _ = run_entity_phase(&mut state, true);
    assert_eq!(state.entities.body(active).pickup_delay, 2);
    assert_eq!(state.entities.body(inactive).pickup_delay, 3);
}

#[test]
fn old_cross_column_type_membership_retains_indexed_admission() {
    let (mut state, slot) = resting_mob("minecraft:villager");
    state.entities.set_kind(
        slot,
        EntityKind::Mob {
            type_id: state.registry.cow_type_id,
        },
    );
    let (body, row) = state.entities.parts_mut(slot);
    row.villager = None;
    body.pickup_delay = 3;
    state.entities.set_pos(slot, [24.5, 101.0, 8.5]);
    state
        .world
        .set_active_chunks([ChunkPos { x: 0, z: 0 }].into_iter().collect(), state.tick);
    assert!(!state.entities.has_exact_chunk_membership());
    assert!(!state.world.is_active(1, 0));
    for global_players in [false, true] {
        let slots = active_entity_slots(&mut state, global_players);
        assert_eq!(
            slots,
            vec![slot],
            "the old active membership remains authoritative"
        );
        state.serial_entity_slots = slots;
    }
    let _ = run_entity_phase(&mut state, true);
    assert_eq!(state.entities.body(slot).pickup_delay, 2);
}

#[test]
fn sparse_admission_retains_indexed_path_for_dormant_rows() {
    let (mut state, active) = resting_cow();
    for _ in 0..3 {
        state.spawn_mob(state.registry.cow_type_id, [24.5, 101.0, 8.5], 10.0);
    }
    state
        .world
        .set_active_chunks([ChunkPos { x: 0, z: 0 }].into_iter().collect(), state.tick);
    assert_eq!(state.serial_entity_marks.capacity(), 0);
    assert_eq!(active_entity_slots(&mut state, true), vec![active]);
    assert!(
        state.serial_entity_marks.capacity() >= state.entities.len(),
        "mostly dormant rows must use indexed admission, not scan cold IDs"
    );
}

#[test]
fn worker_snapshot_keeps_rare_state_in_entity_store() {
    // Exact ratchet: one `RareMotion` (32 B) instead of two `Option<[f64; 3]>`
    // (64 B). The control restores the two fields as a size-only regression and
    // this equality fails.
    let bytes = std::mem::size_of::<ReadRow>();
    assert_eq!(
        bytes, 224,
        "hot combat/breeding scalar snapshot copies {bytes} bytes; the exact bound is 224"
    );
}

// R6b admission, before the partially-active dense path. Keep this indexed
// reference separate from the position-based correctness oracle above.
fn r6b_active_entity_slots(state: &mut TickState, global_players: bool) -> Vec<EntitySlot> {
    let mut slots = std::mem::take(&mut state.serial_entity_slots);
    slots.clear();
    let all_active = state
        .entities
        .villager_chunks()
        .keys()
        .all(|chunk| state.world.is_active(chunk.x, chunk.z))
        && state
            .entities
            .brain_sensor_chunks()
            .keys()
            .all(|chunk| state.world.is_active(chunk.x, chunk.z));
    if all_active {
        slots.extend(state.entities.slots());
        return slots;
    }
    let mut marks = std::mem::take(&mut state.serial_entity_marks);
    marks.resize(state.entities.len(), 0);
    let mut admitted = 0;
    for chunk in state
        .world
        .active_positions()
        .filter(|chunk| state.world.is_active(chunk.x, chunk.z))
    {
        state.entities.for_each_slot_in_chunk(chunk, |slot| {
            let mark = &mut marks[slot.0 as usize];
            admitted += usize::from(*mark == 0);
            *mark = 1;
        });
    }
    if global_players {
        for id in state.players.keys() {
            if let Some(slot) = state.entities.slot_of_any(*id) {
                let mark = &mut marks[slot.0 as usize];
                admitted += usize::from(*mark == 0);
                *mark = 1;
            }
        }
    }
    slots.reserve(admitted);
    for (index, &marked) in marks.iter().enumerate() {
        if marked != 0 {
            slots.push(EntitySlot(index as u32));
        }
    }
    marks.clear();
    state.serial_entity_marks = marks;
    slots
}

#[test]
#[ignore = "algorithm-level release timing; requires Main's exclusive perf GO"]
fn sparse_and_almost_active_admission_algorithm_micro() {
    const ROWS: usize = 100_000;
    const ITERATIONS: usize = 1024;
    type Admission = fn(&mut TickState, bool) -> Vec<EntitySlot>;

    let (mut state, _) = resting_cow();
    let _ = run_tick(
        &mut state,
        &[PlayerInput::Join {
            connection: ConnectionId(993),
            uuid: uuid::Uuid::from_u128(993),
            name: "admission-micro".to_owned(),
            permission_level: 0,
        }],
    );
    assert_eq!(state.players.len(), 1);
    let chunks: Vec<_> = (0..100).map(|x| ChunkPos { x, z: 0 }).collect();
    state
        .world
        .ensure_blocking(&chunks.iter().copied().map(|pos| (pos, 0)).collect());
    let position = |index: usize| [(index / 1000) as f64 * 16.0 + 8.5, 101.0, 8.5];
    for index in 0..state.entities.len() {
        state
            .entities
            .set_pos(EntitySlot(index as u32), position(index));
    }
    while state.entities.len() < ROWS {
        state.spawn_mob(
            state.registry.cow_type_id,
            position(state.entities.len()),
            10.0,
        );
    }
    assert_eq!(state.entities.len(), ROWS);
    assert_eq!(state.entities.brain_sensor_chunks().len(), 100);
    assert!(state.entities.villager_chunks().is_empty());
    assert!(state.entities.has_exact_chunk_membership());

    for active_chunks in [1, 99] {
        state.world.set_active_chunks(
            chunks[..active_chunks].iter().copied().collect(),
            state.tick,
        );
        assert_eq!(prefer_dense_entity_admission(&state), active_chunks == 99);
        let expected = r6b_active_entity_slots(&mut state, true);
        assert_eq!(expected.len(), active_chunks * 1000);
        state.serial_entity_slots = expected.clone();
        let follow_up: Admission = active_entity_slots;
        let reference: Admission = r6b_active_entity_slots;
        for run in [follow_up, reference] {
            for _ in 0..8 {
                let slots = run(&mut state, true);
                assert_eq!(slots, expected);
                state.serial_entity_slots = slots;
            }
        }
        let slot_capacity = state.serial_entity_slots.capacity();
        let mark_capacity = state.serial_entity_marks.capacity();
        let mut samples = Vec::new();
        let mut elapsed_ns = [0.0; 4];
        for (leg, (label, run)) in [
            ("B_follow_up", follow_up),
            ("A_r6b_reference", reference),
            ("B_follow_up", follow_up),
            ("A_r6b_reference", reference),
        ]
        .into_iter()
        .enumerate()
        {
            let run = std::hint::black_box(run);
            let start = std::time::Instant::now();
            for _ in 0..ITERATIONS {
                let slots = run(std::hint::black_box(&mut state), true);
                std::hint::black_box(&slots);
                state.serial_entity_slots = slots;
            }
            let ns = start.elapsed().as_nanos() as f64 / ITERATIONS as f64;
            elapsed_ns[leg] = ns;
            assert_eq!(state.serial_entity_slots, expected);
            assert_eq!(state.serial_entity_slots.capacity(), slot_capacity);
            assert_eq!(state.serial_entity_marks.capacity(), mark_capacity);
            samples.push(serde_json::json!({"algorithm": label, "ns_per_call": ns}));
        }
        let follow_up_ns = (elapsed_ns[0] + elapsed_ns[2]) / 2.0;
        let reference_ns = (elapsed_ns[1] + elapsed_ns[3]) / 2.0;
        println!(
            "ADMISSION_MICRO {}",
            serde_json::json!({
                "scope": "algorithm-level active_entity_slots, not whole-tick/native",
                "rows": ROWS,
                "players": state.players.len(),
                "occupied_chunks": 100,
                "active_chunks": active_chunks,
                "iterations_per_leg": ITERATIONS,
                "order": "B,A,B,A",
                "slot_capacity": slot_capacity,
                "mark_capacity": mark_capacity,
                "samples": samples,
                "follow_up_ns": follow_up_ns,
                "r6b_reference_ns": reference_ns,
                "follow_up_over_r6b": follow_up_ns / reference_ns,
            })
        );
    }
}

#[test]
fn dense_chunk_membership_keeps_floor_saturation_and_nan_semantics() {
    let (mut state, slot) = resting_cow();
    let id = state.entities.body(slot).id;
    for x in [
        f64::NEG_INFINITY,
        f64::MIN,
        -2_147_483_648.5,
        -16.000_000_001,
        -16.0,
        -0.001,
        -0.0,
        0.0,
        15.999_999_999,
        16.0,
        2_147_483_647.5,
        f64::MAX,
        f64::INFINITY,
        f64::NAN,
    ] {
        state.entities.set_pos(slot, [x, 101.0, x]);
        let axis = (x.floor() as i32).div_euclid(16);
        let expected = ChunkPos { x: axis, z: axis };
        assert_eq!(state.entities.chunk_of(slot), expected, "{x:?}");
        assert!(state.entities.brain_sensor_chunks()[&expected].contains(&id));
        assert!(state.entities.has_exact_chunk_membership());
    }
}

#[test]
fn resident_villager_targets_match_the_dense_scan_in_slot_order() {
    let (mut state, _) = resting_cow();
    let type_of = |state: &TickState, name: &str| {
        state
            .registry
            .entity_types
            .id_of(&mc_data::Identifier::parse(name).unwrap())
            .unwrap()
    };
    let villager = type_of(&state, "minecraft:villager");
    let zombie_villager = type_of(&state, "minecraft:zombie_villager");
    let trader = type_of(&state, "minecraft:wandering_trader");
    let cow = state.registry.cow_type_id;
    let mut spawned = Vec::new();
    for index in 0..40_u32 {
        let type_id = match index % 5 {
            0 | 1 => villager,
            2 => zombie_villager,
            3 => trader,
            _ => cow,
        };
        let x = f64::from(index) * 7.0 - 100.0;
        let id = state.spawn_mob(type_id, [x, 101.0, 8.5], 10.0);
        let slot = state.entities.slot_of(id).unwrap();
        if type_id != cow {
            let converting = type_id == zombie_villager && index % 2 == 0;
            state.entities.row_mut(slot).villager =
                Some(Box::new(crate::villager::VillagerState {
                    wandering: type_id == trader,
                    conversion_time: converting.then_some(-1),
                    ..Default::default()
                }));
        }
        spawned.push(id);
    }
    // Dead resident, a chunk-crossing resident and compaction by removal.
    let dead = state.entities.slot_of(spawned[5]).unwrap();
    state.entities.body_mut(dead).alive = false;
    let crossing = state.entities.slot_of(spawned[10]).unwrap();
    state.entities.set_pos(crossing, [-300.0, 101.0, 300.0]);
    let doomed = state.entities.slot_of(spawned[1]).unwrap();
    state.remove_entity(doomed);
    let oracle: Vec<(EntityId, [f64; 3])> = state
        .entities
        .slots()
        .filter(|slot| {
            state.entities.body(*slot).alive
                && state
                    .entities
                    .row(*slot)
                    .villager
                    .as_ref()
                    .is_some_and(|v| v.conversion_time.is_none())
        })
        .map(|slot| (state.entities.body(slot).id, state.entities.pos(slot)))
        .collect();
    assert!(oracle.len() > 10);
    assert_eq!(resident_villager_targets(&state.entities), oracle);
}

#[test]
fn parallel_row_prep_matches_the_serial_prep_including_rare_fixups() {
    let (mut state, _) = resting_cow();
    let villager = state
        .registry
        .entity_types
        .id_of(&mc_data::Identifier::parse("minecraft:villager").unwrap())
        .unwrap();
    let zombie = state
        .registry
        .entity_types
        .id_of(&mc_data::Identifier::parse("minecraft:zombie").unwrap())
        .unwrap();
    let dolphin = state
        .registry
        .entity_types
        .id_of(&mc_data::Identifier::parse("minecraft:dolphin").unwrap())
        .unwrap();
    state.spawn_mob(dolphin, [9.5, 101.0, 8.5], 10.0);
    let chunks: Vec<_> = (0..2).map(|x| ChunkPos { x, z: 0 }).collect();
    state
        .world
        .set_active_chunks(chunks.iter().copied().collect(), 1);
    for index in 0..(3 * PREP_CHUNK + 777) as u32 {
        let x = 8.5 + f64::from(index % 8);
        let type_id = match index % 7 {
            0 => zombie,
            3 => villager,
            _ => state.registry.cow_type_id,
        };
        let id = state.spawn_mob(type_id, [x, 101.0, 8.5], 10.0);
        let slot = state.entities.slot_of(id).unwrap();
        if type_id == state.registry.cow_type_id {
            state.entities.row_mut(slot).love = 600;
        }
        if index % 7 == 3 && index % 21 == 3 {
            // No-AI plugin NPC with a committed route: a rare, serial-only input.
            let row = state.entities.row_mut(slot);
            row.controls.no_ai = true;
            row.persistent = true;
            row.villager = Some(Box::new(crate::villager::VillagerState {
                navigation_path: vec![crate::boundary::BlockPos {
                    x: 10,
                    y: 101,
                    z: 8,
                }],
                ..Default::default()
            }));
        }
    }
    state.entities.prepare_motion_hints(&state.registry);
    let periods: Vec<u8> = (0..state.entities.len())
        .map(|index| [1, 2, MOB_FAR_PERIOD as u8, 0][index % 4])
        .collect();
    let env = PrepEnv {
        targets_empty: true,
        villagers_empty: resident_villager_targets(&state.entities).is_empty(),
        unchanged_since: state.entity_phase_revision,
        rest_proofs: None,
        passive: None,
    };
    let mut serial = PrepChunk::default();
    prepare_rows(&state, &periods, &env, false, &mut serial);
    let mut parallel = PrepChunk::default();
    prepare_rows(&state, &periods, &env, true, &mut parallel);
    assert!(serial.rows.len() > 2 * PREP_CHUNK);
    assert!(
        serial
            .rows
            .iter()
            .any(|row| matches!(row.rare_motion, RareMotion::Plugin(_)))
    );
    assert!(serial.rare.is_empty() && parallel.rare.is_empty());
    assert_eq!(serial.summary, parallel.summary);
    assert!(parallel.summary.has_dolphin);
    assert_eq!(
        parallel.summary.consumers[0],
        serial
            .rows
            .iter()
            .filter(|row| row.chaser && row.alive)
            .count()
    ); // Zombies are the only chase-consumer class in this fixture.
    let mut expected_cells: HashMap<(i32, i32), Vec<usize>> = HashMap::default();
    for (index, row) in serial.rows.iter().enumerate() {
        if row.breed_ready && row.alive {
            expected_cells
                .entry((
                    mc_physics::mth::floor_i32(row.pos[0]) / 4,
                    mc_physics::mth::floor_i32(row.pos[2]) / 4,
                ))
                .or_default()
                .push(index);
        }
    }
    assert!(!expected_cells.is_empty());
    assert_eq!(parallel.summary.cow_cells, expected_cells);
    assert_eq!(format!("{:?}", serial.rows), format!("{:?}", parallel.rows));
    assert_eq!(serial.specials, parallel.specials);
    assert_eq!(serial.resting, parallel.resting);
    let slots: Vec<_> = serial.rows.iter().map(|row| row.slot.0).collect();
    assert!(slots.windows(2).all(|pair| pair[0] < pair[1]));
    // The fix-up equals the all-in-one helper path for every rare row.
    for row in &serial.rows {
        let view = PrepView::of(&state);
        let flags = state.entities.motion_flags(row.slot);
        let period = periods[row.slot.0 as usize];
        let rare = RarePrep::of(&state, row.slot);
        let (expected, _) = read_row(&view, row.slot, flags, period, &rare);
        assert_eq!(format!("{row:?}"), format!("{expected:?}"));
    }
}

#[test]
fn admission_buffers_are_pooled_across_prepares() {
    // The parallel pass used to build one `Vec<Admission>` set per chunk on every
    // tick (three inner `Vec`s each), so a repeated prepare constructed every
    // `AdmissionPart` again. The buffers now live in the phase scratch: over the
    // whole slot range (nine pool chunks) a repeated prepare of the same
    // population must construct none of them. The counter is exact and does not
    // depend on the allocator reusing an address.
    let (mut state, _) = resting_cow();
    let cow = state.registry.cow_type_id;
    // Cover the first (direct) and second (buffered) ranges of nine.
    for index in 0..PREP_CHUNK as u32 + 64 {
        state.spawn_mob(cow, [8.5 + f64::from(index % 8), 101.0, 8.5], 10.0);
    }
    state.entities.prepare_motion_hints(&state.registry);
    let mut periods: Vec<u8> = vec![0; PREP_CHUNK * 8 + 64];
    let entity_count = state.entities.len();
    for (index, period) in periods.iter_mut().take(entity_count).enumerate() {
        *period = u8::from(index % 4 != 0);
    }
    let env = PrepEnv {
        targets_empty: true,
        villagers_empty: true,
        unchanged_since: state.entity_phase_revision,
        rest_proofs: None,
        passive: None,
    };
    let mut out = PrepChunk::default();
    let _ = take_admission_parts_constructed();
    prepare_rows(&state, &periods, &env, true, &mut out);
    assert!(
        take_admission_parts_constructed() >= 9,
        "the first prepare must build every admission buffer of the slot range"
    );
    let capacities = (out.rows.capacity(), out.parts[1].kept.capacity());
    assert!(capacities.0 > 0 && capacities.1 > 0);
    out.rows.clear();
    out.resting.clear();
    out.specials.clear();
    out.rare.clear();
    prepare_rows(&state, &periods, &env, true, &mut out);
    // The count is exact because nextest runs each test in its own process, so
    // no other test constructs an `AdmissionPart` concurrently.
    assert_eq!(
        take_admission_parts_constructed(),
        0,
        "a repeated prepare must not construct admission buffers: the pool is reused"
    );
    // The pooled set is the API the fix adds; checked after the count so a
    // pre-fix tree reds at the count, not at a preserved-API assertion.
    assert_eq!(
        out.parts.len(),
        9,
        "the pool must cover the whole nine-chunk slot range"
    );
    assert_eq!(
        (out.rows.capacity(), out.parts[1].kept.capacity()),
        capacities
    );
}

#[test]
#[ignore = "algorithm-level release timing; run in the perf lane"]
fn parallel_row_prep_algorithm_micro() {
    let rows: usize = std::env::var("PREP_ROWS")
        .map(|value| value.parse().expect("PREP_ROWS must be an integer"))
        .unwrap_or(100_000);
    let iterations: usize = std::env::var("PREP_ITERATIONS")
        .map(|value| value.parse().expect("PREP_ITERATIONS must be an integer"))
        .unwrap_or(20);
    println!(
        "PREP_MICRO size_of_read_row={}",
        std::mem::size_of::<ReadRow>()
    );
    let (mut state, _) = resting_cow();
    while state.entities.len() < rows {
        let index = state.entities.len();
        let id = state.spawn_mob(
            state.registry.cow_type_id,
            [8.5 + (index % 8) as f64, 101.0, 8.5],
            10.0,
        );
        let slot = state.entities.slot_of(id).unwrap();
        state.entities.set_vel(slot, [0.0, -0.08, 0.0]);
    }
    state.entities.prepare_motion_hints(&state.registry);
    let periods: Vec<u8> = (0..rows).map(|index| [1, 2, 4][index % 3]).collect();
    let env = PrepEnv {
        targets_empty: true,
        villagers_empty: true,
        unchanged_since: state.entity_phase_revision,
        rest_proofs: None,
        passive: None,
    };
    let mut out = PrepChunk::default();
    let mut expected = None;
    let mut elapsed = [0.0_f64; 4];
    for (leg, (label, parallel)) in [
        ("B_parallel", true),
        ("A_serial", false),
        ("B_parallel", true),
        ("A_serial", false),
    ]
    .into_iter()
    .enumerate()
    {
        let cpu_before = proc_cpu_ticks();
        let mut total = std::time::Duration::ZERO;
        for _ in 0..iterations {
            out.rows.clear();
            out.specials.clear();
            out.resting.clear();
            let start = std::time::Instant::now();
            prepare_rows(
                &state,
                &periods,
                &env,
                std::hint::black_box(parallel),
                &mut out,
            );
            total += start.elapsed();
            std::hint::black_box(&out.rows);
        }
        let cpu = proc_cpu_ticks() - cpu_before;
        use std::hash::{Hash, Hasher};
        let mut hasher = std::collections::hash_map::DefaultHasher::new();
        for row in &out.rows {
            format!("{row:?}").hash(&mut hasher);
        }
        format!("{:?}", out.resting).hash(&mut hasher);
        let digest = hasher.finish();
        assert_eq!(*expected.get_or_insert(digest), digest);
        elapsed[leg] = total.as_secs_f64() * 1e3 / iterations as f64;
        println!(
            "PREP_MICRO leg={leg} {label} ms={:.3} cpu_ticks={} iterations={} rows={} resting={}",
            elapsed[leg],
            cpu,
            iterations,
            out.rows.len(),
            out.resting.len()
        );
    }
    println!(
        "{}",
        serde_json::json!({
            "scope": "algorithm-level prepare_rows, not whole-tick",
            "rows": rows,
            "order": "B,A,B,A",
            "parallel_ms": (elapsed[0] + elapsed[2]) / 2.0,
            "serial_ms": (elapsed[1] + elapsed[3]) / 2.0,
            "threads": rayon::current_num_threads(),
        })
    );
}

fn proc_cpu_ticks() -> u64 {
    let stat = std::fs::read_to_string("/proc/self/stat").unwrap();
    let fields: Vec<_> = stat
        .rsplit_once(')')
        .unwrap()
        .1
        .split_whitespace()
        .collect();
    fields[11].parse::<u64>().unwrap() + fields[12].parse::<u64>().unwrap()
}

fn full_step_without_early_rest(
    state: &TickState,
    slot: EntitySlot,
) -> (MoveWrite, Vec<RawIntent>) {
    full_step_with_period(state, slot, 1)
}

fn full_step_with_period(
    state: &TickState,
    slot: EntitySlot,
    period: u8,
) -> (MoveWrite, Vec<RawIntent>) {
    let view = PrepView::of(state);
    let flags = state.entities.motion_flags(slot);
    let row = read_row(&view, slot, flags, period, &RarePrep::of(state, slot)).0;
    let targets = [];
    let players: Vec<_> = state
        .entities
        .player_slots()
        .filter(|&slot| state.entities.body(slot).alive)
        .map(|slot| (state.entities.body(slot).id, state.entities.pos(slot)))
        .collect();
    let passive_players = mc_target_grid::TargetGrid::linear(&players);
    let cow_cells = HashMap::default();
    let dolphin_targets = std::collections::HashMap::default();
    let world = &state.world;
    let loaded = |x: i32, z: i32| world.has_chunk(x.div_euclid(16), z.div_euclid(16));
    let revision = |x, z| world.chunk_revision(x, z);
    let ctx = StepCtx {
        land_goals: &state.entity_phase_scratch.land_goals,
        dolphin_targets: &dolphin_targets,
        rows: std::slice::from_ref(&row),
        entities: &state.entities,
        retained_targets: &state.hostile.targets,
        battle: &state.hostile.battle,
        players: mc_target_grid::TargetGrid::for_consumers(&targets, 0),
        passive: passive_follow::Context::new(state, &passive_players),
        dolphin_toys: &[],
        villagers: mc_target_grid::TargetGrid::for_consumers(&targets, 0),
        golem_targets: mc_target_grid::TargetGrid::for_consumers(&targets, 0),
        piglin_targets: mc_target_grid::TargetGrid::for_consumers(&targets, 0),
        zoglin_targets: mc_target_grid::TargetGrid::for_consumers(&targets, 0),
        cow_cells: &cow_cells,
        world: &state.world,
        chunk_loaded: &loaded,
        registry: &state.registry,
        tick: state.tick,
        chunk_revision: &revision,
        unchanged_since: state.entity_phase_revision,
        difficulty: state.difficulty,
        sky_darken: if state.dimension.has_weather() {
            mc_light::sky_darken(state.day_time, state.rain_level, state.thunder_level)
        } else {
            15
        },
    };
    let reader = state.world.physics_reader();
    step_entity(&row, &ctx, &reader)
}

/// The battle facing rule at the phase (receipts/BattleJitterClient): a moving
/// battle soldier or horse without a look target holds its rotation on a step
/// against its previous velocity and turns on one along it. A resting battle
/// row skips its step without a physics proof, so its full step must keep
/// every bit of the rest.
#[test]
fn battle_rows_hold_facing_on_reversing_steps_and_rest_matches_full_step() {
    for species in ["minecraft:husk", "minecraft:horse"] {
        let (mut state, slot) = resting_mob(species);
        state.entities.set_faction(slot, 1);
        state.entities.set_rot(slot, 30.0, 12.0);
        let rotation = state.entities.rot(slot).map(f32::to_bits);
        let pos = state.entities.pos(slot);
        assert!(can_early_rest(&mut state, slot), "{species} rests");
        let (rest, _) = full_step_without_early_rest(&state, slot);
        assert_eq!(
            rest.pos.map(f64::to_bits),
            pos.map(f64::to_bits),
            "{species}"
        );
        assert_eq!(rest.vel.map(f64::to_bits), [0.0_f64; 3].map(f64::to_bits));
        assert_eq!(rest.rotation.map(f32::to_bits), rotation, "{species}");
        let len = state.entities.len();
        let drive = |state: &mut TickState, x: f64| {
            let columns = &mut state.hostile.battle.columns;
            columns.drive_by_slot.resize(len, [0.0; 3]);
            columns.drive_by_slot[slot.0 as usize] = [x, 0.0, 0.0];
        };
        // Last tick +x at .04 block/tick; this tick back at .02.
        state.entities.set_vel(slot, [0.8, 0.0, 0.0]);
        drive(&mut state, -0.4);
        let (held, _) = full_step_without_early_rest(&state, slot);
        assert!(held.pos[0] < pos[0], "{species} steps back");
        assert_eq!(held.rotation.map(f32::to_bits), rotation, "{species} holds");
        drive(&mut state, 0.4);
        let (turned, _) = full_step_without_early_rest(&state, slot);
        assert!(turned.pos[0] > pos[0], "{species} steps on");
        assert_eq!(turned.rotation[0], -60.0, "{species} turns toward +x");
    }
}

/// A resting battle row with a look target must turn to face it
/// (BATTLE-REST-SKIPS-TARGET-FACING, receipts/BattleYawHold) and rest again
/// once it does. Since D36 the facing projection (`battle::facing`) publishes
/// the rotation the step writes and the guard admits the rest only when that
/// rotation is the stored one, bit for bit: the head turns toward the target
/// (a 20 degree dead zone on the smoothed bearing, 15 degrees per tick, landing
/// on the current bearing) and the body follows the client's body rule.
///
/// `run_entity_phase(_, true)` cannot carry this test: it runs `battle::step`,
/// which clears the projection of a battle that is not running. The test
/// drives the decisions the phase makes per tick: the projection
/// (`facing::project_row`, the per-row law of `facing::project`), admission
/// (`early_entity_rest` through `can_early_rest`) and, only when the rest is
/// refused, the production step whose rotation write it applies.
#[test]
fn resting_battle_row_with_a_look_target_faces_it_and_then_rests() {
    let bearing = |target: [f64; 3], pos: [f64; 3]| {
        -((mc_physics::mth::atan2(target[0] - pos[0], target[2] - pos[2]) as f32)
            * mc_physics::mth::RAD_TO_DEG)
    };
    let error = |yaw: f32, wanted: f32| (yaw - wanted + 180.0).rem_euclid(360.0) - 180.0;
    let enemy = mc_domain::EntityId(9_999);
    for species in ["minecraft:husk", "minecraft:horse"] {
        let (mut state, slot) = resting_mob(species);
        state.entities.set_faction(slot, 1);
        let pos = state.entities.pos(slot);
        // One battle tick; true when the row rests.
        let tick = |state: &mut TickState, target: [f64; 3]| {
            crate::battle::facing::project_row(state, slot, Some((enemy, target)));
            if can_early_rest(state, slot) {
                return true;
            }
            let (write, intents) = full_step_without_early_rest(state, slot);
            assert!(intents.is_empty(), "{species} emits no intent");
            assert_eq!(
                write.pos.map(f64::to_bits),
                pos.map(f64::to_bits),
                "{species} does not walk"
            );
            state.entities.set_facing(slot, write.rotation);
            false
        };
        // What the client draws: the projection's body for a split row (its
        // stored yaw stands), the stored yaw for the whole-body look.
        let drawn = |state: &TickState| match state.hostile.battle.facing.of(slot) {
            Some(mc_entity_motion::Facing::Set { body, .. }) => body,
            Some(mc_entity_motion::Facing::Look { .. }) => state.entities.rot(slot)[0],
            other => panic!("{species}: {other:?}"),
        };
        // Inside the dead zone the row keeps resting: 10 degrees off +z.
        state.entities.set_facing(slot, [0.0; 3]);
        let near = [
            pos[0] - 4.0 * 10.0_f64.to_radians().tan(),
            pos[1],
            pos[2] + 4.0,
        ];
        for _ in 0..3 {
            assert!(
                tick(&mut state, near),
                "{species} rests inside the dead zone"
            );
        }
        // Off-axis, and a yaw beyond 256 degrees that `look` never normalizes.
        state.hostile.battle.facing.clear();
        state.entities.set_facing(slot, [300.0, 12.0, 300.0]);
        let target = [pos[0] + 3.0, pos[1], pos[2] + 7.0];
        // The guard pin: with the facing behind the target the rest is refused
        // (red without the fix, where the row rests).
        assert!(
            !tick(&mut state, target),
            "{species} must not rest while its facing is behind the target"
        );
        // The head turns in at most 3 rate steps; the body holds for 10 stable
        // ticks (resting: the projection is the stored rotation) and then
        // aligns over 10, stepping only on the ticks it changes.
        let mut stepped = 1;
        for _ in 0..40 {
            stepped += usize::from(!tick(&mut state, target));
        }
        assert!(
            stepped < 20,
            "{species} rests between its turns: {stepped} steps"
        );
        let [yaw, pitch, head] = state.entities.rot(slot);
        let wanted = bearing(target, pos);
        assert!(
            error(head, wanted).abs() < 0.01,
            "{species} looks at the target: head {head} wanted {wanted}"
        );
        assert!(
            error(drawn(&state), wanted).abs() < 0.01,
            "{species} drawn body follows: {} wanted {wanted}",
            drawn(&state)
        );
        if matches!(
            state.hostile.battle.facing.of(slot),
            Some(mc_entity_motion::Facing::Set { .. })
        ) {
            assert_eq!(
                yaw.to_bits(),
                300.0_f32.to_bits(),
                "{species}: a standing split row writes no yaw"
            );
        }
        assert!(pitch.abs() < 2.0, "{species} levels its pitch: {pitch}");
        // Resting again with a still target: no step, so nothing can move.
        let rotation = state.entities.rot(slot).map(f32::to_bits);
        for _ in 0..3 {
            state.tick += 1;
            assert!(
                tick(&mut state, target),
                "{species} keeps resting while the target stands"
            );
        }
        assert_eq!(
            state.entities.rot(slot).map(f32::to_bits),
            rotation,
            "{species} holds a still target's facing"
        );
        // A new bearing 23 degrees away wakes the row and it turns to it.
        let moved = [pos[0], pos[1], pos[2] + 4.0];
        let mut stepped = 0;
        for _ in 0..40 {
            stepped += usize::from(!tick(&mut state, moved));
        }
        assert!(stepped > 0, "{species} turned");
        assert!(tick(&mut state, moved), "{species} rests again");
        let [yaw, _, head] = state.entities.rot(slot);
        let wanted = bearing(moved, pos);
        assert!(
            error(head, wanted).abs() < 0.01 && error(drawn(&state), wanted).abs() < 0.01,
            "{species} faces the new bearing: drawn {} yaw {yaw} head {head} wanted {wanted}",
            drawn(&state)
        );
        assert_eq!(
            state.entities.pos(slot),
            pos,
            "{species} still does not walk"
        );
    }
}

/// BATTLE-REST-SKIPS-TARGET-FACING through the rest guard (`can_early_rest`):
/// the rest tolerance is half a wire quantum on the signed yaw error, wrapped
/// across +-180 degrees: just inside rests, just outside steps; a head off its
/// body steps. Since D36 this tolerance is the guard of the rows that keep the
/// previous whole-body look (a foot husk whose charge bonus lasts here; also
/// riders and head-on-body mobs), read from the projection as `Facing::Look`;
/// the other standing rows rest only on a bit-identical projected rotation.
#[test]
fn battle_rest_tolerance_is_half_a_quantum_on_the_wrapped_yaw_error() {
    let (mut state, slot) = resting_mob("minecraft:husk");
    state.entities.set_faction(slot, 1);
    let id = state.entities.body(slot).id;
    state.hostile.battle.combat.charge_from(id, 0);
    let pos = state.entities.pos(slot);
    let enemy = mc_domain::EntityId(9_999);
    let rests = |state: &mut TickState, dx: f64, dz: f64| {
        let target = [pos[0] + dx, pos[1], pos[2] + dz];
        crate::battle::facing::project_row(state, slot, Some((enemy, target)));
        can_early_rest(state, slot)
    };
    // tan(0.703125 deg) * 4 = 0.0491 blocks of lateral offset at 4 blocks.
    state.entities.set_facing(slot, [0.0; 3]);
    assert!(rests(&mut state, 0.0480, 4.0), "0.687 deg rests");
    assert!(!rests(&mut state, 0.0502, 4.0), "0.719 deg steps");
    // Behind the row: 179.9 deg against a 180 deg bearing is 0.1 deg, not 359.9.
    state.entities.set_facing(slot, [179.9, 0.0, 179.9]);
    assert!(
        rests(&mut state, 0.0, -4.0),
        "the yaw error wraps across +-180"
    );
    state.entities.set_facing(slot, [0.0, 0.0, 30.0]);
    assert!(!rests(&mut state, 0.0480, 4.0), "a head off its body steps");
}

/// A standing battle row never had the hold: the old selector was
/// `battle && !standing`, so a NoAI battle mob kept the legacy facing and an
/// impulse turned it. Narrowing the legacy facing to the hold's selector would
/// have frozen its yaw at zero (review of this slice).
#[test]
fn standing_battle_row_keeps_the_legacy_facing_on_an_impulse() {
    let (mut state, slot) = resting_mob("minecraft:husk");
    state.entities.set_faction(slot, 1);
    state.entities.set_rot(slot, 0.0, 0.0);
    state.entities.row_mut(slot).controls.no_ai = true;
    state.entities.set_horizontal_impulse(slot, [8.0, 0.0]);
    let (moved, _) = full_step_without_early_rest(&state, slot);
    assert!(moved.pos[0] > 0.0, "the impulse moves the body");
    assert!(
        moved.rotation[0] < -10.0,
        "the legacy look turns it toward the impulse, not holds it at 0: {}",
        moved.rotation[0]
    );
}

/// A mounted battle rider is not a standing row (`taming::suppress_ai` is
/// fenced by `!battle`), so the facing rule covers it. Without a target its own
/// step does not move it sideways; it keeps yaw, pitch and head, where the old
/// look would pitch it toward its post-step velocity.
#[test]
fn battle_rider_without_target_holds_yaw_pitch_and_head() {
    let (mut state, horse_slot) = resting_mob("minecraft:horse");
    let pos = state.entities.pos(horse_slot);
    let horse = state.entities.body(horse_slot).id;
    let husk = state.registry.entity_type_id("minecraft:husk").unwrap();
    let rider = state.spawn_mob(husk, pos, 20.0);
    let rider_slot = state.entities.slot_of(rider).unwrap();
    state.entities.set_faction(horse_slot, 1);
    state.entities.set_faction(rider_slot, 1);
    crate::battle::cavalry::mount(&mut state, rider, horse).unwrap();
    crate::mounts::tick(&mut state, &mut crate::boundary::ChangeSet::default());
    assert_eq!(
        state.entities.row(rider_slot).entity_life.mount.vehicle,
        Some(horse)
    );
    state.entities.set_rot(rider_slot, 30.0, 12.0);
    let rotation = state.entities.rot(rider_slot);
    let (write, _) = full_step_without_early_rest(&state, rider_slot);
    let start = state.entities.pos(rider_slot);
    assert_eq!(
        [write.pos[0], write.pos[2]].map(f64::to_bits),
        [start[0], start[2]].map(f64::to_bits)
    );
    assert_eq!(
        write.rotation.map(f32::to_bits),
        rotation.map(f32::to_bits),
        "the rider holds yaw, pitch and head"
    );
    let old = mc_entity_motion::look(
        rotation,
        mc_physics::Vec3::new(write.pos[0], write.pos[1], write.pos[2]),
        mc_physics::Vec3::new(write.vel[0], write.vel[1], write.vel[2]),
        None,
    );
    assert_ne!(old[1], rotation[1], "the old look pitches the rider");
}

/// Vanilla `LookControl.resetXRotOnTick` (26.3 default true): a mob with no
/// look target levels its pitch while airborne and after landing. A stale
/// skyward pitch must not rest or be stranded by the non-decision shortcut,
/// and a vertical hop with nothing to look at must not pitch upward.
#[test]
fn mob_without_a_target_levels_pitch_on_a_hop_and_at_rest() {
    let (mut state, slot) = resting_mob("minecraft:zombie");
    state.entities.set_rot(slot, 30.0, -72.0);
    assert_eq!(state.entities.rot(slot), [30.0, -72.0, 30.0]);
    assert!(
        !can_early_rest(&mut state, slot),
        "a skyward pitch cannot rest without a step"
    );
    let (step_write, _) = full_step_with_period(&state, slot, MOB_FAR_PERIOD as u8);
    assert_eq!(step_write.pos, state.entities.pos(slot));
    assert_eq!(step_write.rotation[0], 30.0);
    assert_eq!(step_write.rotation[1], 0.0, "rest shortcut kept the pitch");
    assert_eq!(step_write.rotation[2], 30.0);
    let _ = run_entity_phase(&mut state, true);
    assert_eq!(state.entities.rot(slot)[1], 0.0, "persisted skyward pitch");

    let (mut state, slot) = resting_mob("minecraft:zombie");
    state.entities.set_ground(slot, false);
    state.entities.set_vel(slot, [0.0, 8.0, 0.0]);
    let before = state.entities.pos(slot)[1];
    let _ = run_entity_phase(&mut state, true);
    assert!(state.entities.pos(slot)[1] > before, "the mob rose");
    assert_eq!(
        state.entities.rot(slot)[1],
        0.0,
        "rising without a target must not look up"
    );
}

#[test]
fn idle_wander_decision_rest_matches_full_step_for_two_episodes() {
    for (species, creative) in [
        ("minecraft:cow", false),
        ("minecraft:pig", false),
        ("minecraft:sheep", false),
        ("minecraft:chicken", false),
        ("minecraft:skeleton", true),
        ("minecraft:spider", true),
        ("minecraft:creeper", true),
        ("minecraft:zombie", true),
        ("minecraft:zombie_villager", true),
    ] {
        let (mut state, slot) = resting_mob(species);
        let _ = run_tick(
            &mut state,
            &[PlayerInput::Join {
                connection: ConnectionId(994),
                uuid: uuid::Uuid::from_u128(994),
                name: "idle-rest-reference".to_owned(),
                permission_level: 0,
            }],
        );
        let player = *state.players.keys().next().unwrap();
        if creative {
            state.players.get_mut(&player).unwrap().game_mode = crate::commands::GameMode::Creative;
        }
        state
            .entities
            .set_pos(state.entities.slot_of(player).unwrap(), [8.5, 101.0, 8.5]);
        let stone = state.world.block_at(8, 100, 8).unwrap();
        for x in 0..32 {
            for z in 0..16 {
                state.world.set_block(x, 100, z, stone);
            }
        }
        state.world.fold_overlay();
        state.entity_phase_revision = state.world.revision_now();
        state.entities.body_mut(slot).pickup_delay = 240;
        state.entities.body_mut(slot).attack_cooldown = 250;
        let mut rested_decisions = 0;
        for tick in 1..=240 {
            state.tick = tick;
            state.entities.prepare_motion_hints(&state.registry);
            let (expected, raw) = full_step_without_early_rest(&state, slot);
            assert!(raw.is_empty(), "{species} tick={tick}");
            let body = state.entities.body(slot);
            let (pickup, attack) = (
                body.pickup_delay.saturating_sub(1),
                body.attack_cooldown.saturating_sub(1),
            );
            let player_slot = state.entities.slot_of(player).unwrap();
            let players = [(player, state.entities.pos(player_slot))];
            let grid = mc_target_grid::TargetGrid::linear(&players);
            let passive = passive_follow::Context::new(&state, &grid);
            let mut view = PrepView::of(&state);
            view.passive = Some(&passive);
            let mut fluid = fresh_fluid_cache(&view);
            if early_entity_rest(
                &view,
                slot,
                1,
                state.entity_phase_revision,
                true,
                !crate::hostile::has_live_targets(&state),
                &mut fluid,
            ) {
                rested_decisions += 1;
            }
            let intents = run_entity_phase(&mut state, true);
            assert!(
                intents
                    .iter()
                    .all(|intent| intent.actor != state.entities.body(slot).id)
            );
            assert_eq!(
                state.entities.pos(slot).map(f64::to_bits),
                expected.pos.map(f64::to_bits),
                "{species} tick={tick} pos"
            );
            assert_eq!(
                state.entities.vel(slot).map(f64::to_bits),
                expected.vel.map(f64::to_bits),
                "{species} tick={tick} vel"
            );
            assert_eq!(
                state.entities.rot(slot).map(f32::to_bits),
                expected.rotation.map(f32::to_bits),
                "{species} tick={tick} rotation"
            );
            assert_eq!(state.entities.ground(slot), expected.ground);
            let body = state.entities.body(slot);
            assert_eq!(
                state.entities.horizontal_impulse(slot).map(f64::to_bits),
                expected.horizontal_impulse.map(f64::to_bits)
            );
            assert_eq!(body.air_supply, expected.air_supply);
            assert_eq!((body.pickup_delay, body.attack_cooldown), (pickup, attack));
        }
        assert!(
            rested_decisions >= 80,
            "{species}: {rested_decisions} decision rests"
        );
    }
}

#[test]
fn far_idle_slime_does_not_rest_on_its_hop_tick() {
    let (mut state, slot) = resting_mob("minecraft:slime");
    let id = state.entities.body(slot).id;
    state.entities.prepare_motion_hints(&state.registry);
    let flags = state.entities.motion_flags(slot);
    let period = MOB_FAR_PERIOD as u8;
    let tick = (1..400)
        .find(|&tick| {
            !motion_thinks(tick, flags, period)
                && mc_entity_motion::hop_due(id.0, tick, 1, false)
                && mc_entity_motion::wander(
                    state.entities.body(slot).movement,
                    id.0,
                    tick,
                    state.entities.row(slot).speed,
                ) == [0.0; 3]
        })
        .expect("a non-decision hop tick");
    state.tick = tick;
    let before = state.entities.pos(slot);
    let _ = run_entity_phase(&mut state, true);
    assert!(
        state.entities.vel(slot)[1] > 0.0 || state.entities.pos(slot)[1] > before[1],
        "a non-decision hop tick must not be swallowed by early_entity_rest"
    );
}

#[test]
fn slime_contact_damage_respects_size_even_with_an_attack_bonus() {
    for (size, should_damage) in [(1, false), (2, true)] {
        let (mut state, player, centre) = crate::hostile_tests::setup(0.8);
        let slime = audio_test_mob(&mut state, "slime", centre);
        let slot = state.entities.slot_of(slime).unwrap();
        state.entities.row_mut(slot).loot.slime_size = Some(size);
        state.entities.row_mut(slot).attack_damage = 4.0;
        state.entities.set_ground(slot, true);
        let health = state.players[&player].vitals.health;
        for _ in 0..4 {
            crate::tick::run_tick(&mut state, &[]);
        }
        assert_eq!(
            state.players[&player].vitals.health < health,
            should_damage,
            "slime size {size} with positive attack damage"
        );
    }
}

#[test]
fn only_a_damaging_hopper_with_a_target_divides_its_delay() {
    // `SlimeAttackGoal` makes the move control aggressive only when a target
    // exists and `isDealsDamage` holds (slime size > 1, any magma size); an idle
    // magma cube therefore keeps the loop's 40..116 tick delay.
    for (name, size, target, expected) in [
        ("minecraft:magma_cube", 1, false, false),
        ("minecraft:magma_cube", 1, true, true),
        ("minecraft:slime", 1, true, false),
        ("minecraft:slime", 4, true, true),
        ("minecraft:slime", 4, false, false),
    ] {
        let (mut state, slot) = resting_mob(name);
        state.entities.row_mut(slot).loot.slime_size = Some(size);
        let id = state.entities.body(slot).id;
        if target {
            state.hostile.targets.insert(
                id,
                crate::hostile::ChaseTarget::seen(
                    (mc_domain::EntityId(id.0 + 1), [8.0, 101.0, 8.0]),
                    1.5,
                ),
            );
        }
        state.entities.prepare_motion_hints(&state.registry);
        let flags = state.entities.motion_flags(slot);
        let view = PrepView::of(&state);
        let (row, _) = read_row(&view, slot, flags, 1, &RarePrep::of(&state, slot));
        assert_eq!(
            row.has_ai_flag(ReadRow::HOP_AGGRESSIVE),
            expected,
            "{name} size {size} target {target}"
        );
    }
}

#[test]
fn far_slime_hop_tick_is_an_ai_decision_tick() {
    // `think |= hop_tick`: without it a mid/far slime whose activation ring does
    // not decide would hop only on decision phases and some never line up.
    let (mut state, slot) = resting_mob("minecraft:slime");
    let id = state.entities.body(slot).id;
    state.entities.prepare_motion_hints(&state.registry);
    let flags = state.entities.motion_flags(slot);
    let period = MOB_FAR_PERIOD as u8;
    let hop_tick = (1..400)
        .find(|&tick| {
            !motion_thinks(tick, flags, period) && mc_entity_motion::hop_due(id.0, tick, 1, false)
        })
        .expect("a non-decision hop tick");
    state.tick = hop_tick;
    let view = PrepView::of(&state);
    let (row, _) = read_row(&view, slot, flags, period, &RarePrep::of(&state, slot));
    assert!(row.think, "a hop tick must be a decision tick");
    assert!(row.hops);
    let calm = (1..400)
        .find(|&tick| {
            !motion_thinks(tick, flags, period) && !mc_entity_motion::hop_due(id.0, tick, 1, false)
        })
        .expect("a calm non-decision tick");
    state.tick = calm;
    let view = PrepView::of(&state);
    let (row, _) = read_row(&view, slot, flags, period, &RarePrep::of(&state, slot));
    assert!(!row.think, "a calm non-decision tick must stay calm");
}

#[test]
fn far_resting_cow_levitates_on_non_decision_tick() {
    let (mut state, slot) = resting_cow();
    let id = state.entities.body(slot).id;
    state
        .entities
        .row_mut(slot)
        .active_effects
        .add(crate::effects::ActiveEffect::new(
            crate::effects::EffectId::Levitation,
            100,
            0,
        ));
    state.entities.prepare_motion_hints(&state.registry);
    let flags = state.entities.motion_flags(slot);
    let period = MOB_FAR_PERIOD as u8;
    state.tick = (1..120)
        .find(|&tick| {
            !motion_thinks(tick, flags, period)
                && mc_entity_motion::wander(
                    state.entities.body(slot).movement,
                    id.0,
                    tick,
                    state.entities.row(slot).speed,
                ) == [0.0; 3]
        })
        .unwrap();
    assert!(state.players.is_empty());
    let before = state.entities.pos(slot);
    let (reference, raw) = full_step_without_early_rest(&state, slot);
    assert!(raw.is_empty());
    assert!(
        reference.pos[1] > before[1],
        "reference must actually levitate"
    );
    let (non_decision, _) = full_step_with_period(&state, slot, period);
    let _ = run_entity_phase(&mut state, true);
    assert_eq!(
        state.entities.pos(slot).map(f64::to_bits),
        reference.pos.map(f64::to_bits),
        "real phase must integrate levitation on the first non-decision tick"
    );
    assert_eq!(
        non_decision.pos.map(f64::to_bits),
        reference.pos.map(f64::to_bits),
        "step_entity's own non-decision fast path must not suppress levitation"
    );
    assert_eq!(
        state.entities.vel(slot).map(f64::to_bits),
        reference.vel.map(f64::to_bits)
    );
    assert_eq!(state.entities.ground(slot), reference.ground);
}

#[test]
fn early_rest_refuses_missing_footprint_neighbor_chunk() {
    let (mut state, slot) = resting_mob("minecraft:zombie");
    state.entities.set_pos(slot, [8.5, 101.0, 15.8]);
    state.entities.set_vel(slot, [0.0; 3]);
    state.entities.set_ground(slot, true);
    state.entities.prepare_motion_hints(&state.registry);
    let id = state.entities.body(slot).id;
    let flags = state.entities.motion_flags(slot);
    assert!(flags & crate::entities::MOTION_REST != 0);
    let period = MOB_FAR_PERIOD as u8;
    state.tick = (1..120)
        .find(|&tick| {
            !motion_thinks(tick, flags, period)
                && mc_entity_motion::wander(
                    state.entities.body(slot).movement,
                    id.0,
                    tick,
                    state.entities.row(slot).speed,
                ) == [0.0; 3]
        })
        .unwrap();
    state.entity_phase_revision = state.world.revision_now();
    assert!(state.world.pending_block_chunks().is_empty());
    assert_eq!(state.world.revision_now(), state.entity_phase_revision);
    assert!(state.world.chunk_revision(0, 0) <= state.entity_phase_revision);
    assert_eq!(state.world.chunk_revision(0, 1), u64::MAX);
    let view = PrepView::of(&state);
    let mut fluid = fresh_fluid_cache(&view);
    assert!(!early_entity_rest(
        &view,
        slot,
        period,
        state.entity_phase_revision,
        true,
        true,
        &mut fluid,
    ));
}

#[test]
fn pending_console_support_removal_wakes_far_resting_cow() {
    let (mut state, slot) = resting_cow();
    let id = state.entities.body(slot).id;
    state.entities.prepare_motion_hints(&state.registry);
    let flags = state.entities.motion_flags(slot);
    let period = MOB_FAR_PERIOD as u8;
    state.tick = (1..120)
        .find(|&tick| {
            !motion_thinks(tick, flags, period)
                && mc_entity_motion::wander(
                    state.entities.body(slot).movement,
                    id.0,
                    tick,
                    state.entities.row(slot).speed,
                ) == [0.0; 3]
        })
        .unwrap();
    assert!(state.players.is_empty());
    assert!(can_early_rest(&mut state, slot));
    let revision = state.world.chunk_revision(0, 0);
    let (command, _ack) =
        crate::command_console::ConsoleCommand::new("setblock 8 100 8 minecraft:air".to_owned());
    command.execute(&mut state, &mut ChangeSet::default());
    assert_eq!(
        state.world.block_at(8, 100, 8),
        Some(state.registry.states.air)
    );
    assert_eq!(state.world.chunk_revision(0, 0), revision);
    assert!(
        state
            .world
            .pending_block_chunks()
            .contains(&ChunkPos { x: 0, z: 0 })
    );
    let (expected, raw) = full_step_without_early_rest(&state, slot);
    assert!(raw.is_empty());
    assert!(!expected.ground, "the full physics step must lose support");
    let (non_decision, _) = full_step_with_period(&state, slot, period);
    let _ = run_entity_phase(&mut state, true);
    assert_eq!(
        non_decision.pos.map(f64::to_bits),
        expected.pos.map(f64::to_bits)
    );
    assert_eq!(non_decision.ground, expected.ground);
    assert_eq!(
        state.entities.pos(slot).map(f64::to_bits),
        expected.pos.map(f64::to_bits)
    );
    assert_eq!(
        state.entities.vel(slot).map(f64::to_bits),
        expected.vel.map(f64::to_bits)
    );
    assert_eq!(state.entities.ground(slot), expected.ground);
}

#[test]
fn idle_wander_decision_proof_keeps_air_support_and_goal_changes_live() {
    let (mut state, slot) = resting_cow();
    let id = state.entities.body(slot).id;
    state.tick = (1..120)
        .find(|&tick| {
            mc_entity_motion::wander(state.entities.body(slot).movement, id.0, tick, 1.0)
                == [0.0; 3]
        })
        .unwrap();
    state.entities.prepare_motion_hints(&state.registry);
    let can_rest = |state: &TickState| {
        let view = PrepView::of(state);
        let mut fluid = fresh_fluid_cache(&view);
        early_entity_rest(
            &view,
            slot,
            1,
            state.entity_phase_revision,
            true,
            !crate::hostile::has_live_targets(state),
            &mut fluid,
        )
    };
    assert!(can_rest(&state));
    let stone = state.world.block_at(8, 100, 8).unwrap();
    state.world.set_block(12, 100, 8, state.registry.states.air);
    state.world.fold_overlay();
    assert!(
        can_rest(&state),
        "current-geometry proof tolerates unrelated edits"
    );
    state.world.set_block(8, 100, 8, state.registry.states.air);
    state.world.fold_overlay();
    assert!(!can_rest(&state), "removed support must execute");
    state.world.set_block(8, 100, 8, stone);
    state.world.fold_overlay();
    state.entities.body_mut(slot).air_supply = 299;
    state.entities.prepare_motion_hints(&state.registry);
    assert!(!can_rest(&state), "air recovery must execute");
    let (expected, _) = full_step_without_early_rest(&state, slot);
    assert_eq!(expected.air_supply, 300);
    state.entities.body_mut(slot).air_supply = 300;
    state.entities.set_pos(slot, [8.5, 102.0, 8.5]);
    assert!(!can_rest(&state), "imported ground=true is not support");
    state.entities.set_pos(slot, [8.5, 101.0, 8.5]);
    state.entities.row_mut(slot).love = 100;
    state.entities.prepare_motion_hints(&state.registry);
    assert!(!can_rest(&state), "breeding must execute");
    state.entities.row_mut(slot).love = 0;
    state.entities.body_mut(slot).set_hurt_at(Some(state.tick));
    state.entities.prepare_motion_hints(&state.registry);
    assert!(!can_rest(&state), "panic must execute");
    state.entities.body_mut(slot).set_hurt_at(None);
    state
        .entities
        .row_mut(slot)
        .active_effects
        .add(crate::effects::ActiveEffect::new(
            crate::effects::EffectId::Levitation,
            100,
            0,
        ));
    state.entities.prepare_motion_hints(&state.registry);
    assert!(!can_rest(&state), "levitation must execute");
    let _ = state.entities.row_mut(slot).active_effects.clear(None);
    state.entities.row_mut(slot).controls.no_ai = true;
    state.entities.prepare_motion_hints(&state.registry);
    assert!(!can_rest(&state), "standing override is not a wander goal");
}

#[test]
fn idle_cow_ignores_non_food_but_wakes_for_food_in_either_hand() {
    let (mut state, slot) = resting_cow();
    let _ = run_tick(
        &mut state,
        &[PlayerInput::Join {
            connection: ConnectionId(995),
            uuid: uuid::Uuid::from_u128(995),
            name: "rest-food".to_owned(),
            permission_level: 0,
        }],
    );
    let player = *state.players.keys().next().unwrap();
    let cow = state.entities.body(slot).id;
    state.entities.set_vel(slot, [0.0; 3]);
    state.entities.set_ground(slot, true);
    state.tick = (1..120)
        .find(|&tick| {
            mc_entity_motion::wander(state.entities.body(slot).movement, cow.0, tick, 1.0)
                == [0.0; 3]
        })
        .unwrap();
    state.entity_phase_revision = state.world.revision_now();
    // Settle the head on the body: a lagging head is motion the rest refuses.
    let rot = state.entities.rot(slot);
    state.entities.set_rot(slot, rot[0], rot[1]);
    state.entities.prepare_motion_hints(&state.registry);
    let item = |name| {
        state
            .registry
            .items
            .id_of(&mc_data::Identifier::parse(name).unwrap())
            .unwrap()
    };
    let dirt = item("minecraft:dirt");
    let wheat = item("minecraft:wheat");
    for hand in [Hand::Main, Hand::Off] {
        let index = held_slot_index(&state.players[&player], hand);
        state.players.get_mut(&player).unwrap().inventory.slots[index] =
            mc_data::ItemStack::new(dirt, 1);
        let view = PrepView::of(&state);
        assert!(!view.has_tempting_items);
        let mut fluid = fresh_fluid_cache(&view);
        assert!(early_entity_rest(
            &view,
            slot,
            1,
            state.entity_phase_revision,
            true,
            true,
            &mut fluid
        ));
        state.players.get_mut(&player).unwrap().inventory.slots[index] =
            mc_data::ItemStack::new(wheat, 1);
        let view = PrepView::of(&state);
        assert!(view.has_tempting_items);
        let mut fluid = fresh_fluid_cache(&view);
        assert!(!early_entity_rest(
            &view,
            slot,
            1,
            state.entity_phase_revision,
            true,
            true,
            &mut fluid
        ));
        state.players.get_mut(&player).unwrap().inventory.slots[index] =
            mc_data::ItemStack::new(dirt, 1);
    }
}

/// A head still settling toward the body is motion the footprint shortcut cannot
/// see, so every activation period must refuse the rest until it settles. A body
/// whose head is on its body (every battle row holds `head = yaw`) still rests.
#[test]
fn early_rest_refuses_a_settling_head_at_every_activation_period() {
    let (mut state, slot) = resting_cow();
    let cow = state.entities.body(slot).id;
    state.entities.set_vel(slot, [0.0; 3]);
    state.entities.set_ground(slot, true);
    state.tick = (1..120)
        .find(|&tick| {
            mc_entity_motion::wander(state.entities.body(slot).movement, cow.0, tick, 1.0)
                == [0.0; 3]
        })
        .unwrap();
    state.entity_phase_revision = state.world.revision_now();
    let rot = state.entities.rot(slot);
    state.entities.set_rot(slot, rot[0], rot[1]);
    state.entities.prepare_motion_hints(&state.registry);
    for period in [1, 2, 4] {
        let view = PrepView::of(&state);
        let mut fluid = fresh_fluid_cache(&view);
        assert!(
            early_entity_rest(
                &view,
                slot,
                period,
                state.entity_phase_revision,
                true,
                true,
                &mut fluid
            ),
            "settled body rests at period {period}"
        );
        state.entities.set_facing(slot, [40.0, 0.0, 60.0]);
        let view = PrepView::of(&state);
        let mut fluid = fresh_fluid_cache(&view);
        assert!(
            !early_entity_rest(
                &view,
                slot,
                period,
                state.entity_phase_revision,
                true,
                true,
                &mut fluid
            ),
            "a settling head wakes the body at period {period}"
        );
        state.entities.set_rot(slot, 40.0, 0.0);
    }
}

#[test]
fn targetless_chaser_decision_rest_keeps_all_target_classes_live() {
    for species in [
        "minecraft:skeleton",
        "minecraft:spider",
        "minecraft:creeper",
        "minecraft:zombie",
        "minecraft:zombie_villager",
        "minecraft:zoglin",
        "minecraft:iron_golem",
        "minecraft:piglin",
        "minecraft:hoglin",
    ] {
        let (mut state, slot) = resting_mob(species);
        let id = state.entities.body(slot).id;
        state.tick = (1..120)
            .find(|&tick| {
                mc_entity_motion::wander(state.entities.body(slot).movement, id.0, tick, 1.0)
                    == [0.0; 3]
            })
            .unwrap();
        state.entities.prepare_motion_hints(&state.registry);
        let view = PrepView::of(&state);
        let mut fluid = fresh_fluid_cache(&view);
        let targetless_rest = matches!(
            species,
            "minecraft:skeleton"
                | "minecraft:spider"
                | "minecraft:creeper"
                | "minecraft:zombie"
                | "minecraft:zombie_villager"
        );
        assert_eq!(
            early_entity_rest(
                &view,
                slot,
                1,
                state.entity_phase_revision,
                true,
                true,
                &mut fluid
            ),
            targetless_rest,
            "{species}"
        );
        assert!(
            !early_entity_rest(
                &view,
                slot,
                1,
                state.entity_phase_revision,
                true,
                false,
                &mut fluid
            ),
            "a live player target wakes {species}"
        );
    }
}

fn idle_zombie() -> (TickState, EntitySlot) {
    let (mut state, slot) = resting_mob("minecraft:zombie");
    state.day_time = 14_000;
    let id = state.entities.body(slot).id;
    state.tick = (1_u64..120)
        .find(|&tick| {
            tick.wrapping_add(id.0 as u64)
                .is_multiple_of(MOB_FAR_PERIOD)
                && mc_entity_motion::wander(state.entities.body(slot).movement, id.0, tick, 1.0)
                    == [0.0; 3]
        })
        .unwrap();
    assert!(can_early_rest(&mut state, slot));
    assert!(run_entity_phase(&mut state, true).is_empty());
    assert_eq!(state.entity_phase_scratch.writes.capacity(), 0);
    (state, slot)
}

fn phase_admitted(state: &mut TickState, slot: EntitySlot, period: u8) -> bool {
    state.entities.prepare_motion_hints(&state.registry);
    let view = PrepView::of(state);
    let env = PrepEnv {
        targets_empty: !crate::hostile::has_live_targets(state),
        villagers_empty: resident_villager_targets(&state.entities).is_empty(),
        unchanged_since: state.entity_phase_revision,
        rest_proofs: None,
        passive: None,
    };
    let mut fluid = fresh_fluid_cache(&view);
    admit_slot(
        &view,
        slot.0 as usize,
        period,
        &env,
        &mut fluid,
        &mut Vec::new(),
        &mut Vec::new(),
    )
    .is_some()
}

fn join_zombie_target(state: &mut TickState, pos: [f64; 3]) -> EntityId {
    input::session::join(
        state,
        (
            &ConnectionId(996),
            &uuid::Uuid::from_u128(996),
            &"zombie-rest-target".to_owned(),
            &0,
        ),
        &mut ChangeSet::default(),
    );
    let player = *state.players.keys().next().unwrap();
    let slot = state.entities.slot_of(player).unwrap();
    state.entities.set_pos(slot, pos);
    state.entities.set_ground(slot, true);
    player
}

#[test]
fn zombie_rest_acquires_spawned_player_and_resident_on_normal_decision() {
    for resident in [false, true] {
        let (mut state, slot) = idle_zombie();
        let id = state.entities.body(slot).id;
        let pos = [9.5, 101.0, 8.5];
        let target = if resident {
            let type_id = state
                .registry
                .entity_types
                .id_of(&mc_data::Identifier::parse("minecraft:villager").unwrap())
                .unwrap();
            state.spawn_mob(type_id, pos, 20.0)
        } else {
            join_zombie_target(&mut state, pos)
        };
        // Arrival just after a decision cannot extend the ordinary period.
        let mut acquired = None;
        for elapsed in 1..=MOB_FAR_PERIOD {
            state.tick += 1;
            let intents = run_entity_phase(&mut state, true);
            if intents.iter().any(|intent| {
                intent.actor == id
                    && matches!(intent.kind, IntentKind::DamageEntity { target: victim, .. } if victim == target)
            }) {
                acquired = Some(elapsed);
                break;
            }
        }
        assert_eq!(acquired, Some(if resident { MOB_FAR_PERIOD } else { 1 }));
    }
}

/// Vanilla `Drowned.addBehaviourGoals` (26.1.2) adds a `NearestAttackableTargetGoal`
/// on `AbstractVillager`, like the `Zombie` it extends; ISSUE-1-17 births: a
/// resident must not be the one hostile it can walk up to unharmed.
#[test]
fn drowned_rest_acquires_a_resident() {
    let (mut state, slot) = resting_mob("minecraft:drowned");
    state.day_time = 14_000;
    let id = state.entities.body(slot).id;
    let type_id = state
        .registry
        .entity_types
        .id_of(&mc_data::Identifier::parse("minecraft:villager").unwrap())
        .unwrap();
    let target = state.spawn_mob(type_id, [9.5, 101.0, 8.5], 20.0);
    let mut acquired = false;
    for _ in 1..=MOB_FAR_PERIOD {
        state.tick += 1;
        acquired |= run_entity_phase(&mut state, true).iter().any(|intent| {
            intent.actor == id
                && matches!(intent.kind, IntentKind::DamageEntity { target: victim, .. } if victim == target)
        });
    }
    assert!(acquired);
}

#[test]
fn burning_zombie_still_acquires_and_pursues_a_survival_player() {
    // Vanilla (minecraft.wiki/w/Zombie): a zombie on fire that is pursuing a
    // player does not flee; target acquisition is a target-selector concern,
    // independent of the panic movement goal. The panic branch must not
    // preempt acquisition and pursuit of a live player.
    let (mut state, slot) = idle_zombie();
    let id = state.entities.body(slot).id;
    let start = state.entities.pos(slot);
    let _player = join_zombie_target(&mut state, [16.5, 101.0, 8.5]);
    state.entities.body_mut(slot).burn_ticks = 100;
    let mut acquired = false;
    for _ in 1..=MOB_FAR_PERIOD {
        state.tick += 1;
        let _ = run_entity_phase(&mut state, true);
        if state.hostile.targets.contains_key(&id) {
            acquired = true;
            break;
        }
    }
    let pos = state.entities.pos(slot);
    assert!(
        acquired && pos[0] > start[0],
        "burning zombie must still acquire and chase the player: acquired={acquired} pos={pos:?} start={start:?}"
    );
}

#[test]
fn zombie_rest_rechecks_same_chunk_range_entry_and_remote_wall_opening() {
    let (mut state, slot) = idle_zombie();
    let pos = state.entities.pos(slot);
    let sight = f64::from(state.entities.row(slot).sight_range);
    let outside = [pos[0] + sight + 0.25, pos[1], pos[2]];
    let inside = [pos[0] + sight - 0.25, pos[1], pos[2]];
    // The zombie's 35-block sight extends beyond resting_mob's two chunks.
    // Run the range crossing on a resident, unobstructed sight line.
    let far = ChunkPos {
        x: (outside[0].floor() as i32).div_euclid(16),
        z: 0,
    };
    state
        .world
        .ensure_blocking(&[(far, 0)].into_iter().collect());
    let player = join_zombie_target(&mut state, outside);
    let player_slot = state.entities.slot_of(player).unwrap();
    let chunk = state.entities.chunk_of(player_slot);
    assert!(
        phase_admitted(&mut state, slot, 1),
        "conservative wake before range entry"
    );
    let _ = run_entity_phase(&mut state, true);
    assert_eq!(state.entities.pos(slot), pos, "out of sight and idle");
    state.entities.set_pos(player_slot, inside);
    assert_eq!(state.entities.chunk_of(player_slot), chunk);
    state.tick += 1;
    let _ = run_entity_phase(&mut state, true);
    assert!(
        state.entities.pos(slot)[0] > pos[0],
        "next near-player sensor decision chases"
    );

    // Occlusion is not a rest dependency, even outside the mob's footprint chunk.
    state.entities.set_pos(slot, pos);
    state.entities.set_vel(slot, [0.0; 3]);
    state.entities.set_ground(slot, true);
    state.entities.set_pos(player_slot, [18.5, pos[1], pos[2]]);
    state
        .world
        .set_block(17, 102, 8, state.registry.states.stone);
    state.world.fold_overlay();
    let eyes = [pos[0], 102.5, pos[2]];
    let target_eyes = [18.5, 102.5, pos[2]];
    assert!(!crate::hostile::sight_clear(&state, eyes, target_eyes));
    assert!(phase_admitted(&mut state, slot, 1));
    state.world.set_block(17, 102, 8, state.registry.states.air);
    state.world.fold_overlay();
    assert!(crate::hostile::sight_clear(&state, eyes, target_eyes));
    assert!(phase_admitted(&mut state, slot, 1));
    let _ = run_entity_phase(&mut state, true);
    assert!(state.entities.pos(slot)[0] > pos[0]);
}

#[test]
fn zombie_rest_keeps_daylight_water_and_support_reactions() {
    let (mut state, slot) = idle_zombie();
    // Existing daylight processing requires an observer; creative observes
    // without supplying a chase target.
    let observer = join_zombie_target(&mut state, [12.5, 101.0, 8.5]);
    state.players.get_mut(&observer).unwrap().game_mode = crate::commands::GameMode::Creative;
    assert!(can_early_rest(&mut state, slot));
    state.gamerules.insert("spawn_mobs".into(), "false".into());
    state.day_time = 6_000;
    state.tick = crate::natural_spawn::CYCLE;
    crate::natural_spawn::run(&mut state, &mut ChangeSet::default());
    assert!(
        state.entities.body(slot).burn_ticks > 0,
        "daylight ignites a rested zombie"
    );
    assert!(phase_admitted(&mut state, slot, 1));

    for (water, air) in [(false, 300), (true, 300), (true, 299)] {
        let (mut state, slot) = idle_zombie();
        state.entities.body_mut(slot).air_supply = air;
        if water {
            for y in 101..=102 {
                state.world.set_block(8, y, 8, state.registry.states.water);
            }
        } else {
            state.world.set_block(8, 100, 8, state.registry.states.air);
        }
        state.world.fold_overlay();
        if !water || air != 300 {
            assert!(phase_admitted(&mut state, slot, 1));
        }
        let (expected, _) = full_step_without_early_rest(&state, slot);
        let _ = run_entity_phase(&mut state, true);
        assert_eq!(state.entities.pos(slot), expected.pos);
        assert_eq!(state.entities.vel(slot), expected.vel);
        assert_eq!(state.entities.body(slot).air_supply, expected.air_supply);
        if water {
            // The existing generic Walker path replenishes air even in water;
            // rest must preserve that behavior, including non-no-op recovery.
            assert_eq!(expected.air_supply, 300);
        } else {
            assert!(expected.pos[1] < 101.0, "removed support causes a fall");
        }
    }
}

#[test]
fn retained_target_wakes_dwell_on_and_between_decisions_without_writing_a_stamp() {
    let (mut state, slot) = resting_mob("minecraft:zombie");
    state.day_time = 14_000;
    let kind = state
        .registry
        .entity_types
        .id_of(&mc_data::Identifier::parse("minecraft:skeleton").unwrap())
        .unwrap();
    let attacker = state.spawn_mob(kind, [12.5, 101.0, 8.5], 20.0);
    state.entities.prepare_motion_hints(&state.registry);
    let body = state.entities.body(slot);
    let actor = body.id;
    let far = MOB_FAR_PERIOD as u8;
    let flags = state.entities.motion_flags(slot);
    let speed = state.entities.row(slot).speed;
    state.tick = (1..=120)
        .find(|&tick| {
            !motion_thinks(tick, flags, far)
                && mc_entity_motion::wander(body.movement, actor.0, tick, speed) == [0.0; 3]
        })
        .unwrap();
    let check = |state: &TickState, period, proofs: &RestProofs| {
        let mut view = PrepView::of(state);
        view.rest_proofs = Some(proofs);
        let mut fluid = fresh_fluid_cache(&view);
        early_entity_rest(
            &view,
            slot,
            period,
            state.entity_phase_revision,
            true,
            !crate::hostile::has_live_targets(state),
            &mut fluid,
        )
    };
    let mut warm = RestProofs::default();
    warm.begin(state.entities.len(), state.world.revision_now());
    assert!(check(&state, far, &warm));
    assert_eq!(
        warm.get(slot),
        Some((0, 0)),
        "non-decision must not use the idle proof"
    );
    assert!(check(&state, 1, &warm));
    let stamp = warm.get(slot).unwrap();
    assert_ne!(stamp.0, 0);
    crate::hostile::retaliate(&mut state, slot, attacker);
    crate::hostile::refresh_targets(&mut state);
    assert_eq!(state.hostile.targets[&actor].id, attacker);
    assert!(state.entities.body(slot).hurt_at().is_none());
    let mut fresh = RestProofs::default();
    fresh.begin(state.entities.len(), state.world.revision_now());
    assert!(
        !check(&state, far, &fresh),
        "retained target must wake a non-decision row"
    );
    assert!(
        !check(&state, 1, &fresh),
        "retained target must wake a decision row"
    );
    assert_eq!(fresh.get(slot), Some((0, 0)));
    assert!(!check(&state, 1, &warm));
    assert_eq!(warm.get(slot), Some(stamp));
}

fn check_dwell_swim_probe(state: &mut TickState, slot: EntitySlot, wet: bool) {
    state.entities.prepare_motion_hints(&state.registry);
    let body = state.entities.body(slot);
    let speed = state.entities.row(slot).speed;
    if !wet {
        state.tick = (1..=120)
            .find(|&tick| {
                mc_entity_motion::wander(body.movement, body.id.0, tick, speed) == [0.0; 3]
            })
            .unwrap();
    }
    assert_eq!(
        mc_entity_motion::wander(body.movement, body.id.0, state.tick, speed),
        [0.0; 3]
    );
    let view = PrepView::of(state);
    let mut fluid = fresh_fluid_cache(&view);
    let runs = || REST_PHYSICS_PROOFS.with(std::cell::Cell::get);
    let before = runs();
    // Force a decision without a memo: only the dry body reaches full physics.
    let rests = early_entity_rest(
        &view,
        slot,
        1,
        state.entity_phase_revision,
        true,
        !crate::hostile::has_live_targets(state),
        &mut fluid,
    );
    assert_eq!(
        runs() - before,
        usize::from(!wet),
        "swim probe must reject before full physics: wet={wet}"
    );
    assert_eq!(rests, !wet);
}

#[test]
fn fluid_rest_gate_rechecks_after_a_folded_water_write() {
    let (mut state, slot) = resting_cow();
    check_dwell_swim_probe(&mut state, slot, false);
    let _ = run_entity_phase(&mut state, true);
    assert_eq!(state.entity_phase_scratch.writes.capacity(), 0);
    for y in 101..=102 {
        state.world.set_block(8, y, 8, state.registry.states.water);
    }
    state.world.fold_overlay();
    state.entity_phase_revision = state.world.revision_now();
    check_dwell_swim_probe(&mut state, slot, true);
    let _ = run_entity_phase(&mut state, true);
    assert!(
        state.entity_phase_scratch.writes.capacity() > 0,
        "folded water must invalidate the dry fluid palette result"
    );
}

#[test]
fn fluid_rest_gate_rechecks_under_an_unfolded_overlay_write() {
    let (mut state, slot) = resting_cow();
    check_dwell_swim_probe(&mut state, slot, false);
    // Warm the empty-overlay palette memo on the dry cow section.
    let _ = run_entity_phase(&mut state, true);
    assert_eq!(state.entity_phase_scratch.writes.capacity(), 0);
    for y in 101..=102 {
        state.world.set_block(8, y, 8, state.registry.states.water);
    }
    state.world.fold_overlay();
    assert_eq!(
        state.world.block_at(8, 101, 8),
        Some(state.registry.states.water)
    );
    assert!(state.world.overlay_is_empty());
    // Leave the only pending edit in the neighboring chunk outside the cow's
    // footprint, then align the revision so footprint proof alone permits
    // rest. A stale dry palette memo would otherwise skip the exact probe.
    state
        .world
        .set_block(17, 101, 8, state.registry.states.water);
    assert!(!state.world.overlay_is_empty());
    assert!(
        state
            .world
            .pending_block_chunks()
            .contains(&ChunkPos { x: 1, z: 0 })
    );
    assert!(
        !state
            .world
            .pending_block_chunks()
            .contains(&ChunkPos { x: 0, z: 0 })
    );
    state.entity_phase_revision = state.world.revision_now();
    assert!(state.world.chunk_revision(0, 0) <= state.entity_phase_revision);
    check_dwell_swim_probe(&mut state, slot, true);
    let _ = run_entity_phase(&mut state, true);
    assert!(
        state.entity_phase_scratch.writes.capacity() > 0,
        "stale dry palette memo must not hide folded water under a neighboring pending write"
    );
}

#[test]
fn floating_land_mobs_rise_from_a_pond_but_no_ai_and_zombies_do_not() {
    for (name, no_ai, should_float) in [
        ("minecraft:chicken", false, true),
        ("minecraft:cow", false, true),
        ("minecraft:sheep", false, true),
        ("minecraft:chicken", true, false),
        ("minecraft:zombie", false, false),
    ] {
        let (mut state, slot) = resting_mob(name);
        state.entities.row_mut(slot).controls.no_ai = no_ai;
        for x in 5..=11 {
            for z in 5..=11 {
                for y in 101..=103 {
                    state.world.set_block(x, y, z, state.registry.states.water);
                }
            }
        }
        state.world.fold_overlay();
        for _ in 0..100 {
            let _ = run_entity_phase(&mut state, true);
            state.tick += 1;
        }
        let y = state.entities.pos(slot)[1];
        if should_float {
            assert!(y > 102.0, "{name} did not rise: y={y}");
            assert!(y < 104.5, "{name} left the water: y={y}");
        } else {
            assert!(y < 102.0, "{name} floated with no float goal: y={y}");
        }
    }
}

#[test]
fn floating_cow_stays_on_the_floor_in_a_shallow_flow() {
    for level in [5, 6, 7] {
        let (mut state, slot) = resting_mob("minecraft:cow");
        let floor = state.entities.pos(slot)[1];
        let water = state.registry.states.water_levels[level];
        for x in 5..=11 {
            for z in 5..=11 {
                state.world.set_block(x, 101, z, water);
            }
        }
        state.world.fold_overlay();
        for _ in 0..80 {
            let _ = run_entity_phase(&mut state, true);
            state.tick += 1;
            let y = state.entities.pos(slot)[1];
            assert!(y <= floor + 1e-6, "level {level}: cow lifted to {y}");
        }
    }
}

/// Isolated entity-phase acceptance fixture; no player, night, 300 zombies.
fn zombie_rest_probe_state() -> TickState {
    let (mut state, first) = resting_mob("minecraft:zombie");
    state.entities.remove(first);
    let chunks: Vec<_> = (0..8)
        .flat_map(|x| (0..8).map(move |z| ChunkPos { x, z }))
        .collect();
    state
        .world
        .ensure_blocking(&chunks.iter().map(|&pos| (pos, 0)).collect());
    state
        .world
        .set_active_chunks(chunks.into_iter().collect(), 1);
    let stone = state.world.block_at(8, 100, 8).unwrap();
    for x in 0..128 {
        for z in 0..128 {
            state.world.set_block(x, 100, z, stone);
        }
    }
    state.world.fold_overlay();
    state.entity_phase_revision = state.world.revision_now();
    state.day_time = 14_000;
    let zombie_type = state
        .registry
        .entity_types
        .id_of(&mc_data::Identifier::parse("minecraft:zombie").unwrap())
        .unwrap();
    for index in 0..300 {
        let pos = [
            24.5 + f64::from(index % 20) * 4.0,
            101.0,
            24.5 + f64::from(index / 20) * 4.0,
        ];
        let id = state.spawn_mob(zombie_type, pos, 20.0);
        let slot = state.entities.slot_of(id).unwrap();
        state.entities.set_ground(slot, true);
    }
    for _ in 0..120 {
        state.tick += 1;
        let _ = run_entity_phase(&mut state, true);
    }
    state
}

#[test]
#[ignore = "release acceptance measurement; requires Main's exclusive perf GO"]
fn zombie_rest_release_probe_300_zombies_no_player() {
    let mut state = zombie_rest_probe_state();
    let mut prepared = 0;
    let mut decisions = 0;
    for _ in 0..600 {
        state.tick += 1;
        state.entities.prepare_motion_hints(&state.registry);
        let periods = vec![MOB_FAR_PERIOD as u8; state.entities.len()];
        let mut out = PrepChunk::default();
        prepare_rows(
            &state,
            &periods,
            &PrepEnv {
                targets_empty: true,
                villagers_empty: true,
                unchanged_since: state.entity_phase_revision,
                rest_proofs: None,
                passive: None,
            },
            false,
            &mut out,
        );
        assert_eq!(out.rows.len() + out.resting.len(), 300);
        prepared += out.rows.len();
        decisions += out
            .rows
            .iter()
            .filter(|row| (state.tick.wrapping_add(row.id.0 as u64)).is_multiple_of(MOB_FAR_PERIOD))
            .count();
        let _ = run_entity_phase(&mut state, true);
        assert!(state.entities.slots().all(|slot| {
            let chunk = state.entities.chunk_of(slot);
            state.world.is_active_position(chunk.x, chunk.z)
        }));
    }
    eprintln!("ZREST_COUNTS ticks=600 mobs=300 prepared={prepared} decisions={decisions}");
    for sample in 0..3 {
        let mut state = zombie_rest_probe_state();
        let start = std::time::Instant::now();
        for _ in 0..600 {
            state.tick += 1;
            let _ = std::hint::black_box(run_entity_phase(&mut state, true));
        }
        eprintln!(
            "ZREST_TIME sample={sample} entity_phase_600_ticks_ms={:.6}",
            start.elapsed().as_secs_f64() * 1000.0
        );
    }
}

/// Vanilla `Entity.checkFallDamage` applies to mobs: a 20-block drop owes
/// `ceil(20 - 3)` damage on landing, while `#fall_damage_immune` types (a
/// chicken here) and flyers take none.
#[test]
fn mobs_take_fall_damage_on_landing_unless_immune() {
    for (species, immune) in [
        ("minecraft:skeleton", false),
        ("minecraft:chicken", true),
        ("minecraft:spider", false),
        ("minecraft:cave_spider", false),
    ] {
        let (mut state, slot) = resting_mob(species);
        let _ = run_tick(
            &mut state,
            &[PlayerInput::Join {
                connection: ConnectionId(995),
                uuid: uuid::Uuid::from_u128(995),
                name: "fall-watcher".to_owned(),
                permission_level: 0,
            }],
        );
        let player = *state.players.keys().next().unwrap();
        state.players.get_mut(&player).unwrap().game_mode = crate::commands::GameMode::Creative;
        state
            .entities
            .set_pos(state.entities.slot_of(player).unwrap(), [8.5, 101.0, 12.5]);
        let stone = state.world.block_at(8, 100, 8).unwrap();
        for x in 0..32 {
            for z in 0..16 {
                state.world.set_block(x, 100, z, stone);
            }
        }
        state.world.fold_overlay();
        state.entity_phase_revision = state.world.revision_now();
        state.entities.row_mut(slot).health = 100.0;
        state.entities.set_pos(slot, [8.5, 121.0, 8.5]);
        state.entities.set_ground(slot, false);
        // Stop at the first landing: the wandering mob would otherwise leave
        // the stone pad and take a second, longer fall.
        for _ in 0..80 {
            let _ = run_tick(&mut state, &[]);
            if state.entities.ground(slot) && state.entities.pos(slot)[1] < 110.0 {
                break;
            }
        }
        let health = state.entities.row(slot).health;
        if immune {
            assert_eq!(health, 100.0, "{species} is fall_damage_immune");
        } else {
            assert!(
                (82.0..=83.0).contains(&health),
                "{species} fell 20 blocks and took 17-18 damage, health {health}"
            );
        }
    }
}

fn second_sensor_player(state: &mut TickState, pos: [f64; 3]) -> EntityId {
    let connection = ConnectionId(997);
    input::session::join(
        state,
        (
            &connection,
            &uuid::Uuid::from_u128(997),
            &"second-target".to_owned(),
            &0,
        ),
        &mut ChangeSet::default(),
    );
    let id = state.connections.entity_of(connection).unwrap();
    let slot = state.entities.slot_of(id).unwrap();
    state.entities.set_pos(slot, pos);
    id
}

#[test]
fn creeper_walk_input_survives_activation_rings_and_stops() {
    let (mut state, slot) = resting_mob("minecraft:creeper");
    state.entities.prepare_motion_hints(&state.registry);
    let mut walked = false;
    let mut stopped = false;
    for tick in 1..=240 {
        state.tick = tick;
        let (near, _) = full_step_with_period(&state, slot, 1);
        let moved = near.pos != state.entities.pos(slot);
        walked |= moved;
        stopped |= !moved && walked;
        for period in [2, 4] {
            let (far, _) = full_step_with_period(&state, slot, period);
            assert_eq!(far.pos, near.pos, "tick {tick}, period {period}");
            assert_eq!(far.vel, near.vel, "tick {tick}, period {period}");
            assert_eq!(far.horizontal_impulse, near.horizontal_impulse);
            if moved {
                assert!(phase_admitted(&mut state, slot, period));
            }
        }
        if tick == 120 {
            state.entities.set_vel(slot, [0.8, 0.0, 0.0]);
            state.entities.set_horizontal_impulse(slot, [0.8, 0.0]);
        } else {
            // A fresh step from rest as well as the next integration with momentum.
            state
                .entities
                .set_vel(slot, if tick % 5 == 0 { [0.0; 3] } else { near.vel });
            state
                .entities
                .set_horizontal_impulse(slot, near.horizontal_impulse);
        }
    }
    assert!(walked && stopped);
}

#[test]
fn sensors_cannot_follow_player_reversals_through_either_side_of_a_floor() {
    for species in ["minecraft:creeper", "minecraft:zombie"] {
        for dy in [-5, 5] {
            let (mut state, slot) = resting_mob(species);
            state.day_time = 14_000;
            let mob = state.entities.body(slot).id;
            let player = join_zombie_target(&mut state, [8.5, 101.0, 8.5]);
            let player = state.entities.slot_of(player).unwrap();
            let y = if dy > 0 { 105 } else { 100 };
            for x in 0..16 {
                for z in 4..=12 {
                    state.world.set_block(x, y, z, state.registry.states.stone);
                }
            }
            state.world.fold_overlay();
            for x in [4.5, 12.5, 4.5, 12.5] {
                state
                    .entities
                    .set_pos(player, [x, 101.0 + f64::from(dy), 8.5]);
                state.tick += 1;
                let _ = run_entity_phase(&mut state, true);
                assert!(
                    !state.hostile.targets.contains_key(&mob),
                    "{species} dy={dy} x={x}"
                );
                assert_eq!(state.hostile.fuse(mob), 0);
            }
            state.entities.set_pos(player, [12.5, 101.0, 8.5]);
            let _ = run_entity_phase(&mut state, true);
            assert_eq!(
                state.hostile.targets[&mob].id,
                state.entities.body(player).id
            );
        }
    }
}

#[test]
fn sensors_keep_only_the_last_sighting_and_expire_after_sixty_simulated_ticks() {
    for species in ["minecraft:creeper", "minecraft:zombie"] {
        let (mut state, slot) = resting_mob(species);
        state.day_time = 14_000;
        let mob = state.entities.body(slot).id;
        let seen = [12.5, 101.0, 8.5];
        let player = join_zombie_target(&mut state, seen);
        let player = state.entities.slot_of(player).unwrap();
        let _ = run_entity_phase(&mut state, true);
        assert_eq!(state.hostile.targets[&mob].last_seen, seen);
        for y in 101..=104 {
            for z in 2..=14 {
                state.world.set_block(10, y, z, state.registry.states.stone);
            }
        }
        state.world.fold_overlay();
        for tick in 1..=60 {
            state.tick += 1;
            state.entities.set_pos(
                player,
                [11.5, 101.0, if tick % 2 == 0 { 6.5 } else { 10.5 }],
            );
            let _ = run_entity_phase(&mut state, true);
            let memory = state.hostile.targets[&mob];
            assert_eq!(memory.last_seen, seen);
            assert!(!memory.visible());
            assert_eq!(state.hostile.fuse(mob), 0);
        }
        let _ = run_entity_phase(&mut state, false);
        assert!(state.hostile.targets.contains_key(&mob));
        state.tick += 1;
        let _ = run_entity_phase(&mut state, true);
        assert!(!state.hostile.targets.contains_key(&mob));
        state.world.set_block(10, 102, 8, state.registry.states.air);
        state.entities.set_pos(player, seen);
        let _ = run_entity_phase(&mut state, true);
        assert!(state.hostile.targets[&mob].visible());
    }
}

#[test]
fn sensors_choose_visible_player_over_nearer_hidden_player_and_respect_pose() {
    let (mut state, slot) = resting_mob("minecraft:zombie");
    let mob = state.entities.body(slot).id;
    let near = join_zombie_target(&mut state, [11.5, 101.0, 8.5]);
    let near_slot = state.entities.slot_of(near).unwrap();
    let far = second_sensor_player(&mut state, [8.5, 101.0, 14.5]);
    state
        .world
        .set_block(10, 101, 8, state.registry.states.stone);
    Arc::make_mut(&mut state.entities.row_mut(near_slot).appearance).pose = 3;
    let _ = run_entity_phase(&mut state, true);
    assert_eq!(state.hostile.targets[&mob].id, far);
    state.players.get_mut(&far).unwrap().game_mode = crate::commands::GameMode::Creative;
    Arc::make_mut(&mut state.entities.row_mut(near_slot).appearance).pose = 0;
    let _ = run_entity_phase(&mut state, true);
    assert_eq!(state.hostile.targets[&mob].id, near);
}

#[test]
fn unseen_retaliation_cannot_deliver_melee_through_cover() {
    let (mut state, slot) = resting_mob("minecraft:zombie");
    // Stand on adjacent sides of the corner: the stone cuts the eye ray,
    // but both bodies are clear of it and already within melee reach.
    state
        .world
        .set_block(9, 100, 9, state.registry.states.stone);
    let target = join_zombie_target(&mut state, [9.8, 101.0, 9.4]);
    state
        .world
        .set_block(9, 102, 8, state.registry.states.stone);
    assert!(crate::hostile::mob_melee_in_range(
        &state.registry,
        &state.entities,
        slot,
        target
    ));
    crate::hostile::retaliate(&mut state, slot, target);
    let actor = state.entities.body(slot).id;
    let blocked = run_entity_phase(&mut state, true);
    assert!(!state.hostile.targets[&actor].visible());
    assert!(
        !blocked
            .iter()
            .any(|i| i.actor == actor && matches!(i.kind, IntentKind::DamageEntity { .. }))
    );
    state.world.set_block(9, 102, 8, state.registry.states.air);
    let clear = run_entity_phase(&mut state, true);
    assert!(clear.iter().any(|i| i.actor == actor
        && matches!(i.kind, IntentKind::DamageEntity { target: t, .. } if t == target)));
}

#[test]
fn angry_warden_ignores_nearer_bystander_behind_wall() {
    let (mut state, slot) = resting_mob("minecraft:warden");
    let actor = state.entities.body(slot).id;
    let suspect = join_zombie_target(&mut state, [15.5, 101.0, 8.5]);
    let bystander = second_sensor_player(&mut state, [6.6, 101.0, 8.5]);
    let uuid = state
        .entities
        .row(state.entities.slot_of(suspect).unwrap())
        .uuid;
    let Some(crate::special_mobs::Retained::Warden(value)) =
        state.entities.row_mut(slot).special_mob.as_deref_mut()
    else {
        panic!("expected a warden")
    };
    value.anger.insert(uuid, 120);
    value.roaring_target = Some(uuid);
    value.pose = 0;
    for y in 101..=104 {
        state.world.set_block(7, y, 8, state.registry.states.stone);
        state.world.set_block(11, y, 8, state.registry.states.stone);
    }
    let mut sonic = false;
    for tick in 1..=50 {
        state.tick = tick;
        for intent in run_entity_phase(&mut state, true) {
            if intent.actor == actor
                && let IntentKind::DamageEntity { target, kind, .. } = intent.kind
            {
                assert_ne!(target, bystander, "melee selected an unrelated player");
                assert_eq!(target, suspect);
                sonic |= kind == mc_survival::DamageKind::SonicBoom;
            }
        }
    }
    assert!(state.entities.pos(slot)[0] > 8.5);
    assert!(sonic, "the wall must not disable the sonic attack");
}

#[test]
fn sensors_retain_target_until_range_death_removal_or_player_ineligibility() {
    for event in [
        "range",
        "death",
        "despawn",
        "creative",
        "spectator",
        "locked",
    ] {
        let (mut state, mob) = resting_mob("minecraft:zombie");
        state.day_time = 14_000;
        let actor = state.entities.body(mob).id;
        let first = join_zombie_target(&mut state, [12.5, 101.0, 8.5]);
        let second = second_sensor_player(&mut state, [15.5, 101.0, 8.5]);
        let _ = run_entity_phase(&mut state, true);
        assert_eq!(state.hostile.targets[&actor].id, first);
        let first_slot = state.entities.slot_of(first).unwrap();
        let second_slot = state.entities.slot_of(second).unwrap();
        // A closer candidate in the same cell is not a retarget event.
        state.entities.set_pos(second_slot, [9.5, 101.0, 8.5]);
        let _ = run_entity_phase(&mut state, true);
        assert_eq!(state.hostile.targets[&actor].id, first, "{event}: retained");
        match event {
            "range" => state.entities.set_pos(first_slot, [120.5, 101.0, 8.5]),
            "death" => state.entities.body_mut(first_slot).alive = false,
            "despawn" => {
                state.remove_entity(first_slot);
            }
            "creative" => {
                state.players.get_mut(&first).unwrap().game_mode =
                    crate::commands::GameMode::Creative
            }
            "spectator" => {
                state.players.get_mut(&first).unwrap().game_mode =
                    crate::commands::GameMode::Spectator
            }
            "locked" => {
                state.require_plugin_login = true;
                state
                    .locked_sessions
                    .insert(state.players[&first].connection);
            }
            _ => unreachable!(),
        }
        let _ = run_entity_phase(&mut state, true);
        assert_eq!(
            state.hostile.targets[&actor].id, second,
            "{event}: reacquired"
        );
    }
}

#[test]
fn sensors_damage_commit_replaces_target_with_attacker() {
    let (mut state, mob) = resting_mob("minecraft:zombie");
    state.day_time = 14_000;
    let actor = state.entities.body(mob).id;
    let first = join_zombie_target(&mut state, [12.5, 101.0, 8.5]);
    let second = second_sensor_player(&mut state, [15.5, 101.0, 8.5]);
    let _ = run_entity_phase(&mut state, true);
    assert_eq!(state.hostile.targets[&actor].id, first);
    state.merge_damage.push((
        mob,
        DamagePiece {
            physical: None,
            custom_armor: false,
            amount: 1.0,
            kind: mc_survival::DamageKind::Melee,
            source: Some(crate::intent::DamageSource::Melee {
                attacker: second,
                position: [15.5, 101.0, 8.5],
                yaw: 0.0,
                bonus_knockback: 0.0,
                sweep: false,
                fire_ticks: 0,
                bane_ticks: 0,
            }),
        },
    ));
    let _ = state.commit_merge_effects();
    assert_eq!(
        state.hostile.targets[&actor].id, second,
        "damage event wins"
    );
    let _ = run_entity_phase(&mut state, true);
    assert_eq!(
        state.hostile.targets[&actor].id, second,
        "nearer old target does not override revenge"
    );
}

#[test]
fn sensors_mob_revenge_does_not_rest_without_player_targets() {
    let (mut state, mob) = resting_mob("minecraft:zombie");
    state.day_time = 14_000;
    let actor = state.entities.body(mob).id;
    let kind = state
        .registry
        .entity_types
        .id_of(&mc_data::Identifier::parse("minecraft:skeleton").unwrap())
        .unwrap();
    let attacker = state.spawn_mob(kind, [12.5, 101.0, 8.5], 20.0);
    crate::hostile::retaliate(&mut state, mob, attacker);
    crate::hostile::refresh_targets(&mut state);
    assert!(!can_early_rest(&mut state, mob));
    let _ = run_entity_phase(&mut state, true);
    assert_eq!(state.hostile.targets[&actor].id, attacker);
}

/// Negative control: dropping the footprint revision/pending check of a memo
/// hit makes the removed-support and pending-write steps keep resting.
#[test]
fn rest_proof_memo_skips_repeats_and_yields_to_geometry_and_state_changes() {
    let (mut state, slot) = resting_cow();
    let id = state.entities.body(slot).id;
    state.tick = (1..120)
        .find(|&tick| {
            mc_entity_motion::wander(state.entities.body(slot).movement, id.0, tick, 1.0)
                == [0.0; 3]
        })
        .unwrap();
    state.entities.prepare_motion_hints(&state.registry);
    let mut proofs = RestProofs::default();
    let runs = || REST_PHYSICS_PROOFS.with(std::cell::Cell::get);
    // One phase: the memo begins at the world revision of its start.
    let mut phase = |state: &TickState| {
        proofs.begin(state.entities.len(), state.world.revision_now());
        let mut view = PrepView::of(state);
        view.rest_proofs = Some(&proofs);
        let mut fluid = fresh_fluid_cache(&view);
        early_entity_rest(
            &view,
            slot,
            1,
            state.entity_phase_revision,
            true,
            !crate::hostile::has_live_targets(state),
            &mut fluid,
        )
    };
    let before = runs();
    assert!(phase(&state));
    assert_eq!(runs(), before + 1, "the first decision tick proves");
    assert!(phase(&state));
    assert_eq!(runs(), before + 1, "an unchanged repeat is a memo hit");
    let stone = state.world.block_at(8, 100, 8).unwrap();
    state.world.set_block(12, 100, 8, state.registry.states.air);
    state.world.fold_overlay();
    assert!(phase(&state), "an unrelated edit still rests");
    assert_eq!(runs(), before + 2, "a footprint-chunk edit re-proves");
    state.world.set_block(8, 100, 8, state.registry.states.air);
    state.world.fold_overlay();
    assert!(!phase(&state), "removed support must execute");
    state.world.set_block(8, 100, 8, stone);
    state.world.fold_overlay();
    assert!(phase(&state));
    assert_eq!(runs(), before + 4);
    state.entities.body_mut(slot).air_supply = 299;
    assert!(!phase(&state), "air recovery must execute");
    state.entities.body_mut(slot).air_supply = 300;
    assert!(phase(&state));
    assert_eq!(runs(), before + 5, "restoring the state hits the old stamp");
    let (command, _ack) =
        crate::command_console::ConsoleCommand::new("setblock 8 100 8 minecraft:air".to_owned());
    command.execute(&mut state, &mut ChangeSet::default());
    assert!(
        state
            .world
            .pending_block_chunks()
            .contains(&ChunkPos { x: 0, z: 0 })
    );
    assert!(!phase(&state), "a pending write defeats the memo");
}

/// Negative control: marking the ranges of the parallel split from a wrong
/// base slot (or letting a range read another range's chunk cache) breaks the
/// equality with the serial marks.
#[test]
fn parallel_dense_admission_marks_match_the_serial_marks_and_the_slot_oracle() {
    let (mut state, player_slot) = resting_cow();
    state.entities.set_kind(
        player_slot,
        EntityKind::Player {
            connection: mc_domain::ConnectionId(1),
        },
    );
    state.world.set_active_chunks(
        [(0, 0), (1, 0)]
            .into_iter()
            .map(|(x, z)| ChunkPos { x, z })
            .collect(),
        1,
    );
    let cow = state.registry.cow_type_id;
    for index in 0..(6 * PREP_CHUNK + 777) as u32 {
        let x = f64::from(index % 80) * 0.4;
        let z = 8.5 + f64::from(index / 80 % 2) * 16.0;
        state.spawn_mob(cow, [x, 101.0, z], 10.0);
    }
    state.entities.prepare_motion_hints(&state.registry);
    let activation: HashMap<(i32, i32), u64> = [((0, 0), 1)].into_iter().collect();
    let len = state.entities.len();
    let mut expected = vec![0_u8; len];
    for slot in state.entities.motion_slots(MOTION_OWNED) {
        if state.entities.motion_flags(slot) & MOTION_PLAYER != 0 {
            continue;
        }
        let chunk = state.entities.chunk_of(slot);
        if state.world.is_active_position(chunk.x, chunk.z) {
            expected[slot.0 as usize] = activation
                .get(&(chunk.x, chunk.z))
                .copied()
                .unwrap_or(MOB_FAR_PERIOD) as u8;
        }
    }
    let admitted = expected.iter().filter(|&&period| period != 0).count();
    assert!(admitted > PREP_CHUNK, "{admitted}");
    for period in [1, MOB_FAR_PERIOD as u8] {
        assert!(expected.contains(&period), "period {period} is exercised");
    }
    for parallel in [false, true] {
        let mut marks = vec![0_u8; len];
        let count = mark_dense_admission(
            &state.entities,
            &state.world,
            &activation,
            &mut marks,
            parallel,
        );
        assert_eq!(
            (count, &marks),
            (admitted, &expected),
            "parallel={parallel}"
        );
    }
}

/// Negative control: filtering on the quiet-timer flag alone drops the zombies
/// whose raised-arms bit is stale and this goes red.
#[test]
fn parallel_resting_writeback_keeps_exactly_the_rows_the_writeback_changes() {
    let (mut state, _) = resting_cow();
    let zombie = state
        .registry
        .entity_types
        .id_of(&mc_data::Identifier::parse("minecraft:zombie").unwrap())
        .unwrap();
    let cow = state.registry.cow_type_id;
    for index in 0..(PARALLEL_PREP_MIN + 500) as u32 {
        let type_id = if index % 2 == 0 { zombie } else { cow };
        let id = state.spawn_mob(type_id, [8.5 + f64::from(index % 8), 101.0, 8.5], 10.0);
        let slot = state.entities.slot_of(id).unwrap();
        if type_id == zombie && index % 3 == 0 {
            crate::hostile::set_zombie_aggressive(&mut state, slot, true);
        }
        if type_id == cow && index % 5 == 1 {
            state.entities.body_mut(slot).pickup_delay = 3;
        }
    }
    state.entities.prepare_motion_hints(&state.registry);
    let all: Vec<EntitySlot> = state.entities.slots().collect();
    let mut rows = all.clone();
    let mut audible = all.clone();
    let capacity = rows.capacity();
    retain_resting_writeback(&state, &mut rows, false);
    retain_resting_writeback(&state, &mut audible, true);
    assert_eq!(
        rows.capacity(),
        capacity,
        "the resting scratch keeps its capacity"
    );
    let mut expected = Vec::new();
    for &slot in &all {
        let before = state.appearance_changed.len();
        crate::hostile::set_zombie_aggressive(&mut state, slot, false);
        let arms = state.appearance_changed.len() > before;
        let timers = state.entities.motion_flags(slot) & crate::entities::MOTION_QUIET_TIMERS == 0;
        if arms || timers {
            expected.push(slot);
        }
    }
    assert!(
        rows.len() > 1000 && rows.len() < all.len() / 2,
        "{}",
        rows.len()
    );
    assert_eq!(rows, expected);
    let expected_audio: Vec<_> = all
        .into_iter()
        .filter(|&slot| {
            expected.binary_search(&slot).is_ok()
                || sounds::ambient_turn(state.tick, state.entities.body(slot).id)
        })
        .collect();
    assert_eq!(audible, expected_audio);
}

#[test]
fn resting_audio_keeps_serial_cues_and_order_across_the_parallel_cutoff() {
    fn world() -> TickState {
        let (mut state, _) = resting_mob("minecraft:zombie");
        let ty = state.registry.entity_type_id("minecraft:zombie").unwrap();
        for i in 1..=PARALLEL_PREP_MIN {
            let id = state.spawn_mob(ty, [8.5 + (i % 8) as f64, 101.0, 8.5], 20.0);
            let slot = state.entities.slot_of(id).unwrap();
            state.entities.set_ground(slot, true);
        }
        state.entities.prepare_motion_hints(&state.registry);
        state
    }
    let mut reference = world();
    let mut state = world();
    let all: Vec<_> = state.entities.slots().collect();
    let check_clocks = |actual: &TickState, serial: &TickState| {
        for &slot in &all {
            assert_eq!(
                actual.entities.ambient_sound_time(slot),
                serial.entities.ambient_sound_time(slot),
                "ambient clock on {slot:?} at tick {}",
                actual.tick
            );
        }
    };
    let mut resting = all.clone();
    // No listeners: even due actors must remain silent and retain the same
    // next cue when audio resumes. Non-audio quiet rows are still skipped.
    retain_resting_writeback(&state, &mut resting, false);
    assert!(resting.is_empty());
    for tick in 1..=4 {
        state.tick = tick;
        resting.clone_from(&all);
        rest::writeback(&mut state, &mut resting, false);
        check_clocks(&state, &reference);
    }
    assert!(state.hostile.events.is_empty());
    for world in [&mut state, &mut reference] {
        let observer = join_zombie_target(world, [5.5, 101.0, 8.5]);
        world.players.get_mut(&observer).unwrap().game_mode = crate::commands::GameMode::Creative;
    }
    let mut heard_together = [false; 3];
    for tick in 5..=160 {
        state.tick = tick;
        reference.tick = tick;
        let arm = tick as usize % 3;
        let slots = &all[..PARALLEL_PREP_MIN - 1 + arm];
        for &slot in slots {
            sounds::tick_ambient(&mut reference, slot);
        }
        resting.extend_from_slice(slots);
        rest::writeback(&mut state, &mut resting, true);
        check_clocks(&state, &reference);
        assert_eq!(
            state.hostile.events, reference.hostile.events,
            "sound order, actor or seed at tick {tick}"
        );
        heard_together[arm] |= reference.hostile.events.len() >= 2;
        state.hostile.events.clear();
        reference.hostile.events.clear();
    }
    assert_eq!(heard_together, [true; 3]);
}

// --- ENTITY-COLD-ROW-READ: the derived hot column (T1, T2, T4, T5, T6) ---

#[test]
fn read_row_reads_no_cold_row_for_plain_admitted_rows() {
    // The counter is process-global; the exact deltas below hold because nextest
    // gives each test its own process (a plain `cargo test` thread pool would not).
    // A plain fixture: cows in love (love != 0 keeps `MOTION_REST` off, so
    // `early_entity_rest` answers before its own cold reads) with no special
    // mob, rider, tamed state, effect or piglin body. The derived hot column
    // answers every admitted row, so a prepare reads no cold row at all; before
    // the fix every admitted row was read in full.
    for parallel in [false, true] {
        let (mut state, _) = resting_cow();
        let cow = state.registry.cow_type_id;
        for index in 0..64_u32 {
            state.spawn_mob(cow, [8.5 + f64::from(index % 8), 101.0, 8.5], 10.0);
        }
        let slots: Vec<EntitySlot> = state.entities.slots().collect();
        for slot in slots {
            if !matches!(state.entities.body(slot).kind, EntityKind::Player { .. }) {
                state.entities.row_mut(slot).love = 600;
            }
        }
        state.entities.prepare_motion_hints(&state.registry);
        let periods: Vec<u8> = (0..state.entities.len())
            .map(|index| [1, 2, MOB_FAR_PERIOD as u8, 0][index % 4])
            .collect();
        let env = PrepEnv {
            targets_empty: true,
            villagers_empty: true,
            unchanged_since: state.entity_phase_revision,
            rest_proofs: None,
            passive: None,
        };
        let mut out = PrepChunk::default();
        let _ = crate::entities::take_cold_row_reads();
        prepare_rows(&state, &periods, &env, parallel, &mut out);
        assert!(!out.rows.is_empty(), "the fixture must admit rows");
        assert_eq!(
            crate::entities::take_cold_row_reads(),
            0,
            "a clean plain row is answered by the derived column, not by a cold read (parallel={parallel})"
        );
    }
}

#[test]
fn hot_row_stays_within_one_cache_line() {
    let bytes = std::mem::size_of::<crate::entities::HotRow>();
    assert!(
        bytes <= 64,
        "the derived column is one cache line per slot: {bytes} bytes"
    );
}

/// After any writer, a clean slot's derived column must equal the cold row's
/// projection (`hot_row`'s debug assertion) and the fast read must equal the
/// cold read bit for bit.
fn assert_hot_read_matches_cold(state: &mut TickState, slot: EntitySlot) {
    state.entities.prepare_motion_hints(&state.registry);
    {
        let view = PrepView::of(state);
        let flags = state.entities.motion_flags(slot);
        let rare = RarePrep::default();
        let (fast, _) = read_row(&view, slot, flags, 1, &rare);
        let (cold, _) = read_row_from_cold(&view, slot, flags, 1, &rare);
        assert_eq!(
            format!("{fast:?}"),
            format!("{cold:?}"),
            "the derived-column read must equal the cold read"
        );
    }
    state.entities.hot_row(slot);
}

#[test]
fn hot_row_follows_every_writer() {
    let (mut state, slot) = resting_cow();
    state.entities.row_mut(slot).love = 600;
    assert_hot_read_matches_cold(&mut state, slot);
    state.entities.row_mut(slot).speed += 0.25;
    assert_hot_read_matches_cold(&mut state, slot);
    let (_, row) = state.entities.parts_mut(slot);
    row.sight_range += 0.5;
    assert_hot_read_matches_cold(&mut state, slot);
    state.entities.row_mut_unmarked(slot).attack_reach += 0.25;
    assert_hot_read_matches_cold(&mut state, slot);
    state.entities.row_mut_projected(slot).breed_cooldown = 40;
    assert_hot_read_matches_cold(&mut state, slot);
    let mut life = state.entities.row(slot).entity_life.clone();
    life.tamed = true;
    state.entities.set_entity_life(slot, life);
    assert_hot_read_matches_cold(&mut state, slot);
    state
        .entities
        .set_leash(slot, Some(crate::leash::Holder::Fence([8, 101, 8])));
    assert_hot_read_matches_cold(&mut state, slot);
    state
        .entities
        .set_riders(slot, vec![uuid::Uuid::from_u128(7)]);
    assert_hot_read_matches_cold(&mut state, slot);
    // A body write through `body_mut` marks the slot dirty like every other
    // writer, so the column is refreshed, not read stale.
    state.entities.body_mut(slot).alive = true;
    assert_hot_read_matches_cold(&mut state, slot);
    // The piglin-body bit lives in the column's `needs_cold`. The row above has
    // been tamed and seated by its writer cases (both force the cold path on
    // their own), so the kind round-trip runs on a fresh cow row.
    let cow = state.registry.cow_type_id;
    let fresh = state.spawn_mob(cow, [11.5, 101.0, 8.5], 10.0);
    let fresh_slot = state.entities.slot_of(fresh).unwrap();
    state.entities.prepare_motion_hints(&state.registry);
    assert!(
        !state.entities.hot_row(fresh_slot).needs_cold(),
        "a plain cow body stays on the column"
    );
    let piglin = mc_data::entity_types::entity_type_contract_26_1_2_by_name("minecraft:piglin")
        .expect("piglin type")
        .protocol_id;
    state.entities.set_kind(
        fresh_slot,
        crate::entities::EntityKind::Mob { type_id: piglin },
    );
    state.entities.prepare_motion_hints(&state.registry);
    assert!(
        state.entities.hot_row(fresh_slot).needs_cold(),
        "a piglin body routes the row to the cold path"
    );
    state.entities.set_kind(
        fresh_slot,
        crate::entities::EntityKind::Mob { type_id: cow },
    );
    state.entities.prepare_motion_hints(&state.registry);
    assert!(
        !state.entities.hot_row(fresh_slot).needs_cold(),
        "a cow body clears the piglin bit"
    );
    assert_hot_read_matches_cold(&mut state, fresh_slot);
    // Spawn: the new slot's column is derived before its first clean read.
    let cow = state.registry.cow_type_id;
    let born = state.spawn_mob(cow, [9.5, 101.0, 8.5], 10.0);
    let born_slot = state.entities.slot_of(born).unwrap();
    assert_hot_read_matches_cold(&mut state, born_slot);
    // Transfer both sides: the source swap-removes and the destination pushes.
    let mut destination = crate::entities::EntityStore::default();
    let target =
        state
            .entities
            .transfer_to(born_slot, &mut destination, [16.5, 101.0, 8.5], [0.0; 2]);
    state.entities.prepare_motion_hints(&state.registry);
    destination.prepare_motion_hints(&state.registry);
    destination.hot_row(target);
    if !state.entities.is_empty() {
        state.entities.hot_row(EntitySlot(0));
    }
    // Tail swap-remove: the last row swaps into slot 0.
    state.spawn_mob(cow, [10.5, 101.0, 8.5], 10.0);
    state.entities.prepare_motion_hints(&state.registry);
    state.entities.remove(EntitySlot(0));
    if !state.entities.is_empty() {
        assert_hot_read_matches_cold(&mut state, EntitySlot(0));
    }
}

#[test]
fn mutation_after_hint_refresh_reads_cold() {
    let (mut state, slot) = resting_cow();
    state.entities.row_mut(slot).love = 600;
    state.entities.prepare_motion_hints(&state.registry);
    // A row mutated after the hint refresh carries a stale derived column: its
    // read must fall through to the live cold row.
    state.entities.row_mut(slot).controls.no_ai = true;
    let periods: Vec<u8> = (0..state.entities.len()).map(|_| 1).collect();
    let env = PrepEnv {
        targets_empty: true,
        villagers_empty: true,
        unchanged_since: state.entity_phase_revision,
        rest_proofs: None,
        passive: None,
    };
    let mut out = PrepChunk::default();
    let _ = crate::entities::take_cold_row_reads();
    prepare_rows(&state, &periods, &env, false, &mut out);
    assert!(
        out.rows.iter().any(|row| row.slot == slot && row.standing),
        "the read must see the no-AI mutation made after the hint refresh"
    );
    assert_eq!(
        crate::entities::take_cold_row_reads(),
        1,
        "exactly the mutated row reads the cold row"
    );
}

#[test]
fn vehicle_occupancy_not_cached() {
    let (mut state, slot) = resting_cow();
    let cow = state.registry.cow_type_id;
    let rider = state.spawn_mob(cow, [9.5, 101.0, 8.5], 10.0);
    let rider_slot = state.entities.slot_of(rider).unwrap();
    let rider_uuid = state.entities.row(rider_slot).uuid;
    let read = |state: &TickState| {
        let view = PrepView::of(state);
        let flags = state.entities.motion_flags(slot);
        read_row(&view, slot, flags, 1, &RarePrep::default()).0
    };
    state.entities.set_riders(slot, vec![rider_uuid]);
    state.entities.prepare_motion_hints(&state.registry);
    let ridden = read(&state);
    assert!(ridden.standing, "an occupied mount runs no AI");
    assert!(!ridden.leash_follow, "an occupied mount has no leash yet");
    state.entities.set_riders(slot, Vec::new());
    state.entities.prepare_motion_hints(&state.registry);
    let empty = read(&state);
    assert!(
        !empty.standing,
        "the rider left: an unoccupied mount runs AI"
    );
    // A leash holds the mount still on its own, so occupancy is read through
    // `leash_follow` here: it must follow the live seat, never a cached bit.
    state
        .entities
        .set_leash(slot, Some(crate::leash::Holder::Fence([8, 101, 8])));
    state.entities.set_riders(slot, vec![rider_uuid]);
    state.entities.prepare_motion_hints(&state.registry);
    let leashed_ridden = read(&state);
    assert!(
        !leashed_ridden.leash_follow,
        "an occupied mount does not follow its leash"
    );
    state.entities.set_riders(slot, Vec::new());
    state.entities.prepare_motion_hints(&state.registry);
    let leashed = read(&state);
    assert!(
        leashed.leash_follow,
        "an unoccupied leashed mount follows its leash"
    );
}
