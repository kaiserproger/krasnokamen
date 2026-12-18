//! Decode the actual world FIFO, including suffix refusal and a same-level forget.
use super::*;
use mc_data::entity_data_value::EntityDataValue;
use mc_protocol::packets::play::{ClientboundSetEntityLeash, ClientboundSetPassengers};

const ORIGIN: [f64; 3] = [3.0, 64.0, 8.0];
const MODEL: &str = "carriages:wagon_body";

fn kind(name: &str) -> u32 {
    mc_data::entity_types::entity_type_contract_26_1_2_by_name(name)
        .unwrap()
        .protocol_id
}

fn wagon() -> EntityView {
    let mut vehicle = entity(42, ORIGIN);
    vehicle.uuid = uuid::Uuid::from_u128(42);
    vehicle.type_id = kind("minecraft:interaction");
    vehicle.appearance = Arc::new(EntityAppearance {
        wagon: true,
        extra: vec![
            (8, EntityDataValue::Float(2.0)),
            (9, EntityDataValue::Float(1.4)),
            (10, EntityDataValue::Boolean(true)),
        ],
        ..Default::default()
    });
    vehicle
}

fn decode<P: Packet>(packets: &[PlannedPacket]) -> Vec<P> {
    packets
        .iter()
        .filter(|p| p.id == P::ID)
        .map(|p| {
            assert!(!p.reliable);
            P::decode(&mut body_of(p)).unwrap()
        })
        .collect()
}

fn body(packets: &[PlannedPacket]) -> AddEntity {
    let mut displays = decode::<AddEntity>(packets)
        .into_iter()
        .filter(|p| p.entity_type_id == kind("minecraft:item_display") as i32);
    let display = displays.next().expect("wagon display spawn");
    assert!(displays.next().is_none(), "duplicate wagon display");
    display
}

fn removed_pair(packets: &[PlannedPacket], display: i32) -> usize {
    let index = packets
        .iter()
        .position(|p| p.id == RemoveEntities::ID)
        .expect("paired removal");
    let removed = decode::<RemoveEntities>(&packets[index..=index]);
    assert_eq!(removed[0].entity_ids, [42, display]);
    index
}

#[test]
fn only_a_confirmed_body_model_exposes_the_wagon_and_not_a_paper_or_invisible_target() {
    let cache = ChunkPacketCache::new();
    let mut plain = entity(43, [4.0, 64.0, 8.0]);
    plain.type_id = kind("minecraft:interaction");
    let out = output(
        vec![chunk_at(0, 0)],
        vec![wagon(), plain],
        ChangeSet::default(),
    );
    for (conn, models) in [(9_074_001, &[][..]), (9_074_002, &["carriages:wagon"][..])] {
        let mut viewer = viewer_at(conn, ORIGIN);
        if !models.is_empty() {
            crate::vanilla_items::mark_loaded(viewer.connection, models);
        }
        let sent = plan_viewer(&out, &mut viewer, 1, &cache);
        crate::vanilla_items::unmark(viewer.connection);
        let ids: Vec<_> = decode::<AddEntity>(&sent)
            .into_iter()
            .map(|add| add.entity_id)
            .collect();
        assert_eq!(ids, [43], "ordinary interactions must remain visible");
    }
}

#[test]
fn wagon_and_live_cargo_have_independent_wire_identities_and_no_mount() {
    let mut viewer = viewer_at(9_074_003, ORIGIN);
    crate::vanilla_items::mark_loaded(viewer.connection, &[MODEL]);
    let label = viewer.labels.alloc().unwrap();
    let mut vehicle = wagon();
    vehicle.yaw = 90.0;
    Arc::make_mut(&mut vehicle.appearance).leash_holder = Some(EntityId(44));
    let mut cow = entity(43, [3.0, 64.7, 8.0]);
    cow.uuid = uuid::Uuid::from_u128(43);
    cow.type_id = kind("minecraft:cow");
    let mut draft = entity(44, [0.65, 64.0, 8.0]);
    draft.uuid = uuid::Uuid::from_u128(44);
    draft.type_id = kind("minecraft:donkey");
    let out = output(
        vec![chunk_at(0, 0)],
        vec![vehicle, cow, draft],
        ChangeSet::default(),
    );
    let sent = plan_viewer(&out, &mut viewer, 1, &ChunkPacketCache::new());
    crate::vanilla_items::unmark(viewer.connection);
    let adds = decode::<AddEntity>(&sent);
    let hit = adds.iter().find(|p| p.entity_id == 42).unwrap();
    assert_eq!(hit.entity_type_id, kind("minecraft:interaction") as i32);
    assert_eq!(hit.uuid, uuid::Uuid::from_u128(42));
    let display = body(&sent);
    assert!(display.entity_id < 0 && display.entity_id != label);
    assert_ne!(display.uuid, hit.uuid);
    assert_eq!([display.x, display.y, display.z], ORIGIN);
    assert_eq!((display.yaw, display.pitch), (90.0, 0.0));
    assert!(adds.iter().any(|p| p.entity_id == 43 && p.y == 64.7));
    assert!(decode::<ClientboundSetPassengers>(&sent).is_empty());
    let links = decode::<ClientboundSetEntityLeash>(&sent);
    assert_eq!(
        (links[0].source_entity_id, links[0].holder_entity_id),
        (42, Some(44))
    );
    let data = decode::<ClientboundSetEntityData>(&sent);
    let hitbox = &data.iter().find(|p| p.entity_id == 42).unwrap().values;
    for value in [
        WireEntityDataValue::Float {
            index: 8,
            value: 2.0,
        },
        WireEntityDataValue::Float {
            index: 9,
            value: 1.4,
        },
        WireEntityDataValue::Boolean {
            index: 10,
            value: true,
        },
    ] {
        assert!(hitbox.contains(&value));
    }
    let model = &data
        .iter()
        .find(|p| p.entity_id == display.entity_id)
        .unwrap()
        .values;
    let paper = mc_data::items::krasnokamen_required_items()
        .id_of(&mc_data::Identifier::parse("minecraft:paper").unwrap())
        .unwrap();
    assert!(
        model.contains(&WireEntityDataValue::ItemStack {
            index: 23,
            stack: mc_data::ItemStack::new(paper, 1)
                .with_item_model(mc_data::Identifier::parse(MODEL).unwrap()),
        })
    );
    assert!(model.contains(&WireEntityDataValue::Byte {
        index: 24,
        value: 8
    }));
}

#[test]
fn live_passenger_follows_each_wagon_delta_without_waiting_for_cow_cadence() {
    use mc_protocol::packets::play::MoveEntityPos;
    let mut viewer = viewer_at(9_074_006, ORIGIN);
    crate::vanilla_items::mark_loaded(viewer.connection, &[MODEL]);
    let cache = ChunkPacketCache::new();
    let mut vehicle = wagon();
    let mut cow = entity(43, [3.0, 64.7, 8.0]);
    cow.type_id = kind("minecraft:cow");
    cow.uuid = uuid::Uuid::from_u128(43);
    Arc::make_mut(&mut cow.appearance).wagon_passenger = true;
    let mut out = output(
        vec![chunk_at(0, 0)],
        vec![vehicle.clone(), cow.clone()],
        ChangeSet::default(),
    );
    let sent = plan_viewer(&out, &mut viewer, 1, &cache);
    let display = body(&sent).entity_id;
    for _ in 0..4 {
        vehicle.position[2] += 0.5;
        cow.position[2] += 0.5;
        let snapshot = Arc::get_mut(&mut out.snapshot).unwrap();
        snapshot.tick += 1;
        snapshot.entities = vec![vehicle.clone(), cow.clone()].into();
        let packets = plan_viewer(&out, &mut viewer, 1, &cache);
        let mut moved: Vec<_> = decode::<MoveEntityPos>(&packets)
            .into_iter()
            .map(|p| (p.entity_id, p.delta_z))
            .collect();
        moved.sort_unstable();
        assert_eq!(moved, [(display, 2048), (42, 2048), (43, 2048)]);
    }
    crate::vanilla_items::unmark(viewer.connection);
}
#[test]
fn replacing_a_wagon_with_a_plain_interaction_retires_even_a_refused_body_removal() {
    let cache = ChunkPacketCache::new();
    let mut viewer = viewer_at(9_074_005, ORIGIN);
    crate::vanilla_items::mark_loaded(viewer.connection, &[MODEL]);
    let mut out = output(vec![chunk_at(0, 0)], vec![wagon()], ChangeSet::default());
    let first = body(&plan_viewer(&out, &mut viewer, 1, &cache));
    let mut plain = wagon();
    plain.appearance = Arc::default();
    Arc::get_mut(&mut out.snapshot).unwrap().entities = vec![plain].into();
    let replacement = plan_viewer(&out, &mut viewer, 1, &cache);
    viewer.world_frame_unsent(removed_pair(&replacement, first.entity_id));
    let repaired = plan_viewer(&out, &mut viewer, 1, &cache);
    removed_pair(&repaired, first.entity_id);
    let adds = decode::<AddEntity>(&repaired);
    assert_eq!(adds.len(), 1);
    assert_eq!(adds[0].entity_id, 42);

    Arc::get_mut(&mut out.snapshot).unwrap().entities = Vec::new().into();
    let gone = plan_viewer(&out, &mut viewer, 1, &cache);
    crate::vanilla_items::unmark(viewer.connection);
    assert_eq!(decode::<RemoveEntities>(&gone)[0].entity_ids, [42]);
}

#[test]
fn wagon_pairs_credit_motion_repair_unload_and_reentry() {
    let cache = ChunkPacketCache::new();
    let mut viewer = viewer_at(9_074_004, ORIGIN);
    crate::vanilla_items::mark_loaded(viewer.connection, &[MODEL]);
    let mut out = output(vec![chunk_at(0, 0)], vec![], ChangeSet::default());
    plan_viewer(&out, &mut viewer, 1, &cache);
    let mut vehicle = wagon();
    Arc::get_mut(&mut out.snapshot).unwrap().entities = vec![vehicle.clone()].into();
    viewer.world_credit = 3;
    let deferred = plan_viewer(&out, &mut viewer, 1, &cache);
    assert!(decode::<AddEntity>(&deferred).is_empty(), "no half-pair");
    viewer.world_credit = 4;
    let spawn = plan_viewer(&out, &mut viewer, 1, &cache);
    let first = body(&spawn);
    let display = first.entity_id;
    let refused = spawn
        .iter()
        .position(|p| {
            p.id == ClientboundSetEntityData::ID
                && ClientboundSetEntityData::decode(&mut body_of(p))
                    .unwrap()
                    .entity_id
                    == display
        })
        .unwrap();
    viewer.world_frame_unsent(refused);
    viewer.world_credit = usize::MAX;
    let repair = plan_viewer(&out, &mut viewer, 1, &cache);
    let remove = removed_pair(&repair, display);
    assert!(remove < repair.iter().position(|p| p.id == AddEntity::ID).unwrap());
    assert_eq!(body(&repair).entity_id, display);

    vehicle.position[0] += 0.5;
    vehicle.yaw = 90.0;
    Arc::get_mut(&mut out.snapshot).unwrap().entities = vec![vehicle.clone()].into();
    viewer.world_credit = 1;
    let blocked = plan_viewer(&out, &mut viewer, 1, &cache);
    assert!(decode::<MoveEntityPosRot>(&blocked).is_empty());
    viewer.world_credit = 2;
    let moved = plan_viewer(&out, &mut viewer, 1, &cache);
    let deltas: Vec<_> = decode::<MoveEntityPosRot>(&moved)
        .into_iter()
        .map(|p| (p.entity_id, p.delta_x, p.yaw))
        .collect();
    assert_eq!(deltas, [(42, 2048, 64), (display, 2048, 64)]);

    vehicle.position[0] = 13.0;
    Arc::get_mut(&mut out.snapshot).unwrap().entities = vec![vehicle].into();
    let synced = plan_viewer(&out, &mut viewer, 1, &cache);
    let endpoints: Vec<_> = decode::<EntityPositionSync>(&synced)
        .into_iter()
        .map(|p| (p.entity_id, p.position.x, p.yaw))
        .collect();
    assert_eq!(endpoints, [(42, 13.0, 90.0), (display, 13.0, 90.0)]);
    viewer.world_frame_unsent(
        synced
            .iter()
            .rposition(|p| p.id == EntityPositionSync::ID)
            .unwrap(),
    );

    // The viewer leaves before the rejected movement can be repaired, then
    // the removal itself is rejected. Both stale ids must be retried.
    viewer.world_credit = usize::MAX;
    viewer.position = [160.0, 64.0, 160.0];
    let leaving = plan_viewer(&out, &mut viewer, 1, &cache);
    viewer.world_frame_unsent(removed_pair(&leaving, display));
    let retry = plan_viewer(&out, &mut viewer, 1, &cache);
    removed_pair(&retry, display);
    viewer.position = ORIGIN;
    let back = plan_viewer(&out, &mut viewer, 1, &cache);
    let restored = body(&back);
    assert_ne!(restored.entity_id, display);
    assert_eq!(restored.uuid, first.uuid);
    assert_eq!((restored.x, restored.yaw), (13.0, 90.0));
    viewer.forget_all = true;
    let reset = plan_viewer(&out, &mut viewer, 1, &cache);
    removed_pair(&reset, restored.entity_id);
    assert_eq!(body(&reset).uuid, first.uuid);
    crate::vanilla_items::unmark(viewer.connection);
}
