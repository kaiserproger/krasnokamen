//! Item-bearing checkpoints through the production journal queue/native worker.
//! These complement the mc-world transaction-stage tests, not replace them.
use super::*;
use std::io::Write;
use std::path::PathBuf;

#[path = "native_end_fight_rejoin_tests.rs"]
mod end_rejoin;

struct Observe {
    path: PathBuf,
    events: Arc<parking_lot::Mutex<Vec<&'static str>>>,
}
impl Observe {
    fn new(path: &std::path::Path) -> Self {
        let events = Arc::new(parking_lot::Mutex::new(Vec::new()));
        let observed = Arc::clone(&events);
        CHECKPOINT_STAGE_OBSERVERS.lock().push((
            path.to_path_buf(),
            Box::new(move |stage| observed.lock().push(stage)),
        ));
        Self {
            path: path.to_path_buf(),
            events,
        }
    }
}
impl Drop for Observe {
    fn drop(&mut self) {
        CHECKPOINT_STAGE_OBSERVERS
            .lock()
            .retain(|(path, _)| path != &self.path);
    }
}
fn batch_path(config: &CoreConfig, tick: u64) -> PathBuf {
    config
        .world_dir
        .join("journal")
        .join(format!("batch-{tick:020}-{tick:020}.bin"))
}
fn assert_pruned(config: &CoreConfig, through: u64) {
    let journal = config.world_dir.join("journal");
    for entry in std::fs::read_dir(&journal).unwrap() {
        let name = entry.unwrap().file_name();
        if let Some((_, hi)) = crate::journal::parse_batch_name(&name.to_string_lossy()) {
            assert!(hi > through, "covered WAL batch {name:?} was not pruned");
        }
    }
    crate::journal::read_complete_batches_after_test(&journal, through).unwrap();
}
fn assert_new_checkpoint_then_recovery(mut recovered: Drill, expected: &Layout) {
    let previous = recovered.manifest.tick;
    recovered.run(&[]).unwrap();
    recovered.checkpoint();
    assert!(
        recovered.manifest.tick > previous,
        "a NEW checkpoint, not another database open"
    );
    assert_eq!(&recovered.native_layout(), expected);
    assert_pruned(&recovered.config, recovered.manifest.tick);
    recovered = recovered.crash();
    assert_eq!(
        &recovered.layout(),
        expected,
        "recovery after the new checkpoint pruned its WAL"
    );
}

fn inverse_transfer(drill: &mut Drill, before: &Layout) -> (Batch, Layout) {
    let id = drill.state.connections.entity_of(ConnectionId(1)).unwrap();
    let index = drill.state.players[&id]
        .inventory
        .slots
        .iter()
        .position(|stack| stack.custom_name.as_deref() == Some("durable-0"))
        .unwrap();
    let menu = drill.state.players[&id].open.as_ref().unwrap();
    let packet = PlayerInput::ContainerClick {
        connection: ConnectionId(1),
        window: menu.window,
        state_id: menu.state_id,
        slot: (if index < 9 {
            54 + index
        } else {
            27 + index - 9
        }) as i16,
        button: 0,
        mode: ClickMode::QuickMove,
    };
    let batch = drill.capture_tick(&[packet]);
    let after = drill.layout();
    assert_operation(1, Some("durable-0"), before, &after);
    (batch, after)
}

#[test]
fn cold_nether_chest_survives_noop_overlay_checkpoint() {
    checkpoint_cold_nether_chest(ColdEdit::Noop, false);
}

#[test]
fn cold_nether_chest_survives_changed_overlay_checkpoint() {
    checkpoint_cold_nether_chest(ColdEdit::Change, false);
}

#[test]
fn cold_nether_absent_replaced_chest_loses_only_its_old_slots() {
    checkpoint_cold_nether_chest(ColdEdit::Replace, false);
}

#[test]
fn cold_nether_absent_last_owner_removal_preserves_other_chest() {
    checkpoint_cold_nether_chest(ColdEdit::Remove, false);
}

#[test]
fn cold_nether_absent_replacement_survives_wal_only_restart() {
    checkpoint_cold_nether_chest(ColdEdit::Replace, true);
}

#[test]
fn cold_nether_absent_last_owner_survives_wal_only_restart() {
    checkpoint_cold_nether_chest(ColdEdit::Remove, true);
}

#[test]
fn cold_nether_mixed_replacement_clears_live_wal_slots_at_checkpoint() {
    checkpoint_cold_nether_chest(ColdEdit::Mixed, false);
}

#[test]
fn cold_nether_mixed_replacement_clears_live_wal_slots_on_replay() {
    checkpoint_cold_nether_chest(ColdEdit::Mixed, true);
}

#[test]
fn cold_nether_mixed_new_inventory_wins_on_replay_and_checkpoint() {
    checkpoint_cold_nether_chest(ColdEdit::Refill, true);
}

#[test]
fn cold_nether_mixed_quiet_tick_then_replacement_clears_checkpoint() {
    checkpoint_cold_nether_chest(ColdEdit::Quiet, false);
}

#[test]
fn cold_nether_mixed_quiet_tick_then_replacement_clears_replay() {
    checkpoint_cold_nether_chest(ColdEdit::Quiet, true);
}

#[test]
fn cold_nether_first_barrel_checkpoint() {
    checkpoint_cold_nether_chest(ColdEdit::Barrel, false);
}

#[test]
fn cold_nether_first_barrel_replay() {
    checkpoint_cold_nether_chest(ColdEdit::Barrel, true);
}

#[test]
fn cold_nether_first_facing_checkpoint() {
    checkpoint_cold_nether_chest(ColdEdit::Facing, false);
}

#[test]
fn cold_nether_first_facing_replay() {
    checkpoint_cold_nether_chest(ColdEdit::Facing, true);
}

#[test]
fn cold_nether_first_noop_checkpoint() {
    checkpoint_cold_nether_chest(ColdEdit::Keep, false);
}

#[test]
fn cold_nether_first_noop_replay() {
    checkpoint_cold_nether_chest(ColdEdit::Keep, true);
}

#[test]
fn cold_nether_first_admit_between_checkpoint() {
    checkpoint_cold_nether_chest(ColdEdit::Admit, false);
}

#[test]
fn cold_nether_first_admit_between_replay() {
    checkpoint_cold_nether_chest(ColdEdit::Admit, true);
}

#[test]
fn cold_nether_compose_remove_after_checkpoint() {
    checkpoint_cold_nether_chest(ColdEdit::RemoveAfter, false);
}

#[test]
fn cold_nether_compose_remove_after_replay() {
    checkpoint_cold_nether_chest(ColdEdit::RemoveAfter, true);
}

#[test]
fn cold_nether_compose_base_admit_checkpoint() {
    checkpoint_cold_nether_chest(ColdEdit::BaseAdmit, false);
}

#[test]
fn cold_nether_compose_base_admit_replay() {
    checkpoint_cold_nether_chest(ColdEdit::BaseAdmit, true);
}

#[test]
fn cold_nether_compose_changed_keep_checkpoint() {
    checkpoint_cold_nether_chest(ColdEdit::ChangedKeep, false);
}

#[test]
fn cold_nether_compose_changed_keep_replay() {
    checkpoint_cold_nether_chest(ColdEdit::ChangedKeep, true);
}

#[test]
fn cold_nether_compose_changed_facing_checkpoint() {
    checkpoint_cold_nether_chest(ColdEdit::ChangedFacing, false);
}

#[test]
fn cold_nether_compose_changed_facing_replay() {
    checkpoint_cold_nether_chest(ColdEdit::ChangedFacing, true);
}

#[test]
fn cold_nether_compose_changed_barrel_checkpoint() {
    checkpoint_cold_nether_chest(ColdEdit::ChangedBarrel, false);
}

#[test]
fn cold_nether_compose_changed_barrel_replay() {
    checkpoint_cold_nether_chest(ColdEdit::ChangedBarrel, true);
}

#[test]
fn cold_nether_compose_evicted_barrel_checkpoint() {
    checkpoint_cold_nether_chest(ColdEdit::Evicted, false);
}

#[test]
fn cold_nether_compose_evicted_barrel_replay() {
    checkpoint_cold_nether_chest(ColdEdit::Evicted, true);
}

#[test]
fn cold_nether_readmit_base_return_checkpoint() {
    for refill in [true, false] {
        checkpoint_cold_nether_chest(ColdEdit::BaseReturn(refill), false);
    }
}

#[test]
fn cold_nether_readmit_base_return_replay() {
    for refill in [true, false] {
        checkpoint_cold_nether_chest(ColdEdit::BaseReturn(refill), true);
    }
}

#[test]
fn cold_nether_readmit_keep_barrel_checkpoint() {
    for refill in [true, false] {
        checkpoint_cold_nether_chest(ColdEdit::AfterKeep(refill), false);
    }
}

#[test]
fn cold_nether_readmit_keep_barrel_replay() {
    for refill in [true, false] {
        checkpoint_cold_nether_chest(ColdEdit::AfterKeep(refill), true);
    }
}

#[test]
fn cold_nether_readmit_facing_barrel_checkpoint() {
    for refill in [true, false] {
        checkpoint_cold_nether_chest(ColdEdit::AfterFacing(refill), false);
    }
}

#[test]
fn cold_nether_readmit_facing_barrel_replay() {
    for refill in [true, false] {
        checkpoint_cold_nether_chest(ColdEdit::AfterFacing(refill), true);
    }
}

#[derive(Clone, Copy, Debug)]
enum ColdEdit {
    BaseReturn(bool),
    AfterKeep(bool),
    AfterFacing(bool),
    Noop,
    Change,
    Replace,
    Remove,
    Mixed,
    Quiet,
    Refill,
    Barrel,
    Facing,
    Keep,
    Admit,
    RemoveAfter,
    BaseAdmit,
    ChangedKeep,
    ChangedFacing,
    ChangedBarrel,
    Evicted,
}

// A WAL-only inventory is live after recovery but has not admitted its
// neighbours. It must not shadow a later removal at this cell.
fn recover_last_owner(mut drill: Drill, pos: BlockPos) -> Drill {
    let mut slots = vec![mc_data::ItemStack::EMPTY; 27];
    slots[5] = crate::crafter::tests::stack(&drill.state, "emerald", 4);
    let tick = drill.state.tick + 1;
    drill
        .append(&Batch {
            tick,
            entries: vec![JournalEntry::Dimension {
                dimension: Dimension::Nether,
                entries: vec![JournalEntry::BlockEntity {
                    pos: [pos.x, pos.y, pos.z],
                    slots,
                    furnace: None,
                    tick,
                }],
            }],
        })
        .unwrap();
    let config = drill.config.clone();
    drop(drill);
    let mut drill = Drill::open(config);
    let child = drill
        .state
        .other_dimensions
        .get_mut(&Dimension::Nether)
        .unwrap();
    assert!(!child.world.has_chunk(CHUNK.x, CHUNK.z));
    assert_eq!(child.block_entities.len(), 1);
    assert_eq!(
        child.block_entities[&(pos.x, pos.y, pos.z)].slots[5].count,
        4
    );
    drill
}

const COLD_CHEST: BlockPos = BlockPos {
    x: 34,
    y: 80,
    z: 40,
};
const COLD_TARGET: BlockPos = BlockPos {
    x: 38,
    y: 80,
    z: 40,
};

fn cold_nether_chests(drill: &Drill, two_chests: bool) -> mc_world::Chunk {
    use mc_world::{
        BlockStateId, ChestBlockEntity, Chunk, ChunkSection, FurnaceSlot, LightSection,
    };
    let registry = &drill.state.registry;
    let dimension = Dimension::Nether;
    let chest = COLD_CHEST;
    let other = COLD_TARGET;
    let chest_id = BlockStateId(crate::crafter::tests::block(&drill.state, "chest", &[]));
    let rock = crate::crafter::tests::block(&drill.state, "netherrack", &[]);
    let mut contents = ChestBlockEntity::default();
    for (slot, item, count) in [(2, "diamond", 7), (26, "gold_ingot", 19)] {
        contents.slots[slot] = FurnaceSlot {
            item_id: crate::crafter::tests::stack(&drill.state, item, count).item_id,
            count,
            custom_name: Some(format!("Nether {item}")),
            ..FurnaceSlot::EMPTY
        };
    }
    // A sealed pocket keeps seam lighting out of the experiment. Only the
    // upper boundary, not a single in-world sky cell, has stale daylight.
    let air = BlockStateId(registry.states.air);
    let mut base = Chunk::empty_with_geometry(
        CHUNK,
        air,
        mc_data::Identifier::parse("minecraft:nether_wastes").unwrap(),
        dimension.geometry(),
    );
    base.sections
        .fill(ChunkSection::filled(BlockStateId(rock), air));
    for x in 2..=6 {
        base.set_block(x, 80, 8, air);
        base.set_block(x, 81, 8, air);
    }
    base.set_block(2, 80, 8, chest_id);
    base.chests.insert(chest, contents);
    if two_chests {
        let mut old = ChestBlockEntity::default();
        old.slots[5] = FurnaceSlot {
            item_id: crate::crafter::tests::stack(&drill.state, "emerald", 11).item_id,
            count: 11,
            custom_name: Some("Old owner".into()),
            ..FurnaceSlot::EMPTY
        };
        base.set_block(6, 80, 8, chest_id);
        base.chests.insert(other, old);
    }
    base.set_baked_light(&mc_world::light::ChunkLight::filled_for_geometry(
        0,
        0,
        dimension.geometry(),
    ));
    base.boundary_section_lights[1].sky = Some(LightSection::uniform(0xff));
    base
}

fn import_cold_nether_chests(drill: &Drill, two_chests: bool) -> mc_world::Chunk {
    let base = cold_nether_chests(drill, two_chests);
    let registry = &drill.state.registry;
    let dim = crate::native_checkpoint::dimension_id(Dimension::Nether);
    fixture_store(&drill.config)
        .unwrap()
        .import_chunk(dim, &base, &registry.blocks, &registry.items)
        .unwrap();
    base
}

const COLD_CLAIM: &str = "village:2:2:resident:1";

fn cold_admission_owner(path: &std::path::Path) -> Drill {
    recover_last_owner(cold_admission_base(path), COLD_TARGET)
}

fn cold_admission_base(path: &std::path::Path) -> Drill {
    let config = CoreConfig::new(path.to_owned(), 42);
    let drill = Drill::open(config.clone());
    let mut chunk = cold_nether_chests(&drill, true);
    let registry = &drill.state.registry;
    let dimension = Dimension::Nether;
    let dim = crate::native_checkpoint::dimension_id(dimension);
    chunk.set_generated_entities(&[mc_world::GeneratedEntityMarker {
        claim: COLD_CLAIM.into(),
        entity_type: "minecraft:villager".into(),
        position: [35.5, 80., 40.5],
        persistent: true,
        villager_kind: "minecraft:plains".into(),
        profession: "minecraft:farmer".into(),
        level: 1,
        age: 0,
        yaw: 0.,
        pitch: 0.,
    }]);
    let lava = crate::crafter::tests::block(&drill.state, "lava", &[]);
    chunk.set_block(12, 80, 12, mc_world::BlockStateId(lava));
    let pos = BlockPos {
        x: 44,
        y: 80,
        z: 44,
    };
    chunk.load_scheduled_fluid_ticks(vec![mc_world::ScheduledFluidTick::new(
        pos,
        mc_data::Identifier::parse("minecraft:lava").unwrap(),
        123,
        -2,
    )]);
    fixture_store(&config)
        .unwrap()
        .import_chunk(dim, &chunk, &registry.blocks, &registry.items)
        .unwrap();
    drill
}

fn assert_cold_admission(child: &crate::tick::TickState, deadline: u64) {
    let pending = child.fluid_ticks.image();
    let deadlines: Vec<_> = pending
        .due
        .iter()
        .filter(|t| t.pos == [44, 80, 44])
        .map(|t| (t.deadline, t.priority))
        .collect();
    let villagers = child
        .entities
        .slots()
        .filter(|&slot| {
            child.entities.body(slot).alive && child.entities.row(slot).villager.is_some()
        })
        .count();
    assert_eq!(
        (
            deadlines,
            child.generated_entity_claims.contains(COLD_CLAIM),
            villagers
        ),
        (vec![(deadline, -2)], true, 1)
    );
}

#[test]
fn cold_nether_checkpoint_delivers_admission_once_to_fluid_and_marker() {
    let dir = tempfile::tempdir().unwrap();
    let mut drill = cold_admission_owner(dir.path());
    let dimension = Dimension::Nether;
    drill
        .state
        .other_dimensions
        .get_mut(&dimension)
        .unwrap()
        .tickets
        .insert("cold-demand".into(), (CHUNK, 0));
    drill.run(&[]).unwrap();
    let child = &drill.state.other_dimensions[&dimension];
    assert!(child.generated_entity_initial_scan && !child.world.has_chunk(CHUNK.x, CHUNK.z));
    assert!(child.fluid_ticks.image().covered.is_empty());
    drill.checkpoint();
    let child = &drill.state.other_dimensions[&dimension];
    let saved = child.world.chunk(CHUNK).unwrap();
    assert_eq!(saved.scheduled_fluid_ticks().len(), 1);
    assert_eq!(saved.generated_entities()[0].claim, COLD_CLAIM);
    assert!(!child.generated_entity_claims.contains(COLD_CLAIM));
    let deadline = child.tick_control.session_tick(child.tick) + 1 + 123;
    for _ in 0..2 {
        drill.run(&[]).unwrap();
        let child = &drill.state.other_dimensions[&dimension];
        assert_cold_admission(child, deadline);
    }
}

#[test]
fn cold_nether_first_schedule_before_ack_keeps_imported_deadline_on_replay() {
    let dir = tempfile::tempdir().unwrap();
    let mut drill = cold_admission_owner(dir.path());
    drill.join();
    let (job, ack, reply) = drill.capture_checkpoint();
    let child = &drill.state.other_dimensions[&Dimension::Nether];
    assert_eq!(child.desired_chunks().get(&CHUNK), Some(&i32::MAX));
    assert_eq!(
        child.world.chunk(CHUNK).unwrap().scheduled_fluid_ticks()[0].trigger_tick,
        123
    );
    assert!(child.fluid_ticks.image().covered.is_empty());
    let tail = drill.capture_tick(&[PlayerInput::Command {
        connection: ConnectionId(1),
        permission_level: 2,
        command: "execute in minecraft:the_nether run setblock 35 80 40 minecraft:lava".into(),
    }]);
    let tick = tail.tick;
    let child = &drill.state.other_dimensions[&Dimension::Nether];
    let lava = crate::crafter::tests::block(child, "lava", &[]);
    assert_eq!(child.world.block_at(35, 80, 40), Some(lava));
    assert!(!child.generated_entity_claims.contains(COLD_CLAIM));
    let observed = |state: &crate::tick::TickState| {
        let image = state.other_dimensions[&Dimension::Nether]
            .fluid_ticks
            .image();
        assert!(image.due.iter().any(|t| t.pos == [35, 80, 40]));
        image
            .due
            .iter()
            .filter(|t| t.pos == [44, 80, 44])
            .map(|t| (t.deadline, t.priority))
            .collect::<Vec<_>>()
    };
    let live = observed(&drill.state);
    let (sent, received) = mpsc::channel();
    drill.dispatch_checkpoint(job, None, Some((tail, sent)));
    assert!(reply.recv().unwrap());
    acknowledge_checkpoint(&mut drill.state, ack.recv().unwrap());
    assert_eq!(received.recv().unwrap(), tick);
    let config = drill.config.clone();
    drop(drill);
    let mut reopened = Drill::open(config.clone());
    let replay = observed(&reopened.state);
    reopened.checkpoint();
    drop(reopened);
    let final_image = observed(&Drill::open(config).state);
    assert_eq!(
        [live, replay, final_image],
        std::array::from_fn(|_| vec![(tick + 123, -2)])
    );
}

#[test]
fn cold_nether_overlay_lava_cannot_retire_unseen_native_deadlines() {
    use mc_world::{BlockStateId, Chunk, ChunkSection, ScheduledFluidTick};
    let dir = tempfile::tempdir().unwrap();
    let config = CoreConfig::new(dir.path().to_owned(), 42);
    let mut drill = Drill::open(config.clone());
    let dimension = Dimension::Nether;
    let dim = crate::native_checkpoint::dimension_id(dimension);
    let registry = Arc::clone(&drill.state.registry);
    let rock = BlockStateId(crate::crafter::tests::block(
        &drill.state,
        "netherrack",
        &[],
    ));
    let lava = BlockStateId(crate::crafter::tests::block(&drill.state, "lava", &[]));
    let air = BlockStateId(registry.states.air);
    let local = BlockPos {
        x: 44,
        y: 80,
        z: 44,
    };
    let mut chunk = Chunk::empty_with_geometry(
        CHUNK,
        air,
        mc_data::Identifier::parse("minecraft:nether_wastes").unwrap(),
        dimension.geometry(),
    );
    chunk.sections.fill(ChunkSection::filled(rock, air));
    chunk.set_block(12, 80, 12, lava);
    chunk.set_baked_light(&mc_world::light::ChunkLight::filled_for_geometry(
        0,
        0,
        dimension.geometry(),
    ));
    chunk.load_scheduled_fluid_ticks(vec![ScheduledFluidTick::new(
        local,
        mc_data::Identifier::parse("minecraft:lava").unwrap(),
        123,
        -2,
    )]);
    fixture_store(&config)
        .unwrap()
        .import_chunk(dim, &chunk, &registry.blocks, &registry.items)
        .unwrap();
    let edit = BlockPos {
        x: 35,
        y: 80,
        z: 40,
    };
    {
        let child = drill.state.other_dimensions.get_mut(&dimension).unwrap();
        assert!(!child.world.has_chunk(CHUNK.x, CHUNK.z));
        child.write_block(edit, lava.0);
    }
    drill.run(&[]).unwrap();
    let tick = drill.state.tick;
    assert_eq!(tick, 1);
    let mut expected = vec![
        ([edit.x, edit.y, edit.z], tick + 10, 0),
        ([local.x, local.y, local.z], tick + 123, -2),
    ];
    expected.sort_unstable();
    let rows = |state: &crate::tick::TickState| {
        let mut rows: Vec<_> = state.other_dimensions[&dimension]
            .fluid_ticks
            .image()
            .due
            .into_iter()
            .map(|row| (row.pos, row.deadline, row.priority))
            .collect();
        rows.sort_unstable();
        rows
    };
    assert_eq!(rows(&drill.state), expected);
    {
        let child = &drill.state.other_dimensions[&dimension];
        assert!(!child.world.has_chunk(CHUNK.x, CHUNK.z));
        assert!(
            child
                .fluid_ticks
                .image()
                .covered
                .contains(&[CHUNK.x, CHUNK.z])
        );
        assert!(!child.fluid_ticks.has_pending_runoff_admissions());
        let saved = child
            .world
            .chunk_source()
            .load_native(CHUNK)
            .unwrap()
            .unwrap();
        assert_eq!(saved.scheduled_fluid_ticks()[0].trigger_tick, 123);
    }
    drop(drill);
    let mut replay = Drill::open(config.clone());
    assert_eq!(rows(&replay.state), expected);
    {
        let child = replay.state.other_dimensions.get_mut(&dimension).unwrap();
        child.tickets.insert("demand".into(), (CHUNK, 0));
    }
    for _ in 0..2 {
        replay.run(&[]).unwrap();
        assert_eq!(rows(&replay.state), expected);
        let child = &replay.state.other_dimensions[&dimension];
        assert!(child.world.has_chunk(CHUNK.x, CHUNK.z));
        assert_eq!(
            child.world.chunk(CHUNK).unwrap().scheduled_fluid_ticks()[0].trigger_tick,
            123
        );
    }
    replay.checkpoint();
    drop(replay);
    let mut restored = Drill::open(config);
    assert_eq!(rows(&restored.state), expected);
    assert!(
        !restored.state.other_dimensions[&dimension]
            .world
            .has_chunk(CHUNK.x, CHUNK.z)
    );
    let saved = restored.state.other_dimensions[&dimension]
        .world
        .chunk_source()
        .load_native(CHUNK)
        .unwrap()
        .unwrap();
    assert!(saved.scheduled_fluid_ticks().is_empty());
    restored
        .state
        .other_dimensions
        .get_mut(&dimension)
        .unwrap()
        .tickets
        .insert("return".into(), (CHUNK, 0));
    for _ in 0..2 {
        restored.run(&[]).unwrap();
        assert_eq!(rows(&restored.state), expected);
    }
}

#[test]
fn replay_of_a_dry_edit_does_not_start_a_cold_native_clock_or_claim() {
    let dir = tempfile::tempdir().unwrap();
    let mut drill = cold_admission_owner(dir.path());
    drill.join();
    let (job, ack, reply) = drill.capture_checkpoint();
    let dimension = Dimension::Nether;
    let tail = drill.capture_tick(&[PlayerInput::Command {
        connection: ConnectionId(1),
        permission_level: 2,
        command: "execute in minecraft:the_nether run setblock 36 80 40 minecraft:stone".into(),
    }]);
    let cold = |state: &crate::tick::TickState| {
        let child = &state.other_dimensions[&dimension];
        assert_eq!(
            child.world.block_at(36, 80, 40),
            Some(child.registry.states.stone)
        );
        assert!(!child.generated_entity_claims.contains(COLD_CLAIM));
        assert!(child.fluid_ticks.image().covered.is_empty());
        assert_eq!(
            child.world.chunk(CHUNK).unwrap().scheduled_fluid_ticks()[0].trigger_tick,
            123
        );
    };
    cold(&drill.state);
    let tick = tail.tick;
    let (sent, received) = mpsc::channel();
    drill.dispatch_checkpoint(job, None, Some((tail, sent)));
    assert!(reply.recv().unwrap());
    acknowledge_checkpoint(&mut drill.state, ack.recv().unwrap());
    assert_eq!(received.recv().unwrap(), tick);
    let config = drill.config.clone();
    drop(drill);
    let mut reopened = Drill::open(config);
    cold(&reopened.state);
    let child = reopened.state.other_dimensions.get_mut(&dimension).unwrap();
    child.tickets.insert("demand".into(), (CHUNK, 0));
    let deadline = child.tick_control.session_tick(child.tick) + 1 + 123;
    for _ in 0..2 {
        reopened.run(&[]).unwrap();
        assert_cold_admission(&reopened.state.other_dimensions[&dimension], deadline);
    }
}

#[test]
fn cold_nether_storage_pin_does_not_consume_gameplay_before_ack() {
    let dir = tempfile::tempdir().unwrap();
    let mut drill = cold_admission_owner(dir.path());
    drill.join();
    let (job, ack, reply) = drill.capture_checkpoint();
    let child = &drill.state.other_dimensions[&Dimension::Nether];
    assert!(child.generated_entity_initial_scan && child.world.has_chunk(CHUNK.x, CHUNK.z));
    assert_eq!(child.desired_chunks().get(&CHUNK), Some(&i32::MAX));
    let tail = drill.capture_tick(&[]);
    let child = &drill.state.other_dimensions[&Dimension::Nether];
    assert_eq!(
        (
            child.fluid_ticks.image().due.len(),
            child.generated_entity_claims.contains(COLD_CLAIM)
        ),
        (0, false),
        "no demand except pending storage ACK"
    );
    let (sent, received) = mpsc::channel();
    let tick = tail.tick;
    drill.dispatch_checkpoint(job, None, Some((tail, sent)));
    assert!(reply.recv().unwrap());
    acknowledge_checkpoint(&mut drill.state, ack.recv().unwrap());
    assert_eq!(received.recv().unwrap(), tick);
}

#[test]
fn cold_nether_travel_readmission_after_evict_delivers_work_without_republishing() {
    let dir = tempfile::tempdir().unwrap();
    let mut drill = cold_admission_owner(dir.path());
    drill.join();
    drill.checkpoint();
    let child = &drill.state.other_dimensions[&Dimension::Nether];
    assert!(child.generated_entity_initial_scan && child.world.has_chunk(CHUNK.x, CHUNK.z));
    assert!(!child.desired_chunks().contains_key(&CHUNK));
    let command = PlayerInput::Command {
        connection: ConnectionId(1),
        command: format!("execute in minecraft:the_nether run tp {PLAYER} 36.5 80 40.5"),
        permission_level: 2,
    };
    let (output, _, _) = crate::tick::run_tick(&mut drill.state, &[command]);
    let changes = &output.snapshot.dimensions[&Dimension::Nether].changes;
    assert!(changes.chunks_unloaded.contains(&CHUNK));
    assert!(changes.chunks_loaded.contains(&CHUNK));
    let child = &drill.state.other_dimensions[&Dimension::Nether];
    assert!(child.connections.entity_of(ConnectionId(1)).is_some());
    assert!(child.world.has_chunk(CHUNK.x, CHUNK.z));
    let deadline = child.tick_control.session_tick(child.tick) + 1 + 123;
    for _ in 0..2 {
        let (output, _, _) = crate::tick::run_tick(&mut drill.state, &[]);
        let changes = &output.snapshot.dimensions[&Dimension::Nether].changes;
        assert!(!changes.chunks_loaded.contains(&CHUNK));
        let child = &drill.state.other_dimensions[&Dimension::Nether];
        assert_cold_admission(child, deadline);
    }
}

#[test]
fn cold_nether_demand_starts_every_fluid_clock_in_the_first_active_frame() {
    use mc_world::{BlockStateId, Chunk, ChunkPos, ChunkSection, ScheduledFluidTick};
    let dir = tempfile::tempdir().unwrap();
    let config = CoreConfig::new(dir.path().to_owned(), 42);
    let mut drill = Drill::open(config.clone());
    drill.run(&[]).unwrap();
    let dim = Dimension::Nether;
    let child = drill.state.other_dimensions.get_mut(&dim).unwrap();
    let registry = Arc::clone(&child.registry);
    let rock = BlockStateId(crate::crafter::tests::block(child, "netherrack", &[]));
    let air = BlockStateId(registry.states.air);
    let lava = BlockStateId(crate::crafter::tests::block(child, "lava", &[]));
    let columns: Vec<_> = (0..=mc_chunk_loader::READY_LOADS_MAX as i32)
        .map(|x| ChunkPos { x, z: 2 })
        .collect();
    let store = fixture_store(&config).unwrap();
    let mut expected = Vec::new();
    for &pos in &columns {
        let mut chunk = Chunk::empty_with_geometry(
            pos,
            air,
            mc_data::Identifier::parse("minecraft:nether_wastes").unwrap(),
            dim.geometry(),
        );
        chunk.sections.fill(ChunkSection::filled(rock, air));
        chunk.set_block(8, 80, 8, lava);
        let cell = BlockPos {
            x: pos.x * 16 + 8,
            y: 80,
            z: 40,
        };
        expected.push([cell.x, cell.y, cell.z]);
        chunk.load_scheduled_fluid_ticks(vec![ScheduledFluidTick::new(
            cell,
            mc_data::Identifier::parse("minecraft:lava").unwrap(),
            123,
            -2,
        )]);
        chunk.set_baked_light(&mc_world::light::ChunkLight::filled_for_geometry(
            0,
            0,
            dim.geometry(),
        ));
        store
            .import_chunk(
                crate::native_checkpoint::dimension_id(dim),
                &chunk,
                &registry.blocks,
                &registry.items,
            )
            .unwrap();
        child.write_block(
            BlockPos {
                x: cell.x + 4,
                ..cell
            },
            registry.states.stone,
        );
    }
    drop(store);
    drill.run(&[]).unwrap();
    drill.checkpoint();
    let child = drill.state.other_dimensions.get_mut(&dim).unwrap();
    assert!(child.fluid_ticks.image().due.is_empty());
    for &pos in &columns {
        assert!(child.world.has_chunk(pos.x, pos.z));
        child.tickets.insert(format!("demand-{}", pos.x), (pos, 0));
    }
    let deadline = child.tick_control.session_tick(child.tick) + 1 + 123;
    for _ in 0..2 {
        drill.run(&[]).unwrap();
        let child = &drill.state.other_dimensions[&dim];
        assert!(
            columns
                .iter()
                .all(|p| child.world.is_block_active(p.x, p.z))
        );
        let mut actual: Vec<_> = child
            .fluid_ticks
            .image()
            .due
            .iter()
            .filter(|t| t.deadline == deadline && t.priority == -2)
            .map(|t| t.pos)
            .collect();
        actual.sort_unstable();
        assert_eq!(
            actual, expected,
            "active before its original deadline was admitted"
        );
    }
}

#[test]
fn burned_shelf_keeps_one_named_drop_across_wal_and_checkpoint() {
    let dir = tempfile::tempdir().unwrap();
    let mut config = CoreConfig::new(dir.path().to_owned(), 42);
    config.view_distance = 0;
    config.simulation_distance = 0;
    let mut drill = Drill::open(config);
    drill.join();
    drill.hydrate();
    let state = &mut drill.state;
    state.tickets.insert("shelf".into(), (CHUNK, 0));
    state.gamerules.insert("spawn_mobs".into(), "false".into());
    state
        .gamerules
        .insert("random_tick_speed".into(), "0".into());
    let flame = BlockPos {
        x: 37,
        y: 201,
        z: 42,
    };
    let shelf = BlockPos { x: 38, ..flame };
    let cell = (shelf.x, shelf.y, shelf.z);
    let id = crate::crafter::tests::block(state, "oak_shelf", &[("facing", "south")]);
    let stone = state.registry.states.stone;
    for pos in [flame, shelf] {
        state.write_block(BlockPos { y: 200, ..pos }, stone);
    }
    state.write_block(
        BlockPos {
            x: 34,
            y: 199,
            z: 42,
        },
        stone,
    );
    state.write_block(shelf, id);
    let actor = state.connections.entity_of(ConnectionId(1)).unwrap();
    let mut stack = crate::crafter::tests::stack(state, "diamond", 7);
    stack.custom_name = Some("shelf fire".into());
    state.players.get_mut(&actor).unwrap().inventory.slots[0] = stack.clone();
    assert!(crate::shelf::use_on(
        state,
        actor,
        Hand::Main,
        shelf,
        3,
        [0.5; 3]
    ));
    drill.run(&[]).unwrap();
    assert!(drill.state.players[&actor].inventory.slots[0].is_empty());
    assert_eq!(drill.state.block_entities[&cell].slots[1], stack);
    drill.checkpoint();
    // At seed 42, ignition at tick 2 burns this neighbour down to air.
    let state = &mut drill.state;
    assert!(crate::fire::ignite_block(state, flame));
    let fire = state.world.block_at(flame.x, flame.y, flame.z).unwrap();
    state.merge_block_writes.push((flame, fire));
    for _ in 0..40 {
        drill.run(&[]).unwrap();
        if drill.state.world.block_at(shelf.x, shelf.y, shelf.z) != Some(id) {
            break;
        }
    }
    let released = |state: &TickState| {
        assert_eq!(
            state.world.block_at(shelf.x, shelf.y, shelf.z),
            Some(state.registry.states.air)
        );
        assert!(!state.block_entities.contains_key(&cell));
        let mut items = state.entities.item_slots().filter_map(|slot| {
            let row = state.entities.row(slot);
            let item = row.item.as_ref()?.full_stack();
            (item.item_id == stack.item_id).then_some((row.uuid, item))
        });
        let (uuid, actual) = items.next().expect("diamond drop");
        assert_eq!(actual, stack);
        assert!(items.next().is_none(), "duplicate diamond drop");
        uuid
    };
    let drop_id = released(&drill.state);
    let mut wal = drill.crash();
    assert_eq!(released(&wal.state), drop_id);
    wal.checkpoint();
    let mut saved = wal.crash();
    assert_eq!(released(&saved.state), drop_id);
    saved.state.write_block(shelf, id);
    saved.run(&[]).unwrap();
    let replaced = saved.crash();
    assert_eq!(
        replaced.state.world.block_at(shelf.x, shelf.y, shelf.z),
        Some(id)
    );
    assert!(
        replaced
            .state
            .block_entities
            .get(&cell)
            .is_none_or(|owner| owner.slots.iter().all(|s| s.is_empty()))
    );
}

#[test]
fn cold_nether_new_barrel_after_ack_and_quiet_wal() {
    fresh_barrel_tail(true, true);
}

#[test]
fn cold_nether_new_barrel_without_ack_and_quiet_wal() {
    fresh_barrel_tail(false, true);
}

#[test]
fn cold_nether_empty_barrel_after_quiet_wal() {
    for commit in [true, false] {
        fresh_barrel_tail(commit, false);
    }
}

fn cold_comparator_nbt(pos: BlockPos, output: u8) -> Vec<u8> {
    let fields = vec![
        (
            "id".into(),
            mc_nbt::Tag::String("minecraft:comparator".into()),
        ),
        ("x".into(), mc_nbt::Tag::Int(pos.x)),
        ("y".into(), mc_nbt::Tag::Int(pos.y)),
        ("z".into(), mc_nbt::Tag::Int(pos.z)),
        ("OutputSignal".into(), mc_nbt::Tag::Int(i32::from(output))),
    ];
    let mut bytes = Vec::new();
    mc_nbt::write_network(&mut bytes, &mc_nbt::Tag::Compound(fields)).unwrap();
    bytes
}

fn cold_comparator_output(chunk: &mc_world::Chunk, pos: BlockPos) -> Option<u8> {
    let mut bytes = chunk.block_entities.get(&pos)?.as_slice();
    let Ok(mc_nbt::Tag::Compound(fields)) = mc_nbt::read_network(&mut bytes) else {
        return None;
    };
    fields.iter().find_map(|(name, tag)| {
        if name == "OutputSignal"
            && let mc_nbt::Tag::Int(value) = tag
        {
            u8::try_from(*value).ok()
        } else {
            None
        }
    })
}

fn assert_cold_barrel_comparator(old_filled: bool, new_filled: bool, restart: bool) {
    use mc_world::{BlockStateId, FurnaceSlot};
    let directory = tempfile::tempdir().unwrap();
    let config = CoreConfig::new(directory.path().to_owned(), 42);
    let mut drill = Drill::open(config.clone());
    let registry = Arc::clone(&drill.state.registry);
    let dimension = Dimension::Nether;
    let dim = crate::native_checkpoint::dimension_id(dimension);
    let mut base = cold_nether_chests(&drill, true);
    if !old_filled {
        for slot in &mut base.chests.get_mut(&COLD_TARGET).unwrap().slots {
            *slot = FurnaceSlot::default();
        }
    }
    let comparator = BlockPos {
        x: COLD_TARGET.x - 1,
        y: COLD_TARGET.y,
        z: COLD_TARGET.z,
    };
    let old_power = if old_filled { "true" } else { "false" };
    let comparator_id = crate::crafter::tests::block(
        &drill.state,
        "comparator",
        &[("facing", "east"), ("powered", old_power)],
    );
    base.set_block(5, 80, 8, BlockStateId(comparator_id));
    base.block_entities.insert(
        comparator,
        cold_comparator_nbt(comparator, u8::from(old_filled)),
    );
    fixture_store(&config)
        .unwrap()
        .import_chunk(dim, &base, &registry.blocks, &registry.items)
        .unwrap();
    let barrel = crate::crafter::tests::block(&drill.state, "barrel", &[]);
    let replacement =
        new_filled.then(|| crate::crafter::tests::stack(&drill.state, "lapis_lazuli", 3));
    let child = drill.state.other_dimensions.get_mut(&dimension).unwrap();
    assert!(!child.world.has_chunk(CHUNK.x, CHUNK.z));
    child.write_block(COLD_TARGET, barrel);
    if let Some(stack) = replacement {
        let mut slots = vec![mc_data::ItemStack::EMPTY; 27];
        slots[7] = stack;
        child.block_entities.insert(
            (COLD_TARGET.x, COLD_TARGET.y, COLD_TARGET.z),
            crate::tick::BlockEntityState {
                slots,
                furnace: None,
            },
        );
        child.world.mark_block_entity_dirty(COLD_TARGET);
    }
    let batch = drill.capture_tick(&[]);
    drill.append(&batch).unwrap();
    if restart {
        drop(drill);
        drill = Drill::open(config.clone());
    }
    drill.checkpoint();
    let raw = fixture_store(&config)
        .unwrap()
        .read_chunk(
            dim,
            CHUNK,
            &registry.blocks,
            &registry.items,
            &registry.chest_loot,
        )
        .unwrap()
        .unwrap();
    let expected_power = if new_filled { "true" } else { "false" };
    let expected_id = crate::crafter::tests::block(
        &drill.state,
        "comparator",
        &[("facing", "east"), ("powered", expected_power)],
    );
    let context = format!("old_filled={old_filled}, new_filled={new_filled}, restart={restart}");
    assert_eq!(
        raw.get_block(5, 80, 8),
        Some(BlockStateId(expected_id)),
        "comparator block state stayed stale: {context}"
    );
    assert_eq!(
        cold_comparator_output(&raw, comparator),
        Some(u8::from(new_filled)),
        "comparator OutputSignal stayed stale: {context}"
    );
    assert_eq!(
        raw.chests[&COLD_CHEST].slots[26].count, 19,
        "neighbouring chest lost its gold: {context}"
    );
}

#[test]
fn cold_nether_barrel_comparator_power_survives_checkpoint() {
    for restart in [false, true] {
        assert_cold_barrel_comparator(false, true, restart);
        assert_cold_barrel_comparator(true, false, restart);
    }
}

#[test]
fn cold_comparator_side_input_change_settles_at_checkpoint() {
    use mc_world::BlockStateId;
    let directory = tempfile::tempdir().unwrap();
    let config = CoreConfig::new(directory.path().to_owned(), 42);
    let mut drill = Drill::open(config.clone());
    let registry = Arc::clone(&drill.state.registry);
    let dimension = Dimension::Nether;
    let dim = crate::native_checkpoint::dimension_id(dimension);
    let mut base = cold_nether_chests(&drill, true);
    let comparator = BlockPos {
        x: COLD_TARGET.x - 1,
        y: COLD_TARGET.y,
        z: COLD_TARGET.z,
    };
    let side = BlockPos {
        x: comparator.x,
        y: comparator.y,
        z: comparator.z + 1,
    };
    let redstone = crate::crafter::tests::block(&drill.state, "redstone_block", &[]);
    let comparator_id = crate::crafter::tests::block(
        &drill.state,
        "comparator",
        &[
            ("facing", "east"),
            ("mode", "subtract"),
            ("powered", "false"),
        ],
    );
    base.set_block(5, comparator.y, 8, BlockStateId(comparator_id));
    base.set_block(5, side.y, 9, BlockStateId(redstone));
    base.block_entities
        .insert(comparator, cold_comparator_nbt(comparator, 0));
    fixture_store(&config)
        .unwrap()
        .import_chunk(dim, &base, &registry.blocks, &registry.items)
        .unwrap();
    let child = drill.state.other_dimensions.get_mut(&dimension).unwrap();
    assert!(!child.world.has_chunk(CHUNK.x, CHUNK.z));
    child.write_block(side, registry.states.air);
    let batch = drill.capture_tick(&[]);
    drill.append(&batch).unwrap();
    drill.checkpoint();
    let raw = fixture_store(&config)
        .unwrap()
        .read_chunk(
            dim,
            CHUNK,
            &registry.blocks,
            &registry.items,
            &registry.chest_loot,
        )
        .unwrap()
        .unwrap();
    let expected_id = crate::crafter::tests::block(
        &drill.state,
        "comparator",
        &[
            ("facing", "east"),
            ("mode", "subtract"),
            ("powered", "true"),
        ],
    );
    assert_eq!(
        raw.get_block(5, comparator.y, 8),
        Some(BlockStateId(expected_id)),
        "side input removal left comparator powered stale"
    );
    assert_eq!(
        cold_comparator_output(&raw, comparator),
        Some(1),
        "side input removal left comparator OutputSignal stale"
    );
}

#[test]
fn cold_comparator_across_nonresident_chunk_boundary_settles_at_checkpoint() {
    use mc_world::{BlockStateId, ChunkPos, ChunkSection};
    let directory = tempfile::tempdir().unwrap();
    let config = CoreConfig::new(directory.path().to_owned(), 42);
    let mut drill = Drill::open(config.clone());
    let registry = Arc::clone(&drill.state.registry);
    let dimension = Dimension::Nether;
    let dim = crate::native_checkpoint::dimension_id(dimension);
    let base = cold_nether_chests(&drill, false);
    let comparator = BlockPos {
        x: CHUNK.x * 16 - 1,
        y: 80,
        z: CHUNK.z * 16 + 8,
    };
    let left_pos = ChunkPos {
        x: CHUNK.x - 1,
        z: CHUNK.z,
    };
    let air = BlockStateId(registry.states.air);
    let rock = BlockStateId(crate::crafter::tests::block(
        &drill.state,
        "netherrack",
        &[],
    ));
    let mut left = mc_world::Chunk::empty_with_geometry(
        left_pos,
        air,
        mc_data::Identifier::parse("minecraft:nether_wastes").unwrap(),
        dimension.geometry(),
    );
    left.sections.fill(ChunkSection::filled(rock, air));
    let comparator_id = crate::crafter::tests::block(
        &drill.state,
        "comparator",
        &[("facing", "east"), ("powered", "false")],
    );
    left.set_block(15, comparator.y, 8, BlockStateId(comparator_id));
    left.block_entities
        .insert(comparator, cold_comparator_nbt(comparator, 0));
    left.set_baked_light(&mc_world::light::ChunkLight::filled_for_geometry(
        0,
        0,
        dimension.geometry(),
    ));
    let store = fixture_store(&config).unwrap();
    store
        .import_chunk(dim, &base, &registry.blocks, &registry.items)
        .unwrap();
    store
        .import_chunk(dim, &left, &registry.blocks, &registry.items)
        .unwrap();
    let target = BlockPos {
        x: CHUNK.x * 16,
        y: 80,
        z: CHUNK.z * 16 + 8,
    };
    let barrel = crate::crafter::tests::block(&drill.state, "barrel", &[]);
    let lapis = crate::crafter::tests::stack(&drill.state, "lapis_lazuli", 3);
    let child = drill.state.other_dimensions.get_mut(&dimension).unwrap();
    assert!(!child.world.has_chunk(CHUNK.x, CHUNK.z));
    assert!(!child.world.has_chunk(left_pos.x, left_pos.z));
    child.write_block(target, barrel);
    let mut slots = vec![mc_data::ItemStack::EMPTY; 27];
    slots[7] = lapis;
    child.block_entities.insert(
        (target.x, target.y, target.z),
        crate::tick::BlockEntityState {
            slots,
            furnace: None,
        },
    );
    child.world.mark_block_entity_dirty(target);
    let batch = drill.capture_tick(&[]);
    drill.append(&batch).unwrap();
    drill.checkpoint();
    let raw = fixture_store(&config)
        .unwrap()
        .read_chunk(
            dim,
            left_pos,
            &registry.blocks,
            &registry.items,
            &registry.chest_loot,
        )
        .unwrap()
        .unwrap();
    let expected_id = crate::crafter::tests::block(
        &drill.state,
        "comparator",
        &[("facing", "east"), ("powered", "true")],
    );
    assert_eq!(
        raw.get_block(15, comparator.y, 8),
        Some(BlockStateId(expected_id)),
        "cross-chunk comparator block state stayed stale"
    );
    assert_eq!(
        cold_comparator_output(&raw, comparator),
        Some(1),
        "cross-chunk comparator OutputSignal stayed stale"
    );
}

#[test]
fn cold_comparator_double_chest_partner_through_conductor_settles_at_checkpoint() {
    use mc_world::{BlockStateId, ChestBlockEntity, FurnaceSlot};
    let directory = tempfile::tempdir().unwrap();
    let config = CoreConfig::new(directory.path().to_owned(), 42);
    let mut drill = Drill::open(config.clone());
    let registry = Arc::clone(&drill.state.registry);
    let dimension = Dimension::Nether;
    let dim = crate::native_checkpoint::dimension_id(dimension);
    let mut base = cold_nether_chests(&drill, false);
    base.chests.clear();
    let air = BlockStateId(registry.states.air);
    let rock = BlockStateId(crate::crafter::tests::block(
        &drill.state,
        "netherrack",
        &[],
    ));
    let chest_left = BlockStateId(crate::crafter::tests::block(
        &drill.state,
        "chest",
        &[("facing", "north"), ("type", "left")],
    ));
    let chest_right = BlockStateId(crate::crafter::tests::block(
        &drill.state,
        "chest",
        &[("facing", "north"), ("type", "right")],
    ));
    let comparator_id = crate::crafter::tests::block(
        &drill.state,
        "comparator",
        &[("facing", "east"), ("powered", "true")],
    );
    for x in 0..=6 {
        base.set_block(x, 80, 8, air);
    }
    base.set_block(1, 80, 8, BlockStateId(comparator_id));
    base.set_block(2, 80, 8, rock);
    base.set_block(3, 80, 8, chest_left);
    base.set_block(4, 80, 8, chest_right);
    let base_x = CHUNK.x * 16;
    let base_z = CHUNK.z * 16;
    let comparator = BlockPos {
        x: base_x + 1,
        y: 80,
        z: base_z + 8,
    };
    let chest_a = BlockPos {
        x: base_x + 3,
        y: 80,
        z: base_z + 8,
    };
    let chest_b = BlockPos {
        x: base_x + 4,
        y: 80,
        z: base_z + 8,
    };
    base.block_entities
        .insert(comparator, cold_comparator_nbt(comparator, 1));
    base.chests.insert(chest_a, ChestBlockEntity::default());
    let mut filled = ChestBlockEntity::default();
    filled.slots[0] = FurnaceSlot {
        item_id: crate::crafter::tests::stack(&drill.state, "lapis_lazuli", 3).item_id,
        count: 3,
        ..FurnaceSlot::EMPTY
    };
    base.chests.insert(chest_b, filled);
    fixture_store(&config)
        .unwrap()
        .import_chunk(dim, &base, &registry.blocks, &registry.items)
        .unwrap();
    let child = drill.state.other_dimensions.get_mut(&dimension).unwrap();
    assert!(!child.world.has_chunk(CHUNK.x, CHUNK.z));
    child.write_block(chest_b, air.0);
    let batch = drill.capture_tick(&[]);
    drill.append(&batch).unwrap();
    drill.checkpoint();
    let raw = fixture_store(&config)
        .unwrap()
        .read_chunk(
            dim,
            CHUNK,
            &registry.blocks,
            &registry.items,
            &registry.chest_loot,
        )
        .unwrap()
        .unwrap();
    let expected_id = crate::crafter::tests::block(
        &drill.state,
        "comparator",
        &[("facing", "east"), ("powered", "false")],
    );
    assert_eq!(
        raw.get_block(1, 80, 8),
        Some(BlockStateId(expected_id)),
        "partner removal through conductor left comparator powered stale"
    );
    assert_eq!(
        cold_comparator_output(&raw, comparator),
        Some(0),
        "partner removal through conductor left OutputSignal stale"
    );
}

#[test]
fn cold_comparator_cascade_settles_downstream_comparator() {
    use mc_world::{BlockStateId, ChestBlockEntity, FurnaceSlot};
    let directory = tempfile::tempdir().unwrap();
    let config = CoreConfig::new(directory.path().to_owned(), 42);
    let mut drill = Drill::open(config.clone());
    let registry = Arc::clone(&drill.state.registry);
    let dimension = Dimension::Nether;
    let dim = crate::native_checkpoint::dimension_id(dimension);
    let mut base = cold_nether_chests(&drill, false);
    base.chests.clear();
    let air = BlockStateId(registry.states.air);
    let chest = BlockStateId(crate::crafter::tests::block(&drill.state, "chest", &[]));
    let comparator_id = crate::crafter::tests::block(
        &drill.state,
        "comparator",
        &[("facing", "east"), ("powered", "true")],
    );
    for x in 0..=6 {
        base.set_block(x, 80, 8, air);
    }
    base.set_block(0, 80, 8, BlockStateId(comparator_id));
    base.set_block(1, 80, 8, BlockStateId(comparator_id));
    base.set_block(2, 80, 8, chest);
    let base_x = CHUNK.x * 16;
    let base_z = CHUNK.z * 16;
    let upstream = BlockPos {
        x: base_x + 1,
        y: 80,
        z: base_z + 8,
    };
    let downstream = BlockPos {
        x: base_x,
        y: 80,
        z: base_z + 8,
    };
    let storage = BlockPos {
        x: base_x + 2,
        y: 80,
        z: base_z + 8,
    };
    for cell in [upstream, downstream] {
        base.block_entities
            .insert(cell, cold_comparator_nbt(cell, 1));
    }
    let mut contents = ChestBlockEntity::default();
    contents.slots[0] = FurnaceSlot {
        item_id: crate::crafter::tests::stack(&drill.state, "lapis_lazuli", 3).item_id,
        count: 3,
        ..FurnaceSlot::EMPTY
    };
    base.chests.insert(storage, contents);
    fixture_store(&config)
        .unwrap()
        .import_chunk(dim, &base, &registry.blocks, &registry.items)
        .unwrap();
    let child = drill.state.other_dimensions.get_mut(&dimension).unwrap();
    assert!(!child.world.has_chunk(CHUNK.x, CHUNK.z));
    child.write_block(storage, air.0);
    let batch = drill.capture_tick(&[]);
    drill.append(&batch).unwrap();
    drill.checkpoint();
    let raw = fixture_store(&config)
        .unwrap()
        .read_chunk(
            dim,
            CHUNK,
            &registry.blocks,
            &registry.items,
            &registry.chest_loot,
        )
        .unwrap()
        .unwrap();
    let expected_id = crate::crafter::tests::block(
        &drill.state,
        "comparator",
        &[("facing", "east"), ("powered", "false")],
    );
    for (x, label) in [(0, "downstream"), (1, "upstream")] {
        assert_eq!(
            raw.get_block(x, 80, 8),
            Some(BlockStateId(expected_id)),
            "{label} comparator block state stayed stale"
        );
    }
    assert_eq!(
        cold_comparator_output(&raw, downstream),
        Some(0),
        "downstream comparator OutputSignal stayed stale"
    );
    assert_eq!(
        cold_comparator_output(&raw, upstream),
        Some(0),
        "upstream comparator OutputSignal stayed stale"
    );
}

#[test]
fn cold_comparator_unrelated_to_removed_container_is_not_rewritten() {
    use mc_world::{BlockStateId, ChestBlockEntity, FurnaceSlot};
    let directory = tempfile::tempdir().unwrap();
    let config = CoreConfig::new(directory.path().to_owned(), 42);
    let mut drill = Drill::open(config.clone());
    let registry = Arc::clone(&drill.state.registry);
    let dimension = Dimension::Nether;
    let dim = crate::native_checkpoint::dimension_id(dimension);
    let mut base = cold_nether_chests(&drill, false);
    base.chests.clear();
    let air = BlockStateId(registry.states.air);
    let chest = BlockStateId(crate::crafter::tests::block(&drill.state, "chest", &[]));
    let comparator_id = crate::crafter::tests::block(
        &drill.state,
        "comparator",
        &[("facing", "east"), ("powered", "false")],
    );
    for x in 0..=6 {
        base.set_block(x, 80, 8, air);
    }
    base.set_block(0, 80, 8, chest);
    base.set_block(1, 80, 8, BlockStateId(comparator_id));
    base.set_block(2, 80, 8, chest);
    let base_x = CHUNK.x * 16;
    let base_z = CHUNK.z * 16;
    let removed = BlockPos {
        x: base_x,
        y: 80,
        z: base_z + 8,
    };
    let comparator = BlockPos {
        x: base_x + 1,
        y: 80,
        z: base_z + 8,
    };
    let unrelated_storage = BlockPos {
        x: base_x + 2,
        y: 80,
        z: base_z + 8,
    };
    base.block_entities
        .insert(comparator, cold_comparator_nbt(comparator, 0));
    let mut filled = ChestBlockEntity::default();
    filled.slots[0] = FurnaceSlot {
        item_id: crate::crafter::tests::stack(&drill.state, "lapis_lazuli", 3).item_id,
        count: 3,
        ..FurnaceSlot::EMPTY
    };
    base.chests.insert(removed, ChestBlockEntity::default());
    base.chests.insert(unrelated_storage, filled);
    fixture_store(&config)
        .unwrap()
        .import_chunk(dim, &base, &registry.blocks, &registry.items)
        .unwrap();
    let child = drill.state.other_dimensions.get_mut(&dimension).unwrap();
    assert!(!child.world.has_chunk(CHUNK.x, CHUNK.z));
    child.write_block(removed, air.0);
    let batch = drill.capture_tick(&[]);
    drill.append(&batch).unwrap();
    drill.checkpoint();
    let raw = fixture_store(&config)
        .unwrap()
        .read_chunk(
            dim,
            CHUNK,
            &registry.blocks,
            &registry.items,
            &registry.chest_loot,
        )
        .unwrap()
        .unwrap();
    let expected_id = crate::crafter::tests::block(
        &drill.state,
        "comparator",
        &[("facing", "east"), ("powered", "false")],
    );
    assert_eq!(
        raw.get_block(1, 80, 8),
        Some(BlockStateId(expected_id)),
        "unrelated comparator was rewritten from a nearby cold source"
    );
    assert_eq!(
        cold_comparator_output(&raw, comparator),
        Some(0),
        "unrelated comparator OutputSignal was rewritten"
    );
}

#[test]
fn cold_comparator_direct_wire_back_is_not_settled_from_stale_power() {
    use mc_world::BlockStateId;
    let directory = tempfile::tempdir().unwrap();
    let config = CoreConfig::new(directory.path().to_owned(), 42);
    let mut drill = Drill::open(config.clone());
    let registry = Arc::clone(&drill.state.registry);
    let dimension = Dimension::Nether;
    let dim = crate::native_checkpoint::dimension_id(dimension);
    let mut base = cold_nether_chests(&drill, false);
    base.chests.clear();
    let air = BlockStateId(registry.states.air);
    let rock = BlockStateId(crate::crafter::tests::block(
        &drill.state,
        "redstone_block",
        &[],
    ));
    let wire = BlockStateId(crate::crafter::tests::block(
        &drill.state,
        "redstone_wire",
        &[("power", "15")],
    ));
    let comparator_id = crate::crafter::tests::block(
        &drill.state,
        "comparator",
        &[("facing", "east"), ("powered", "true")],
    );
    for x in 0..=7 {
        base.set_block(x, 80, 8, air);
    }
    base.set_block(4, 80, 8, BlockStateId(comparator_id));
    base.set_block(5, 80, 8, wire);
    base.set_block(6, 80, 8, rock);
    let base_x = CHUNK.x * 16;
    let base_z = CHUNK.z * 16;
    let comparator = BlockPos {
        x: base_x + 4,
        y: 80,
        z: base_z + 8,
    };
    let source = BlockPos {
        x: base_x + 6,
        y: 80,
        z: base_z + 8,
    };
    base.block_entities
        .insert(comparator, cold_comparator_nbt(comparator, 1));
    fixture_store(&config)
        .unwrap()
        .import_chunk(dim, &base, &registry.blocks, &registry.items)
        .unwrap();
    let child = drill.state.other_dimensions.get_mut(&dimension).unwrap();
    assert!(!child.world.has_chunk(CHUNK.x, CHUNK.z));
    child.write_block(source, air.0);
    let batch = drill.capture_tick(&[]);
    drill.append(&batch).unwrap();
    drill.checkpoint();
    let raw = fixture_store(&config)
        .unwrap()
        .read_chunk(
            dim,
            CHUNK,
            &registry.blocks,
            &registry.items,
            &registry.chest_loot,
        )
        .unwrap()
        .unwrap();
    assert_eq!(
        raw.get_block(4, 80, 8),
        Some(BlockStateId(comparator_id)),
        "wire-back comparator was rewritten from stale dust power"
    );
    assert_eq!(
        cold_comparator_output(&raw, comparator),
        Some(1),
        "wire-back comparator NBT was rewritten from stale dust power"
    );
}

#[test]
fn cold_comparator_multihop_dust_network_settles_through_scheduled_repair() {
    use mc_world::BlockStateId;
    let directory = tempfile::tempdir().unwrap();
    let config = CoreConfig::new(directory.path().to_owned(), 42);
    let mut drill = Drill::open(config.clone());
    let registry = Arc::clone(&drill.state.registry);
    let dimension = Dimension::Nether;
    let dim = crate::native_checkpoint::dimension_id(dimension);
    let mut base = cold_nether_chests(&drill, false);
    base.chests.clear();
    let air = BlockStateId(registry.states.air);
    let rock = BlockStateId(crate::crafter::tests::block(
        &drill.state,
        "redstone_block",
        &[],
    ));
    let wire = BlockStateId(crate::crafter::tests::block(
        &drill.state,
        "redstone_wire",
        &[("power", "15")],
    ));
    let comparator_id = crate::crafter::tests::block(
        &drill.state,
        "comparator",
        &[("facing", "east"), ("powered", "true")],
    );
    for x in 0..=7 {
        base.set_block(x, 80, 8, air);
    }
    base.set_block(4, 80, 8, BlockStateId(comparator_id));
    base.set_block(5, 80, 8, wire);
    base.set_block(6, 80, 8, wire);
    base.set_block(7, 80, 8, rock);
    let base_x = CHUNK.x * 16;
    let base_z = CHUNK.z * 16;
    let comparator = BlockPos {
        x: base_x + 4,
        y: 80,
        z: base_z + 8,
    };
    let source = BlockPos {
        x: base_x + 7,
        y: 80,
        z: base_z + 8,
    };
    base.block_entities
        .insert(comparator, cold_comparator_nbt(comparator, 1));
    fixture_store(&config)
        .unwrap()
        .import_chunk(dim, &base, &registry.blocks, &registry.items)
        .unwrap();
    let child = drill.state.other_dimensions.get_mut(&dimension).unwrap();
    assert!(!child.world.has_chunk(CHUNK.x, CHUNK.z));
    child.write_block(source, air.0);
    let batch = drill.capture_tick(&[]);
    drill.append(&batch).unwrap();
    drill.checkpoint();
    let raw = fixture_store(&config)
        .unwrap()
        .read_chunk(
            dim,
            CHUNK,
            &registry.blocks,
            &registry.items,
            &registry.chest_loot,
        )
        .unwrap()
        .unwrap();
    assert_eq!(
        raw.get_block(4, 80, 8),
        Some(BlockStateId(comparator_id)),
        "multihop wire comparator was rewritten from a stale intermediate"
    );
    assert_eq!(
        cold_comparator_output(&raw, comparator),
        Some(1),
        "multihop wire comparator NBT was rewritten from a stale intermediate"
    );
    let mut drill = drill.crash();
    {
        let identifiers = [
            mc_data::Identifier::parse("minecraft:comparator").unwrap(),
            mc_data::Identifier::parse("minecraft:redstone_wire").unwrap(),
        ];
        let network = BlockPos {
            x: base_x + 6,
            y: 80,
            z: base_z + 8,
        };
        let child = drill.state.other_dimensions.get(&dimension).unwrap();
        assert!(
            child.block_ticks.contains(comparator, &identifiers[0], 0),
            "selected multihop wire comparator tick was not persisted"
        );
        assert!(
            child.block_ticks.contains(network, &identifiers[1], 0),
            "source-adjacent wire wake tick was not persisted"
        );
    }
    let child = drill.state.other_dimensions.get_mut(&dimension).unwrap();
    child.tickets.insert("comparator-repair".into(), (CHUNK, 0));
    child.refresh_active_chunks(child.tick);
    let wanted = [(CHUNK, 0)].into_iter().collect();
    child.world.ensure_blocking(&wanted);
    for _ in 0..6 {
        drill.run(&[]).unwrap();
    }
    drill.checkpoint();
    let raw = fixture_store(&config)
        .unwrap()
        .read_chunk(
            dim,
            CHUNK,
            &registry.blocks,
            &registry.items,
            &registry.chest_loot,
        )
        .unwrap()
        .unwrap();
    let expected_id = crate::crafter::tests::block(
        &drill.state,
        "comparator",
        &[("facing", "east"), ("powered", "false")],
    );
    assert_eq!(
        raw.get_block(4, 80, 8),
        Some(BlockStateId(expected_id)),
        "multihop wire comparator was not repaired by scheduled network ticks"
    );
    assert_eq!(
        cold_comparator_output(&raw, comparator),
        Some(0),
        "multihop wire comparator NBT was not repaired"
    );
}

fn admit_conductor_monitor(drill: &mut Drill) {
    use mc_carrier_blocks::CarrierBlocks;
    use mc_data::Identifier;
    use mc_data::item_components::{CustomItemDefinition, ItemFacts};
    use mc_loader::CarrierBlockDeclaration;
    let id = |name: &str| Identifier::parse(name).unwrap();
    let registry = Arc::make_mut(&mut drill.state.registry);
    registry.item_facts = std::mem::take(&mut registry.item_facts)
        .with_custom_items(
            [CustomItemDefinition {
                id: id("computer:monitor"),
                carrier: id("minecraft:gray_glazed_terracotta"),
                name: "Monitor".into(),
                crafting_ingredient: None,
                facts: ItemFacts {
                    max_stack_size: Some(64),
                    ..ItemFacts::default()
                },
            }],
            &registry.items,
        )
        .unwrap();
    registry.carrier_blocks = CarrierBlocks::admit(
        &[CarrierBlockDeclaration {
            id: "computer:monitor".into(),
            name: "Monitor".into(),
            model: "computer:block/monitor".into(),
            carrier: "minecraft:gray_glazed_terracotta".into(),
            drop_item: "computer:monitor".into(),
            redstone_conductor: true,
        }],
        &registry.blocks,
        &registry.item_facts,
    )
    .unwrap();
    let registry = Arc::clone(&drill.state.registry);
    for world in drill.state.other_dimensions.values_mut() {
        world.registry = Arc::clone(&registry);
    }
}

#[test]
fn cold_comparator_multihop_carrier_network_settles_through_scheduled_repair() {
    use mc_world::BlockStateId;
    let directory = tempfile::tempdir().unwrap();
    let config = CoreConfig::new(directory.path().to_owned(), 42);
    let mut drill = Drill::open(config.clone());
    admit_conductor_monitor(&mut drill);
    let registry = Arc::clone(&drill.state.registry);
    let dimension = Dimension::Nether;
    let dim = crate::native_checkpoint::dimension_id(dimension);
    let mut base = cold_nether_chests(&drill, false);
    base.chests.clear();
    let air = BlockStateId(registry.states.air);
    let rock = BlockStateId(crate::crafter::tests::block(
        &drill.state,
        "redstone_block",
        &[],
    ));
    let carrier = BlockStateId(crate::crafter::tests::block(
        &drill.state,
        "gray_glazed_terracotta",
        &[("facing", "north")],
    ));
    let comparator_id = crate::crafter::tests::block(
        &drill.state,
        "comparator",
        &[("facing", "east"), ("powered", "true")],
    );
    for x in 0..=7 {
        base.set_block(x, 80, 8, air);
    }
    base.set_block(4, 80, 8, BlockStateId(comparator_id));
    base.set_block(5, 80, 8, carrier);
    base.set_block(6, 80, 8, carrier);
    base.set_block(7, 80, 8, rock);
    let base_x = CHUNK.x * 16;
    let base_z = CHUNK.z * 16;
    let comparator = BlockPos {
        x: base_x + 4,
        y: 80,
        z: base_z + 8,
    };
    let source = BlockPos {
        x: base_x + 7,
        y: 80,
        z: base_z + 8,
    };
    base.block_entities
        .insert(comparator, cold_comparator_nbt(comparator, 1));
    fixture_store(&config)
        .unwrap()
        .import_chunk(dim, &base, &registry.blocks, &registry.items)
        .unwrap();
    let child = drill.state.other_dimensions.get_mut(&dimension).unwrap();
    assert!(!child.world.has_chunk(CHUNK.x, CHUNK.z));
    child.write_block(source, air.0);
    let batch = drill.capture_tick(&[]);
    drill.append(&batch).unwrap();
    drill.checkpoint();
    let raw = fixture_store(&config)
        .unwrap()
        .read_chunk(
            dim,
            CHUNK,
            &registry.blocks,
            &registry.items,
            &registry.chest_loot,
        )
        .unwrap()
        .unwrap();
    assert_eq!(
        raw.get_block(4, 80, 8),
        Some(BlockStateId(comparator_id)),
        "multihop carrier comparator was rewritten from an empty derived cache"
    );
    assert_eq!(
        cold_comparator_output(&raw, comparator),
        Some(1),
        "multihop carrier comparator NBT was rewritten from an empty derived cache"
    );
    let mut drill = drill.crash();
    {
        let identifiers = [
            mc_data::Identifier::parse("minecraft:comparator").unwrap(),
            mc_data::Identifier::parse("minecraft:gray_glazed_terracotta").unwrap(),
        ];
        let network = BlockPos {
            x: base_x + 6,
            y: 80,
            z: base_z + 8,
        };
        let child = drill.state.other_dimensions.get(&dimension).unwrap();
        assert!(
            child.block_ticks.contains(comparator, &identifiers[0], 0),
            "selected multihop carrier comparator tick was not persisted"
        );
        assert!(
            child.block_ticks.contains(network, &identifiers[1], 0),
            "source-adjacent carrier wake tick was not persisted"
        );
    }
    let child = drill.state.other_dimensions.get_mut(&dimension).unwrap();
    child.tickets.insert("comparator-repair".into(), (CHUNK, 0));
    child.refresh_active_chunks(child.tick);
    let wanted = [(CHUNK, 0)].into_iter().collect();
    child.world.ensure_blocking(&wanted);
    for _ in 0..6 {
        drill.run(&[]).unwrap();
    }
    drill.checkpoint();
    let raw = fixture_store(&config)
        .unwrap()
        .read_chunk(
            dim,
            CHUNK,
            &registry.blocks,
            &registry.items,
            &registry.chest_loot,
        )
        .unwrap()
        .unwrap();
    let expected_id = crate::crafter::tests::block(
        &drill.state,
        "comparator",
        &[("facing", "east"), ("powered", "false")],
    );
    assert_eq!(
        raw.get_block(4, 80, 8),
        Some(BlockStateId(expected_id)),
        "multihop carrier comparator was not repaired by scheduled network ticks"
    );
    assert_eq!(
        cold_comparator_output(&raw, comparator),
        Some(0),
        "multihop carrier comparator NBT was not repaired"
    );
}

#[test]
fn checkpoint_network_wake_repairs_comparator_outside_scan_box() {
    use crate::farming_tests::{Y, setup};
    let block_state = crate::crafter::tests::block;
    let (mut state, _) = setup();
    let y = Y + 1;
    let source = BlockPos { x: 3, y, z: 2 };
    let comparator = BlockPos { x: 9, y, z: 2 };
    let air = state.registry.states.air;
    let rock = block_state(&state, "redstone_block", &[]);
    let wire = block_state(&state, "redstone_wire", &[("power", "15")]);
    let powered = block_state(
        &state,
        "comparator",
        &[("facing", "west"), ("powered", "true")],
    );
    for x in 4..=8 {
        state.world.set_block(x, y, 2, wire);
    }
    state.world.set_block(source.x, source.y, source.z, rock);
    state
        .world
        .set_block(comparator.x, comparator.y, comparator.z, powered);
    state
        .world
        .set_opaque_block_entity(comparator, Some(cold_comparator_nbt(comparator, 1)));
    state.world.fold_overlay();
    // The chunk is already resident and redstone-hydrated; mutate the cold
    // source without triggering hydrate's reactive scan.
    state.world.set_block(source.x, source.y, source.z, air);
    assert!(
        crate::redstone::settle_checkpoint_comparators(&mut state, &[source]),
        "network wake settlement failed"
    );
    assert_eq!(
        state
            .world
            .block_at(comparator.x, comparator.y, comparator.z),
        Some(powered),
        "comparator outside the scan box was rewritten without a wire solve"
    );
    let wire_cell = BlockPos { x: 4, y, z: 2 };
    assert!(
        state.block_ticks.contains(
            wire_cell,
            &mc_data::Identifier::parse("minecraft:redstone_wire").unwrap(),
            0,
        ),
        "source-adjacent network cell was not woken"
    );
    assert!(
        !state.block_ticks.contains(
            comparator,
            &mc_data::Identifier::parse("minecraft:comparator").unwrap(),
            0,
        ),
        "comparator outside the scan box was selected directly"
    );
    let chunk_pos = crate::boundary::ChunkPos { x: 0, z: 0 };
    assert_eq!(
        cold_comparator_output(state.world.chunk(chunk_pos).unwrap(), comparator),
        Some(1)
    );
    for _ in 0..8 {
        let _ = crate::tick::run_tick(&mut state, &[]);
    }
    let unpowered = block_state(
        &state,
        "comparator",
        &[("facing", "west"), ("powered", "false")],
    );
    assert_eq!(
        state
            .world
            .block_at(comparator.x, comparator.y, comparator.z),
        Some(unpowered),
        "source-adjacent wake tick did not propagate to comparator outside scan box"
    );
    assert_eq!(
        cold_comparator_output(state.world.chunk(chunk_pos).unwrap(), comparator),
        Some(0)
    );
}

#[test]
fn cold_comparator_trapped_chest_viewers_are_not_settled_as_zero() {
    use mc_world::BlockStateId;
    let directory = tempfile::tempdir().unwrap();
    let config = CoreConfig::new(directory.path().to_owned(), 42);
    let mut drill = Drill::open(config.clone());
    let registry = Arc::clone(&drill.state.registry);
    let dimension = Dimension::Nether;
    let dim = crate::native_checkpoint::dimension_id(dimension);
    let mut base = cold_nether_chests(&drill, false);
    base.chests.clear();
    let air = BlockStateId(registry.states.air);
    let rock = BlockStateId(crate::crafter::tests::block(
        &drill.state,
        "netherrack",
        &[],
    ));
    let trapped = BlockStateId(crate::crafter::tests::block(
        &drill.state,
        "trapped_chest",
        &[],
    ));
    let side_redstone = BlockStateId(crate::crafter::tests::block(
        &drill.state,
        "redstone_block",
        &[],
    ));
    let comparator_id = crate::crafter::tests::block(
        &drill.state,
        "comparator",
        &[("facing", "east"), ("powered", "true")],
    );
    for x in 0..=7 {
        base.set_block(x, 80, 8, air);
        base.set_block(x, 81, 8, air);
    }
    base.set_block(4, 80, 8, BlockStateId(comparator_id));
    base.set_block(5, 80, 8, rock);
    base.set_block(5, 81, 8, trapped);
    base.set_block(4, 80, 9, side_redstone);
    let base_x = CHUNK.x * 16;
    let base_z = CHUNK.z * 16;
    let comparator = BlockPos {
        x: base_x + 4,
        y: 80,
        z: base_z + 8,
    };
    let side = BlockPos {
        x: base_x + 4,
        y: 80,
        z: base_z + 9,
    };
    base.block_entities
        .insert(comparator, cold_comparator_nbt(comparator, 1));
    fixture_store(&config)
        .unwrap()
        .import_chunk(dim, &base, &registry.blocks, &registry.items)
        .unwrap();
    let child = drill.state.other_dimensions.get_mut(&dimension).unwrap();
    assert!(!child.world.has_chunk(CHUNK.x, CHUNK.z));
    child.write_block(side, air.0);
    let batch = drill.capture_tick(&[]);
    drill.append(&batch).unwrap();
    drill.checkpoint();
    let raw = fixture_store(&config)
        .unwrap()
        .read_chunk(
            dim,
            CHUNK,
            &registry.blocks,
            &registry.items,
            &registry.chest_loot,
        )
        .unwrap()
        .unwrap();
    assert_eq!(
        raw.get_block(4, 80, 8),
        Some(BlockStateId(comparator_id)),
        "trapped-chest viewer comparator was settled as zero viewers"
    );
    assert_eq!(
        cold_comparator_output(&raw, comparator),
        Some(1),
        "trapped-chest viewer comparator NBT was settled as zero viewers"
    );
    let mut drill = drill.crash();
    {
        let ident = mc_data::Identifier::parse("minecraft:comparator").unwrap();
        let child = drill.state.other_dimensions.get(&dimension).unwrap();
        assert!(
            child.block_ticks.contains(comparator, &ident, 0),
            "scheduled comparator tick missing after checkpoint reopen"
        );
    }
    let child = drill.state.other_dimensions.get_mut(&dimension).unwrap();
    child.tickets.insert("comparator-repair".into(), (CHUNK, 0));
    child.refresh_active_chunks(child.tick);
    let wanted = [(CHUNK, 0)].into_iter().collect();
    child.world.ensure_blocking(&wanted);
    for _ in 0..6 {
        drill.run(&[]).unwrap();
    }
    drill.checkpoint();
    let raw = fixture_store(&config)
        .unwrap()
        .read_chunk(
            dim,
            CHUNK,
            &registry.blocks,
            &registry.items,
            &registry.chest_loot,
        )
        .unwrap()
        .unwrap();
    let expected_id = crate::crafter::tests::block(
        &drill.state,
        "comparator",
        &[("facing", "east"), ("powered", "false")],
    );
    assert_eq!(
        raw.get_block(4, 80, 8),
        Some(BlockStateId(expected_id)),
        "trapped-chest viewer comparator was not repaired by its scheduled tick"
    );
    assert_eq!(
        cold_comparator_output(&raw, comparator),
        Some(0),
        "trapped-chest viewer comparator NBT was not repaired by its scheduled tick"
    );
}

#[test]
fn checkpoint_comparator_update_bound_rolls_back_partial_settlement() {
    use crate::farming_tests::{Y, setup};
    let (mut state, _) = setup();
    let comparator = BlockPos {
        x: 10,
        y: Y + 1,
        z: 2,
    };
    let source = BlockPos {
        x: 11,
        y: Y + 1,
        z: 2,
    };
    let old_id = crate::crafter::tests::block(
        &state,
        "comparator",
        &[("facing", "east"), ("powered", "false")],
    );
    let source_id = crate::crafter::tests::block(&state, "redstone_block", &[]);
    state
        .world
        .set_block(comparator.x, comparator.y, comparator.z, old_id);
    state
        .world
        .set_block(source.x, source.y, source.z, source_id);
    let old_nbt = cold_comparator_nbt(comparator, 0);
    state
        .world
        .set_opaque_block_entity(comparator, Some(old_nbt.clone()));
    let before_opaque = state.opaque_changes.len();
    assert!(
        !crate::redstone::settle_checkpoint_comparators_with_limit(&mut state, &[source], 0),
        "zero update bound must decline settlement"
    );
    assert_eq!(
        state
            .world
            .block_at(comparator.x, comparator.y, comparator.z),
        Some(old_id),
        "failed bounded settlement retained comparator block state"
    );
    let chunk_pos = crate::boundary::ChunkPos {
        x: comparator.x.div_euclid(16),
        z: comparator.z.div_euclid(16),
    };
    let old_opaque = state
        .world
        .chunk(chunk_pos)
        .and_then(|chunk| chunk.block_entities.get(&comparator).cloned());
    assert_eq!(old_opaque, Some(old_nbt));
    assert_eq!(
        state.opaque_changes.len(),
        before_opaque,
        "failed bounded settlement leaked opaque_changes"
    );
    assert!(
        crate::redstone::settle_checkpoint_comparators(&mut state, &[source]),
        "unbounded settlement must succeed"
    );
    let new_id = crate::crafter::tests::block(
        &state,
        "comparator",
        &[("facing", "east"), ("powered", "true")],
    );
    assert_eq!(
        state
            .world
            .block_at(comparator.x, comparator.y, comparator.z),
        Some(new_id)
    );
    let chunk = state.world.chunk(chunk_pos).unwrap();
    assert_eq!(cold_comparator_output(chunk, comparator), Some(15));
    assert_eq!(state.opaque_changes.len(), before_opaque + 1);
}

// The WAL cut precedes checkpoint admission. An old chest discovered during
// capture must not erase the new barrel one journal batch later.
fn fresh_barrel_tail(commit: bool, filled: bool) {
    let directory = tempfile::tempdir().unwrap();
    let config = CoreConfig::new(directory.path().to_owned(), 42);
    let mut drill = Drill::open(config.clone());
    let base = import_cold_nether_chests(&drill, true);
    assert_eq!(base.chests[&COLD_TARGET].slots[5].count, 11);
    let barrel = crate::crafter::tests::block(&drill.state, "barrel", &[]);
    let mut slots = vec![mc_data::ItemStack::EMPTY; 27];
    if filled {
        slots[7] = crate::crafter::tests::stack(&drill.state, "lapis_lazuli", 3);
    }
    let BlockPos { x, y, z } = COLD_TARGET;
    let child = drill
        .state
        .other_dimensions
        .get_mut(&Dimension::Nether)
        .unwrap();
    assert!(child.block_entities.is_empty());
    child.write_block(COLD_TARGET, barrel);
    child.block_entities.insert(
        (x, y, z),
        crate::tick::BlockEntityState {
            slots: slots.clone(),
            furnace: None,
        },
    );
    child.world.mark_block_entity_dirty(COLD_TARGET);
    drill.run(&[]).unwrap();
    let cut = drill.state.tick;
    assert!(
        !drill.state.other_dimensions[&Dimension::Nether]
            .world
            .has_chunk(CHUNK.x, CHUNK.z)
    );
    if commit {
        drill.checkpoint();
        assert_pruned(&config, cut);
    } else {
        // Capture did materialize the column, but no writer has committed it.
        let (pending, ack, _) = drill.capture_checkpoint();
        assert!(matches!(ack.try_recv(), Err(mpsc::TryRecvError::Empty)));
        assert!(drill.manifest.tick < cut && batch_path(&config, cut).exists());
        drop(pending);
    }
    let child = &drill.state.other_dimensions[&Dimension::Nether];
    assert!(child.world.has_chunk(CHUNK.x, CHUNK.z));
    assert_eq!(child.block_entities[&(x, y, z)].slots, slots);
    drill.run(&[]).unwrap();
    assert!(batch_path(&config, cut + 1).exists());
    drop(drill);
    let mut reopened = Drill::open(config);
    assert_eq!(reopened.state.tick, cut + 1);
    let child = reopened
        .state
        .other_dimensions
        .get_mut(&Dimension::Nether)
        .unwrap();
    child
        .world
        .ensure_blocking(&[(CHUNK, 0)].into_iter().collect());
    crate::tick::sync_chunk_block_entities(child);
    assert_eq!(child.world.block_at(x, y, z), Some(barrel));
    assert_eq!(child.block_entities[&(34, 80, 40)].slots[26].count, 19);
    let live = child.block_entities.get(&(x, y, z));
    assert!(
        live.is_some_and(|owner| owner.slots == slots),
        "barrel lost after quiet WAL: commit={commit}, filled={filled}, slot7={:?}",
        live.map(|owner| owner.slots[7].count)
    );
}

fn checkpoint_cold_nether_chest(case: ColdEdit, restart: bool) {
    use mc_world::{BlockStateId, FurnaceSlot, LightSection};

    let directory = tempfile::tempdir().unwrap();
    let config = CoreConfig::new(directory.path().to_owned(), 42);
    let mut drill = Drill::open(config.clone());
    let registry = Arc::clone(&drill.state.registry);
    let dimension = Dimension::Nether;
    let dim = crate::native_checkpoint::dimension_id(dimension);
    let chest = COLD_CHEST;
    let other = COLD_TARGET;
    let edit = BlockPos { y: 79, ..other };
    let chest_id = BlockStateId(crate::crafter::tests::block(&drill.state, "chest", &[]));
    let rock = crate::crafter::tests::block(&drill.state, "netherrack", &[]);
    let target = match case {
        ColdEdit::Change => registry.states.stone,
        _ => rock,
    };
    let air = BlockStateId(registry.states.air);
    let two_chests = !matches!(case, ColdEdit::Noop | ColdEdit::Change);
    let base = import_cold_nether_chests(&drill, two_chests);
    let raw = || {
        fixture_store(&config)
            .unwrap()
            .read_chunk(
                dim,
                CHUNK,
                &registry.blocks,
                &registry.items,
                &registry.chest_loot,
            )
            .unwrap()
            .unwrap()
    };
    let before = raw();
    assert_eq!(before.chests, base.chests);
    assert_eq!(before.get_block(2, 80, 8), Some(chest_id));
    assert_eq!(before.get_block(6, 79, 8), Some(BlockStateId(rock)));
    assert!(
        before
            .section_lights
            .iter()
            .all(|s| s.sky.as_ref().unwrap().is_zero())
    );
    assert_eq!(
        before.boundary_section_lights[1]
            .sky
            .as_ref()
            .unwrap()
            .get(0),
        15
    );

    let mixed = !matches!(
        case,
        ColdEdit::Noop
            | ColdEdit::Change
            | ColdEdit::Replace
            | ColdEdit::Remove
            | ColdEdit::BaseAdmit
            | ColdEdit::BaseReturn(_)
    );
    let keep = matches!(
        case,
        ColdEdit::Keep | ColdEdit::Facing | ColdEdit::ChangedKeep | ColdEdit::ChangedFacing
    );
    let changed = matches!(
        case,
        ColdEdit::ChangedKeep
            | ColdEdit::ChangedFacing
            | ColdEdit::ChangedBarrel
            | ColdEdit::AfterFacing(_)
    );
    let kept_count = if changed { 3 } else { 4 };
    let before_admission = match case {
        ColdEdit::BaseReturn(_) => Some(air.0),
        ColdEdit::AfterKeep(_) => Some(chest_id.0),
        ColdEdit::AfterFacing(_) => {
            let facing = crate::crafter::tests::block(&drill.state, "chest", &[("facing", "east")]);
            assert_ne!(facing, chest_id.0);
            Some(facing)
        }
        _ => None,
    };
    let final_block = match case {
        ColdEdit::AfterKeep(_)
        | ColdEdit::AfterFacing(_)
        | ColdEdit::Barrel
        | ColdEdit::ChangedBarrel
        | ColdEdit::BaseAdmit
        | ColdEdit::Evicted => crate::crafter::tests::block(&drill.state, "barrel", &[]),
        ColdEdit::Facing | ColdEdit::ChangedFacing => {
            let facing = crate::crafter::tests::block(&drill.state, "chest", &[("facing", "east")]);
            assert_ne!(facing, chest_id.0);
            facing
        }
        _ => chest_id.0,
    };
    if mixed || matches!(case, ColdEdit::Remove) {
        drill = recover_last_owner(drill, other);
    }
    if matches!(case, ColdEdit::Evicted) {
        drill.checkpoint();
        let child = drill.state.other_dimensions.get_mut(&dimension).unwrap();
        let evicted = child
            .world
            .evict_with_owners(&Default::default(), Some(&child.block_entities));
        assert!(evicted.contains(&CHUNK));
        assert_eq!(
            child.block_entities[&(other.x, other.y, other.z)].slots[5].count,
            4
        );
    }
    if matches!(case, ColdEdit::Quiet) {
        drill.run(&[]).unwrap();
        assert_eq!(
            drill.state.other_dimensions[&dimension].block_entities[&(other.x, other.y, other.z)]
                .slots[5]
                .count,
            4
        );
    }
    let replacement = matches!(
        case,
        ColdEdit::Refill
            | ColdEdit::AfterKeep(true)
            | ColdEdit::AfterFacing(true)
            | ColdEdit::BaseReturn(true)
    )
    .then(|| crate::crafter::tests::stack(&drill.state, "lapis_lazuli", 3));
    // With no earlier tick, the checkpoint materializes the base. A quiet
    // tick instead submitted the dirty pin: finish loading but admit only
    // in the real tick AFTER both writes were accepted against the cold cell.
    let child = drill.state.other_dimensions.get_mut(&dimension).unwrap();
    assert!(!child.world.has_chunk(CHUNK.x, CHUNK.z));
    if changed {
        let live = child
            .block_entities
            .get_mut(&(other.x, other.y, other.z))
            .unwrap();
        assert_eq!(live.slots[5].count, 4);
        live.slots[5].count = 3;
        child.world.mark_block_entity_dirty(other);
    }
    if matches!(case, ColdEdit::Quiet) {
        child.world.wait_for_ready_for_test(CHUNK);
    }
    if two_chests {
        assert_eq!(before.get_block(6, 80, 8), Some(chest_id));
    }
    match case {
        ColdEdit::Noop | ColdEdit::Change => child.write_block(edit, target),
        ColdEdit::Replace
        | ColdEdit::Mixed
        | ColdEdit::Quiet
        | ColdEdit::Refill
        | ColdEdit::Admit => {
            child.write_block(other, air.0);
            assert_eq!(child.world.block_at(other.x, other.y, other.z), Some(air.0));
            if matches!(case, ColdEdit::Admit) {
                child
                    .world
                    .ensure_blocking(&[(CHUNK, 0)].into_iter().collect());
                assert!(child.world.has_chunk(CHUNK.x, CHUNK.z));
            }
            child.write_block(other, chest_id.0);
        }
        ColdEdit::Barrel
        | ColdEdit::Facing
        | ColdEdit::Keep
        | ColdEdit::ChangedBarrel
        | ColdEdit::Evicted
        | ColdEdit::ChangedFacing
        | ColdEdit::ChangedKeep
        | ColdEdit::RemoveAfter
        | ColdEdit::BaseAdmit => {
            child.write_block(other, final_block);
            if matches!(case, ColdEdit::Evicted) {
                // The dirty pin will re-admit this column from the recent
                // cache during capture. The old owner must be gone already.
                assert!(!child.world.has_chunk(CHUNK.x, CHUNK.z));
                assert!(
                    !child
                        .block_entities
                        .contains_key(&(other.x, other.y, other.z))
                );
            }
            if matches!(case, ColdEdit::RemoveAfter) {
                child.stage_command_container_removal(other);
            } else if matches!(case, ColdEdit::BaseAdmit) {
                child
                    .world
                    .ensure_blocking(&[(CHUNK, 0)].into_iter().collect());
                assert!(child.world.has_chunk(CHUNK.x, CHUNK.z));
            }
        }
        ColdEdit::AfterKeep(_) | ColdEdit::AfterFacing(_) | ColdEdit::BaseReturn(_) => {
            child.write_block(other, before_admission.unwrap());
            child
                .world
                .ensure_blocking(&[(CHUNK, 0)].into_iter().collect());
            assert!(child.world.has_chunk(CHUNK.x, CHUNK.z));
            child.write_block(other, final_block);
        }
        ColdEdit::Remove => child.stage_command_container_removal(other),
    }
    if let Some(stack) = &replacement {
        let mut slots = vec![mc_data::ItemStack::EMPTY; 27];
        slots[7] = stack.clone();
        child.block_entities.insert(
            (other.x, other.y, other.z),
            crate::tick::BlockEntityState {
                slots,
                furnace: None,
            },
        );
        child.world.mark_block_entity_dirty(other);
    }
    let batch = drill.capture_tick(&[]);
    let tick = batch.tick;
    let entries = batch
        .entries
        .iter()
        .find_map(|entry| match entry {
            JournalEntry::Dimension {
                dimension: Dimension::Nether,
                entries,
            } => Some(entries),
            _ => None,
        })
        .expect("Nether WAL");
    let writes: Vec<_> = entries
        .iter()
        .filter_map(|entry| match entry {
            JournalEntry::Block { pos, state } => Some((*pos, *state)),
            _ => None,
        })
        .collect();
    let child = &drill.state.other_dimensions[&dimension];
    assert_eq!(
        child.world.has_chunk(CHUNK.x, CHUNK.z),
        matches!(
            case,
            ColdEdit::Quiet
                | ColdEdit::Admit
                | ColdEdit::BaseAdmit
                | ColdEdit::Evicted
                | ColdEdit::AfterKeep(_)
                | ColdEdit::AfterFacing(_)
                | ColdEdit::BaseReturn(_)
        )
    );
    if !mixed && !matches!(case, ColdEdit::BaseAdmit | ColdEdit::BaseReturn(_)) {
        assert!(child.block_entities.is_empty());
    }
    match case {
        ColdEdit::AfterKeep(_) | ColdEdit::AfterFacing(_) | ColdEdit::BaseReturn(_) => {
            let cell = [other.x, other.y, other.z];
            assert_eq!(
                writes,
                [(cell, before_admission.unwrap()), (cell, final_block)]
            );
            assert_eq!(
                child.world.block_at(other.x, other.y, other.z),
                Some(final_block)
            );
        }
        ColdEdit::Noop | ColdEdit::Change => {
            assert!(writes.contains(&([38, 79, 40], target)));
            assert_eq!(child.world.block_at(edit.x, edit.y, edit.z), Some(target));
        }
        ColdEdit::Replace
        | ColdEdit::Mixed
        | ColdEdit::Quiet
        | ColdEdit::Refill
        | ColdEdit::Admit => {
            let cell = [other.x, other.y, other.z];
            assert_eq!(writes, [(cell, air.0), (cell, chest_id.0)]);
            assert_eq!(
                child.world.block_at(other.x, other.y, other.z),
                Some(chest_id.0)
            );
        }
        ColdEdit::Barrel
        | ColdEdit::Facing
        | ColdEdit::Keep
        | ColdEdit::ChangedBarrel
        | ColdEdit::Evicted
        | ColdEdit::ChangedFacing
        | ColdEdit::ChangedKeep
        | ColdEdit::RemoveAfter
        | ColdEdit::BaseAdmit => {
            assert_eq!(writes, [([other.x, other.y, other.z], final_block)]);
            assert_eq!(
                child.world.block_at(other.x, other.y, other.z),
                Some(final_block)
            );
        }
        ColdEdit::Remove => {
            assert!(writes.is_empty() && child.world.overlay_is_empty());
            assert!(child.world.dirty_pins().any(|pos| pos == CHUNK));
            assert!(entries.iter().any(|entry| matches!(
                entry,
                JournalEntry::RemoveBlockEntity {
                    pos: [38, 80, 40],
                    ..
                }
            )));
        }
    }

    let pending = if restart {
        drill.append(&batch).unwrap();
        drop(drill);
        drill = Drill::open(config.clone());
        let child = drill.state.other_dimensions.get_mut(&dimension).unwrap();
        crate::tick::sync_chunk_block_entities(child);
        let slots = |pos: BlockPos| child.block_entities.get(&(pos.x, pos.y, pos.z));
        if keep {
            let live = slots(other).expect("same-family owner missing on replay");
            assert_eq!(
                live.slots[5],
                crate::crafter::tests::stack(child, "emerald", kept_count)
            );
        } else if let Some(stack) = &replacement {
            let slots = &slots(other).expect("new inventory missing on replay").slots;
            assert_eq!(slots[7], *stack);
            assert!(slots[5].is_empty());
        } else {
            let retired = slots(other).map(|c| c.slots[5].count);
            assert!(
                slots(other).is_none_or(|c| c.slots.iter().all(mc_data::ItemStack::is_empty)),
                "retired slots returned on WAL replay: {retired:?}"
            );
        }
        assert_eq!(slots(chest).unwrap().slots[26].count, 19);
        None
    } else {
        Some(batch)
    };
    let (work, received) = journal_work_channel();
    let (done, ack) = mpsc::channel();
    let (reply, result) = mpsc::channel();
    assert!(start_checkpoint_with_reply(
        &mut drill.state,
        &work,
        &done,
        tick,
        Some(reply)
    ));
    let JournalWork::Checkpoint(job) = received.try_recv().unwrap() else {
        panic!("expected checkpoint");
    };
    let regions = &job.dimensions[&dimension].regions;
    let written = regions.written();
    let mut frozen_chest = None;
    let mut frozen_target = None;
    regions
        .visit_native(|image| {
            if image.effective.pos == CHUNK {
                frozen_chest = Some(image.effective.chests.get(&chest) == base.chests.get(&chest));
                frozen_target = image.effective.chests.get(&other).map(|c| c.slots[5].count);
            }
            Ok(())
        })
        .unwrap();
    let child = &drill.state.other_dimensions[&dimension];
    assert!(child.world.overlay_is_empty());
    assert_eq!(
        child.world.stored_block_at(edit.x, edit.y, edit.z),
        Some(target)
    );
    let hydrated = child
        .block_entities
        .contains_key(&(chest.x, chest.y, chest.z));
    drill.dispatch_checkpoint(job, pending, None);
    let ack = ack.recv().unwrap();
    assert!(result.recv().unwrap());
    let committed = ack.as_ref().expect("durable checkpoint ACK");
    assert_eq!(committed.0, tick);
    assert_eq!(committed.4[&dimension].written, written);
    acknowledge_checkpoint(&mut drill.state, ack);
    assert_eq!(drill.manifest.tick, tick);
    assert_pruned(&config, tick);
    drop(drill);
    assert!(!crate::native_checkpoint::tests::store_open(&config));

    // Read the durable effective image directly, before any loader can
    // repair light in memory or create an empty chest from the block ID.
    let after = raw();
    if two_chests {
        assert_eq!(after.get_block(6, 80, 8), Some(BlockStateId(final_block)));
        if keep {
            let slot = &after.chests[&other].slots[5];
            assert_eq!(slot.item_id, base.chests[&other].slots[5].item_id);
            assert_eq!(slot.count, kept_count);
            assert_eq!(frozen_target, Some(kept_count));
        } else if let Some(stack) = &replacement {
            let slots = &after.chests[&other].slots;
            assert!(slots[5].is_empty());
            assert_eq!((slots[7].item_id, slots[7].count), (stack.item_id, 3));
        } else {
            let retired = after.chests.get(&other).map(|c| c.slots[5].count);
            assert!(
                after
                    .chests
                    .get(&other)
                    .is_none_or(|c| c.slots.iter().all(FurnaceSlot::is_empty)),
                "{case:?}: retired inventory returned: {retired:?}"
            );
        }
        if !keep {
            assert!(frozen_target.is_none_or(|count| count == 0));
        }
    }
    assert!(
        after.boundary_section_lights[1]
            .sky
            .as_ref()
            .is_none_or(LightSection::is_zero)
    );
    assert_eq!(after.get_block(6, 79, 8), Some(BlockStateId(target)));
    assert_eq!(after.get_block(2, 80, 8), Some(chest_id));
    let saved = after
        .chests
        .get(&chest)
        .expect("missing raw Nether chest after checkpoint");
    assert_eq!(
        saved, &base.chests[&chest],
        "every slot, item identity and count"
    );
    assert!(hydrated, "cold inventory never reached live storage");
    assert_eq!(frozen_chest, Some(true), "checkpoint froze the wrong slots");
}

#[test]
fn transfer_checkpoint_failure_sends_negative_ack_and_retains_replay_custody() {
    let directory = tempfile::tempdir().unwrap();
    let (mut drill, batch, before, after) = prepared_transfer(directory.path());
    let target_tick = batch.tick;
    let previous_checkpoint = drill.manifest.tick;
    let observe = Observe::new(directory.path());
    let (job, ack, reply) = drill.capture_checkpoint();
    FAIL_CHECKPOINT_AFTER_REGIONS
        .lock()
        .unwrap()
        .push(directory.path().to_path_buf());
    drill.dispatch_checkpoint(job, Some(batch), None);
    assert!(
        ack.recv().unwrap().is_none(),
        "failed checkpoint cannot acknowledge captured revisions"
    );
    assert!(!reply.recv().unwrap());
    assert!(
        !FAIL_CHECKPOINT_AFTER_REGIONS
            .lock()
            .unwrap()
            .contains(&directory.path().to_path_buf()),
        "the requested failure was actually consumed"
    );
    assert_eq!(
        *observe.events.lock(),
        [
            "wal_gated",
            "before_native_commit",
            "before_ack",
            "ack_none_sent"
        ]
    );
    assert_eq!(drill.manifest.tick, previous_checkpoint);
    assert_eq!(
        drill.native_layout(),
        before,
        "failed checkpoint retained the complete old native placement"
    );
    assert!(
        batch_path(&drill.config, target_tick).exists(),
        "failed checkpoint must not prune the item transfer"
    );
    drop(observe);
    let recovered = drill.crash();
    assert_eq!(recovered.state.tick, target_tick);
    assert_eq!(
        recovered.layout(),
        after,
        "retained WAL recovers the COMPLETE transferred placement"
    );
    assert_new_checkpoint_then_recovery(recovered, &after);
}

#[test]
fn transfer_checkpoint_without_wal_coverage_refuses_ack_and_keeps_previous_transfer() {
    let directory = tempfile::tempdir().unwrap();
    let (mut drill, take, native_before, after_take) = prepared_transfer(directory.path());
    let take_tick = take.tick;
    drill.append(&take).unwrap();
    // Now request a real inverse transfer, but do not publish its tick. The
    // checkpoint must refuse the gap, retaining the earlier item-bearing WAL.
    let (missing, _) = inverse_transfer(&mut drill, &after_take);
    assert_eq!(missing.tick, take_tick + 1);
    let observe = Observe::new(directory.path());
    let (job, ack, reply) = drill.capture_checkpoint();
    let previous_checkpoint = drill.manifest.tick;
    drill.dispatch_checkpoint(job, None, None);
    assert!(ack.recv().unwrap().is_none());
    assert!(!reply.recv().unwrap());
    assert_eq!(
        *observe.events.lock(),
        ["gate_refused", "before_ack", "ack_none_sent"]
    );
    assert_eq!(drill.manifest.tick, previous_checkpoint);
    assert_eq!(drill.native_layout(), native_before);
    assert!(
        batch_path(&drill.config, take_tick).exists(),
        "the gate refusal cannot prune the PREVIOUS durable transfer"
    );
    assert!(!batch_path(&drill.config, missing.tick).exists());
    drop(observe);
    let recovered = drill.crash();
    assert_eq!(recovered.state.tick, take_tick);
    assert_eq!(
        recovered.layout(),
        after_take,
        "refused inverse transfer must not be smuggled into a checkpoint"
    );
    assert_new_checkpoint_then_recovery(recovered, &after_take);
}

#[test]
fn successful_transfer_checkpoint_acknowledges_and_prunes_only_covered_wal() {
    let directory = tempfile::tempdir().unwrap();
    let (mut drill, batch, _, after) = prepared_transfer(directory.path());
    let target_tick = batch.tick;
    let observe = Observe::new(directory.path());
    let (job, ack, reply) = drill.capture_checkpoint();
    let (tail, after_tail) = inverse_transfer(&mut drill, &after);
    let tail_tick = tail.tick;
    assert_eq!(tail_tick, target_tick + 1);
    let config = drill.config.clone();
    let previous_checkpoint = drill.manifest.tick;
    drill = std::thread::scope(|scope| {
        let (tail_ack, tail_received) = mpsc::channel();
        let tail_received = parking_lot::Mutex::new(tail_received);
        let (entered, before_commit) = mpsc::channel();
        // Own the release sender INSIDE this scope. An assertion failure drops
        // it before scope joins, waking the worker instead of stranding it.
        let (release, resume) = mpsc::channel();
        let resume = parking_lot::Mutex::new(resume);
        CHECKPOINT_STAGE_OBSERVERS.lock().push((
            config.world_dir.clone(),
            Box::new(move |stage| {
                if stage == "before_native_commit" {
                    assert_eq!(tail_received.lock().recv().unwrap(), tail_tick);
                    entered.send(tail_tick).unwrap();
                    resume.lock().recv().expect("pre-commit probe released");
                }
            }),
        ));
        let worker = scope.spawn(move || {
            drill.dispatch_checkpoint(job, Some(batch), Some((tail, tail_ack)));
            drill
        });
        assert_eq!(before_commit.recv().unwrap(), tail_tick);
        assert!(
            matches!(ack.try_recv(), Err(mpsc::TryRecvError::Empty)),
            "no ACK before the native commit"
        );
        assert!(
            matches!(reply.try_recv(), Err(mpsc::TryRecvError::Empty)),
            "no positive save reply before the native commit"
        );
        assert_eq!(read_manifest(&config).unwrap().tick, previous_checkpoint);
        assert!(
            batch_path(&config, target_tick).exists(),
            "captured transfer cannot be pruned before commit"
        );
        assert!(
            batch_path(&config, tail_tick).exists(),
            "newer transfer was actually append-ACKed"
        );
        release.send(()).unwrap();
        worker.join().unwrap()
    });
    let ack = ack.recv().unwrap();
    assert_eq!(ack.as_ref().map(|ack| ack.0), Some(target_tick));
    assert!(reply.recv().unwrap());
    assert_eq!(
        *observe.events.lock(),
        [
            "wal_gated",
            "before_native_commit",
            "native_committed",
            "before_ack",
            "ack_some_sent",
            "pruned"
        ]
    );
    assert_eq!(drill.manifest.tick, target_tick);
    assert_eq!(drill.native_layout(), after);
    assert!(!batch_path(&drill.config, target_tick).exists());
    assert!(
        batch_path(&drill.config, tail_tick).exists(),
        "newer inverse-transfer WAL is not covered by this checkpoint"
    );
    acknowledge_checkpoint(&mut drill.state, ack);
    drop(observe);
    // Apply the older capture's ACK to the LIVE newer state, not a recovered
    // state with newly seeded dirty marks. The next checkpoint must preserve
    // the inverse transfer even after that stale ACK, before any restart.
    drill.writer = Some(
        JournalWriter::open_recovered_test(&drill.config.world_dir, 1, target_tick, tail_tick)
            .unwrap(),
    );
    drill.checkpoint();
    assert_eq!(drill.manifest.tick, tail_tick);
    assert_eq!(drill.native_layout(), after_tail);
    assert_pruned(&drill.config, tail_tick);
    let recovered = drill.crash();
    assert_eq!(recovered.state.tick, tail_tick);
    assert_eq!(
        recovered.layout(),
        after_tail,
        "new native placement plus the complete newer inverse-transfer tail"
    );
    assert_new_checkpoint_then_recovery(recovered, &after_tail);
}

#[test]
fn abrupt_stop_at_core_checkpoint_boundaries_keeps_whole_item_placement() {
    const CHILD: &str = "KRASNOKAMEN_ITEM_CHECKPOINT_DRILL_PATH";
    const STAGES: [&str; 6] = [
        "wal_gated",
        "before_native_commit",
        "native_committed",
        "before_ack",
        "ack_some_sent",
        "pruned",
    ];
    if let Some(path) = std::env::var_os(CHILD) {
        let path = PathBuf::from(path);
        let stage = std::env::var("KRASNOKAMEN_ITEM_CHECKPOINT_DRILL_STAGE").unwrap();
        let stop = STAGES
            .into_iter()
            .find(|candidate| *candidate == stage)
            .unwrap();
        let mut config = CoreConfig::new(path.clone(), 42);
        config.view_distance = 0;
        config.simulation_distance = 0;
        let mut drill = Drill::open(config);
        let (id, _, _) = drill.open_chest().unwrap();
        drill.checkpoint();
        let before = drill.layout();
        let menu = drill.state.players[&id].open.as_ref().unwrap();
        let click = PlayerInput::ContainerClick {
            connection: ConnectionId(1),
            window: menu.window,
            state_id: menu.state_id,
            slot: 0,
            button: 0,
            mode: ClickMode::QuickMove,
        };
        let batch = drill.capture_tick(&[click]);
        assert_operation(0, Some("durable-0"), &before, &drill.layout());
        let (job, _ack, _reply) = drill.capture_checkpoint();
        let log_path = path.join("checkpoint-stage-receipt");
        CHECKPOINT_STAGE_OBSERVERS.lock().push((
            path.clone(),
            Box::new(move |stage| {
                let mut file = std::fs::OpenOptions::new()
                    .create(true)
                    .append(true)
                    .open(&log_path)
                    .unwrap();
                writeln!(file, "{stage}").unwrap();
                file.sync_all().unwrap();
                if stage == stop {
                    std::process::exit(39);
                }
            }),
        ));
        drill.dispatch_checkpoint(job, Some(batch), None);
        panic!("checkpoint stop hook not reached");
    }
    let mut actual_stops = 0;
    for (stop_index, stage) in STAGES.into_iter().enumerate() {
        let directory = tempfile::tempdir().unwrap();
        let (drill, _, before, after) = prepared_transfer(directory.path());
        let config = drill.config.clone();
        drop(drill);
        let status = std::process::Command::new(std::env::current_exe().unwrap())
            .args(["--exact", "core::native_checkpoint_crash_tests::persistence_drills::checkpoint_pipeline::abrupt_stop_at_core_checkpoint_boundaries_keeps_whole_item_placement", "--nocapture"])
            .env(CHILD, directory.path()).env("KRASNOKAMEN_ITEM_CHECKPOINT_DRILL_STAGE", stage).status().unwrap();
        assert_eq!(status.code(), Some(39), "{stage}");
        actual_stops += 1;
        let receipt =
            std::fs::read_to_string(directory.path().join("checkpoint-stage-receipt")).unwrap();
        assert_eq!(
            receipt.lines().collect::<Vec<_>>(),
            STAGES[..=stop_index],
            "only ACTUALLY reached gate/commit/ACK/prune stages count"
        );
        let mut recovered = Drill::open(config);
        recovered.hydrate();
        let committed = stop_index >= 2;
        assert_eq!(
            &recovered.native_layout(),
            if committed { &after } else { &before },
            "{stage}: native checkpoint is wholly old or new"
        );
        assert_eq!(
            recovered.layout(),
            after,
            "{stage}: native plus retained WAL is the whole real transfer"
        );
        if stage == "pruned" {
            assert_pruned(&recovered.config, recovered.manifest.tick);
            assert_eq!(recovered.state.tick, recovered.manifest.tick);
        } else {
            assert!(
                batch_path(&recovered.config, recovered.state.tick).exists(),
                "{stage}: WAL cannot disappear before pruning"
            );
        }
        assert_new_checkpoint_then_recovery(recovered, &after);
    }
    assert_eq!(actual_stops, STAGES.len());
}
