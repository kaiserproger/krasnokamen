//! Exercise the real TCP login and the first held-item action after a saved player rejoins.

use std::path::PathBuf;
use std::time::Duration;

use mc_protocol::codec::{ReadMc, WriteMc};
use mc_protocol::packets::Packet;
use mc_protocol::packets::configuration::{
    AcknowledgeFinishConfiguration, ClientboundKnownPacks, FinishConfiguration,
    ServerboundKnownPacks,
};
use mc_protocol::packets::handshake::{Handshake, NextState};
use mc_protocol::packets::login::{LoginAcknowledged, LoginStart, LoginSuccess, SetCompression};
use mc_protocol::packets::play::{
    ClientboundContainerSetContent, ClientboundContainerSetSlot, ClientboundSetHeldSlot,
    ConfirmTeleportation, Direction, LoginPlay, PlayerActionKind, ServerboundPlayerAction,
    ServerboundPlayerLoaded, ServerboundSetCarriedItem, SynchronizePlayerPosition,
};
use mc_vanilla::wire_client::Client;
use tokio::task::JoinHandle;

use super::*;

const WAIT: Duration = Duration::from_secs(15);
const NAME: &str = "HeldSlot";
const HOTBAR_ZERO: i16 = 36;
const HOTBAR_FOUR: i16 = 40;
const OFF_HAND: i16 = 45;

async fn login(
    listener: &TcpListener,
    server: &Arc<EdgeServer>,
    protocol: i32,
) -> (Client, uuid::Uuid, JoinHandle<anyhow::Result<()>>) {
    let addr = listener.local_addr().unwrap();
    let mut client = Client::connect(addr).await.unwrap();
    let (stream, _) = listener.accept().await.unwrap();
    let permit = server.pre_play.try_acquire().unwrap();
    let connection = tokio::spawn(handle_connection(stream, Arc::clone(server), permit));
    let uuid = tokio::time::timeout(WAIT, async {
        if protocol < 777 {
            legacy_login(&mut client, addr, protocol).await
        } else {
            let login = client.drive_login(addr, NAME).await.unwrap();
            client.drive_configuration().await.unwrap();
            login.uuid
        }
    })
    .await
    .unwrap();
    (client, uuid, connection)
}

/// 26.1.2 and 26.2 use the same IDs here (local releases' reports/packets.json).
/// Read only the GameProfile UUID; 775 does not append 776's session UUID.
async fn legacy_login(
    client: &mut Client,
    addr: std::net::SocketAddr,
    protocol: i32,
) -> uuid::Uuid {
    client
        .write_packet(&Handshake {
            protocol_version: protocol,
            server_address: "127.0.0.1".into(),
            server_port: addr.port(),
            next_state: NextState::Login,
        })
        .await
        .unwrap();
    client
        .write_packet(&LoginStart {
            name: NAME.into(),
            player_uuid: uuid::Uuid::nil(),
        })
        .await
        .unwrap();
    let compression: SetCompression = client.read_typed().await.unwrap();
    client.set_compression(mc_protocol::Compression::Threshold(
        usize::try_from(compression.threshold).unwrap(),
    ));
    let mut success = client.read_frame().await.unwrap();
    assert_eq!(success.id, LoginSuccess::ID, "protocol {protocol}");
    let uuid = success.body.read_uuid().unwrap();
    client.write_packet(&LoginAcknowledged).await.unwrap();

    loop {
        let mut frame = client.read_frame().await.unwrap();
        match frame.id {
            14 => {
                let known = ClientboundKnownPacks::decode(&mut frame.body).unwrap();
                client
                    .write_packet(&ServerboundKnownPacks { packs: known.packs })
                    .await
                    .unwrap();
            }
            FinishConfiguration::ID => break,
            _ => {}
        }
    }
    client
        .write_packet(&AcknowledgeFinishConfiguration)
        .await
        .unwrap();
    // Chunk-batch acknowledgement IDs are shared across the three versions.
    client.enter_play();
    uuid
}

async fn initial_inventory(
    client: &mut Client,
    protocol: i32,
) -> (i32, ClientboundContainerSetContent, i32) {
    // Older CB IDs from the same reports: login, set_held_slot, player_position.
    let (login_id, held_id, teleport_id) = if protocol < 777 {
        (49, 105, 72)
    } else {
        (
            LoginPlay::ID,
            ClientboundSetHeldSlot::ID,
            SynchronizePlayerPosition::ID,
        )
    };
    let mut login = client.read_frame_with_timeout(WAIT).await.unwrap();
    assert_eq!(login.id, login_id, "first Play packet for {protocol}");
    let entity = login.body.read_i32().unwrap();
    let mut first_slot = None;
    let mut teleport = None;
    let inventory = tokio::time::timeout(WAIT, async {
        loop {
            let mut frame = client.read_frame().await.unwrap();
            match frame.id {
                id if id == held_id => {
                    let packet = ClientboundSetHeldSlot::decode(&mut frame.body).unwrap();
                    assert!(frame.body.is_empty());
                    first_slot.get_or_insert(packet.slot);
                }
                id if id == teleport_id => teleport = Some(frame.body),
                ClientboundContainerSetContent::ID => {
                    let content = ClientboundContainerSetContent::decode(&mut frame.body).unwrap();
                    assert_eq!(content.container_id, 0);
                    break content;
                }
                _ => {}
            }
        }
    })
    .await
    .expect("first player inventory");
    let mut teleport = teleport.expect("spawn synchronization before inventory");
    if protocol < 777 {
        let mut ack = Vec::new();
        ack.write_varint(teleport.read_varint().unwrap());
        client
            .write_raw(ConfirmTeleportation::ID, &ack)
            .await
            .unwrap();
    } else {
        let sync = SynchronizePlayerPosition::decode(&mut teleport).unwrap();
        client
            .write_packet(&ConfirmTeleportation::accepting(&sync))
            .await
            .unwrap();
    }
    client.write_packet(&ServerboundPlayerLoaded).await.unwrap();
    (
        first_slot.expect("a held slot must precede the first inventory"),
        inventory,
        entity,
    )
}

async fn wait_slot(client: &mut Client, slot: i16) -> mc_data::ItemStack {
    tokio::time::timeout(WAIT, async {
        loop {
            let mut frame = client.read_frame().await.unwrap();
            if frame.id == ClientboundContainerSetSlot::ID {
                let update = ClientboundContainerSetSlot::decode(&mut frame.body).unwrap();
                if update.container_id == 0 && update.slot == slot {
                    break update.item_stack;
                }
            }
        }
    })
    .await
    .unwrap_or_else(|_| panic!("no player inventory update for slot {slot}"))
}

async fn console(server: &EdgeServer, text: String) {
    let (command, completed) = mc_core::command_console::ConsoleCommand::new(text);
    assert!(
        server
            .hub
            .submit(mc_core::boundary::PlayerInput::ConsoleCommand(command))
    );
    tokio::time::timeout(WAIT, completed)
        .await
        .unwrap()
        .unwrap();
}

async fn replace(
    client: &mut Client,
    server: &EdgeServer,
    slot: u8,
    item: &str,
) -> mc_data::ItemStack {
    console(
        server,
        format!("item replace entity {NAME} hotbar.{slot} with minecraft:{item}"),
    )
    .await;
    let mut frame = client
        .wait_for_frame_id_with_timeout(ClientboundContainerSetContent::ID, WAIT)
        .await
        .unwrap();
    let update = ClientboundContainerSetContent::decode(&mut frame.body).unwrap();
    assert_eq!(update.container_id, 0);
    update
        .items
        .into_iter()
        .nth(usize::from(slot) + HOTBAR_ZERO as usize)
        .unwrap()
}

async fn select_four(client: &mut Client, protocol: i32) {
    let selection = ServerboundSetCarriedItem { slot: 4 };
    if protocol < 777 {
        let mut body = Vec::new();
        selection.encode(&mut body).unwrap();
        // 775 and 776 set_carried_item.
        client.write_raw(53, &body).await.unwrap();
    } else {
        client.write_packet(&selection).await.unwrap();
    }
}

async fn swap_hands(client: &mut Client, protocol: i32) {
    let action = ServerboundPlayerAction {
        action: PlayerActionKind::SwapItemWithOffhand,
        position: 0,
        direction: Direction::Down,
        sequence: 0,
    };
    if protocol < 777 {
        let mut body = Vec::new();
        action.encode(&mut body).unwrap();
        // 777 inserted ChangeDestroyDirection, shifting offhand swap from 6 to 7.
        body[0] = 6;
        client
            .write_raw(ServerboundPlayerAction::ID, &body)
            .await
            .unwrap();
    } else {
        client.write_packet(&action).await.unwrap();
    }
}

async fn quit(client: Client, connection: JoinHandle<anyhow::Result<()>>) {
    drop(client);
    // Completion of the actual connection task fences submission of Leave.
    // The tick snapshot and shutdown below establish application and persistence.
    let _result = tokio::time::timeout(WAIT, connection)
        .await
        .unwrap()
        .unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn travel_replays_selection_menu_and_xp_in_order_on_the_play_socket() {
    use mc_protocol::packets::play::{
        ClientboundRespawn, ClientboundSetEntityEquipment, ClientboundSetExperience,
        ClientboundSetHealth, ClientboundUpdateEntityAttributes,
    };

    let dir = tempfile::tempdir().unwrap();
    let server = Arc::new(leave_tests::server_with(dir.path(), |_| {}));
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let pump = spawn_pump(Arc::clone(&server)).unwrap();
    let protocol = mc_protocol::PROTOCOL_VERSION;
    let (mut client, _, connection) = login(&listener, &server, protocol).await;
    let (_, _, entity) = initial_inventory(&mut client, protocol).await;
    let stone = replace(&mut client, &server, 0, "stone").await;
    let bucket = replace(&mut client, &server, 4, "bucket").await;
    select_four(&mut client, protocol).await;
    swap_hands(&mut client, protocol).await;
    assert_eq!(wait_slot(&mut client, OFF_HAND).await, bucket);
    swap_hands(&mut client, protocol).await;
    assert!(wait_slot(&mut client, OFF_HAND).await.is_empty());
    console(&server, format!("experience add {NAME} 71 points")).await;
    console(
        &server,
        format!("attribute {NAME} minecraft:max_health base set 13"),
    )
    .await;
    console(
        &server,
        format!("item replace entity {NAME} armor.chest with diamond_chestplate"),
    )
    .await;

    for dimension in ["minecraft:the_end", "minecraft:overworld"] {
        console(
            &server,
            format!("execute in {dimension} run tp {NAME} 8 150 8"),
        )
        .await;
        // Read the actual frame stream, including the source tail. Never
        // satisfy a post-reset check from an earlier inventory or XP packet.
        let mut sync = None;
        let mut respawned = false;
        let mut selected = None;
        let mut menu = None;
        let mut xp = None;
        let mut attributes = None;
        let vitals = tokio::time::timeout(WAIT, async {
            loop {
                let mut frame = client.read_frame().await.unwrap();
                match frame.id {
                    ClientboundRespawn::ID => {
                        assert!(!respawned);
                        let reset = ClientboundRespawn::decode(&mut frame.body).unwrap();
                        assert_eq!(reset.dimension_name.as_str(), dimension);
                        respawned = true;
                    }
                    _ if !respawned => {}
                    SynchronizePlayerPosition::ID => {
                        sync = Some(SynchronizePlayerPosition::decode(&mut frame.body).unwrap());
                    }
                    ClientboundSetHeldSlot::ID => {
                        assert!(selected.is_none());
                        selected = Some(
                            ClientboundSetHeldSlot::decode(&mut frame.body)
                                .unwrap()
                                .slot,
                        );
                    }
                    ClientboundContainerSetContent::ID => {
                        assert_eq!(selected, Some(4));
                        assert!(menu.is_none());
                        menu =
                            Some(ClientboundContainerSetContent::decode(&mut frame.body).unwrap());
                    }
                    ClientboundSetExperience::ID => {
                        assert!(menu.is_some() && xp.is_none());
                        xp = Some(ClientboundSetExperience::decode(&mut frame.body).unwrap());
                    }
                    ClientboundSetEntityEquipment::ID => {
                        let packet =
                            ClientboundSetEntityEquipment::decode(&mut frame.body).unwrap();
                        assert_ne!(
                            packet.entity_id, entity,
                            "owner never receives tracker equipment"
                        );
                    }
                    ClientboundUpdateEntityAttributes::ID => {
                        let packet =
                            ClientboundUpdateEntityAttributes::decode(&mut frame.body).unwrap();
                        if packet.entity_id == entity {
                            assert!(xp.is_some() && attributes.is_none());
                            attributes = Some(packet.attributes);
                        }
                    }
                    ClientboundSetHealth::ID => {
                        break ClientboundSetHealth::decode(&mut frame.body).unwrap();
                    }
                    _ => {}
                }
            }
        })
        .await
        .expect("ordered Play reset and inventory");
        assert_eq!((vitals.health, vitals.food), (13.0, 20));
        let attributes = attributes.expect("owner attributes before first health");
        let attr = |id| {
            attributes
                .iter()
                .find(|a| a.attribute_id.raw() == id)
                .unwrap()
        };
        assert_eq!(attr(23).base, 13.0);
        assert_eq!(attr(1).modifiers.iter().map(|m| m.amount).sum::<f64>(), 8.0);
        let xp = xp.expect("experience before first health");
        let menu = menu.expect("window zero before XP");
        assert_eq!(menu.container_id, 0);
        assert_eq!(menu.items[HOTBAR_ZERO as usize], stone);
        assert_eq!(menu.items[HOTBAR_FOUR as usize], bucket);
        assert!(menu.items[OFF_HAND as usize].is_empty());
        assert_eq!(xp.total_experience, 71);
        assert!(xp.experience_level > 0 && xp.experience_progress > 0.0);

        // A normal action before the teleport ACK must use the restored hand.
        // No SetCarriedItem is sent after the reset.
        swap_hands(&mut client, protocol).await;
        assert_eq!(wait_slot(&mut client, OFF_HAND).await, bucket);
        client
            .write_packet(&ConfirmTeleportation::accepting(&sync.unwrap()))
            .await
            .unwrap();
        swap_hands(&mut client, protocol).await;
        assert!(wait_slot(&mut client, OFF_HAND).await.is_empty());
    }
    quit(client, connection).await;
    server.hub.shutdown();
    pump.abort();
    let _ = pump.await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn rejoin_inventory_uses_the_first_wire_held_slot_777() {
    rejoin_inventory(mc_protocol::PROTOCOL_VERSION, None).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires the read-only 26.3, 26.2, 26.1.2 and adjacent steps content cache"]
async fn rejoin_inventory_uses_the_first_wire_held_slot_776() {
    rejoin_with_adjacent_cache(776).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires the read-only 26.3, 26.2, 26.1.2 and adjacent steps content cache"]
async fn rejoin_inventory_uses_the_first_wire_held_slot_775() {
    rejoin_with_adjacent_cache(775).await;
}

async fn rejoin_with_adjacent_cache(protocol: i32) {
    let content = std::env::var_os("KRASNOKAMEN_TEST_PROTOCOL_CACHE")
        .expect("set KRASNOKAMEN_TEST_PROTOCOL_CACHE to the canonical directory of the full cache");
    rejoin_inventory(protocol, Some(PathBuf::from(content))).await;
}

async fn rejoin_inventory(protocol: i32, content: Option<PathBuf>) {
    let dir = tempfile::tempdir().unwrap();
    let open = || {
        let server = leave_tests::server_with(dir.path(), |cfg| {
            if let Some(content) = &content {
                cfg.data.vanilla_data_dir.clone_from(content);
            }
        });
        if protocol < 777 {
            assert!(
                server.protocols.get(protocol).is_some(),
                "protocol {protocol} unavailable"
            );
        }
        Arc::new(server)
    };
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let server = open();
    let pump = spawn_pump(Arc::clone(&server)).unwrap();
    let (mut first, uuid, connection) = login(&listener, &server, protocol).await;
    let (selected, inventory, _) = initial_inventory(&mut first, protocol).await;
    assert_eq!(selected, 0, "new player's first held-slot packet");
    assert!(inventory.items.iter().all(mc_data::ItemStack::is_empty));

    let stone = replace(&mut first, &server, 0, "stone").await;
    let bucket = replace(&mut first, &server, 4, "bucket").await;
    assert!(!stone.is_empty() && !bucket.is_empty() && stone.item_id != bucket.item_id);
    select_four(&mut first, protocol).await;
    swap_hands(&mut first, protocol).await;
    assert_eq!(wait_slot(&mut first, OFF_HAND).await, bucket);
    swap_hands(&mut first, protocol).await;
    assert!(wait_slot(&mut first, OFF_HAND).await.is_empty());

    let mut ticks = server.hub.subscribe();
    quit(first, connection).await;
    leave_tests::wait_snapshot(&mut ticks, WAIT, |snapshot| {
        !snapshot.entities.iter().any(|row| row.uuid == uuid)
    })
    .await;
    server.hub.shutdown();
    pump.abort();
    let _ = pump.await;
    drop(server);

    let server = open();
    let pump = spawn_pump(Arc::clone(&server)).unwrap();
    let (mut returning, returning_uuid, connection) = login(&listener, &server, protocol).await;
    assert_eq!(returning_uuid, uuid);
    let (first_slot, inventory, _) = initial_inventory(&mut returning, protocol).await;
    assert_eq!(inventory.items[HOTBAR_ZERO as usize], stone);
    assert_eq!(inventory.items[HOTBAR_FOUR as usize], bucket);
    assert!(inventory.items[OFF_HAND as usize].is_empty());
    // No resending SetCarriedItem: the normal F key acts on the server's
    // restored main hand, and its result must agree with the first wire slot.
    swap_hands(&mut returning, protocol).await;
    let cleared = wait_slot(&mut returning, HOTBAR_FOUR).await;
    let moved = wait_slot(&mut returning, OFF_HAND).await;
    assert!(cleared.is_empty());
    assert_eq!(moved, bucket, "first action used the restored bucket");
    quit(returning, connection).await;
    server.hub.shutdown();
    pump.abort();
    let _ = pump.await;
    assert_eq!(
        first_slot, 4,
        "protocol {protocol}: first held-slot packet must select the restored bucket the first action used"
    );
}
