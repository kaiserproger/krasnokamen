use super::*;
use crate::boundary::{ChunkPos, PlayerInput};
use crate::registry::CoreRegistry;
use crate::world::ChunkWorld;
use mc_domain::ConnectionId;
use std::sync::{Arc, LazyLock};

pub(crate) const POS: BlockPos = BlockPos { x: 4, y: 201, z: 4 };
pub(crate) fn state(dir: Option<std::path::PathBuf>) -> TickState {
    state_at_tick(dir, 0)
}

pub(crate) fn state_at_tick(dir: Option<std::path::PathBuf>, tick: u64) -> TickState {
    static REGISTRY: LazyLock<Arc<CoreRegistry>> =
        LazyLock::new(|| Arc::new(CoreRegistry::load(None).unwrap()));
    let registry = Arc::clone(&REGISTRY);
    let generator = Arc::new(mc_worldgen::TerrainGenerator::new(
        42,
        Arc::clone(&registry.blocks),
    ));
    let mut world = match dir {
        Some(directory) => ChunkWorld::new_native(
            42,
            crate::native_checkpoint::tests::fixture_store(&crate::config::CoreConfig::new(
                directory, 42,
            ))
            .unwrap(),
            0,
            generator,
            &registry,
            mc_world::BlockStateId(registry.states.air),
            [4, 201, 6],
            mc_world::OVERWORLD_GEOMETRY,
        ),
        None => ChunkWorld::new(
            42,
            generator,
            &registry,
            mc_world::BlockStateId(registry.states.air),
            [4, 201, 6],
            mc_world::OVERWORLD_GEOMETRY,
        ),
    };
    // Native chunk admission compares its saved simulation frontier to this clock.
    world.refresh_active_clock(tick);
    world.ensure_blocking(&[(ChunkPos { x: 0, z: 0 }, 0)].into_iter().collect());
    let mut state = TickState::new(registry, world, 0, 512);
    state.tick = tick;
    state.day_time = 1000;
    // Strict radius split: fixture intent carries a ticket; activation flows
    // through the same refresh run_tick uses (tickets simulate, Main binding).
    state
        .tickets
        .insert("bees-test".into(), (ChunkPos { x: 0, z: 0 }, 0));
    state.refresh_active_chunks(state.tick);
    state
}
pub(crate) fn place(state: &mut TickState, p: BlockPos, name: &str) {
    let id = state
        .registry
        .blocks
        .block(&Identifier::parse(name).unwrap())
        .unwrap()
        .default
        .0;
    state.world.set_block(p.x, p.y, p.z, id);
    state.world.fold_overlay();
}
pub(crate) fn item(state: &TickState, name: &str, count: i32) -> ItemStack {
    ItemStack::new(
        state
            .registry
            .items
            .id_of(&Identifier::parse(name).unwrap())
            .unwrap(),
        count,
    )
}
pub(crate) fn joined(state: &mut TickState) -> EntityId {
    crate::tick::run_tick(
        state,
        &[PlayerInput::Join {
            connection: ConnectionId(1),
            uuid: uuid::Uuid::new_v4(),
            name: "beekeeper".into(),
            permission_level: 0,
        }],
    );
    let id = state.connections.entity_of(ConnectionId(1)).unwrap();
    state
        .entities
        .set_pos(state.entities.slot_of(id).unwrap(), [4.5, 201.0, 6.5]);
    id
}
pub(crate) fn mob(state: &mut TickState, name: &str, p: [f64; 3]) -> EntityId {
    let type_id = state
        .registry
        .entity_types
        .id_of(&Identifier::parse(name).unwrap())
        .unwrap();
    state.spawn_mob(type_id, p, 20.0)
}
#[test]
fn native_hive_keys_round_trip_and_corruption_fails_closed() {
    let mut data = to_fields(&BeeState {
        nectar: true,
        anger_end: -1,
        ..Default::default()
    });
    data.push(("id".into(), Tag::String("minecraft:bee".into())));
    let hive = Hive {
        bees: vec![Occupant {
            data,
            ticks: 137,
            minimum: 2400,
        }],
        flower: Some(POS),
        pending_placement: false,
    };
    let bytes = hive.encode(POS);
    assert_eq!(Hive::decode(&bytes).unwrap(), hive);
    let mut bad = hive.clone();
    bad.bees[0].ticks = -1;
    assert!(
        Hive::decode(&bad.encode(POS))
            .unwrap_err()
            .to_string()
            .contains("ticks_in_hive: expected nonnegative int")
    );
    let mut bytes = bytes;
    bytes.push(0);
    assert!(
        Hive::decode(&bytes)
            .unwrap_err()
            .to_string()
            .contains("Beehive: trailing NBT bytes")
    );
}
fn suffocating(state: &mut TickState, id: EntityId) -> bool {
    let mut intents = Vec::new();
    crate::contact_hazards::run(state, &mut intents);
    intents.iter().any(|intent| {
        matches!(
            intent.kind,
            crate::intent::IntentKind::DamageEntity {
                target,
                kind: mc_survival::DamageKind::Suffocation,
                ..
            } if target == id
        )
    })
}

#[test]
fn flight_sweeps_glass_bookshelf_floor_ceiling_and_corner() {
    let mut state = state(None);
    let id = mob(&mut state, "minecraft:bee", [3.5, 201.0, 4.5]);
    let slot = state.entities.slot_of(id).unwrap();
    for name in ["minecraft:glass", "minecraft:bookshelf"] {
        place(&mut state, POS, name);
        for (start, end) in [
            ([3.7, 201.25, 4.5], [4.5, 201.25, 4.5]),
            ([4.5, 200.45, 4.5], [4.5, 201.25, 4.5]),
            ([4.5, 202.05, 4.5], [4.5, 201.25, 4.5]),
        ] {
            state.entities.set_pos(slot, start);
            fly(&mut state, slot, end);
            let at = state.entities.pos(slot);
            assert!(
                crate::spawn_egg::clear_body(&state, at, f64::from(0.55_f32) / 2.0, 0.5),
                "{name} from {start:?} to {at:?}"
            );
            assert!(!suffocating(&mut state, id));
        }
        // Both endpoints fit, but the middle of the segment cuts the NW corner.
        let start = [3.70, 201.25, 3.80];
        state.entities.set_pos(slot, start);
        fly(&mut state, slot, [3.80, 201.25, 3.70]);
        let end = state.entities.pos(slot);
        let middle = std::array::from_fn(|i| (start[i] + end[i]) * 0.5);
        assert!(crate::spawn_egg::clear_body(&state, middle, 0.275, 0.5));
        assert!(crate::spawn_egg::clear_body(&state, end, 0.275, 0.5));
    }
    // The detector is live: an actual eye embedded in the shelf still hurts.
    state.entities.set_pos(slot, centre(POS));
    assert!(suffocating(&mut state, id));
}

#[test]
fn flight_detours_through_opening_to_flower_and_back_to_nest() {
    let mut state = state(None);
    let hive = BlockPos { x: 2, ..POS };
    let flower = BlockPos { x: 7, ..POS };
    place(&mut state, hive, "minecraft:bee_nest");
    place(&mut state, flower, "minecraft:poppy");
    for y in 198..=204 {
        for z in 1..=7 {
            if z != 5 {
                let name = if y == 201 {
                    "minecraft:glass"
                } else {
                    "minecraft:bookshelf"
                };
                place(&mut state, BlockPos { x: 5, y, z }, name);
            }
        }
    }
    let id = mob(&mut state, "minecraft:bee", [3.5, 201.6, 4.5]);
    let slot = state.entities.slot_of(id).unwrap();
    let bee = state.entities.row_mut(slot).bee.as_mut().unwrap();
    bee.flower = Some(flower);
    bee.hive = Some(hive);
    bee.pollination = 399;
    let mut changes = ChangeSet::default();
    let mut crossed = [false; 2];
    for tick in 1..=100 {
        state.tick = tick;
        run(&mut state, &mut Vec::new(), &mut changes);
        let at = state.entities.pos(slot);
        assert!(
            crate::spawn_egg::clear_body(&state, at, 0.275, 0.5),
            "{at:?}"
        );
        assert!(!suffocating(&mut state, id));
        if (5.0..6.0).contains(&at[0]) {
            assert!((5.275..=5.725).contains(&at[2]), "{at:?}");
            crossed[usize::from(state.entities.row(slot).bee.as_ref().unwrap().nectar)] = true;
        }
        commit(&mut state, &mut changes);
        if state.entities.slot_of(id).is_none() {
            break;
        }
    }
    assert_eq!(crossed, [true, true]);
    assert_eq!(changes.entities_removed, [id]);
    assert_eq!(inhabited_bees(&state, hive).unwrap(), Some(1));
}

#[test]
fn flight_cannot_sting_pollinate_or_enter_through_a_sealed_corner() {
    let mut state = state(None);
    let actor = joined(&mut state);
    let victim = state.entities.slot_of(actor).unwrap();
    let target = BlockPos { x: 5, z: 5, ..POS };
    state.entities.set_pos(victim, centre(target));
    place(&mut state, BlockPos { x: 5, ..POS }, "minecraft:glass");
    place(&mut state, BlockPos { z: 5, ..POS }, "minecraft:bookshelf");
    let start = [4.85, 201.5, 4.85];
    let id = mob(&mut state, "minecraft:bee", start);
    crate::entity_life::make_child(&mut state, id);
    let slot = state.entities.slot_of(id).unwrap();
    let uuid = state.entities.row(victim).uuid;
    let bee = state.entities.row_mut(slot).bee.as_mut().unwrap();
    bee.angry_at = Some(uuid);
    bee.anger_end = 2;
    state.tick = 1;
    let mut changes = ChangeSet::default();
    run(&mut state, &mut Vec::new(), &mut changes);
    assert!(state.merge_damage.is_empty());
    assert!(crate::spawn_egg::clear_body(
        &state,
        state.entities.pos(slot),
        0.1375,
        0.25
    ));

    state.tick = 3;
    state.entities.set_pos(slot, start);
    place(&mut state, target, "minecraft:dandelion");
    let bee = state.entities.row_mut(slot).bee.as_mut().unwrap();
    bee.flower = Some(target);
    bee.pollination = 399;
    run(&mut state, &mut Vec::new(), &mut changes);
    assert!(!state.entities.row(slot).bee.as_ref().unwrap().nectar);

    place(&mut state, target, "minecraft:beehive");
    state.entities.set_pos(slot, start);
    let bee = state.entities.row_mut(slot).bee.as_mut().unwrap();
    bee.hive = Some(target);
    bee.nectar = true;
    commit(&mut state, &mut changes);
    assert!(state.entities.slot_of(id).is_some());
    assert!(changes.entities_removed.is_empty());
    place(&mut state, BlockPos { x: 5, ..POS }, "minecraft:air");
    place(&mut state, BlockPos { z: 5, ..POS }, "minecraft:air");
    commit(&mut state, &mut changes);
    assert_eq!(changes.entities_removed, [id]);
    assert_eq!(inhabited_bees(&state, target).unwrap(), Some(1));
}

#[test]
fn flight_baby_fits_under_ceiling_and_allay_uses_its_own_height() {
    let mut state = state(None);
    place(&mut state, POS, "minecraft:bookshelf");
    for (name, child, height) in [
        ("minecraft:bee", false, 0.5),
        ("minecraft:bee", true, 0.25),
        ("minecraft:allay", false, f64::from(0.6_f32)),
    ] {
        let id = mob(&mut state, name, [4.5, 200.35, 4.5]);
        if child {
            crate::entity_life::make_child(&mut state, id);
        }
        let slot = state.entities.slot_of(id).unwrap();
        for _ in 0..5 {
            fly(&mut state, slot, [4.5, 201.5, 4.5]);
        }
        assert!(
            (state.entities.pos(slot)[1] + height - 201.0).abs() < 1e-7,
            "{name}"
        );
    }
    place(&mut state, POS, "minecraft:stone_slab");
    let id = mob(&mut state, "minecraft:bee", [4.5, 201.5, 4.5]);
    let slot = state.entities.slot_of(id).unwrap();
    fly(&mut state, slot, [4.8, 201.5, 4.5]);
    assert!((state.entities.pos(slot)[0] - 4.65).abs() < 1e-7);
}

#[test]
fn hive_exit_waits_for_clear_body_then_applies_vanilla_baby_bounds_to_consumers() {
    let mut state = state(None);
    let actor = joined(&mut state);
    occupied_hive(&mut state);
    let front = exit_cell(&state, POS);
    let below = BlockPos {
        y: front.y - 1,
        ..front
    };
    place(&mut state, below, "minecraft:cobblestone_wall");
    let occupant = &mut state.hives.get_mut(&key(POS)).unwrap().bees[0];
    occupant.data.push(("Age".into(), Tag::Int(-5000)));
    occupant.ticks = 2400;
    let mut changes = ChangeSet::default();
    run(&mut state, &mut Vec::new(), &mut changes);
    assert!(changes.entities_spawned.is_empty());
    assert_eq!(honey(&state, POS), Some(4));
    assert_eq!(inhabited_bees(&state, POS).unwrap(), Some(1));
    place(&mut state, below, "minecraft:air");
    place(&mut state, front, "minecraft:glass");
    release_for_dispenser(&mut state, POS, &mut changes.entities_spawned);
    assert!(changes.entities_spawned.is_empty());
    assert_eq!(inhabited_bees(&state, POS).unwrap(), Some(1));
    place(&mut state, front, "minecraft:air");
    release_for_dispenser(&mut state, POS, &mut changes.entities_spawned);
    assert_eq!(changes.entities_spawned.len(), 1);
    let id = changes.entities_spawned[0];
    let slot = state.entities.slot_of(id).unwrap();
    let at = state.entities.pos(slot);
    assert!((at[1] - 201.375).abs() < 1e-7);
    assert!(crate::spawn_egg::clear_body(&state, at, 0.1375, 0.25));
    assert_eq!(state.entities.row(slot).entity_life.child_ticks, 2599);
    assert!(state.entities.row(slot).appearance.baby);
    let selector =
        crate::commands::target_of("@e[type=minecraft:bee,x=9.7,y=202,z=6,dx=0,dy=0,dz=0]")
            .unwrap();
    // Player eyes at x=4.5; packet reach 6.0. The boundary at x=10.5
    // intersects the adult only. Selector likewise ends at x=10.7.
    for baby in [true, false] {
        if !baby {
            state.entities.row_mut(slot).entity_life.child_ticks = 1;
            crate::entity_life::advance(&mut state);
        }
        state.entities.set_pos(slot, [10.9, 202.5, 6.5]);
        assert_eq!(
            crate::command_execution::resolve_target(&state, actor, &selector)
                .unwrap()
                .contains(&id),
            !baby
        );
        state.entities.set_pos(slot, [10.7, 202.5, 6.5]);
        state.entities.row_mut(slot).controls.no_ai = true;
        let before = state.entities.row(slot).health;
        crate::tick::run_tick(
            &mut state,
            &[PlayerInput::Attack {
                connection: ConnectionId(1),
                target: id,
            }],
        );
        assert_eq!(state.entities.row(slot).health < before, !baby);
    }
}

#[test]
fn native_hive_exit_grows_occupant_unless_age_locked() {
    let mut state = state(None);
    place(&mut state, POS, "minecraft:bee_nest");
    let mut changes = ChangeSet::default();
    for locked in [false, true] {
        let id = mob(&mut state, "minecraft:bee", [5.5, 201.5, 4.5]);
        crate::entity_life::make_child(&mut state, id);
        let slot = state.entities.slot_of(id).unwrap();
        let row = state.entities.row_mut(slot);
        row.entity_life.child_ticks = 10;
        row.entity_life.age_lock.locked = locked;
        let bee = row.bee.as_mut().unwrap();
        bee.nectar = true;
        bee.hive = Some(POS);
    }
    commit(&mut state, &mut changes);
    assert_eq!(changes.entities_removed.len(), 2);
    for bee in &mut state.hives.get_mut(&key(POS)).unwrap().bees {
        bee.ticks = 2400;
    }
    state.tick = 1;
    run(&mut state, &mut Vec::new(), &mut changes);
    assert_eq!(changes.entities_spawned.len(), 2);
    for (&id, baby) in changes.entities_spawned.iter().zip([false, true]) {
        let slot = state.entities.slot_of(id).unwrap();
        let row = state.entities.row(slot);
        assert_eq!(row.appearance.baby, baby);
        assert_eq!(row.entity_life.child_ticks, if baby { 10 } else { 0 });
        let body = state.entities.body(slot);
        let scale = if baby { 0.5 } else { 1.0 };
        assert_eq!(body.half_width, f64::from(0.55_f32) * scale / 2.0);
        assert_eq!(body.height, 0.5 * scale);
        let at = state.entities.pos(slot);
        assert_eq!(at[1] + body.height * 0.5, 201.5);
        assert!(crate::spawn_egg::clear_body(
            &state,
            at,
            body.half_width,
            body.height
        ));
    }
    assert_eq!(honey(&state, POS), Some(2));
}

#[test]
fn summoned_forager_flies_straight_then_hovers_across_wander_cycles() {
    for age in [0, -24000] {
        let mut world = state(None);
        let actor = joined(&mut world);
        let flower = BlockPos { z: 12, ..POS };
        place(&mut world, BlockPos { y: 200, ..flower }, "minecraft:dirt");
        place(&mut world, flower, "minecraft:poppy");
        // A nearer flower must not replace the authored destination.
        place(
            &mut world,
            BlockPos {
                x: 6,
                y: 200,
                ..POS
            },
            "minecraft:dirt",
        );
        place(&mut world, BlockPos { x: 6, ..POS }, "minecraft:dandelion");
        let command = crate::commands::parse(
            &format!(
                "summon bee 4.5 201.5 4.5 {{Age:{age},Rotation:[90f,0f],flower_pos:[I;4,201,12]}}"
            ),
            true,
        )
        .unwrap();
        let mut changes = ChangeSet::default();
        crate::command_execution::execute(
            &mut world,
            ConnectionId(1),
            actor,
            &command,
            &mut changes,
        );
        let [id] = changes.entities_spawned[..] else {
            panic!("expected one summoned bee: {:?}", world.outbox);
        };
        let mut z = 4.5;
        let keeper = world.entities.slot_of(actor).unwrap();
        let mut cleared_keeper = false;
        for _ in 0..125 {
            crate::tick::run_tick(&mut world, &[]);
            let slot = world.entities.slot_of(id).unwrap();
            let p = world.entities.pos(slot);
            assert!((p[0] - 4.5).abs() < 1e-8 && p[2] >= z, "age {age}: {p:?}");
            let body = world.entities.body(keeper);
            let at = world.entities.pos(keeper);
            if (p[2] - at[2]).abs() < body.half_width + world.entities.body(slot).half_width - 1e-8
            {
                assert!(
                    p[1] >= at[1] + body.height,
                    "age {age}: crossed keeper at {p:?}"
                );
                cleared_keeper = true;
            }
            if p[2] > z {
                let [body, _, head] = world.entities.rot(slot);
                assert!(
                    body.abs() < 0.01 && head.abs() < 0.01,
                    "flying south: {body} {head}"
                );
            }
            z = p[2];
        }
        assert!((z - 12.5).abs() < 0.01, "age {age}: stopped at {z}");
        assert!(cleared_keeper, "age {age}: no flight above beekeeper");
    }
}

#[test]
fn pollination_enters_hive_then_exits_once_with_honey() {
    let mut state = state(None);
    place(&mut state, POS, "minecraft:beehive");
    let flower = BlockPos { x: 5, ..POS };
    place(&mut state, flower, "minecraft:poppy");
    let id = mob(&mut state, "minecraft:bee", centre(flower));
    let slot = state.entities.slot_of(id).unwrap();
    state.entities.row_mut(slot).bee.as_mut().unwrap().hive = Some(POS);
    state.entities.row_mut(slot).bee.as_mut().unwrap().flower = Some(flower);
    let mut changes = ChangeSet::default();
    let mut writes = Vec::new();
    for _ in 0..440 {
        state.tick += 1;
        run(&mut state, &mut writes, &mut changes);
        commit(&mut state, &mut changes);
    }
    assert!(state.entities.slot_of(id).is_none());
    assert_eq!(state.hives[&key(POS)].bees.len(), 1);
    for _ in 0..2401 {
        state.tick += 1;
        run(&mut state, &mut writes, &mut changes);
        commit(&mut state, &mut changes);
    }
    assert_eq!(honey(&state, POS), Some(1));
    assert_eq!(changes.entities_removed, vec![id]);
    assert_eq!(changes.entities_spawned.len(), 1);
}
#[test]
fn hive_checkpoint_preserves_occupation_and_single_release() {
    let dir = std::env::temp_dir().join(format!("bees-checkpoint-{}", uuid::Uuid::new_v4()));
    let mut original = state(Some(dir.clone()));
    place(&mut original, POS, "minecraft:bee_nest");
    let mut data = to_fields(&BeeState {
        nectar: true,
        anger_end: -1,
        ..Default::default()
    });
    data.push(("id".into(), Tag::String("minecraft:bee".into())));
    original.hives.insert(
        key(POS),
        Hive {
            bees: vec![Occupant {
                data,
                ticks: 137,
                minimum: 2400,
            }],
            flower: Some(POS),
            pending_placement: false,
        },
    );
    let expected = original.hives[&key(POS)].clone();
    checkpoint(&mut original);
    original
        .world
        .capture_dirty(&BTreeMap::new())
        .write()
        .unwrap();
    drop(original);
    let mut restored = state(Some(dir.clone()));
    crate::tick::sync_chunk_block_entities(&mut restored);
    assert_eq!(restored.hives[&key(POS)], expected);
    let mut changes = ChangeSet::default();
    let mut writes = Vec::new();
    for _ in 137..2401 {
        restored.tick += 1;
        run(&mut restored, &mut writes, &mut changes);
        commit(&mut restored, &mut changes);
    }
    assert_eq!(honey(&restored, POS), Some(1));
    assert!(restored.hives[&key(POS)].bees.is_empty());
    assert_eq!(changes.entities_spawned.len(), 1);
    drop(restored);
    std::fs::remove_dir_all(dir).unwrap();
}
#[test]
fn crafted_beehive_forager_survives_checkpoint_restart_and_exits_once() {
    use crate::journal::{JournalWriter, Replay, replay_batches};
    let dir =
        std::env::temp_dir().join(format!("bees-crafted-checkpoint-{}", uuid::Uuid::new_v4()));
    let mut original = state(Some(dir.clone()));
    let actor = joined(&mut original);
    place(
        &mut original,
        BlockPos {
            y: POS.y - 1,
            ..POS
        },
        "minecraft:stone",
    );
    let flower = BlockPos {
        x: POS.x + 1,
        ..POS
    };
    place(&mut original, flower, "minecraft:poppy");
    // Plain recipe output for minecraft:beehive (6 planks + 3 honeycomb):
    // no minecraft:bees or block_state component rides on the crafted item.
    let crafted = item(&original, "minecraft:beehive", 1);
    assert!(
        item_component(&crafted, "minecraft:bees")
            .unwrap()
            .is_none()
    );
    assert!(
        item_component(&crafted, "minecraft:block_state")
            .unwrap()
            .is_none()
    );
    original.players.get_mut(&actor).unwrap().inventory.slots[0] = crafted;
    let (output, _, _) = crate::tick::run_tick(&mut original, &[hive_place_input(1)]);
    let entries = crate::core::journal_entries_for_tick(&mut original, &output).unwrap();
    let mut writer = JournalWriter::open_test(&dir, 1).unwrap();
    writer.append(1, output.tick, &entries).unwrap();
    writer.flush().unwrap();
    drop(writer);
    // The placed block is exactly the crafted beehive, never a bee nest,
    // in the live world and in the WAL replay of the placement tick.
    assert_eq!(block(&original, POS).unwrap().block.id.path(), "beehive");
    assert_eq!(honey(&original, POS), Some(0));
    assert_eq!(inhabited_bees(&original, POS).unwrap(), Some(0));
    assert!(original.hives[&key(POS)].bees.is_empty());
    assert!(original.players[&actor].inventory.slots[0].is_empty());
    let batches =
        crate::journal::read_complete_batches_after_test(&dir.join("journal"), 0).unwrap();
    let replay = replay_batches(Replay::default(), &batches);
    let replay_block = original
        .registry
        .blocks
        .by_id(mc_world::BlockStateId(replay.blocks[&key(POS)]))
        .unwrap();
    assert_eq!(replay_block.block.id.path(), "beehive");
    let replay_hive =
        Hive::decode(replay.opaque_block_entities[&key(POS)].as_ref().unwrap()).unwrap();
    assert!(replay_hive.bees.is_empty());
    // A wild forager finds the crafted hive and the flower on its own,
    // feeds to nectar, returns, and enters that exact hive.
    let id = mob(&mut original, "minecraft:bee", centre(flower));
    let uuid = original
        .entities
        .row(original.entities.slot_of(id).unwrap())
        .uuid;
    let mut changes = ChangeSet::default();
    let mut writes = Vec::new();
    let (mut found, mut fed) = (false, false);
    for _ in 0..2000 {
        original.tick += 1;
        run(&mut original, &mut writes, &mut changes);
        if let Some(slot) = original.entities.slot_of(id) {
            let bee = original.entities.row(slot).bee.as_ref().unwrap();
            found |= bee.hive == Some(POS) && bee.flower == Some(flower);
            fed |= bee.nectar;
        }
        commit(&mut original, &mut changes);
        if original.entities.slot_of(id).is_none() {
            break;
        }
    }
    assert!(found, "forager never adopted the crafted hive and flower");
    assert!(fed, "forager never collected nectar");
    assert!(original.entities.slot_of_any(id).is_none());
    assert_eq!(inhabited_bees(&original, POS).unwrap(), Some(1));
    let hive_before = original.hives[&key(POS)].clone();
    assert_eq!(hive_before.bees.len(), 1);
    assert!(boolean(&hive_before.bees[0].data, "HasNectar").unwrap());
    assert_eq!(block(&original, POS).unwrap().block.id.path(), "beehive");
    assert_eq!(honey(&original, POS), Some(0));
    assert!(
        original
            .entities
            .slots()
            .all(|slot| original.entities.row(slot).bee.is_none())
    );
    // Real local cycle: native server checkpoint, drop, restart. The saved
    // occupant must come back at the placed beehive, not a substitute nest.
    checkpoint(&mut original);
    original
        .world
        .capture_dirty(&BTreeMap::new())
        .write()
        .unwrap();
    let checkpoint_tick = original.tick;
    drop(original);
    let mut restored = state_at_tick(Some(dir.clone()), checkpoint_tick);
    crate::tick::sync_chunk_block_entities(&mut restored);
    assert_eq!(block(&restored, POS).unwrap().block.id.path(), "beehive");
    assert_eq!(honey(&restored, POS), Some(0));
    assert_eq!(restored.hives[&key(POS)], hive_before);
    assert_eq!(inhabited_bees(&restored, POS).unwrap(), Some(1));
    assert!(
        restored
            .entities
            .slots()
            .all(|slot| restored.entities.row(slot).bee.is_none())
    );
    // Exactly one exit after restart: nectar delivery raises honey once,
    // and no duplicate occupant releases in the ticks that follow.
    let mut changes = ChangeSet::default();
    let mut writes = Vec::new();
    let mut exited = false;
    for _ in 0..3000 {
        restored.tick += 1;
        run(&mut restored, &mut writes, &mut changes);
        commit(&mut restored, &mut changes);
        if changes.entities_spawned.len() == 1 {
            exited = true;
            break;
        }
    }
    assert!(exited, "saved occupant never exited after restart");
    assert!(restored.hives[&key(POS)].bees.is_empty());
    assert_eq!(honey(&restored, POS), Some(1));
    let freed = changes.entities_spawned[0];
    let slot = restored.entities.slot_of(freed).unwrap();
    assert_ne!(restored.entities.row(slot).uuid, uuid);
    assert!(
        !restored.entities.row(slot).bee.as_ref().unwrap().nectar,
        "delivery exit must clear nectar"
    );
    for _ in 0..300 {
        restored.tick += 1;
        run(&mut restored, &mut writes, &mut changes);
        commit(&mut restored, &mut changes);
    }
    assert_eq!(changes.entities_spawned.len(), 1);
    assert_eq!(honey(&restored, POS), Some(1));
    assert!(restored.entities.slot_of(freed).is_some());
    drop(restored);
    std::fs::remove_dir_all(dir).unwrap();
}
#[test]
fn bottle_and_shears_harvest_and_smoke_prevents_anger() {
    let mut state = state(None);
    let actor = joined(&mut state);
    place(&mut state, POS, "minecraft:beehive");
    let bee = mob(&mut state, "minecraft:bee", centre(POS));
    let fire = BlockPos {
        y: POS.y - 3,
        ..POS
    };
    place(&mut state, fire, "minecraft:campfire");
    assert!(smoke(&state, POS));
    let next = property(&state, POS, "honey_level", "5").unwrap();
    state.world.set_block(POS.x, POS.y, POS.z, next);
    let bottle = item(&state, "minecraft:glass_bottle", 1);
    state.players.get_mut(&actor).unwrap().inventory.slots[0] = bottle.clone();
    assert!(use_on(
        &mut state,
        actor,
        Hand::Main,
        POS,
        &bottle,
        &mut ChangeSet::default()
    ));
    assert_eq!(honey(&state, POS), Some(0));
    assert_eq!(
        state.players[&actor].inventory.slots[0],
        item(&state, "minecraft:honey_bottle", 1)
    );
    assert!(
        state
            .entities
            .row(state.entities.slot_of(bee).unwrap())
            .bee
            .as_ref()
            .unwrap()
            .angry_at
            .is_none()
    );
    place(&mut state, fire, "minecraft:air");
    state.world.set_block(POS.x, POS.y, POS.z, next);
    let shears = item(&state, "minecraft:shears", 1);
    state.players.get_mut(&actor).unwrap().inventory.slots[0] = shears.clone();
    use_on(
        &mut state,
        actor,
        Hand::Main,
        POS,
        &shears,
        &mut ChangeSet::default(),
    );
    assert!(
        state.players[&actor]
            .inventory
            .slots
            .iter()
            .any(|s| *s == item(&state, "minecraft:honeycomb", 3))
    );
    assert_eq!(state.players[&actor].inventory.slots[0].damage, Some(1));
    assert!(
        state
            .entities
            .row(state.entities.slot_of(bee).unwrap())
            .bee
            .as_ref()
            .unwrap()
            .angry_at
            .is_some()
    );
}

#[test]
fn bee_crop_growth_requires_nectar_valid_home_and_remaining_budget() {
    let hive_pos = BlockPos { x: 8, y: 201, z: 4 };
    for (home, destroyed, nectar, crops, expected_age) in [
        (false, false, true, 0, "0"),
        (true, true, true, 0, "0"),
        (true, false, false, 0, "0"),
        (true, false, true, 10, "0"),
        (true, false, true, 0, "1"),
    ] {
        let mut state = state(None);
        let bed = BlockPos {
            y: POS.y - 1,
            ..POS
        };
        place(&mut state, bed, "minecraft:farmland");
        state.world.hydro.soil.put(bed, Some(40));
        place(&mut state, POS, "minecraft:wheat");
        if home {
            place(&mut state, hive_pos, "minecraft:beehive");
        }
        let id = mob(&mut state, "minecraft:bee", [4.5, 202.5, 4.5]);
        let slot = state.entities.slot_of(id).unwrap();
        let bee = state.entities.row_mut(slot).bee.as_mut().unwrap();
        bee.hive = home.then_some(hive_pos);
        bee.nectar = nectar;
        bee.crops = crops;
        if destroyed {
            place(&mut state, hive_pos, "minecraft:air");
        }
        state.tick = 20;
        run(&mut state, &mut Vec::new(), &mut ChangeSet::default());
        let crop = block(&state, POS).unwrap();
        let age = crop
            .properties
            .iter()
            .find(|(key, _)| key == "age")
            .unwrap();
        assert_eq!(
            age.1, expected_age,
            "home={home} destroyed={destroyed} nectar={nectar} crops={crops}"
        );
        assert_eq!(
            state.world.hydro.soil.get(bed),
            (expected_age == "0").then_some(40)
        );
    }
}

#[test]
fn nectar_grows_crops_and_sting_poisons_then_bee_dies() {
    let mut state = state(None);
    let actor = joined(&mut state);
    state.difficulty = mc_survival::Difficulty::Normal;
    let bed = BlockPos {
        y: POS.y - 1,
        ..POS
    };
    place(&mut state, bed, "minecraft:farmland");
    state.world.hydro.soil.put(bed, Some(40));
    place(&mut state, POS, "minecraft:wheat");
    let hive_pos = BlockPos { x: 8, y: 201, z: 4 };
    place(&mut state, hive_pos, "minecraft:beehive");
    let id = mob(&mut state, "minecraft:bee", [4.5, 202.5, 4.5]);
    let slot = state.entities.slot_of(id).unwrap();
    let bee = state.entities.row_mut(slot).bee.as_mut().unwrap();
    bee.nectar = true;
    bee.hive = Some(hive_pos);
    state.tick = 20;
    run(&mut state, &mut Vec::new(), &mut ChangeSet::default());
    assert!(
        block(&state, POS)
            .unwrap()
            .properties
            .iter()
            .any(|(k, v)| k == "age" && v == "1")
    );
    let victim = state.entities.slot_of(actor).unwrap();
    let source = Some(crate::intent::DamageSource::Melee {
        attacker: id,
        position: state.entities.pos(slot),
        yaw: 0.0,
        bonus_knockback: 0.0,
        sweep: false,
        fire_ticks: 0,
        bane_ticks: 0,
    });
    accepted_hit(&mut state, victim, source);
    assert!(
        state.players[&actor]
            .active_effects
            .has(crate::effects::EffectId::Poison)
    );
    assert!(state.entities.row(slot).bee.as_ref().unwrap().stung);
    state
        .entities
        .row_mut(slot)
        .bee
        .as_mut()
        .unwrap()
        .sting_ticks = 1199;
    let mut changes = ChangeSet::default();
    run(&mut state, &mut Vec::new(), &mut changes);
    commit(&mut state, &mut changes);
    assert!(state.entities.slot_of_any(id).is_none());
    assert_eq!(changes.entities_removed, vec![id]);
}

#[test]
fn wal_hive_entry_tombstones_source_and_replays_one_full_bee() {
    use crate::journal::{JournalWriter, Replay, replay_batches};
    let dir = std::env::temp_dir().join(format!("bees-wal-{}", uuid::Uuid::new_v4()));
    let mut original = state(None);
    place(&mut original, POS, "minecraft:beehive");
    let id = mob(&mut original, "minecraft:bee", centre(POS));
    let slot = original.entities.slot_of(id).unwrap();
    original.entities.row_mut(slot).controls.no_ai = true;
    let uuid = original.entities.row(slot).uuid;
    let (mut output, _, _) = crate::tick::run_tick(&mut original, &[]);
    Arc::get_mut(&mut output.changes)
        .expect("tick output uniquely owns its changes")
        .entities_spawned
        .push(id);
    let birth = crate::core::journal_entries_for_tick(&mut original, &output).unwrap();
    let bee = original.entities.row_mut(slot).bee.as_mut().unwrap();
    bee.nectar = true;
    bee.hive = Some(POS);
    let (output, _, _) = crate::tick::run_tick(&mut original, &[]);
    assert!(original.entities.slot_of_any(id).is_none());
    let entry = crate::core::journal_entries_for_tick(&mut original, &output).unwrap();
    let mut writer = JournalWriter::open_test(&dir, 1).unwrap();
    writer.append(1, 1, &birth).unwrap();
    writer.append(2, 2, &entry).unwrap();
    writer.flush().unwrap();
    drop(writer);
    let replay = replay_batches(
        Replay::default(),
        &crate::journal::read_complete_batches_after_test(&dir.join("journal"), 0).unwrap(),
    );
    assert!(!replay.entities.contains_key(&id.0));
    let bytes = replay.opaque_block_entities[&key(POS)].as_ref().unwrap();
    let mut restored = state(None);
    // Recovery resumes the world clock; derived uuids are keyed on it.
    restored.tick = original.tick;
    place(&mut restored, POS, "minecraft:beehive");
    restored
        .world
        .set_opaque_block_entity(POS, Some(bytes.clone()));
    let chunk = restored.world.chunk(ChunkPos { x: 0, z: 0 }).unwrap();
    let decoded = decode_chunk(&restored.hives, &restored.registry, chunk).unwrap();
    restored.hives.extend(decoded);
    assert_eq!(restored.hives[&key(POS)].bees.len(), 1);
    restored.hives.get_mut(&key(POS)).unwrap().bees[0].ticks = 2400;
    let mut changes = ChangeSet::default();
    run(&mut restored, &mut Vec::new(), &mut changes);
    assert_eq!(changes.entities_spawned.len(), 1);
    let slot = restored
        .entities
        .slot_of(changes.entities_spawned[0])
        .unwrap();
    assert_ne!(restored.entities.row(slot).uuid, uuid);
    assert!(restored.entities.row(slot).controls.no_ai);
    assert_eq!(honey(&restored, POS), Some(1));
    run(&mut restored, &mut Vec::new(), &mut changes);
    assert_eq!(changes.entities_spawned.len(), 1);
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn native_elapsed_pollination_timer_is_not_flower_progress() {
    let mut original = state(None);
    let fields = vec![
        ("TicksSincePollination".into(), Tag::Int(1234)),
        ("krasnokamen:BeePollinationTicks".into(), Tag::Int(399)),
        ("flower_pos".into(), pos_tag(POS)),
    ];
    let value = from_fields(&fields).unwrap();
    assert_eq!(value.ticks_since_pollination, 1234);
    assert_eq!(value.pollination, 399);
    assert_eq!(
        field(&to_fields(&value), "TicksSincePollination").unwrap(),
        Some(&Tag::Int(1234))
    );
    place(&mut original, POS, "minecraft:dandelion");
    let id = mob(&mut original, "minecraft:bee", centre(POS));
    let slot = original.entities.slot_of(id).unwrap();
    original.entities.row_mut(slot).bee = Some(Box::new(value));
    original.tick = 1;
    run(&mut original, &mut Vec::new(), &mut ChangeSet::default());
    let value = original.entities.row_mut(slot).bee.as_mut().unwrap();
    assert!(value.nectar);
    assert_eq!(value.pollination, 0);
    assert_eq!(value.ticks_since_pollination, 0);
    value.nectar = false;
    value.flower = None;
    value.pollination = 17;
    value.ticks_since_pollination = 42;
    run(&mut original, &mut Vec::new(), &mut ChangeSet::default());
    let value = original.entities.row(slot).bee.as_ref().unwrap();
    assert_eq!(value.pollination, 17);
    assert_eq!(value.ticks_since_pollination, 43);
    assert_eq!(from_fields(&to_fields(value)).unwrap(), **value);
    let error = from_fields(&[("krasnokamen:BeePollinationTicks".into(), Tag::Int(401))])
        .unwrap_err()
        .to_string();
    assert!(error.contains("Bee.krasnokamen:BeePollinationTicks: expected 0..=400"));
}

#[test]
fn idle_occupied_hive_skips_wal_and_checkpoint_restores_elapsed_ticks() {
    let dir = std::env::temp_dir().join(format!("bees-idle-clock-{}", uuid::Uuid::new_v4()));
    let mut original = state(Some(dir.clone()));
    place(&mut original, POS, "minecraft:beehive");
    let mut data = to_fields(&BeeState {
        nectar: true,
        anger_end: -1,
        ..Default::default()
    });
    data.push(("id".into(), Tag::String("minecraft:bee".into())));
    original.hives.insert(
        key(POS),
        Hive {
            bees: vec![Occupant {
                data,
                ticks: 137,
                minimum: 2400,
            }],
            flower: None,
            pending_placement: false,
        },
    );
    for _ in 0..100 {
        let (output, _, _) = crate::tick::run_tick(&mut original, &[]);
        let entries = crate::core::journal_entries_for_tick(&mut original, &output).unwrap();
        assert!(!entries.iter().any(|entry| matches!(
            entry,
            crate::journal::JournalEntry::OpaqueBlockEntity { pos, .. }
                if *pos == [POS.x, POS.y, POS.z]
        )));
    }
    assert_eq!(original.hives[&key(POS)].bees[0].ticks, 237);
    checkpoint(&mut original);
    original
        .world
        .capture_dirty(&BTreeMap::new())
        .write()
        .unwrap();
    let checkpoint_tick = original.tick;
    drop(original);
    let mut restored = state_at_tick(Some(dir.clone()), checkpoint_tick);
    crate::tick::sync_chunk_block_entities(&mut restored);
    assert_eq!(restored.hives[&key(POS)].bees[0].ticks, 237);
    run(&mut restored, &mut Vec::new(), &mut ChangeSet::default());
    assert_eq!(restored.hives[&key(POS)].bees[0].ticks, 238);
    assert!(restored.opaque_changes.is_empty());
    drop(restored);
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn failed_hive_and_flower_search_waits_before_rescanning() {
    let mut original = state(None);
    let id = mob(&mut original, "minecraft:bee", centre(POS));
    let slot = original.entities.slot_of(id).unwrap();
    original.tick = 20;
    run(&mut original, &mut Vec::new(), &mut ChangeSet::default());
    let bee = original.entities.row(slot).bee.as_ref().unwrap();
    assert_eq!(bee.search_cooldown_until, 220);
    assert!(bee.hive.is_none());
    assert!(bee.flower.is_none());
    place(&mut original, POS, "minecraft:beehive");
    let flower = BlockPos {
        x: POS.x + 1,
        ..POS
    };
    place(&mut original, flower, "minecraft:dandelion");
    original.tick = 40;
    run(&mut original, &mut Vec::new(), &mut ChangeSet::default());
    let bee = original.entities.row(slot).bee.as_ref().unwrap();
    assert!(bee.hive.is_none());
    assert!(bee.flower.is_none());
    original.tick = 220;
    run(&mut original, &mut Vec::new(), &mut ChangeSet::default());
    let bee = original.entities.row(slot).bee.as_ref().unwrap();
    assert_eq!(bee.hive, Some(POS));
    assert_eq!(bee.flower, Some(flower));
}

fn occupied_hive(state: &mut TickState) -> Occupant {
    place(state, POS, "minecraft:beehive");
    let level = property(state, POS, "honey_level", "4").unwrap();
    state.world.set_block(POS.x, POS.y, POS.z, level);
    let mut data = to_fields(&BeeState {
        nectar: true,
        flower: Some(BlockPos { x: 9, ..POS }),
        ..Default::default()
    });
    data.push(("id".into(), Tag::String("minecraft:bee".into())));
    data.push(("Health".into(), Tag::Float(7.5)));
    let occupant = Occupant {
        data,
        ticks: 137,
        minimum: 2400,
    };
    let mut hive = Hive {
        bees: vec![occupant.clone()],
        ..Default::default()
    };
    // Chunk bytes deliberately lag the authoritative owner's occupation clock.
    hive.bees[0].ticks = 17;
    persist(state, POS, &hive);
    hive.bees[0].ticks = 137;
    state.hives.insert(key(POS), hive);
    occupant
}

fn component(stack: &mut ItemStack, name: &str, tag: Tag) {
    let mut value = Vec::new();
    mc_nbt::write_network_value(&mut value, &tag).unwrap();
    stack
        .extended_mut()
        .preserved_components
        .push(mc_data::item_stack::PreservedItemComponent {
            name: name.into(),
            value,
            baseline: None,
        });
}

fn hive_place_input(sequence: i32) -> PlayerInput {
    PlayerInput::UseItemOn {
        connection: ConnectionId(1),
        position: BlockPos {
            y: POS.y - 1,
            ..POS
        },
        hand: Hand::Main,
        face: 1,
        cursor: [0.5, 1.0, 0.5],
        sequence,
    }
}

#[test]
fn silk_touch_break_pickup_place_disk_wal_and_checkpoint_have_one_bee_owner() {
    use crate::journal::{JournalWriter, Replay, replay_batches};
    let dir = std::env::temp_dir().join(format!("bees-item-custody-{}", uuid::Uuid::new_v4()));
    let mut original = state(None);
    let actor = joined(&mut original);
    place(
        &mut original,
        BlockPos {
            y: POS.y - 1,
            ..POS
        },
        "minecraft:stone",
    );
    let occupant = occupied_hive(&mut original);
    let mut tool = item(&original, "minecraft:diamond_axe", 1);
    tool.enchantments.push(mc_data::ItemEnchantment {
        id: Identifier::parse("minecraft:silk_touch").unwrap(),
        level: 1,
    });
    original.players.get_mut(&actor).unwrap().inventory.slots[0] = tool;
    crate::tick::mining_tests::ready_to_finish(&mut original, ConnectionId(1), POS);
    let (seed_output, _, _) = crate::tick::run_tick(&mut original, &[]);
    let seed_entries = crate::core::journal_entries_for_tick(&mut original, &seed_output).unwrap();
    let mut writer = JournalWriter::open_test(&dir, 1).unwrap();
    writer.append(1, seed_output.tick, &seed_entries).unwrap();
    let (output, _, _) = crate::tick::run_tick(
        &mut original,
        &[PlayerInput::Dig {
            connection: ConnectionId(1),
            position: POS,
            action: mc_domain::DigAction::Finish,
            face: 0,
            sequence: 2,
        }],
    );
    let entries = crate::core::journal_entries_for_tick(&mut original, &output).unwrap();
    writer.append(output.tick, output.tick, &entries).unwrap();
    assert!(!original.hives.contains_key(&key(POS)));
    assert!(
        original
            .entities
            .slots()
            .all(|slot| original.entities.row(slot).bee.is_none())
    );
    let hive_item = output
        .changes
        .entities_spawned
        .iter()
        .copied()
        .find(|id| {
            original.entities.slot_of(*id).is_some_and(|slot| {
                original
                    .entities
                    .row(slot)
                    .item
                    .as_ref()
                    .and_then(|row| row.stack.as_ref())
                    .is_some_and(|stack| item_component(stack, "minecraft:bees").unwrap().is_some())
            })
        })
        .expect("silk-touch hive drop carries its bees");
    let slot = original.entities.slot_of(hive_item).unwrap();
    let stack = original
        .entities
        .row(slot)
        .item
        .as_ref()
        .unwrap()
        .stack
        .as_ref()
        .unwrap();
    let carried =
        occupants_from_tag(item_component(stack, "minecraft:bees").unwrap().unwrap()).unwrap();
    assert_eq!(carried.len(), 1);
    assert_eq!(carried[0].data, occupant.data);
    assert!(carried[0].ticks >= occupant.ticks);
    assert_eq!(carried[0].minimum, occupant.minimum);
    assert_eq!(
        item_component(stack, "minecraft:block_state").unwrap(),
        Some(Tag::Compound(vec![(
            "honey_level".into(),
            Tag::String("4".into())
        )]))
    );
    original.entities.body_mut(slot).pickup_delay = 0;
    let actor_pos = original
        .entities
        .pos(original.entities.slot_of(actor).unwrap());
    original.entities.set_pos(slot, actor_pos);
    let (output, _, _) = crate::tick::run_tick(&mut original, &[]);
    let entries = crate::core::journal_entries_for_tick(&mut original, &output).unwrap();
    writer.append(output.tick, output.tick, &entries).unwrap();
    assert!(original.entities.slot_of_any(hive_item).is_none());
    let selected = original.players[&actor]
        .inventory
        .slots
        .iter()
        .position(|stack| item_component(stack, "minecraft:bees").unwrap().is_some())
        .expect("player picked up occupied hive");
    assert!(selected < 9);
    original.players.get_mut(&actor).unwrap().inventory.selected = selected as u8;
    let (output, _, _) = crate::tick::run_tick(&mut original, &[hive_place_input(3)]);
    let entries = crate::core::journal_entries_for_tick(&mut original, &output).unwrap();
    writer.append(output.tick, output.tick, &entries).unwrap();
    writer.flush().unwrap();
    drop(writer);
    assert_eq!(honey(&original, POS), Some(4));
    assert_eq!(original.hives[&key(POS)].bees.len(), 1);
    assert_eq!(original.hives[&key(POS)].bees[0].data, occupant.data);
    assert!(original.players[&actor].inventory.slots[selected].is_empty());
    assert!(
        original
            .entities
            .slots()
            .all(|slot| original.entities.row(slot).bee.is_none())
    );
    let batches =
        crate::journal::read_complete_batches_after_test(&dir.join("journal"), 0).unwrap();
    let once = replay_batches(Replay::default(), &batches);
    let twice = replay_batches(once, &batches);
    assert!(
        twice
            .entities
            .values()
            .all(|entity| entity.state.bee.is_none())
    );
    assert!(twice.entities.values().all(|entity| {
        entity
            .item
            .as_ref()
            .is_none_or(|stack| item_component(stack, "minecraft:bees").unwrap().is_none())
    }));
    assert!(twice.players.values().all(|player| {
        player
            .inventory
            .iter()
            .all(|stack| item_component(stack, "minecraft:bees").unwrap().is_none())
    }));
    let recovered_hive =
        Hive::decode(twice.opaque_block_entities[&key(POS)].as_ref().unwrap()).unwrap();
    assert_eq!(recovered_hive.bees.len(), 1);
    assert_eq!(recovered_hive.bees[0], carried[0]);
    let mut restored = state(Some(dir.clone()));
    for (&(x, y, z), &block) in &twice.blocks {
        restored.world.set_block(x, y, z, block);
    }
    // Match production recovery: fold block post-images before opaque images.
    // Hydration reads the resident chunk, not the tick's block overlay.
    restored.world.fold_overlay();
    for (&(x, y, z), bytes) in &twice.opaque_block_entities {
        restored
            .world
            .set_opaque_block_entity(BlockPos { x, y, z }, bytes.clone());
    }
    let chunk = restored.world.chunk(ChunkPos { x: 0, z: 0 }).unwrap();
    let decoded = decode_chunk(&restored.hives, &restored.registry, chunk).unwrap();
    restored.hives.extend(decoded);
    checkpoint(&mut restored);
    let checkpoint_hive = restored.hives[&key(POS)].clone();
    restored
        .world
        .capture_dirty(&BTreeMap::new())
        .write()
        .unwrap();
    drop(restored);
    let mut restarted = state(Some(dir.clone()));
    crate::tick::sync_chunk_block_entities(&mut restarted);
    assert_eq!(restarted.hives[&key(POS)], checkpoint_hive);
    assert_eq!(honey(&restarted, POS), Some(4));
    assert!(
        restarted
            .entities
            .slots()
            .all(|slot| restarted.entities.row(slot).bee.is_none())
    );
    drop(restarted);
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn non_silk_break_releases_nectar_bee_once_even_when_hive_is_replaced() {
    let mut original = state(None);
    let actor = joined(&mut original);
    occupied_hive(&mut original);
    let tool = item(&original, "minecraft:diamond_axe", 1);
    original.players.get_mut(&actor).unwrap().inventory.slots[0] = tool;
    crate::tick::mining_tests::ready_to_finish(&mut original, ConnectionId(1), POS);
    let (output, _, _) = crate::tick::run_tick(
        &mut original,
        &[PlayerInput::Dig {
            connection: ConnectionId(1),
            position: POS,
            action: mc_domain::DigAction::Finish,
            face: 0,
            sequence: 2,
        }],
    );
    assert!(!original.hives.contains_key(&key(POS)));
    let bees: Vec<_> = output
        .changes
        .entities_spawned
        .iter()
        .filter_map(|id| {
            original
                .entities
                .slot_of(*id)
                .filter(|slot| original.entities.row(*slot).bee.is_some())
        })
        .collect();
    assert_eq!(bees.len(), 1);
    assert!(original.entities.row(bees[0]).bee.as_ref().unwrap().nectar);
    assert!(output.changes.entities_spawned.iter().all(|id| {
        original.entities.slot_of(*id).is_none_or(|slot| {
            original
                .entities
                .row(slot)
                .item
                .as_ref()
                .and_then(|row| row.stack.as_ref())
                .is_none_or(|stack| item_component(stack, "minecraft:bees").unwrap().is_none())
        })
    }));
    place(&mut original, POS, "minecraft:beehive");
    let (output, _, _) = crate::tick::run_tick(&mut original, &[]);
    assert!(output.changes.entities_spawned.is_empty());
    assert_eq!(
        original
            .entities
            .slots()
            .filter(|slot| original.entities.row(*slot).bee.is_some())
            .count(),
        1
    );
    assert!(!original.hives.contains_key(&key(POS)));
}

#[test]
fn malformed_hive_item_placement_is_rejected_without_debit_or_owner_mutation() {
    let mut original = state(None);
    let actor = joined(&mut original);
    place(
        &mut original,
        BlockPos {
            y: POS.y - 1,
            ..POS
        },
        "minecraft:stone",
    );
    let mut stack = item(&original, "minecraft:beehive", 1);
    component(
        &mut stack,
        "minecraft:bees",
        Tag::List(ListTag {
            element_type: 10,
            elements: vec![Tag::Compound(Vec::new()); 4],
        }),
    );
    original.players.get_mut(&actor).unwrap().inventory.slots[0] = stack.clone();
    crate::tick::run_tick(&mut original, &[hive_place_input(1)]);
    assert_eq!(
        original.world.block_at(POS.x, POS.y, POS.z),
        Some(original.registry.states.air)
    );
    assert!(!original.hives.contains_key(&key(POS)));
    assert_eq!(original.players[&actor].inventory.slots[0], stack);
    let error = occupants_from_tag(item_component(&stack, "minecraft:bees").unwrap().unwrap())
        .unwrap_err()
        .to_string();
    assert!(
        error.ends_with("Beehive.bees: expected at most three occupants"),
        "{error}"
    );
    stack.extended_mut().preserved_components[0].value.push(0);
    let error = item_component(&stack, "minecraft:bees")
        .unwrap_err()
        .to_string();
    assert!(
        error.ends_with("minecraft:bees: trailing NBT bytes"),
        "{error}"
    );
}

#[test]
fn accepted_break_and_replacement_in_one_merge_do_not_keep_old_occupants() {
    use crate::intent::{Footprint, Intent, IntentKind, InvClaim};
    let mut original = state(None);
    let actor = joined(&mut original);
    occupied_hive(&mut original);
    let stack = item(&original, "minecraft:beehive", 1);
    original.players.get_mut(&actor).unwrap().inventory.slots[0] = stack.clone();
    let block_id = original
        .registry
        .blocks
        .block(&Identifier::parse("minecraft:beehive").unwrap())
        .unwrap()
        .default
        .0;
    // These operations have the same ordering as two accepted merge intents.
    break_custody(&mut original, POS, &mut Vec::new()).unwrap();
    assert!(!original.hives.contains_key(&key(POS)));
    assert_eq!(original.hostile.spawned.len(), 1);
    let bee = original.hostile.spawned[0];
    original.merge_block_writes.push((POS, block_id));
    place_from_item(
        &mut original,
        &Intent {
            actor,
            seq: 2,
            kind: IntentKind::PlaceBlock {
                pos: POS,
                state: block_id,
            },
            footprint: Footprint {
                block_write: vec![(POS, block_id)],
                inv: vec![InvClaim {
                    owner: actor,
                    slot: 0,
                    expect_item: stack.item_id,
                    expect_count: 1,
                    take: 1,
                    put_item: None,
                    put_count: 0,
                }],
                ..Default::default()
            },
        },
    )
    .unwrap();
    original.world.set_block(POS.x, POS.y, POS.z, block_id);
    let mut changes = ChangeSet::default();
    run(&mut original, &mut Vec::new(), &mut changes);
    assert!(changes.entities_spawned.is_empty());
    assert!(original.hives[&key(POS)].bees.is_empty());
    let live = original
        .entities
        .row(original.entities.slot_of(bee).unwrap());
    assert!(live.bee.as_ref().unwrap().nectar);
    let bytes = original
        .world
        .chunk(ChunkPos { x: 0, z: 0 })
        .unwrap()
        .block_entities
        .get(&POS)
        .unwrap();
    assert!(Hive::decode(bytes).unwrap().bees.is_empty());
    assert_eq!(
        original
            .entities
            .slots()
            .filter(|slot| original.entities.row(*slot).bee.is_some())
            .count(),
        1
    );
}

#[test]
fn break_custody_normalizes_zero_multiple_and_malformed_bee_carriers() {
    for carrier_counts in [vec![], vec![0], vec![1, 1], vec![3, 2], vec![0, 3, 1]] {
        let mut original = state(None);
        let occupant = occupied_hive(&mut original);
        let mut drops: Vec<_> = carrier_counts
            .iter()
            .map(|count| {
                let mut stack = item(&original, "minecraft:beehive", *count);
                // Malformed copied bytes are not trusted or decoded: custody comes
                // from the validated authoritative owner and replaces this payload.
                stack.extended_mut().preserved_components.push(
                    mc_data::item_stack::PreservedItemComponent {
                        name: "minecraft:bees".into(),
                        value: vec![0xff],
                        baseline: None,
                    },
                );
                stack
            })
            .collect();
        if carrier_counts.is_empty() {
            drops.push(item(&original, "minecraft:beehive", 1));
        }
        let total: i32 = drops.iter().map(|stack| stack.count).sum();
        break_custody(&mut original, POS, &mut drops).unwrap();
        assert!(!original.hives.contains_key(&key(POS)));
        assert_eq!(drops.iter().map(|stack| stack.count).sum::<i32>(), total);
        let carriers: Vec<_> = drops
            .iter()
            .filter(|stack| item_component(stack, "minecraft:bees").unwrap().is_some())
            .collect();
        if carrier_counts.iter().any(|count| *count > 0) {
            assert_eq!(carriers.len(), 1);
            assert_eq!(carriers[0].count, 1);
            assert_eq!(
                occupants_from_tag(
                    item_component(carriers[0], "minecraft:bees")
                        .unwrap()
                        .unwrap()
                )
                .unwrap(),
                vec![occupant]
            );
            assert!(original.hostile.spawned.is_empty());
            assert!(
                original
                    .entities
                    .slots()
                    .all(|slot| original.entities.row(slot).bee.is_none())
            );
        } else {
            assert!(carriers.is_empty());
            assert_eq!(original.hostile.spawned.len(), 1);
            let released = original.hostile.spawned[0];
            assert!(
                original
                    .entities
                    .row(original.entities.slot_of(released).unwrap())
                    .bee
                    .as_ref()
                    .unwrap()
                    .nectar
            );
        }
    }
}

#[test]
fn corrupt_break_owner_returns_typed_error_without_mutating_custody() {
    let mut original = state(None);
    place(&mut original, POS, "minecraft:beehive");
    let mut bytes = Vec::new();
    mc_nbt::write_network(
        &mut bytes,
        &Tag::Compound(vec![("bees".into(), Tag::Int(1))]),
    )
    .unwrap();
    original
        .world
        .set_opaque_block_entity(POS, Some(bytes.clone()));
    let mut drops = vec![item(&original, "minecraft:beehive", 1)];
    let before = drops.clone();
    let error = break_custody(&mut original, POS, &mut drops).unwrap_err();
    assert!(matches!(&error, CoreError::Storage(message)
        if message == "Beehive.bees: expected compound list"));
    assert_eq!(drops, before);
    assert_eq!(
        original
            .world
            .chunk(ChunkPos { x: 0, z: 0 })
            .unwrap()
            .block_entities[&POS],
        bytes
    );
    assert!(!original.hives.contains_key(&key(POS)));
    assert!(original.hostile.spawned.is_empty());
}

#[test]
fn advancement_inhabited_count_reads_owner_then_saved_image_and_rejects_corruption() {
    let mut state = state(None);
    assert_eq!(inhabited_bees(&state, POS).unwrap(), None);
    let occupant = occupied_hive(&mut state);
    state.hives.get_mut(&key(POS)).unwrap().bees.push(occupant);
    assert_eq!(inhabited_bees(&state, POS).unwrap(), Some(2));
    state.hives.remove(&key(POS));
    assert_eq!(inhabited_bees(&state, POS).unwrap(), Some(1));
    let mut bytes = Vec::new();
    mc_nbt::write_network(
        &mut bytes,
        &Tag::Compound(vec![("bees".into(), Tag::Int(1))]),
    )
    .unwrap();
    state.world.set_opaque_block_entity(POS, Some(bytes));
    assert!(inhabited_bees(&state, POS).is_err());
}

#[test]
fn pending_item_placement_checkpoint_before_run_restarts_with_one_owner() {
    use crate::intent::{Footprint, Intent, IntentKind, InvClaim};
    let dir =
        std::env::temp_dir().join(format!("bees-pending-checkpoint-{}", uuid::Uuid::new_v4()));
    let mut original = state(Some(dir.clone()));
    let actor = joined(&mut original);
    let occupant = occupied_hive(&mut original);
    let mut stack = item(&original, "minecraft:beehive", 1);
    component(
        &mut stack,
        "minecraft:bees",
        occupants_tag(std::slice::from_ref(&occupant)),
    );
    component(
        &mut stack,
        "minecraft:block_state",
        Tag::Compound(vec![("honey_level".into(), Tag::String("4".into()))]),
    );
    break_custody(&mut original, POS, &mut vec![stack.clone()]).unwrap();
    original
        .world
        .set_block(POS.x, POS.y, POS.z, original.registry.states.air);
    original.world.fold_overlay();
    original.players.get_mut(&actor).unwrap().inventory.slots[0] = stack.clone();
    let block_id = original
        .registry
        .blocks
        .block(&Identifier::parse("minecraft:beehive").unwrap())
        .unwrap()
        .default
        .0;
    original.merge_block_writes.push((POS, block_id));
    let intent = Intent {
        actor,
        seq: 2,
        kind: IntentKind::PlaceBlock {
            pos: POS,
            state: block_id,
        },
        footprint: Footprint {
            block_write: vec![(POS, block_id)],
            inv: vec![InvClaim {
                owner: actor,
                slot: 0,
                expect_item: stack.item_id,
                expect_count: 1,
                take: 1,
                put_item: None,
                put_count: 0,
            }],
            ..Default::default()
        },
    };
    place_from_item(&mut original, &intent).unwrap();
    original.players.get_mut(&actor).unwrap().inventory.slots[0] = ItemStack::EMPTY;
    assert!(original.hives[&key(POS)].pending_placement);
    assert_eq!(original.hives[&key(POS)].bees, vec![occupant.clone()]);
    assert_eq!(
        original.world.block_at(POS.x, POS.y, POS.z),
        Some(original.registry.states.air)
    );
    // No bees::run or block phase has occurred after accepted placement.
    checkpoint(&mut original);
    original
        .world
        .capture_dirty(&BTreeMap::new())
        .write()
        .unwrap();
    let checkpoint_tick = original.tick;
    drop(original);
    let mut restarted = state_at_tick(Some(dir.clone()), checkpoint_tick);
    crate::tick::sync_chunk_block_entities(&mut restarted);
    assert_eq!(restarted.hives[&key(POS)].bees, vec![occupant]);
    assert!(!restarted.hives[&key(POS)].pending_placement);
    assert_eq!(honey(&restarted, POS), Some(4));
    assert!(
        restarted
            .entities
            .slots()
            .all(|slot| restarted.entities.row(slot).bee.is_none())
    );
    assert!(restarted.players.values().all(|player| {
        player
            .inventory
            .slots
            .iter()
            .all(|stack| item_component(stack, "minecraft:bees").unwrap().is_none())
    }));
    drop(restarted);
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn corrupt_resident_hive_is_quarantined_without_panicking_the_tick() {
    let mut original = state(None);
    joined(&mut original);
    place(&mut original, POS, "minecraft:beehive");
    let mut bytes = Vec::new();
    mc_nbt::write_network(
        &mut bytes,
        &Tag::Compound(vec![("bees".into(), Tag::Int(1))]),
    )
    .unwrap();
    original.world.set_opaque_block_entity(POS, Some(bytes));
    let (output, _, _) = crate::tick::run_tick(&mut original, &[]);
    let chunk = ChunkPos { x: 0, z: 0 };
    let error = original
        .world
        .load_error(chunk)
        .expect("invalid hive quarantines its chunk");
    assert_eq!(
        error.reason,
        "storage: Beehive.bees: expected compound list"
    );
    assert!(!original.world.has_chunk(0, 0));
    assert!(!original.hives.contains_key(&key(POS)));
    assert!(output.changes.entities_spawned.is_empty());
}

#[test]
fn tnt_break_releases_occupied_hive_once_without_bee_bearing_loot() {
    use crate::journal::{Replay, replay_batches};
    let mut original = state(None);
    joined(&mut original);
    occupied_hive(&mut original);
    original
        .gamerules
        .insert("tnt_explosion_drop_decay".into(), "false".into());
    let tnt = crate::tnt::prime_at(
        &mut original,
        [
            f64::from(POS.x) + 0.5,
            f64::from(POS.y),
            f64::from(POS.z) + 0.5,
        ],
        1,
    )
    .unwrap();
    let (output, _, _) = crate::tick::run_tick(&mut original, &[]);
    assert_eq!(output.changes.explosions.len(), 1);
    assert!(original.entities.slot_of_any(tnt).is_none());
    assert_eq!(
        original.world.block_at(POS.x, POS.y, POS.z),
        Some(original.registry.states.air)
    );
    assert!(!original.hives.contains_key(&key(POS)));
    assert!(
        !original
            .world
            .chunk(ChunkPos { x: 0, z: 0 })
            .unwrap()
            .block_entities
            .contains_key(&POS)
    );
    let released: Vec<_> = original
        .entities
        .slots()
        .filter(|slot| original.entities.row(*slot).bee.is_some())
        .map(|slot| original.entities.body(slot).id)
        .collect();
    assert_eq!(released.len(), 1);
    let bee = released[0];
    let slot = original.entities.slot_of(bee).unwrap();
    assert!(original.entities.row(slot).bee.as_ref().unwrap().nectar);
    assert_eq!(original.entities.row(slot).health, 7.5);
    let hive_item = item(&original, "minecraft:beehive", 1).item_id;
    let dropped: Vec<_> = original
        .entities
        .slots()
        .filter_map(|slot| original.entities.row(slot).item.as_ref())
        .collect();
    assert!(dropped.iter().any(|stack| stack.item_id == hive_item));
    assert!(dropped.iter().all(|row| {
        row.stack
            .as_ref()
            .is_none_or(|stack| item_component(stack, "minecraft:bees").unwrap().is_none())
    }));
    let first = crate::core::journal_entries_for_tick(&mut original, &output).unwrap();
    let (next, _, _) = crate::tick::run_tick(&mut original, &[]);
    assert!(next.changes.explosions.is_empty());
    assert!(!next.changes.entities_spawned.contains(&bee));
    assert_eq!(
        original
            .entities
            .slots()
            .filter(|slot| original.entities.row(*slot).bee.is_some())
            .count(),
        1
    );
    let second = crate::core::journal_entries_for_tick(&mut original, &next).unwrap();
    let batches = vec![
        (output.tick, output.tick, first),
        (next.tick, next.tick, second),
    ];
    let replay = replay_batches(Replay::default(), &batches);
    let twice = replay_batches(replay, &batches);
    assert_eq!(twice.opaque_block_entities[&key(POS)], None);
    assert_eq!(
        twice
            .entities
            .iter()
            .filter(|(_, image)| image.state.bee.is_some())
            .map(|(&id, _)| id)
            .collect::<Vec<_>>(),
        vec![bee.0]
    );
    assert!(twice.entities.values().all(|image| {
        image
            .item
            .as_ref()
            .is_none_or(|stack| item_component(stack, "minecraft:bees").unwrap().is_none())
    }));
}

#[test]
fn hive_bottle_floor_refusal_keeps_honey_bees_and_item_custody() {
    let mut state = state(None);
    let actor = joined(&mut state);
    place(&mut state, POS, "minecraft:beehive");
    let bee = mob(&mut state, "minecraft:bee", centre(POS));
    let full = property(&state, POS, "honey_level", "5").unwrap();
    state.world.set_block(POS.x, POS.y, POS.z, full);
    let bottle = item(&state, "minecraft:glass_bottle", 1);
    state.players.get_mut(&actor).unwrap().inventory.slots[0] = bottle.clone();
    crate::crafter::tests::hold(
        &mut state,
        mc_script::ScriptInventoryEndpoint::PlayerInventory { player_id: 1 },
        "glass_bottle",
        1,
    );
    let mut changes = ChangeSet::default();
    assert!(use_on(
        &mut state,
        actor,
        Hand::Main,
        POS,
        &bottle,
        &mut changes
    ));
    assert_eq!(honey(&state, POS), Some(5));
    assert_eq!(state.players[&actor].inventory.slots[0], bottle);
    assert!(changes.entities_spawned.is_empty());
    assert!(
        state
            .entities
            .row(state.entities.slot_of(bee).unwrap())
            .bee
            .as_ref()
            .unwrap()
            .angry_at
            .is_none()
    );
    state.players.get_mut(&actor).unwrap().inventory.slots[0].count = 2;
    let bottle = state.players[&actor].inventory.slots[0].clone();
    assert!(use_on(
        &mut state,
        actor,
        Hand::Main,
        POS,
        &bottle,
        &mut changes
    ));
    assert_eq!(honey(&state, POS), Some(0));
    assert_eq!(state.players[&actor].inventory.slots[0].count, 1);
    assert!(
        state.players[&actor]
            .inventory
            .slots
            .iter()
            .any(|stack| { *stack == item(&state, "minecraft:honey_bottle", 1) })
    );
}

#[test]
fn hive_unbreaking_plan_refuses_break_without_spending_rng_and_admits_skip() {
    let mut state = state(None);
    let actor = joined(&mut state);
    place(&mut state, POS, "minecraft:beehive");
    let full = property(&state, POS, "honey_level", "5").unwrap();
    state.world.set_block(POS.x, POS.y, POS.z, full);
    let mut shears = item(&state, "minecraft:shears", 1);
    let max = state
        .registry
        .item_facts
        .facts_for_stack(&shears, &state.registry.items)
        .unwrap()
        .max_damage
        .unwrap();
    shears.damage = Some(max as i32 - 1);
    shears.enchantments.push(mc_data::ItemEnchantment {
        id: Identifier::parse("minecraft:unbreaking").unwrap(),
        level: 3,
    });
    state.players.get_mut(&actor).unwrap().inventory.slots[0] = shears.clone();
    crate::crafter::tests::hold(
        &mut state,
        mc_script::ScriptInventoryEndpoint::PlayerInventory { player_id: 1 },
        "shears",
        1,
    );
    let breaking = (0..1024)
        .find(|seed| {
            let mut seed = *seed;
            crate::enchantments::durability_damage(&shears, 1, false, &mut seed) == 1
        })
        .unwrap();
    state.players.get_mut(&actor).unwrap().enchantment_seed = breaking;
    let before = state.players[&actor].inventory.slots.clone();
    let mut changes = ChangeSet::default();
    assert!(use_on(
        &mut state,
        actor,
        Hand::Main,
        POS,
        &shears,
        &mut changes
    ));
    assert_eq!(state.players[&actor].inventory.slots, before);
    assert_eq!(state.players[&actor].enchantment_seed, breaking);
    assert_eq!(honey(&state, POS), Some(5));
    assert!(changes.entities_spawned.is_empty());
    let skipping = (0..1024)
        .find(|seed| {
            let mut seed = *seed;
            crate::enchantments::durability_damage(&shears, 1, false, &mut seed) == 0
        })
        .unwrap();
    let mut expected_seed = skipping;
    assert_eq!(
        crate::enchantments::durability_damage(&shears, 1, false, &mut expected_seed),
        0
    );
    state.players.get_mut(&actor).unwrap().enchantment_seed = skipping;
    assert!(use_on(
        &mut state,
        actor,
        Hand::Main,
        POS,
        &shears,
        &mut changes
    ));
    assert_eq!(honey(&state, POS), Some(0));
    assert_eq!(state.players[&actor].inventory.slots[0], shears);
    assert_eq!(state.players[&actor].enchantment_seed, expected_seed);
}

#[test]
fn flowerless_bee_finds_wither_rose_and_rejects_waterlogged() {
    let mut state = state(None);
    let pos = BlockPos { x: 6, y: 201, z: 4 };
    for name in [
        "minecraft:open_eyeblossom",
        "minecraft:wither_rose",
        "minecraft:mangrove_propagule",
        "minecraft:chorus_flower",
        "minecraft:spore_blossom",
    ] {
        place(&mut state, pos, name);
        assert_eq!(
            nearby_flower(&state, [4.5, 201.0, 4.5]),
            Some(pos),
            "{name}"
        );
    }
    state
        .world
        .set_block(pos.x, pos.y, pos.z, state.registry.states.air);
    state.world.fold_overlay();
    assert_eq!(nearby_flower(&state, [4.5, 201.0, 4.5]), None);
}

#[test]
fn flower_rules_exclude_waterlogged_and_tall_upper() {
    // BEE-FLOWER-TABLE waterlogged/tall-half rules (post-fix coverage).
    let mut state = state(None);
    // mangrove_propagule is a waterloggable bee-attractive member.
    let propagule = state
        .registry
        .blocks
        .by_name_and_props(
            &Identifier::parse("minecraft:mangrove_propagule").unwrap(),
            &[
                ("age".into(), "0".into()),
                ("hanging".into(), "false".into()),
                ("stage".into(), "0".into()),
                ("waterlogged".into(), "true".into()),
            ],
        )
        .expect("waterlogged propagule state");
    state.world.set_block(2, 201, 4, propagule.0);
    state.world.fold_overlay();
    assert_eq!(nearby_flower(&state, [2.5, 201.0, 4.5]), None);
    let lilac = state.registry.blocks.by_name_and_props(
        &Identifier::parse("minecraft:lilac").unwrap(),
        &[("half".into(), "upper".into())],
    );
    let lilac = lilac.expect("upper lilac state");
    state.world.set_block(4, 201, 6, lilac.0);
    state.world.fold_overlay();
    assert_eq!(nearby_flower(&state, [4.5, 201.0, 6.5]), None);
}
