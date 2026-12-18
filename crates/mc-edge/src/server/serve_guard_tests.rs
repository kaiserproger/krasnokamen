//! Accept-loop guard: a pump that ends is a server-wide failure, not a silent
//! "serve nothing" state. Every client frame comes from the pump, so serving
//! after it is gone freezes every viewer without a log line.
use super::*;
use mc_protocol::packets::configuration::{
    ClientboundKnownPacks, ConfigurationDisconnect, FinishConfiguration, ServerboundKnownPacks,
};
use mc_protocol::packets::handshake::{Handshake, NextState};
use mc_protocol::packets::login::{LoginDisconnect, LoginStart, LoginSuccess, SetCompression};
use mc_protocol::packets::play::{LoginPlay, PlayDisconnect};
use mc_protocol::packets::status::{StatusRequest, StatusResponse};
use mc_vanilla::wire_client::Client;
use std::time::Duration;
use tokio::time::timeout;

fn server(root: &std::path::Path) -> EdgeServer {
    let mut config = mc_core::CoreConfig::new(root.join("world"), 42);
    config.vanilla_data_dir =
        Some(std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../data/vanilla"));
    config.view_distance = 0;
    config.simulation_distance = 0;
    let core = Arc::new(mc_core::Core::open(config).unwrap());
    let mut cfg = crate::config::EdgeConfig {
        server_dir: root.join("server"),
        ..Default::default()
    };
    std::fs::create_dir_all(&cfg.server_dir).unwrap();
    cfg.data.world_dir = root.join("world");
    cfg.data.vanilla_data_dir =
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../data/vanilla");
    cfg.auth.online_mode = false;
    let data = crate::server::load_vanilla_data(&cfg).unwrap();
    let tags = crate::server::load_tags(&cfg, &data).unwrap();
    EdgeServer::new(core, data, tags, cfg).unwrap()
}

async fn handshake(address: std::net::SocketAddr, state: NextState) -> Client {
    let mut client = Client::connect(address).await.unwrap();
    client
        .write_packet(&Handshake {
            protocol_version: mc_protocol::PROTOCOL_VERSION,
            server_address: "127.0.0.1".into(),
            server_port: address.port(),
            next_state: state,
        })
        .await
        .unwrap();
    client
}

async fn refusal(address: std::net::SocketAddr, state: NextState) -> serde_json::Value {
    let mut client = handshake(address, state).await;
    let packet = timeout(
        Duration::from_secs(3),
        client.read_typed::<LoginDisconnect>(),
    )
    .await
    .expect("the listener answers a valid handshake")
    .expect("the first reply is a Login disconnect");
    serde_json::from_str(&packet.reason_json).unwrap()
}

#[tokio::test]
async fn bound_listener_refuses_login_until_first_tick_and_during_stop() {
    let dir = tempfile::tempdir().unwrap();
    let server = Arc::new(server(dir.path()));
    let mut ticks = server.hub.subscribe_tick_times();
    // Withhold the first real tick from the binary's admission boundary.
    let (publish, first_tick) = broadcast::channel(1);
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let serving = tokio::spawn(serve_with_console(
        listener,
        Arc::clone(&server),
        false,
        first_tick,
    ));
    assert_eq!(
        refusal(addr, NextState::Login).await["text"],
        "Server is still starting"
    );
    assert_eq!(
        refusal(addr, NextState::Transfer).await["translate"],
        "multiplayer.disconnect.transfers_disabled"
    );
    assert!(server.connections.is_empty());
    publish.send(ticks.recv().await.unwrap()).unwrap();
    let mut client = Client::connect(addr).await.unwrap();
    client.drive_login(addr, "Ready").await.unwrap();
    client.drive_configuration().await.unwrap();
    client.read_typed::<LoginPlay>().await.unwrap();

    // Keep a real status exchange open through stop. A new handshake must
    // see Server closed, not a hung accept backlog or another Play admission.
    let mut status = handshake(addr, NextState::Status).await;
    status.write_packet(&StatusRequest).await.unwrap();
    status.read_typed::<StatusResponse>().await.unwrap();
    server.request_stop();
    let frame = client
        .wait_for_frame_id_with_timeout(PlayDisconnect::ID, Duration::from_secs(3))
        .await
        .expect("active player is disconnected");
    assert_shutdown(
        &PlayDisconnect::decode(&mut &frame.body[..])
            .unwrap()
            .reason_nbt,
    );
    assert_eq!(
        refusal(addr, NextState::Login).await["translate"],
        "multiplayer.disconnect.server_shutdown"
    );
    drop(status);
    timeout(Duration::from_secs(10), serving)
        .await
        .unwrap()
        .unwrap()
        .unwrap();
}

fn assert_shutdown(mut nbt: &[u8]) {
    assert_eq!(
        mc_nbt::read_network(&mut nbt).unwrap(),
        mc_nbt::Tag::Compound(vec![(
            "translate".into(),
            mc_nbt::Tag::String("multiplayer.disconnect.server_shutdown".into())
        )])
    );
}

#[tokio::test]
async fn shutdown_uses_the_outbound_phase_across_both_acks_and_join_wait() {
    let dir = tempfile::tempdir().unwrap();
    let server = Arc::new(server(dir.path()));
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let pump = tokio::spawn(std::future::pending::<()>());
    let serving = tokio::spawn(serve_with_wedged_pump(listener, Arc::clone(&server), pump));
    let mut login = handshake(addr, NextState::Login).await;
    login
        .write_packet(&LoginStart {
            name: "LoginAck".into(),
            player_uuid: uuid::Uuid::nil(),
        })
        .await
        .unwrap();
    let compression = login.read_typed::<SetCompression>().await.unwrap();
    login.set_compression(mc_protocol::frame::Compression::Threshold(
        compression.threshold as usize,
    ));
    login.read_typed::<LoginSuccess>().await.unwrap();

    let mut config = Client::connect(addr).await.unwrap();
    config.drive_login(addr, "ConfigAck").await.unwrap();
    let wait = Duration::from_secs(3);
    let mut known = config
        .wait_for_frame_id_with_timeout(ClientboundKnownPacks::ID, wait)
        .await
        .unwrap();
    let packs = ClientboundKnownPacks::decode(&mut known.body)
        .unwrap()
        .packs;
    config
        .write_packet(&ServerboundKnownPacks { packs })
        .await
        .unwrap();
    config
        .wait_for_frame_id_with_timeout(FinishConfiguration::ID, wait)
        .await
        .unwrap();

    let mut joining = Client::connect(addr).await.unwrap();
    joining.drive_login(addr, "Joining").await.unwrap();
    joining.drive_configuration().await.unwrap();
    let mut ticks = server.hub.subscribe();
    timeout(wait, async {
        while !ticks
            .recv()
            .await
            .unwrap()
            .snapshot
            .player_roster
            .iter()
            .any(|p| p.name == "Joining")
        {}
    })
    .await
    .expect("native Join landed before stop; pump has not registered a writer");
    server.request_stop();
    timeout(wait, async {
        let packet = login.read_typed::<ConfigurationDisconnect>().await.unwrap();
        assert_shutdown(&packet.reason_nbt);
        for client in [&mut config, &mut joining] {
            let frame = client
                .wait_for_frame_id_with_timeout(PlayDisconnect::ID, wait)
                .await
                .unwrap();
            assert_shutdown(
                &PlayDisconnect::decode(&mut &frame.body[..])
                    .unwrap()
                    .reason_nbt,
            );
        }
    })
    .await
    .expect("all three transitions must disconnect without waiting for the pump");
    timeout(Duration::from_secs(10), serving)
        .await
        .unwrap()
        .unwrap()
        .unwrap();
}

/// A pump that returns (its broadcast closed) must end `serve` with the
/// explicit pump error instead of accepting connections that never receive a
/// tick.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn finished_pump_stops_the_server_with_the_pump_error() {
    let dir = tempfile::tempdir().unwrap();
    let server = Arc::new(server(dir.path()));
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let pump = tokio::spawn(async {});
    let ended = tokio::time::timeout(
        std::time::Duration::from_secs(30),
        serve_with_wedged_pump(listener, Arc::clone(&server), pump),
    )
    .await
    .expect("serve returns once its pump is gone")
    .expect_err("a finished pump ends the server");
    assert!(
        format!("{ended:#}").contains("edge pump stopped"),
        "the accept loop names the pump as the cause: {ended:#}"
    );
    server.hub.shutdown();
}

/// A pump that panics (any unexpected panic in planning) must end `serve` with
/// the panic as the cause, not leave the task dead and the listener alive.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn panicked_pump_stops_the_server_with_its_cause() {
    let dir = tempfile::tempdir().unwrap();
    let server = Arc::new(server(dir.path()));
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let pump = tokio::spawn(async { panic!("pump publish panicked") });
    let ended = tokio::time::timeout(
        std::time::Duration::from_secs(30),
        serve_with_wedged_pump(listener, Arc::clone(&server), pump),
    )
    .await
    .expect("serve returns once its pump is gone")
    .expect_err("a panicked pump ends the server");
    assert!(
        format!("{ended:#}").contains("edge pump died"),
        "the accept loop reports the panic as the cause: {ended:#}"
    );
    server.hub.shutdown();
}
