//! Exercise the binary's real signal/console selection, not a synthetic queue.

use clap::Parser;
use mc_protocol::packets::Packet;
use mc_protocol::packets::configuration::{ClientboundKnownPacks, ConfigurationDisconnect};
use mc_protocol::packets::handshake::{Handshake, NextState};
use mc_protocol::packets::login::LoginDisconnect;
use mc_protocol::packets::play::{ClientboundSystemChat, LoginPlay, PlayDisconnect};
use mc_vanilla::wire_client::Client;
use std::process::Stdio;
use std::time::Duration;
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::time::timeout;

const SHUTDOWN: &str = "multiplayer.disconnect.server_shutdown";
const WAIT: Duration = Duration::from_secs(60);

#[test]
fn isolated_server_child() {
    if std::env::var_os("EDGE_STOP_CHILD").is_none() {
        return;
    }
    tracing_subscriber::fmt().with_ansi(false).init();
    let mut cfg = mc_edge::config::EdgeConfig::default();
    cfg.network.port = 0;
    cfg.dashboard.enabled = false;
    cfg.server.view_distance = 2;
    cfg.server.simulation_distance = 2;
    cfg.data.vanilla_data_dir =
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../data/vanilla");
    mc_edge::server::resolve_content_config(&mut cfg).expect("installed offline content");
    mc_edge::run_on_edge_runtime(super::run(super::Cli::parse_from(["krasnokamen"]), cfg)).unwrap();
}

async fn shutdown_on_wire(signal: Option<&str>) {
    let dir = tempfile::tempdir().unwrap();
    let mut child = tokio::process::Command::new(std::env::current_exe().unwrap())
        .args([
            "--exact",
            "stop_tests::isolated_server_child",
            "--nocapture",
        ])
        .current_dir(dir.path())
        .env("EDGE_STOP_CHILD", "1")
        .env("TOKIO_WORKER_THREADS", "2")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .kill_on_drop(true)
        .spawn()
        .unwrap();
    let mut lines = BufReader::new(child.stdout.take().unwrap()).lines();
    let address = timeout(WAIT, async {
        loop {
            let line = lines.next_line().await.unwrap().expect("server started");
            if line.contains("Krasnokamen is listening (edge v2)") {
                let addr = line.split_once("addr=").unwrap().1;
                break addr.split_whitespace().next().unwrap().parse().unwrap();
            }
        }
    })
    .await
    .unwrap();
    let output = tokio::spawn(async move { while let Ok(Some(_)) = lines.next_line().await {} });
    let mut player = Client::connect(address).await.unwrap();
    player.drive_login(address, "Resident").await.unwrap();
    player.drive_configuration().await.unwrap();
    player.read_typed::<LoginPlay>().await.unwrap();
    // A routed welcome proves this is a registered session with a live writer.
    player
        .wait_for_frame_id_with_timeout(ClientboundSystemChat::ID, WAIT)
        .await
        .unwrap();
    let mut login = Client::connect(address).await.unwrap();
    login
        .write_packet(&Handshake {
            protocol_version: mc_protocol::PROTOCOL_VERSION,
            server_address: "127.0.0.1".into(),
            server_port: address.port(),
            next_state: NextState::Login,
        })
        .await
        .unwrap();
    let mut config = Client::connect(address).await.unwrap();
    config.drive_login(address, "Configuring").await.unwrap();
    config
        .wait_for_frame_id_with_timeout(ClientboundKnownPacks::ID, WAIT)
        .await
        .unwrap();
    if let Some(signal) = signal {
        let status = tokio::process::Command::new("kill")
            .args([signal, &child.id().unwrap().to_string()])
            .status()
            .await
            .unwrap();
        assert!(status.success());
    } else {
        child
            .stdin
            .as_mut()
            .unwrap()
            .write_all(b"stop\n")
            .await
            .unwrap();
    }
    let drain = Duration::from_secs(5);
    let (play, configuration, login) = tokio::join!(
        player.wait_for_frame_id_with_timeout(PlayDisconnect::ID, drain),
        config.wait_for_frame_id_with_timeout(ConfigurationDisconnect::ID, drain),
        login.read_frame_with_timeout(drain),
    );
    let mut play = play.expect("Play Disconnect before EOF");
    assert_closed(&PlayDisconnect::decode(&mut play.body).unwrap().reason_nbt);
    let mut configuration = configuration.expect("Configuration Disconnect before EOF");
    assert_closed(
        &ConfigurationDisconnect::decode(&mut configuration.body)
            .unwrap()
            .reason_nbt,
    );
    let mut login = login.expect("Login Disconnect before EOF");
    assert_eq!(login.id, LoginDisconnect::ID);
    let packet = LoginDisconnect::decode(&mut login.body).unwrap();
    let reason: serde_json::Value = serde_json::from_str(&packet.reason_json).unwrap();
    assert_eq!(reason["translate"], SHUTDOWN);
    assert!(
        timeout(WAIT, child.wait())
            .await
            .unwrap()
            .unwrap()
            .success()
    );
    output.await.unwrap();
}

fn assert_closed(mut nbt: &[u8]) {
    assert_eq!(
        mc_nbt::read_network(&mut nbt).unwrap(),
        mc_nbt::Tag::Compound(vec![(
            "translate".into(),
            mc_nbt::Tag::String(SHUTDOWN.into())
        )])
    );
}

#[tokio::test]
async fn sigterm_delivers_shutdown_on_wire() {
    shutdown_on_wire(Some("-TERM")).await;
}

#[tokio::test]
async fn sigint_delivers_shutdown_on_wire() {
    shutdown_on_wire(Some("-INT")).await;
}

#[tokio::test]
async fn console_stop_delivers_shutdown_on_wire() {
    shutdown_on_wire(None).await;
}
