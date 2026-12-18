//! Observer selection and interest-walk witnesses: repeated per-viewer
//! lookups, collective majority bridging, and identity replacement.
use super::*;
use crate::fanout::{AddressedPacket, Priority};
use crate::plan::entity_interest::walk_probes;
use crate::plan::{ChunkPacketCache, PlanRegistries, PublicationHistory};
use mc_core::entities::{ColdFields, EntityKind, EntityStore};
use mc_domain::{ConnectionId, EntityId};
use std::sync::Arc;

fn display_type() -> u32 {
    mc_data::entity_types::entity_type_contract_26_1_2_by_name("minecraft:block_display")
        .expect("display contract")
        .protocol_id
}

fn cold(pos: [f64; 3]) -> ColdFields {
    ColdFields {
        pos,
        vel: [0.0; 3],
        yaw: 0.0,
        pitch: 0.0,
        ground: true,
        health: 20.0,
        breed_cooldown: 0,
        pickup_delay: 0,
        item: None,
        appearance: Arc::new(EntityAppearance::default()),
        movement: mc_blueprint::MovementClass::Walker,
        half_width: 0.45,
        height: 1.4,
        speed: 0.1,
        attack_damage: 1.0,
        sight_range: 16.0,
        attack_reach: 1.0,
    }
}

fn store_output(store: &mut EntityStore, tick: u64) -> TickOutput {
    let mut out = output(vec![], vec![], ChangeSet::default());
    let snapshot = Arc::get_mut(&mut out.snapshot).expect("sole snapshot");
    snapshot.tick = tick;
    snapshot.entities = store.views();
    out
}

fn walk_viewer(connection: u64) -> ViewerState {
    let mut viewer = viewer_at(connection, [8.0, 64.0, 8.0]);
    viewer.dimension = mc_core::dimensions::Dimension::Overworld;
    for x in -1..=1 {
        for z in -1..=1 {
            viewer.loaded_chunks.insert((x, z), 0);
        }
    }
    viewer
}

fn plan_walk(
    out: &TickOutput,
    viewer: &mut ViewerState,
    index: &TickPlanIndex,
    credit: usize,
) -> Vec<PlannedPacket> {
    let mut scratch = PlanScratch::default();
    let mut packets = Vec::new();
    let mut credit = WorldCredit::frames(credit);
    plan_entities(
        &out.snapshot,
        viewer,
        1,
        &mut scratch,
        index,
        &mut packets,
        &mut credit,
    );
    packets
}

fn planned_wire(packets: &[PlannedPacket]) -> Vec<(i32, bytes::Bytes)> {
    packets
        .iter()
        .map(|packet| (packet.id, body_of(packet)))
        .collect()
}

fn removed_ids(packets: &[PlannedPacket]) -> Vec<i32> {
    packets
        .iter()
        .filter(|packet| packet.id == RemoveEntities::ID)
        .flat_map(|packet| {
            RemoveEntities::decode(&mut body_of(packet))
                .expect("remove packet decodes")
                .entity_ids
        })
        .collect()
}

fn added_entities(packets: &[PlannedPacket]) -> Vec<(i32, uuid::Uuid)> {
    packets
        .iter()
        .filter(|packet| packet.id == AddEntity::ID)
        .map(|packet| {
            let added = AddEntity::decode(&mut body_of(packet)).expect("add packet decodes");
            (added.entity_id, added.uuid)
        })
        .collect()
}

fn frames(packets: &[AddressedPacket], connection: ConnectionId) -> Vec<(Priority, bytes::Bytes)> {
    packets
        .iter()
        .filter(|packet| packet.connection == connection)
        .map(|packet| (packet.priority, packet.data.clone()))
        .collect()
}

fn tracked_ids(viewer: &ViewerState) -> Vec<i32> {
    let mut ids: Vec<i32> = viewer.tracked_entities.keys().map(|id| id.0).collect();
    ids.sort_unstable();
    ids
}

fn registries_fixture() -> (
    mc_data::Registry,
    mc_world::BlockRegistry,
    mc_data::items::ItemRegistry,
    mc_data::block_entity_types::BlockEntityTypeRegistry,
) {
    (
        crate::chunks::test_biome_registry(&["minecraft:plains"]),
        mc_world::BlockRegistry::from_report(&mc_data::blocks::krasnokamen_required_blocks_report())
            .expect("blocks build"),
        mc_data::items::krasnokamen_required_items(),
        mc_data::block_entity_types::krasnokamen_required_block_entity_types(),
    )
}

#[test]
fn incremental_walk_probes_every_held_and_loaded_chunk_for_moved_removed_and_reinserted_rows() {
    let type_id = display_type();
    let kind = || EntityKind::Mob { type_id };
    let mut store = EntityStore::default();
    let first = store.spawn(
        EntityId(10),
        uuid::Uuid::from_u128(10),
        kind(),
        cold([15.0, 64.0, 8.0]),
    );
    let second = store.spawn(
        EntityId(11),
        uuid::Uuid::from_u128(11),
        kind(),
        cold([4.0, 64.0, 4.0]),
    );
    let moved = store.spawn(
        EntityId(13),
        uuid::Uuid::from_u128(13),
        kind(),
        cold([20.0, 64.0, 8.0]),
    );
    let removed = store.spawn(
        EntityId(12),
        uuid::Uuid::from_u128(12),
        kind(),
        cold([8.0, 64.0, 24.0]),
    );

    let out0 = store_output(&mut store, 1);
    let mut incremental = walk_viewer(1);
    let mut reference = walk_viewer(2);
    walk_probes::reset();
    let packets0 = plan_walk(&out0, &mut incremental, &TickPlanIndex::new(&out0), 128);
    let probes0 = walk_probes::take();
    let _ = plan_walk(&out0, &mut reference, &TickPlanIndex::new(&out0), 128);
    assert_eq!(incremental.rescans, 1);
    assert_eq!(reference.rescans, 1);
    assert_eq!(tracked_ids(&incremental), vec![10, 11, 12, 13]);
    assert_eq!(
        probes0,
        walk_probes::Probes {
            held_chunks: 0,
            delta_chunks: 0,
            seed_rows: 0,
            collect_chunks: 9,
            collect_rows: 4,
        }
    );
    assert!(added_entities(&packets0).iter().any(|&(id, _)| id == 12));

    store.set_pos(first, [-8.0, 64.0, 8.0]);
    store.set_pos(second, [5.0, 64.0, 4.0]);
    store.remove(removed);
    store.spawn(
        EntityId(14),
        uuid::Uuid::from_u128(14),
        kind(),
        cold([8.0, 64.0, 20.0]),
    );
    let out1 = store_output(&mut store, 2);
    let index1 = TickPlanIndex::with_previous(&out1, incremental.previous_entities());
    walk_probes::reset();
    let packets1 = plan_walk(&out1, &mut incremental, &index1, 128);
    let probes1 = walk_probes::take();
    let ref_index1 = TickPlanIndex::with_previous(&out1, reference.previous_entities());
    let ref_packets1 = plan_walk(&out1, &mut reference, &ref_index1, 128);
    assert_eq!(incremental.rescans, 1);
    assert_eq!(
        probes1,
        walk_probes::Probes {
            held_chunks: 9,
            delta_chunks: 9,
            seed_rows: 4,
            collect_chunks: 0,
            collect_rows: 0,
        },
        "one changed row still probes every held and loaded chunk for every viewer"
    );
    assert_eq!(
        planned_wire(&packets1),
        planned_wire(&ref_packets1),
        "equal viewers must keep canonical order across moved, removed and new rows"
    );
    assert!(removed_ids(&packets1).contains(&12));
    assert!(
        added_entities(&packets1)
            .iter()
            .any(|&(id, uuid)| id == 14 && uuid == uuid::Uuid::from_u128(14))
    );
    assert!(!added_entities(&packets1).iter().any(|&(id, _)| id == 12));

    store.set_pos(first, [12.0, 64.0, 8.0]);
    store.set_pos(moved, [18.0, 64.0, 8.0]);
    store.spawn(
        EntityId(12),
        uuid::Uuid::from_u128(1200),
        kind(),
        cold([20.0, 64.0, 12.0]),
    );
    let out2 = store_output(&mut store, 3);
    let index2 = TickPlanIndex::with_previous(&out2, incremental.previous_entities());
    walk_probes::reset();
    let packets2 = plan_walk(&out2, &mut incremental, &index2, 128);
    let probes2 = walk_probes::take();
    let ref_packets2 = plan_walk(&out2, &mut reference, &TickPlanIndex::new(&out2), 128);
    assert_eq!(incremental.rescans, 1);
    assert_eq!(reference.rescans, 2, "the reference really rescanned");
    assert_eq!(
        probes2,
        walk_probes::Probes {
            held_chunks: 9,
            delta_chunks: 9,
            seed_rows: 0,
            collect_chunks: 0,
            collect_rows: 0,
        }
    );
    assert_eq!(
        planned_wire(&packets2),
        planned_wire(&ref_packets2),
        "incremental moved/removed/reinserted rows must match a full rescan in order"
    );
    assert!(!removed_ids(&packets2).contains(&12));
    assert!(
        added_entities(&packets2)
            .iter()
            .any(|&(id, uuid)| id == 12 && uuid == uuid::Uuid::from_u128(1200))
    );
}

#[test]
fn collective_fanout_bridges_the_majority_base_and_keeps_equal_visibility_order() {
    let (biomes, blocks, items, block_entity_types) = registries_fixture();
    let registries = PlanRegistries {
        biomes: &biomes,
        blocks: &blocks,
        items: &items,
        block_entity_types: &block_entity_types,
    };
    let type_id = display_type();
    let kind = || EntityKind::Mob { type_id };
    let mut store = EntityStore::default();
    let first = store.spawn(
        EntityId(100),
        uuid::Uuid::from_u128(100),
        kind(),
        cold([12.0, 64.0, 8.0]),
    );
    let removed = store.spawn(
        EntityId(101),
        uuid::Uuid::from_u128(101),
        kind(),
        cold([4.0, 64.0, 4.0]),
    );
    let moved = store.spawn(
        EntityId(103),
        uuid::Uuid::from_u128(103),
        kind(),
        cold([20.0, 64.0, 8.0]),
    );
    let gone = store.spawn(
        EntityId(102),
        uuid::Uuid::from_u128(102),
        kind(),
        cold([8.0, 64.0, 24.0]),
    );

    let mut history = PublicationHistory::new(8);
    let one = store_output(&mut store, 1);
    history.record(&one);

    store.set_pos(first, [-8.0, 64.0, 8.0]);
    store.remove(gone);
    let e104 = store.spawn(
        EntityId(104),
        uuid::Uuid::from_u128(104),
        kind(),
        cold([8.0, 64.0, 20.0]),
    );
    let two = store_output(&mut store, 2);
    history.record(&two);

    store.set_pos(first, [12.0, 64.0, 8.0]);
    store.set_pos(removed, [5.0, 64.0, 4.0]);
    store.spawn(
        EntityId(105),
        uuid::Uuid::from_u128(105),
        kind(),
        cold([20.0, 64.0, 12.0]),
    );
    let three = store_output(&mut store, 3);
    history.record(&three);

    store.set_pos(first, [11.0, 64.0, 8.0]);
    store.set_pos(moved, [5.0, 64.0, 8.0]);
    store.set_pos(e104, [8.0, 64.0, 22.0]);
    store.remove(removed);
    let four = store_output(&mut store, 4);
    history.record(&four);
    assert_ne!(
        one.snapshot.entities.revision(),
        four.snapshot.entities.base_revision()
    );
    assert_ne!(
        two.snapshot.entities.revision(),
        four.snapshot.entities.base_revision()
    );

    let plan = |out: &TickOutput,
                viewer: &mut ViewerState,
                cache: &mut ChunkPacketCache,
                history: Option<&PublicationHistory>| {
        crate::fanout::publish_with_registries_chain(
            out,
            std::iter::once(&mut *viewer),
            1,
            &registries,
            cache,
            history,
        )
    };

    let mut majority_a = walk_viewer(11);
    plan(&one, &mut majority_a, &mut ChunkPacketCache::new(), None);
    let mut majority_b = walk_viewer(12);
    plan(&one, &mut majority_b, &mut ChunkPacketCache::new(), None);
    let mut minority = walk_viewer(13);
    plan(&two, &mut minority, &mut ChunkPacketCache::new(), None);
    let mut reference_majority = walk_viewer(21);
    plan(
        &one,
        &mut reference_majority,
        &mut ChunkPacketCache::new(),
        None,
    );
    let mut reference_minority = walk_viewer(22);
    plan(
        &two,
        &mut reference_minority,
        &mut ChunkPacketCache::new(),
        None,
    );
    assert_eq!(
        [
            majority_a.rescans,
            majority_b.rescans,
            minority.rescans,
            reference_majority.rescans,
            reference_minority.rescans,
        ],
        [1, 1, 1, 1, 1]
    );

    let mut all = [majority_a, majority_b, minority];
    let mut cache = ChunkPacketCache::new();
    let packets = crate::fanout::publish_with_registries_chain(
        &four,
        all.iter_mut(),
        1,
        &registries,
        &mut cache,
        Some(&history),
    );
    assert_eq!(all[0].rescans, 1, "the majority base must be bridged");
    assert_eq!(all[1].rescans, 1, "the majority base must be bridged");
    assert_eq!(
        all[2].rescans, 2,
        "the minority base loses the collective bridge and rescans once"
    );

    let reference_majority_packets = plan(
        &four,
        &mut reference_majority,
        &mut ChunkPacketCache::new(),
        None,
    );
    let reference_minority_packets = plan(
        &four,
        &mut reference_minority,
        &mut ChunkPacketCache::new(),
        None,
    );
    assert_eq!(reference_majority.rescans, 2);
    assert_eq!(reference_minority.rescans, 2);
    assert_eq!(tracked_ids(&all[0]), tracked_ids(&reference_majority));
    assert_eq!(tracked_ids(&all[1]), tracked_ids(&reference_majority));
    assert_eq!(tracked_ids(&all[2]), tracked_ids(&reference_minority));
    let majority_frames = frames(&packets, ConnectionId(11));
    assert!(!majority_frames.is_empty());
    assert_eq!(
        majority_frames,
        frames(&packets, ConnectionId(12)),
        "equal-visibility bridged viewers receive identical ordered frames"
    );
    assert_eq!(
        majority_frames,
        frames(&reference_majority_packets, ConnectionId(21)),
        "the collective majority bridge matches its full-rescan reference"
    );
    assert_eq!(
        frames(&packets, ConnectionId(13)),
        frames(&reference_minority_packets, ConnectionId(22)),
        "the rescanned minority matches its own full-rescan reference"
    );
}

#[test]
fn a_reinserted_id_with_a_new_uuid_is_removed_before_its_replacement_is_added() {
    let type_id = display_type();
    let kind = || EntityKind::Mob { type_id };
    let mut store = EntityStore::default();
    let stale = store.spawn(
        EntityId(200),
        uuid::Uuid::from_u128(200),
        kind(),
        cold([12.0, 64.0, 8.0]),
    );
    let _other = store.spawn(
        EntityId(201),
        uuid::Uuid::from_u128(201),
        kind(),
        cold([4.0, 64.0, 4.0]),
    );
    let out0 = store_output(&mut store, 1);
    let mut viewer = walk_viewer(1);
    let packets0 = plan_walk(&out0, &mut viewer, &TickPlanIndex::new(&out0), 128);
    assert_eq!(tracked_ids(&viewer), vec![200, 201]);
    assert!(added_entities(&packets0).iter().any(|&(id, _)| id == 200));

    store.remove(stale);
    store.spawn(
        EntityId(200),
        uuid::Uuid::from_u128(2200),
        kind(),
        cold([10.0, 64.0, 8.0]),
    );
    let out1 = store_output(&mut store, 2);
    let index1 = TickPlanIndex::with_previous(&out1, viewer.previous_entities());
    let packets1 = plan_walk(&out1, &mut viewer, &index1, 128);
    let removed = removed_ids(&packets1);
    let added = added_entities(&packets1);
    assert_eq!(
        added
            .iter()
            .find(|(id, _)| *id == 200)
            .map(|(_, uuid)| *uuid),
        Some(uuid::Uuid::from_u128(2200)),
        "the replacement AddEntity must carry the new identity"
    );
    assert!(
        removed.contains(&200),
        "the old incarnation must be removed before the replacement"
    );
    let remove_at = packets1
        .iter()
        .position(|packet| packet.id == RemoveEntities::ID)
        .expect("remove frame");
    let add_at = packets1
        .iter()
        .position(|packet| packet.id == AddEntity::ID)
        .expect("add frame");
    assert!(remove_at < add_at);
    assert_eq!(tracked_ids(&viewer), vec![200, 201]);
}
