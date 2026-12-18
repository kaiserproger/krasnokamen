use super::*;
use mc_data::{Identifier, ItemStack};
use mc_protocol::packets::play::{
    ClientboundContainerSetContent, ClientboundContainerSetSlot, ClientboundSetCursorItem,
    ClientboundSetEntityData, ClientboundSetEntityEquipment, ClientboundSetPlayerInventory,
    EntityDataValue, EntityEquipment, EquipmentSlot, ITEM_ENTITY_DATA_ITEM_INDEX,
};

fn received<P: Packet>(viewer: ConnectionId, packet: &P) -> P {
    let mut body = Vec::new();
    encode(viewer, packet, &mut body).unwrap();
    let mut bytes = body.as_slice();
    let decoded = P::decode(&mut bytes).unwrap();
    assert!(bytes.is_empty(), "trailing bytes for packet {:#x}", P::ID);
    decoded
}

#[test]
fn simultaneous_viewers_get_their_own_models_in_slots_hands_and_metadata() {
    let first = ConnectionId(9_000_001);
    let second = ConnectionId(9_000_002);
    let plain = ConnectionId(9_000_003);
    let items = mc_data::items::krasnokamen_required_items();
    let carrier = |id, name| {
        ItemStack::new(items.id_of(&Identifier::parse(id).unwrap()).unwrap(), 1)
            .with_custom_name(name)
    };
    let stick = carrier("minecraft:stick", "Carriage harness");
    let paper = carrier("minecraft:paper", "Wooden wagon");
    let harness = stick
        .clone()
        .with_item_model(Identifier::parse("carriages:harness").unwrap());
    let wagon = paper
        .clone()
        .with_item_model(Identifier::parse("carriages:wagon").unwrap());
    let body = paper
        .clone()
        .with_item_model(Identifier::parse("carriages:wagon_body").unwrap());
    let unknown = paper
        .clone()
        .with_item_model(Identifier::parse("carriages:wagon_body/extra").unwrap());
    let vanilla = paper
        .clone()
        .with_item_model(Identifier::parse("minecraft:diamond").unwrap());
    let contents = ClientboundContainerSetContent {
        container_id: 0,
        state_id: 7,
        items: vec![harness.clone(), wagon.clone(), unknown, vanilla.clone()],
        carried_item: wagon.clone(),
    };
    let slot = ClientboundContainerSetSlot {
        container_id: 0,
        state_id: 8,
        slot: 36,
        item_stack: harness.clone(),
    };
    let inventory = ClientboundSetPlayerInventory {
        slot: 40,
        item_stack: wagon.clone(),
    };
    let equipment = ClientboundSetEntityEquipment {
        entity_id: 15,
        equipment: vec![
            EntityEquipment {
                slot: EquipmentSlot::MainHand,
                item: harness.clone(),
            },
            EntityEquipment {
                slot: EquipmentSlot::OffHand,
                item: wagon.clone(),
            },
            EntityEquipment {
                slot: EquipmentSlot::Body,
                item: harness.clone(),
            },
        ],
    };
    let metadata = |index, stack| ClientboundSetEntityData {
        entity_id: 19,
        values: vec![EntityDataValue::ItemStack { index, stack }],
    };
    let display = metadata(23, body.clone());
    let dropped = metadata(ITEM_ENTITY_DATA_ITEM_INDEX, wagon.clone());
    let check = |id, hand: &ItemStack, kit: &ItemStack, shown_body: &ItemStack| {
        let page = received(id, &contents);
        assert_eq!(
            page.items,
            [hand.clone(), kit.clone(), paper.clone(), vanilla.clone()]
        );
        assert_eq!(&page.carried_item, kit);
        assert_eq!(&received(id, &slot).item_stack, hand);
        assert_eq!(&received(id, &inventory).item_stack, kit);
        let worn = received(id, &equipment);
        assert_eq!(worn.equipment.len(), 3);
        for (entry, (position, stack)) in worn.equipment.iter().zip([
            (EquipmentSlot::MainHand, hand),
            (EquipmentSlot::OffHand, kit),
            (EquipmentSlot::Body, hand),
        ]) {
            assert_eq!((entry.slot, &entry.item), (position, stack));
        }
        assert_eq!(received(id, &display), metadata(23, shown_body.clone()));
        assert_eq!(
            received(id, &dropped),
            metadata(ITEM_ENTITY_DATA_ITEM_INDEX, kit.clone())
        );
    };

    mark_loaded(first, &["carriages:harness"]);
    mark_loaded(second, &["carriages:wagon", "carriages:wagon_body"]);
    let start = std::sync::Barrier::new(2);
    std::thread::scope(|scope| {
        scope.spawn(|| {
            start.wait();
            check(first, &harness, &paper, &paper);
        });
        start.wait();
        check(second, &stick, &wagon, &body);
    });
    check(plain, &stick, &paper, &paper);
    check(first, &harness, &paper, &paper);
    assert!(!can_present_model(first, "carriages:wagon_body"));
    assert!(can_present_model(second, "carriages:wagon_body"));
    unmark(second);
    assert!(!can_present_model(second, "carriages:wagon_body"));
    check(second, &stick, &paper, &paper);
    check(first, &harness, &paper, &paper);
    unmark(first);
}

#[test]
fn loader_cursor_keeps_its_plugin_model_without_granting_pack_assets() {
    let loader = ConnectionId(9_000_004);
    let vanilla = ConnectionId(9_000_005);
    let carrier = ItemStack::new(1, 1).with_custom_name("Chisel");
    let cursor = ClientboundSetCursorItem {
        item_stack: carrier
            .clone()
            .with_item_model(Identifier::parse("chisel:chisel").unwrap()),
    };
    mark(loader, presentation(&Default::default(), false, true));
    assert_eq!(received(loader, &cursor), cursor);
    assert_eq!(received(vanilla, &cursor).item_stack, carrier);
    assert!(!can_present_model(loader, "carriages:wagon_body"));
    assert_eq!(received(loader, &cursor), cursor);
    unmark(loader);
    assert_eq!(received(loader, &cursor).item_stack, carrier);
}
