//! Duplicate login through the real listener and connection pipeline (vanilla order):
//! the newer login kicks the session already in Play when its login finishes, a connection that
//! finishes configuration while the profile is in Play is refused with the duplicate-login
//! reason, and a full server refuses a same-profile login before any session is kicked.

use std::time::Duration;

use super::*;
use mc_protocol::packets::Packet;
use mc_protocol::packets::configuration::{
    AcknowledgeFinishConfiguration, ClientboundKnownPacks, ConfigurationDisconnect,
    FinishConfiguration, ServerboundKnownPacks,
};
use mc_protocol::packets::handshake::{Handshake, NextState};
use mc_protocol::packets::login::{
    GameProfileProperty, LoginAcknowledged, LoginPluginRequest, LoginPluginResponse, LoginStart,
    LoginSuccess, SetCompression,
};
use mc_protocol::packets::play::{LoginPlay, PlayDisconnect, PlayerInfoActions, PlayerInfoUpdate};
use mc_vanilla::wire_client::Client;

const REASON: &str = "You logged in from another location";
const WAIT: Duration = Duration::from_secs(60);
const VELOCITY_SECRET: &str = "duplicate-profile-test-secret";

fn server(root: &std::path::Path, max_players: u32, velocity: bool) -> Arc<EdgeServer> {
    let content = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../data/vanilla");
    let mut config = mc_core::CoreConfig::new(root.join("world"), 82);
    config.vanilla_data_dir = Some(content.clone());
    config.view_distance = 4;
    config.simulation_distance = 4;
    let core = Arc::new(mc_core::Core::open(config).unwrap());
    let mut cfg = crate::config::EdgeConfig {
        server_dir: root.join("server"),
        ..Default::default()
    };
    std::fs::create_dir_all(&cfg.server_dir).unwrap();
    cfg.server.view_distance = 4;
    cfg.server.simulation_distance = 4;
    cfg.server.max_players = max_players;
    cfg.data.world_dir = root.join("world");
    cfg.data.vanilla_data_dir = content;
    cfg.auth.online_mode = false;
    let data = crate::server::load_vanilla_data(&cfg).unwrap();
    let tags = crate::server::load_tags(&cfg, &data).unwrap();
    let mut server = EdgeServer::new(core, data, tags, cfg).unwrap();
    if velocity {
        server.velocity = Some(crate::proxy::VelocityForwarding::new(VELOCITY_SECRET).unwrap());
    }
    Arc::new(server)
}

/// Real listener and connection pipeline plus the pump that routes the core's output.
async fn listen(
    server: &Arc<EdgeServer>,
) -> (std::net::SocketAddr, Vec<tokio::task::JoinHandle<()>>) {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let pump = crate::server::spawn_pump(Arc::clone(server)).unwrap();
    let accept = tokio::spawn({
        let server = Arc::clone(server);
        async move {
            while let Ok((stream, _)) = listener.accept().await {
                drop(spawn_connection(stream, &server));
            }
        }
    });
    (addr, vec![pump, accept])
}

fn spawn_connection(
    stream: tokio::net::TcpStream,
    server: &Arc<EdgeServer>,
) -> tokio::task::JoinHandle<anyhow::Result<()>> {
    let slot = server.pre_play.try_acquire().expect("pre-play slot");
    tokio::spawn(super::handle_connection(stream, Arc::clone(server), slot))
}

/// Read until a Play disconnect arrives and return its reason bytes.
async fn play_disconnect_reason(client: &mut Client, wait: Duration) -> String {
    let mut frame = client
        .wait_for_frame_id_with_timeout(PlayDisconnect::ID, wait)
        .await
        .expect("a Play disconnect with the refusal reason");
    String::from_utf8_lossy(&PlayDisconnect::decode(&mut frame.body).unwrap().reason_nbt)
        .into_owned()
}

/// Login, finish configuration and wait for the Play login packet: the connection is in Play.
async fn enter_play(addr: std::net::SocketAddr, name: &str) -> Client {
    let mut client = Client::connect(addr).await.unwrap();
    client.drive_login(addr, name).await.unwrap();
    client.drive_configuration().await.unwrap();
    client
        .wait_for_frame_id_with_timeout(LoginPlay::ID, WAIT)
        .await
        .expect("the connection reaches Play");
    client
}

/// Login and walk configuration up to, but excluding, the acknowledgement that ends it.
async fn login_held_in_configuration(addr: std::net::SocketAddr, name: &str) -> Client {
    let mut client = Client::connect(addr).await.unwrap();
    client.drive_login(addr, name).await.unwrap();
    loop {
        let frame = client.read_frame_with_timeout(WAIT).await.unwrap();
        if frame.id == ClientboundKnownPacks::ID {
            let known = ClientboundKnownPacks::decode(&mut frame.body.clone()).unwrap();
            client
                .write_packet(&ServerboundKnownPacks { packs: known.packs })
                .await
                .unwrap();
        } else if frame.id == FinishConfiguration::ID {
            return client;
        }
    }
}

/// D2: the edge sends `ProfileLogin` when login finishes, ahead of `Join`. Without it the second
/// login would be refused while the first session is in Play.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn newer_login_of_the_same_account_kicks_the_session_in_play_and_reaches_play() {
    use mc_protocol::packets::play::{ClientboundContainerSetContent, ClientboundContainerSetSlot};

    let dir = tempfile::tempdir().unwrap();
    let server = server(dir.path(), 20, false);
    let (addr, tasks) = listen(&server).await;
    let mut first = enter_play(addr, "Dup").await;
    let registry = server.hub.current_registry();
    let diamond = registry
        .item_rules()
        .items
        .id_of(&mc_data::Identifier::parse("minecraft:diamond").unwrap())
        .unwrap();
    let (give, completed) =
        mc_core::command_console::ConsoleCommand::new("give Dup minecraft:diamond 1".to_owned());
    assert!(
        server
            .hub
            .submit(mc_core::boundary::PlayerInput::ConsoleCommand(give))
    );
    tokio::time::timeout(WAIT, completed)
        .await
        .unwrap()
        .unwrap();
    let mut granted = first
        .wait_for_frame_id_with_timeout(ClientboundContainerSetSlot::ID, WAIT)
        .await
        .expect("incumbent receives the granted diamond");
    let granted = ClientboundContainerSetSlot::decode(&mut granted.body).unwrap();
    assert_eq!(
        (
            granted.container_id,
            granted.item_stack.item_id,
            granted.item_stack.count
        ),
        (0, diamond, 1)
    );

    let mut second = enter_play(addr, "Dup").await;
    let mut inventory = second
        .wait_for_frame_id_with_timeout(ClientboundContainerSetContent::ID, WAIT)
        .await
        .expect("replacement receives a full inventory");
    let inventory = ClientboundContainerSetContent::decode(&mut inventory.body).unwrap();
    assert!(
        play_disconnect_reason(&mut first, WAIT)
            .await
            .contains(REASON)
    );
    server.hub.shutdown();
    tasks.into_iter().for_each(|task| task.abort());
    assert_eq!(inventory.container_id, 0);
    assert_eq!(
        inventory
            .items
            .iter()
            .filter(|stack| stack.item_id == diamond)
            .map(|stack| stack.count)
            .sum::<i32>(),
        1,
        "the replacement's first inventory carries the incumbent's diamond"
    );
}

/// D5: the first connection is still in configuration when the second logs in and plays; on
/// finishing configuration it is refused and sees the vanilla duplicate-login reason, not a bare
/// closed connection or a join timeout. The second keeps playing.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn late_configuration_finisher_receives_the_duplicate_login_reason() {
    let dir = tempfile::tempdir().unwrap();
    let server = server(dir.path(), 20, false);
    let (addr, tasks) = listen(&server).await;
    let mut held = login_held_in_configuration(addr, "Dup").await;
    let mut playing = enter_play(addr, "Dup").await;
    held.write_packet(&AcknowledgeFinishConfiguration)
        .await
        .unwrap();
    // Well inside the 10 s join deadline: the refusal wakes the join wait, it is not a timeout.
    assert!(
        play_disconnect_reason(&mut held, Duration::from_secs(5))
            .await
            .contains(REASON)
    );
    // The player in Play was not kicked: no Play disconnect can be waiting for it.
    assert!(
        playing
            .wait_for_frame_id_with_timeout(PlayDisconnect::ID, Duration::from_secs(2))
            .await
            .is_err(),
        "the session in Play keeps playing"
    );
    server.hub.shutdown();
    tasks.into_iter().for_each(|task| task.abort());
}

/// D3: with the server full, a same-profile login is refused (vanilla `canPlayerLogin` runs before
/// `disconnectAllPlayersWithProfile`) and the session in Play is not kicked.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn full_server_refuses_a_same_account_login_before_kicking_the_session_in_play() {
    let dir = tempfile::tempdir().unwrap();
    let server = server(dir.path(), 1, false);
    let (addr, tasks) = listen(&server).await;
    let mut playing = enter_play(addr, "Dup").await;
    let mut refused = Client::connect(addr).await.unwrap();
    refused.drive_login(addr, "Dup").await.unwrap();
    let mut frame = refused
        .wait_for_frame_id_with_timeout(ConfigurationDisconnect::ID, WAIT)
        .await
        .expect("the full server refuses the login");
    let reason = ConfigurationDisconnect::decode(&mut frame.body)
        .unwrap()
        .reason_nbt;
    assert!(String::from_utf8_lossy(&reason).contains("The server is full!"));
    assert!(
        playing
            .wait_for_frame_id_with_timeout(PlayDisconnect::ID, Duration::from_secs(2))
            .await
            .is_err(),
        "the refused login must not kick the session in Play"
    );
    assert_eq!(
        server
            .admin
            .sessions_for_uuid(crate::crypto::offline_uuid("Dup"))
            .len(),
        1
    );
    server.hub.shutdown();
    tasks.into_iter().for_each(|task| task.abort());
}

/// Run the real Velocity login, returning each accepted connection's task so the test can
/// await server-side teardown rather than racing TCP EOF against `ConnectionLifecycle::drop`.
async fn forwarded_login(
    listener: &tokio::net::TcpListener,
    server: &Arc<EdgeServer>,
    name: &str,
    uuid: uuid::Uuid,
    property: &GameProfileProperty,
) -> (Client, tokio::task::JoinHandle<anyhow::Result<()>>) {
    use mc_protocol::codec::WriteMc;

    let addr = listener.local_addr().unwrap();
    let mut client = Client::connect(addr).await.unwrap();
    let (stream, _) = listener.accept().await.unwrap();
    let task = spawn_connection(stream, server);
    client
        .write_packet(&Handshake {
            protocol_version: mc_protocol::PROTOCOL_VERSION,
            server_address: "127.0.0.1".into(),
            server_port: addr.port(),
            next_state: NextState::Login,
        })
        .await
        .unwrap();
    client
        .write_packet(&LoginStart {
            name: name.into(),
            player_uuid: uuid::Uuid::nil(),
        })
        .await
        .unwrap();
    let request: LoginPluginRequest = client.read_typed().await.unwrap();
    assert_eq!(request.channel.as_str(), crate::proxy::CHANNEL);
    let mut body = Vec::new();
    body.write_varint(i32::from(crate::proxy::MAX_FORWARDING_VERSION));
    body.write_string("127.0.0.1", 255).unwrap();
    body.write_uuid(uuid);
    body.write_string(name, 16).unwrap();
    body.write_varint(1);
    body.write_string(&property.name, 32_767).unwrap();
    body.write_string(&property.value, 32_767).unwrap();
    body.write_bool(false);
    let mut data = crate::proxy::hmac_sha256(VELOCITY_SECRET.as_bytes(), &body).to_vec();
    data.extend_from_slice(&body);
    client
        .write_packet(&LoginPluginResponse {
            message_id: request.message_id,
            successful: true,
            data,
        })
        .await
        .unwrap();
    let compression: SetCompression = client.read_typed().await.unwrap();
    client.set_compression(mc_protocol::frame::Compression::Threshold(
        usize::try_from(compression.threshold).unwrap(),
    ));
    let success: LoginSuccess = client.read_typed().await.unwrap();
    assert_eq!(success.uuid, uuid);
    assert_eq!(success.properties, std::slice::from_ref(property));
    client.write_packet(&LoginAcknowledged).await.unwrap();
    (client, task)
}

async fn roster_properties(client: &mut Client, uuid: uuid::Uuid) -> Vec<GameProfileProperty> {
    tokio::time::timeout(WAIT, async {
        loop {
            let mut frame = client
                .wait_for_frame_id_with_timeout(PlayerInfoUpdate::ID, WAIT)
                .await
                .unwrap();
            let update = PlayerInfoUpdate::decode(&mut frame.body).unwrap();
            if update.actions == PlayerInfoActions::minimal_add_player()
                && let Some(entry) = update
                    .entries
                    .into_iter()
                    .find(|entry| entry.profile_id == uuid)
            {
                return entry.properties;
            }
        }
    })
    .await
    .expect("a fresh tab-list entry for the incumbent")
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn refused_duplicate_login_drop_preserves_the_incumbent_roster_properties() {
    let dir = tempfile::tempdir().unwrap();
    let server = server(dir.path(), 2, true);
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let pump = crate::server::spawn_pump(Arc::clone(&server)).unwrap();
    let incumbent_uuid = uuid::Uuid::from_u128(1);
    let textures = |value: &str| GameProfileProperty {
        name: "textures".into(),
        value: value.into(),
        signature: None,
    };
    let p1 = textures("aW5jdW1iZW50");
    let p2 = textures("ZHVwbGljYXRl");
    let (mut incumbent, incumbent_task) =
        forwarded_login(&listener, &server, "Dup", incumbent_uuid, &p1).await;
    incumbent.drive_configuration().await.unwrap();

    // Fill the second slot and capture what an independent client sees before the refusal.
    let (mut before, before_task) = forwarded_login(
        &listener,
        &server,
        "Observer",
        uuid::Uuid::from_u128(2),
        &p1,
    )
    .await;
    before.drive_configuration().await.unwrap();
    let before_properties = roster_properties(&mut before, incumbent_uuid).await;

    let (mut refused, refused_task) =
        forwarded_login(&listener, &server, "Dup", incumbent_uuid, &p2).await;
    let mut frame = refused
        .wait_for_frame_id_with_timeout(ConfigurationDisconnect::ID, WAIT)
        .await
        .expect("the full server refuses the duplicate after successful Login");
    let refusal = ConfigurationDisconnect::decode(&mut frame.body).unwrap();
    assert!(String::from_utf8_lossy(&refusal.reason_nbt).contains("The server is full!"));
    tokio::time::timeout(WAIT, refused_task)
        .await
        .expect("the refused connection finishes teardown")
        .unwrap()
        .expect("the refusal exits normally");

    // Free one slot and use a fresh client with no cached roster or buffered pre-refusal frame.
    drop(before);
    let _ = tokio::time::timeout(WAIT, before_task)
        .await
        .unwrap()
        .unwrap();
    let (mut after, after_task) = forwarded_login(
        &listener,
        &server,
        "NewObserver",
        uuid::Uuid::from_u128(3),
        &p1,
    )
    .await;
    after.drive_configuration().await.unwrap();
    let after_properties = roster_properties(&mut after, incumbent_uuid).await;
    // Compare two wire observations so disabling forwarding on both sides is not a false
    // lifecycle failure. The separate roster forwarding test requires the property to be sent.
    eprintln!(
        "incumbent roster before refusal: {before_properties:?}; after Drop: {after_properties:?}"
    );
    assert_eq!(
        after_properties, before_properties,
        "refusing and dropping the duplicate must not replace or erase the incumbent's properties"
    );

    server.hub.shutdown();
    pump.abort();
    incumbent_task.abort();
    after_task.abort();
}
