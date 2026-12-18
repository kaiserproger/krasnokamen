//! A wagon's interaction is the only gameplay entity. Its item display shares
//! that entity's world credit, movement baseline and removal/repair lifetime.
use super::*;
use std::sync::LazyLock;

pub(super) const MODEL: &str = "carriages:wagon_body";

static DISPLAY_TYPE: LazyLock<i32> = LazyLock::new(|| {
    mc_data::entity_types::entity_type_contract_26_1_2_by_name("minecraft:item_display")
        .expect("canonical item_display entity contract")
        .protocol_id as i32
});

static BODY: LazyLock<mc_data::ItemStack> = LazyLock::new(|| {
    let paper = mc_data::Identifier::parse("minecraft:paper").expect("paper id");
    let id = mc_data::items::krasnokamen_required_items()
        .id_of(&paper)
        .expect("paper carrier in canonical item registry");
    mc_data::ItemStack::new(id, 1)
        .with_item_model(mc_data::Identifier::parse(MODEL).expect("wagon body model id"))
});

/// Java nameUUIDFromBytes(model name || wagon UUID). The wire id is local
/// to one connection, but the display identity survives re-pairing and reload.
fn display_uuid(wagon: uuid::Uuid) -> uuid::Uuid {
    use md5::Digest as _;
    let mut hash = md5::Md5::new();
    hash.update(MODEL.as_bytes());
    hash.update(wagon.as_bytes());
    let mut bytes: [u8; 16] = hash.finalize().into();
    bytes[6] = (bytes[6] & 0x0f) | 0x30;
    bytes[8] = (bytes[8] & 0x3f) | 0x80;
    uuid::Uuid::from_bytes(bytes)
}

pub(super) fn push_spawn(
    out: &mut Vec<PlannedPacket>,
    conn: ConnectionId,
    display: i32,
    wagon: &EntityView,
) {
    let [x, y, z] = wagon.position;
    push_best_effort(
        out,
        conn,
        &AddEntity {
            entity_id: display,
            uuid: display_uuid(wagon.uuid),
            entity_type_id: *DISPLAY_TYPE,
            x,
            y,
            z,
            movement: EntityVec3::ZERO,
            pitch: 0.0,
            yaw: wagon.yaw,
            head_yaw: wagon.yaw,
            data: 0,
        },
    );
    // Stock 26.3 Display owns 8..22 (fixed billboard, identity transform
    // by default); ItemDisplay adds stack 23 and context 24. FIXED selects
    // display.fixed.scale = [2,2,2] in the pack. The box is part of the body;
    // inventory stays server-side and the live passenger has its own position.
    push_best_effort(
        out,
        conn,
        &ClientboundSetEntityData {
            entity_id: display,
            values: vec![
                // Cover the interaction's ten-chunk square, including corners.
                WireEntityDataValue::Float {
                    index: 17,
                    value: 4.0,
                },
                WireEntityDataValue::ItemStack {
                    index: 23,
                    stack: BODY.clone(),
                },
                WireEntityDataValue::Byte {
                    index: 24,
                    value: 8,
                },
            ],
        },
    );
}
