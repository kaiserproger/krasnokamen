//! Per-connection lifecycle: accept, login/config/play handling, play writer.

use super::*;
use crate::connection::{Connection, Stopping};
use mc_protocol::packets::configuration::ConfigurationDisconnect;
use mc_protocol::packets::login::LoginDisconnect;
use mc_protocol::packets::play::PlayDisconnect;

fn shutdown_reason() -> serde_json::Value {
    serde_json::json!({"translate":"multiplayer.disconnect.server_shutdown"})
}

fn shutdown_packet() -> anyhow::Result<PlayDisconnect> {
    Ok(PlayDisconnect {
        reason_nbt: EdgeServer::disconnect_component(&shutdown_reason())?,
    })
}

async fn stop_configuration(conn: &mut Connection) -> anyhow::Result<()> {
    conn.send_packet(&ConfigurationDisconnect {
        reason_nbt: EdgeServer::disconnect_component(&shutdown_reason())?,
    })
    .await
}

impl EdgeServer {
    /// Queue handles for one Play connection, paced by
    /// `[network] chunks_per_tick_per_player`.
    pub(super) fn connection_handles(
        &self,
        reliable_tx: mpsc::Sender<bytes::Bytes>,
        world_tx: WorldSender,
    ) -> ConnectionHandles {
        ConnectionHandles::new(
            reliable_tx,
            world_tx,
            self.cfg.network.chunks_per_tick_per_player as usize,
        )
    }
}

/// Test-only rendezvous at the admission boundary "native Join submitted, the
/// session not yet registered with `admin`". A test arms it for one UUID; the
/// admission reports arrival and waits for release, so a real op/deop command can
/// run inside the historical window deterministically. Disarmed it is a no-op and
/// non-test builds compile it away.
#[cfg(test)]
type AdmitRendezvous = (
    uuid::Uuid,
    tokio::sync::oneshot::Sender<()>,
    tokio::sync::oneshot::Receiver<()>,
);

#[cfg(test)]
pub(super) static ADMIT_RENDEZVOUS: std::sync::Mutex<Option<AdmitRendezvous>> =
    std::sync::Mutex::new(None);

#[cfg(test)]
pub(super) async fn admit_rendezvous(uuid: uuid::Uuid) {
    let armed = {
        let mut slot = ADMIT_RENDEZVOUS
            .lock()
            .expect("admission rendezvous poisoned");
        if slot.as_ref().is_some_and(|(armed, _, _)| *armed == uuid) {
            slot.take()
        } else {
            None
        }
    };
    if let Some((_, reached, release)) = armed {
        let _ = reached.send(());
        let _ = release.await;
    }
}

/// Register the session and enqueue its native Join under the same fence as
/// op/deop, so a permission update cannot overtake the Join it targets.
pub(super) async fn admit_native_session(
    server: &EdgeServer,
    id: ConnectionId,
    uuid: uuid::Uuid,
    name: String,
    properties: Vec<mc_protocol::packets::login::GameProfileProperty>,
    ip: std::net::IpAddr,
    settings: mc_core::boundary::ClientSettings,
) -> Result<mc_core::core::PlayerSession, mc_core::CoreError> {
    let _guard = server.operator_updates.lock().await;
    server.admin.register(id, uuid, name.clone(), ip);
    // Vanilla `ServerPlayer.getGameProfile()` keeps the login's properties and the tab-list
    // entry enumerates them. Registering after the refusal and inside this fence means a
    // refused duplicate login never reaches the active player's row; the row is keyed by
    // this connection, so its teardown can only remove its own.
    server.profile_properties.set(id, properties);
    let session = server
        .hub
        .join_session(id, uuid, name, server.admin.session_level(id), settings);
    if session.is_err() {
        server.admin.remove(id);
        server.profile_properties.remove(id);
    }
    drop(_guard);
    #[cfg(test)]
    admit_rendezvous(uuid).await;
    session
}

pub(super) fn refresh_join_permission_tree(
    server: &EdgeServer,
    id: ConnectionId,
    burst_level: u8,
) -> anyhow::Result<()> {
    let current = if server.hub.session_locked(id) {
        0
    } else {
        server.admin.session_level(id)
    };
    if current != burst_level {
        server.send(
            id,
            &crate::command_tree::tree(current, server.hub.plugin_commands()),
        )?;
    }
    Ok(())
}

/// Vanilla Netty sets `TCP_NODELAY` on every accepted child channel. Without
/// it a small clientbound frame (keepalive, block ack, position correction)
/// waits behind an in-flight world batch for the delayed ACK, up to ~40 ms of
/// jitter on a high-RTT link.
pub(super) fn tune_game_socket(stream: &TcpStream) -> std::io::Result<()> {
    stream.set_nodelay(true)
}

#[derive(Debug, PartialEq, Eq)]
pub(super) enum AcceptFailure {
    /// One pending connection failed; the listener is fine.
    Transient,
    /// Descriptor/buffer exhaustion while our own sessions hold sockets: wait
    /// for one to end instead of failing the whole server.
    WaitForSession,
    /// Nothing of ours can free the resource, or the listener itself broke.
    Fatal,
}

pub(super) fn accept_failure(error: &std::io::Error, open_sessions: usize) -> AcceptFailure {
    use std::io::ErrorKind;
    match error.kind() {
        ErrorKind::ConnectionAborted | ErrorKind::ConnectionReset | ErrorKind::Interrupted => {
            return AcceptFailure::Transient;
        }
        _ => {}
    }
    // EMFILE, ENFILE, ENOBUFS, ENOMEM.
    let exhausted = matches!(error.raw_os_error(), Some(24 | 23 | 105 | 12));
    if exhausted && open_sessions > 0 {
        AcceptFailure::WaitForSession
    } else {
        AcceptFailure::Fatal
    }
}

struct PrePlayPermit<'a> {
    limiter: &'a crate::conn_limit::AddressLimiter,
    ip: std::net::IpAddr,
}

impl Drop for PrePlayPermit<'_> {
    fn drop(&mut self) {
        self.limiter.release(self.ip);
    }
}

fn pre_play_permit<'a>(
    stream: &TcpStream,
    server: &'a EdgeServer,
) -> anyhow::Result<Option<PrePlayPermit<'a>>> {
    if server.velocity.is_some() {
        return Ok(None);
    }
    let ip = stream.peer_addr()?.ip();
    if !server.pre_play_addresses.admit(ip) {
        warn!(%ip, "too many simultaneous pre-play connections from this address");
        anyhow::bail!("Too many simultaneous pre-play connections from this address");
    }
    Ok(Some(PrePlayPermit {
        limiter: &server.pre_play_addresses,
        ip,
    }))
}

async fn login_handshake(
    conn: &mut Connection,
    server: &EdgeServer,
    peer: &str,
    id: ConnectionId,
) -> anyhow::Result<Option<crate::handshake::HandshakeOutcome>> {
    let Some(handshake) = crate::handshake::read_handshake(
        conn,
        server.cfg.server.accepts_transfers,
        Some(&server.protocols),
    )
    .await
    .inspect_err(|error| {
        warn!(%peer, connection = id.0, stage = "handshake", %error, "connection closed");
    })?
    else {
        warn!(%peer, connection = id.0, stage = "handshake", "handshake refused (disconnect packet sent); connection closed");
        return Ok(None);
    };
    if handshake.next == crate::handshake::NextState::Status {
        crate::status::handle_status(
            conn,
            &server.cfg.server.motd,
            server.cfg.server.max_players,
            server.connections.len(),
            handshake.status_version,
        )
        .await
        .inspect_err(|error| {
            warn!(%peer, connection = id.0, stage = "status", %error, "connection closed");
        })?;
        return Ok(None);
    }
    Ok(Some(handshake))
}

/// Connections accepted during startup or the final checkpoint never enter
/// authentication, configuration or gameplay. Preserve Status, protocol and
/// transfer checks, both address limits and the shared pre-play budget.
pub(super) async fn handle_transition(
    stream: TcpStream,
    server: Arc<EdgeServer>,
    _slot: pre_play_limit::PrePlaySlot,
) -> anyhow::Result<()> {
    let permit = pre_play_permit(&stream, &server)?;
    let peer = stream.peer_addr()?.to_string();
    let mut conn = Connection::new(stream);
    let id = server.connections.alloc_id();
    let login = tokio::time::timeout(
        crate::connection::PRE_PLAY_TOTAL_TIMEOUT,
        login_handshake(&mut conn, &server, &peer, id),
    )
    .await??;
    if login.is_some() {
        let reason = if *server.stop.borrow() {
            shutdown_reason()
        } else {
            serde_json::json!({"text":"Server is still starting"})
        };
        conn.send_packet(&LoginDisconnect {
            reason_json: reason.to_string(),
        })
        .await?;
    }
    drop(permit);
    Ok(())
}

/// Per-connection pipeline. Status connections return after the ping;
/// Play connections run until disconnect or overflow. `pre_play` is the
/// server-wide slot taken by the accept loop and released at the Play handoff.
pub(super) async fn handle_connection(
    stream: TcpStream,
    server: Arc<EdgeServer>,
    pre_play_slot: crate::server::pre_play_limit::PrePlaySlot,
) -> anyhow::Result<()> {
    let peer = stream
        .peer_addr()
        .map(|a| a.to_string())
        .unwrap_or_else(|_| "<unknown>".to_owned());
    let id = server.connections.alloc_id();
    let mut lifecycle = ConnectionLifecycle::new(
        &server.connections,
        &server.admin,
        &server.profile_properties,
        id,
    );
    let cancelled = lifecycle.cancelled.take().expect("one connection owner");
    let result = tokio::select! {
        biased;
        cause = cancelled => {
            // A dropped sender is a registry entry replaced or discarded without a reason.
            let cause = cause.unwrap_or("closer dropped");
            warn!(%peer, connection = id.0, cause, "connection closed by delivery policy");
            Err(anyhow::anyhow!("connection delivery stopped"))
        }
        result = run_connection(stream, Arc::clone(&server), id, peer.clone(), &mut lifecycle, pre_play_slot) => result,
    };
    lifecycle.stop_writer().await;
    result
}

async fn run_connection(
    stream: TcpStream,
    server: Arc<EdgeServer>,
    id: ConnectionId,
    peer: String,
    lifecycle: &mut ConnectionLifecycle<'_>,
    pre_play_slot: crate::server::pre_play_limit::PrePlaySlot,
) -> anyhow::Result<()> {
    let permit = pre_play_permit(&stream, &server)?;
    let mut conn = Connection::new(stream);
    let pre_play = async {
        let Some(handshake) = login_handshake(&mut conn, &server, &peer, id).await? else {
            return Ok(None);
        };
        // A valid Login handshake is the first point at which a Minecraft
        // Disconnect has a defined codec. Keep this watch through Play.
        conn.watch_stop(server.stop.subscribe());

        // --- Login (offline, or online verification when configured). ---
        let peer_ip = stream_peer_ip(&peer);
        let outcome = match crate::login::handle_login_admitted(
            &mut conn,
            &crate::login::LoginOpts {
                online_mode: server.cfg.auth.online_mode,
                compression_threshold: crate::login::DEFAULT_COMPRESSION_THRESHOLD,
                velocity: server.velocity.clone(),
            },
            server.online_authentication.as_ref(),
            peer_ip,
            |uuid, ip| server.admin.admission(uuid, ip, false),
        )
        .await
        {
            Ok(outcome) => outcome,
            Err(error) if error.is::<Stopping>() => {
                if conn.finish_stop() {
                    stop_configuration(&mut conn).await?;
                } else {
                    conn.send_packet(&LoginDisconnect {
                        reason_json: shutdown_reason().to_string(),
                    })
                    .await?;
                }
                return Ok(None);
            }
            Err(error) => {
                warn!(%peer, connection = id.0, stage = "login", %error, "connection closed");
                return Err(error);
            }
        };
        let Some(outcome) = outcome else {
            warn!(%peer, connection = id.0, stage = "login", "login rejected (disconnect packet sent); connection closed");
            return Ok(None);
        };
        let version = handshake
            .status_version
            .unwrap_or(mc_data::protocol_versions::Version {
                release: mc_protocol::TARGET_RELEASE,
                protocol: mc_protocol::PROTOCOL_VERSION,
            });
        tracing::info!(
            %peer, connection = id.0, name = %outcome.name, protocol = version.protocol,
            release = version.release, "login admitted"
        );
        Ok(Some(outcome))
    };
    let Some(outcome) = tokio::time::timeout(crate::connection::PRE_PLAY_TOTAL_TIMEOUT, pre_play)
        .await
        .map_err(|_| anyhow::anyhow!("total login deadline exceeded"))??
    else {
        return Ok(());
    };

    if *server.stop.borrow() {
        conn.finish_stop();
        return stop_configuration(&mut conn).await;
    }
    // Vanilla `verifyLoginAndFinishConnectionSetup` runs `canPlayerLogin` (server full) before
    // `disconnectAllPlayersWithProfile`: a full server refuses a same-profile login and the
    // session in Play is not kicked.
    if server
        .connections
        .is_full(server.cfg.server.max_players as usize)
        && !server.admin.sessions_for_uuid(outcome.uuid).is_empty()
        && server
            .admin
            .admission(
                outcome.uuid,
                outcome.remote_address.or(stream_peer_ip(&peer)),
                true,
            )
            .is_some()
    {
        warn!(%peer, connection = id.0, name = %outcome.name, "login refused: server full, same profile in Play");
        conn.send_packet(
            &mc_protocol::packets::configuration::ConfigurationDisconnect {
                reason_nbt: crate::connection::text_component_nbt("The server is full!")?,
            },
        )
        .await?;
        return Ok(());
    }
    // Vanilla kicks a session of the profile already in Play when the newer login finishes,
    // not when its configuration ends (that late finisher is refused in the core's Join).
    anyhow::ensure!(
        server.hub.submit(PlayerInput::ProfileLogin {
            connection: id,
            uuid: outcome.uuid,
        }),
        "authoritative login admission queue is full or stopped"
    );

    // Configuration has its own per-read and resource-pack deadlines.
    let profile = conn.profile().cloned();
    let (data, tags) = match &profile {
        Some(profile) => (&profile.data, &profile.tags),
        None => (&*server.data, &*server.tags),
    };
    let config_outcome = match crate::configuration::handle_configuration_with_horizon(
        &mut conn,
        data,
        tags,
        server.loader_manifest.as_ref(),
        server.loader_required,
        &server.cfg.resource_pack,
        server
            .cfg
            .horizon_lod
            .enabled
            .then_some(server.cfg.horizon_lod.distance_chunks),
    )
    .await
    {
        Ok(outcome) => outcome,
        Err(error) if error.is::<Stopping>() => {
            return if conn.finish_stop() {
                conn.send_packet(&shutdown_packet()?).await
            } else {
                stop_configuration(&mut conn).await
            };
        }
        Err(error) => {
            warn!(%peer, connection = id.0, stage = "configuration", name = %outcome.name, %error, "connection closed");
            return Err(error);
        }
    };
    drop(permit);
    // Access-list changes during Configuration revoke admission before Join.
    if let Some(reason) =
        server
            .connections
            .admit(id, server.cfg.server.max_players as usize, |full| {
                server.admin.admission(
                    outcome.uuid,
                    outcome.remote_address.or(stream_peer_ip(&peer)),
                    full,
                )
            })
    {
        warn!(%peer, %reason, "admission refused after configuration");
        conn.send_packet(&mc_protocol::packets::play::PlayDisconnect {
            reason_nbt: crate::connection::text_component_nbt(
                "Server is full or access was revoked",
            )?,
        })
        .await?;
        return Ok(());
    }

    // The radius and locale precede Join on the reliable queue: the first
    // residency reconciliation never expands this client to the server-wide
    // maximum, and a dialog opened right after join already reads the client
    // language. A recorder always takes the server-wide maximum.
    let recorder = server.cfg.recorder.grants(
        &outcome.name,
        stream_peer_ip(&peer),
        server.cfg.proxy.mode != crate::config::ProxyMode::None,
    );
    if !recorder && server.cfg.recorder.is_recorder(&outcome.name) {
        warn!(%peer, name = %outcome.name, "recorder name from a remote or proxied peer joins as a player; set [recorder] allow_remote to grant it");
    }
    let view_distance = effective_view_distance(
        config_outcome.client_view_distance,
        server.cfg.server.view_distance,
        recorder,
    );
    let ip = outcome
        .remote_address
        .or(stream_peer_ip(&peer))
        .ok_or_else(|| anyhow::anyhow!("cannot admit player {peer}: remote IP unavailable"))?;
    // The pump may already plan this connection's first snapshot during Join.
    conn.publish_item_models(id);
    let admission = admit_native_session(
        &server,
        id,
        outcome.uuid,
        outcome.name.clone(),
        outcome.properties,
        ip,
        mc_core::boundary::ClientSettings {
            view_distance: view_distance as u8,
            locale: config_outcome.client_language.clone(),
            chat_visibility: config_outcome.client_chat_visibility,
        },
    );
    let Ok(admitted) = conn.while_running(admission).await else {
        conn.finish_stop();
        return conn.send_packet(&shutdown_packet()?).await;
    };
    lifecycle.native = Some(admitted.inspect_err(|error| {
        warn!(%peer, connection = id.0, stage = "join-submit", name = %outcome.name, %error, "native session refused; connection closed");
    })?);

    // --- Wait for our Joined (bounded): the tick loop answers with the
    // --- entity id, spawn and rotation the burst needs.
    let JoinedSpawn {
        entity,
        position: spawn,
        rotation,
        game_mode,
        selected_slot,
        dimension,
    } = match conn
        .while_running(wait_for_join(
            &server,
            id,
            recorder,
            config_outcome.client_view_distance,
            &config_outcome.client_language,
            config_outcome.client_chat_visibility,
        ))
        .await
    {
        Ok(Ok(joined)) => joined,
        Err(_) => {
            conn.finish_stop();
            return conn.send_packet(&shutdown_packet()?).await;
        }
        Ok(Err(error)) => {
            warn!(%peer, connection = id.0, stage = "join-wait", name = %outcome.name, %error, "connection closed");
            // Vanilla `handleConfigurationFinished` has already switched its outbound
            // protocol to Play when it refuses a duplicate login, so the refusal is a Play
            // disconnect carrying the reason (26.3 javap ServerConfigurationPacketListenerImpl).
            if let Some(reason) = server.connections.take_disconnect_reason(id) {
                conn.send_packet(&mc_protocol::packets::play::PlayDisconnect {
                    reason_nbt: crate::connection::text_component_nbt(&reason)?,
                })
                .await?;
            }
            return Err(error);
        }
    };

    if config_outcome.loader_session.is_some() {
        // The input follows Join on the same reliable authority queue. It is
        // never inferred from declared bundles or a client-provided brand.
        let ready = PlayerInput::PluginClientReady { connection: id };
        anyhow::ensure!(
            server.hub.submit(ready),
            "authoritative Loader session admission queue is full or stopped"
        );
    }

    // --- Join burst (compressed from here on). ---
    let simulation_distance = i32::from(server.cfg.server.simulation_distance);
    let burst_op_level = if server.hub.session_locked(id) {
        0
    } else {
        server.admin.session_level(id)
    };
    let recipes = match crate::recipes::for_join(&server.hub.current_registry()) {
        Ok(recipes) => recipes,
        Err(error) => {
            warn!(%peer, connection = id.0, stage = "join-burst", name = %outcome.name, %error, "connection closed");
            return Err(error);
        }
    };
    if let Err(error) = crate::play::send_join_burst(crate::play::JoinBurst {
        conn: &mut conn,
        data: &server.data,
        viewer_entity: entity,
        dimension,
        pos: spawn,
        rotation,
        view_distance,
        simulation_distance,
        game_mode,
        selected_slot,
        recipes: &recipes,
        op_level: burst_op_level,
        plugin_commands: server.hub.plugin_commands(),
        online_mode: server.cfg.auth.online_mode,
    })
    .await
    {
        if error.is::<Stopping>() {
            conn.finish_stop();
            return conn.send_packet(&shutdown_packet()?).await;
        }
        warn!(%peer, connection = id.0, stage = "join-burst", name = %outcome.name, %error, "connection closed");
        return Err(error);
    }

    // The pump replays this connection's stashed changes on the same viewer
    // that will plan its first world snapshot.
    let (reliable_tx, reliable_rx) =
        mpsc::channel::<bytes::Bytes>(crate::fanout::RELIABLE_QUEUE_BOUND);
    let (world_tx, world_rx) = world_queue_for(&server.cfg.recorder, recorder);
    let Ok(operator_guard) = conn.while_running(server.operator_updates.lock()).await else {
        conn.finish_stop();
        return conn.send_packet(&shutdown_packet()?).await;
    };
    server
        .connections
        .register(id, server.connection_handles(reliable_tx, world_tx), || {
            server.hub.published_knockback_count(id)
        })?;
    server.connections.set_name(id, outcome.name.clone());
    refresh_join_permission_tree(&server, id, burst_op_level)?;
    drop(operator_guard);
    // Play: this session now counts against `max_players`, not the
    // server-wide pre-play cap.
    drop(pre_play_slot);
    server.feedback(
        id,
        mc_core::settlements::welcome(Some(&config_outcome.client_language)),
    )?;
    // Far-terrain LOD: only the negotiated native client is told about it and
    // may ask for tiles (`[lod]`).
    let native_client = config_outcome
        .loader_session
        .as_ref()
        .is_some_and(|session| session.platform() == mc_loader::LoaderPlatform::Native);
    let mut lod = (server.cfg.lod.enabled && native_client)
        .then(|| crate::lod::LodConnection::new(spawn, entity, server.hub.subscribe()));
    if lod.is_some()
        && let Some(handles) = server.connections.get(id)
    {
        for frame in crate::lod::hello_frames(&server)? {
            let _ = handles.reliable_tx.try_send(frame);
        }
    }
    let mut horizon_lod = None;
    let (dh_tx, dh_rx) = mpsc::channel(128);
    let dh =
        server.dh.as_ref().filter(|_| !native_client).map(|_| {
            crate::dh::Connection::start(Arc::clone(&server), id, entity, dimension, dh_tx)
        });
    if dh.is_some()
        && let Some(handles) = server.connections.get(id)
    {
        let _ = handles.reliable_tx.try_send(crate::dh::advertisement()?);
    }
    let computer = if server.cfg.computer.enabled {
        Some(crate::computer::Connection::start(
            Arc::clone(&server),
            id,
            entity,
            peer.parse()?,
        ))
    } else {
        None
    };
    // Krasnokamen Loader clients (native, or the Fabric mod that admitted the monitor
    // bundle's `krasnokamen:screen` channel) take part in screen sharing.
    let screen_client = supports_screen_sharing(
        config_outcome
            .loader_session
            .as_ref()
            .map(|session| session.platform()),
    );
    let screen = screen_client.then(|| {
        tracing::info!(
            connection = id.0,
            platform = ?config_outcome.loader_session.as_ref().map(|s| s.platform()),
            "screen service started for admitted loader session"
        );
        crate::screen_service::Connection::start(
            Arc::clone(&server),
            id,
            entity,
            outcome.uuid,
            outcome.name.clone(),
        )
    });

    let voice = native_client.then(|| {
        crate::voice_service::Connection::start(
            Arc::clone(&server),
            id,
            entity,
            outcome.uuid,
            outcome.name.clone(),
        )
    });
    let svc = crate::svc_service::Connection::start(
        Arc::clone(&server),
        id,
        entity,
        outcome.uuid,
        outcome.name.clone(),
    );

    // --- Play: reads and writes progress independently. A writer task owns
    // --- the write half (keepalive, then reliable before world); this task
    // --- reads inputs, so a slow socket write never delays the client's
    // --- inputs/acks. Queue discipline: a full reliable queue disconnects
    // --- at route time; world packets are planned within free slots.
    let mut decode_state = crate::decode::DecodeState::default();
    let mut inputs = Vec::new();
    let mut sheds = 0u32;
    let mut packet_limiter = PacketLimiter::new(&server.cfg.anti_cheat);
    let mut pending_frames = PendingPlayFrames::default();
    let (mut reader, writer) = conn.into_play_halves();
    let (keepalive_tx, keepalive_rx) = mpsc::channel(1);
    lifecycle.writer = Some(tokio::spawn(play_writer(
        writer,
        Arc::clone(&server.net_counters),
        Arc::clone(&server.connections),
        id,
        outcome.uuid,
        PlayReceivers {
            reliable: reliable_rx,
            world: world_rx,
            dh: dh_rx,
            keepalive: keepalive_rx,
        },
    )));
    let writer_task = lifecycle.writer.as_mut().expect("one writer owner");
    let mut writer_finished = false;
    // The writer records its own terminal stage; the loop records only a stage the
    // writer did not count, judged by the registry's own rule, so one session counts
    // its end exactly once and an abnormal loop stage (a protocol fault, an
    // undeliverable kick) still stands when the writer's own end was a normal one.
    let mut writer_recorded = false;
    let exit_stage: &'static str = 'play_loop: loop {
        tokio::select! {
            ended = &mut *writer_task => {
                writer_finished = true;
                match ended {
                    Ok((stage, Some(reason))) => {
                        writer_recorded = ConnectionRegistry::close_cause_counts(stage);
                        warn!(%peer, connection = id.0, stage = "play", name = %outcome.name, reason = %reason, "core-ordered disconnect flushed; connection closed");
                        break 'play_loop stage;
                    }
                    Ok((stage, None)) => {
                        writer_recorded = ConnectionRegistry::close_cause_counts(stage);
                        break 'play_loop stage;
                    }
                    Err(_) => break 'play_loop "writer-panicked",
                }
            }
            // No read deadline in Play: client silence is governed by
            // keepalive, never by the pre-play 10 s timeout.
            frame = async {
                if let Some(frame) = pending_frames.pop_front() {
                    Ok((frame, true))
                } else {
                    reader.read_frame().await.map(|frame| (frame, false))
                }
            } => {
                let (frame, admitted) = match frame {
                    Ok(frame) => frame,
                    Err(error) => {
                        warn!(%peer, connection = id.0, stage = "play-read", name = %outcome.name, error = %format_args!("{error:#}"), "connection closed");
                        break 'play_loop "read-frame";
                    }
                };
                if !admitted && !packet_limiter.allow(&frame) {
                    let packet = match &frame {
                        Serverbound::Frame(frame) => Some(frame.id),
                        Serverbound::LegacySwing(_) => None,
                    };
                    warn!(%peer, connection = id.0, stage = "play-rate-limit", name = %outcome.name, ?packet, "play packet rate limit exceeded");
                    if let Err(error) = server.kick(id, serde_json::json!({"text":"Too many packets of this type"})) {
                        warn!(%peer, connection = id.0, %error, "rate-limit kick undeliverable; connection closed");
                        break 'play_loop "rate-limit-kick";
                    }
                    continue;
                }
                match frame {
                    Serverbound::LegacySwing(hand) => {
                        inputs.push(PlayerInput::LegacySwing { connection: id, hand });
                    }
                    Serverbound::Frame(frame) => {
                        if frame.id == mc_protocol::packets::play::ServerboundKeepAlive::ID {
                            if let Err(stage) = forward_keepalive(&frame.body, &keepalive_tx) {
                                break 'play_loop stage;
                            }
                            continue;
                        }
                        match server.handle_edge_frame(id, frame.id, &frame.body).await {
                            Ok(true) => continue,
                            Ok(false) => {}
                            Err(error) => {
                                warn!(%error, connection = id.0, "edge command decode/delivery failed");
                                break 'play_loop "edge-command-error";
                            }
                        }
                        if let Some(voice) = &voice
                            && frame.id == mc_protocol::packets::play::ServerboundCustomPayload::ID
                        {
                            match crate::voice_service::payload(&frame.body) {
                                Ok(Some(payload)) => {
                                    voice.receive(&payload);
                                    continue;
                                }
                                Ok(None) => {}
                                Err(error) => {
                                    warn!(%error, connection = id.0, "voice packet malformed");
                                    break 'play_loop "voice-decode";
                                }
                            }
                        }
                        if let Some(svc) = &svc
                            && frame.id == mc_protocol::packets::play::ServerboundCustomPayload::ID
                            && let Some((channel, payload)) = crate::svc_service::payload(&frame.body)
                        {
                            svc.receive(&channel, &payload);
                            continue;
                        }
                        if let Some(screen) = &screen
                            && frame.id == mc_protocol::packets::play::ServerboundCustomPayload::ID
                        {
                            match crate::screen_service::payload(&frame.body) {
                                Ok(Some(payload)) => {
                                    screen.receive(&payload);
                                    continue;
                                }
                                Ok(None) => {}
                                Err(error) => {
                                    warn!(%error, connection = id.0, "screen packet malformed");
                                    break 'play_loop "screen-decode";
                                }
                            }
                        }
                        if let Some(computer) = &computer
                            && frame.id == mc_protocol::packets::play::ServerboundCustomPayload::ID
                        {
                            match crate::computer::payload(&frame.body) {
                                Ok(Some(payload)) => {
                                    if let Err(error) = computer.receive(&payload) {
                                        warn!(%error, connection = id.0, "computer input refused");
                                        break 'play_loop "computer-input";
                                    }
                                    continue;
                                }
                                Ok(None) => {}
                                Err(error) => {
                                    warn!(%error, connection = id.0, "computer packet malformed");
                                    break 'play_loop "computer-decode";
                                }
                            }
                        }
                        if server.cfg.horizon_lod.enabled
                            && frame.id == mc_protocol::packets::play::ServerboundCustomPayload::ID
                            && let Some(payload) = crate::horizon_lod::payload(&frame.body)
                        {
                            let horizon = horizon_lod.get_or_insert_with(|| {
                                crate::horizon_lod::Connection::new(
                                    spawn,
                                    entity,
                                    server.hub.subscribe(),
                                    dimension == mc_core::dimensions::Dimension::Overworld,
                                )
                            });
                            horizon.request(&server, id, &payload);
                            continue;
                        }
                        if let Some(dh) = &dh
                            && frame.id == mc_protocol::packets::play::ServerboundCustomPayload::ID
                            && let Some(payload) = crate::dh::payload(&frame.body)
                        {
                            dh.receive(payload);
                            continue;
                        }
                        if let Some(lod) = &mut lod
                            && frame.id == mc_protocol::packets::play::ServerboundCustomPayload::ID
                            && let Some(payload) = crate::lod::request_payload(&frame.body)
                        {
                            if let Err(error) = lod.request(&server, id, &payload) {
                                warn!(%peer, connection = id.0, stage = "lod-request", name = %outcome.name, %error, "connection closed");
                                break 'play_loop "lod-request-decode";
                            }
                            continue;
                        }
                        // A Loader view request is admitted only from the connection
                        // that completed Configuration negotiation. It bypasses the
                        // generic decoder so the same custom payload is never decoded
                        // twice, while other Loader action-channel messages remain
                        // intentionally inert until their native authorities land.
                        let handled_loader = if config_outcome.loader_session.is_some()
                            && frame.id == mc_protocol::packets::play::ServerboundCustomPayload::ID
                        {
                            match loader_view_ingress(
                                server
                                    .loader_manifest
                                    .as_ref()
                                    .expect("negotiated Loader session retains its manifest"),
                                id,
                                &frame.body,
                            ) {
                                Ok(LoaderViewIngress::NotLoader) => false,
                                Ok(LoaderViewIngress::Discard) => true,
                                Ok(LoaderViewIngress::Request(input)) => {
                                    inputs.push(input);
                                    true
                                }
                                Err(error) => {
                                    warn!(%peer, connection = id.0, stage = "loader-view-decode", name = %outcome.name, %error, "connection closed");
                                    break 'play_loop "loader-view-decode";
                                }
                            }
                        } else {
                            false
                        };
                        if !handled_loader
                            && let Err(reason) = crate::decode::decode_play_frame(
                                id,
                                frame.id,
                                &frame.body,
                                &mut decode_state,
                                &mut inputs,
                            )
                        {
                            warn!(%peer, connection = id.0, stage = "play-decode", name = %outcome.name, frame = frame.id, reason = %reason, "connection closed");
                            if reason == crate::decode::ILLEGAL_CHAT_CHARACTERS {
                                server.kick(id, serde_json::json!({"translate":"multiplayer.disconnect.illegal_characters"}))?;
                                if let Ok((stage, _)) = (&mut *writer_task).await {
                                    writer_recorded = ConnectionRegistry::close_cause_counts(stage);
                                }
                                writer_finished = true;
                                break 'play_loop "illegal-chat-characters";
                            }
                            break 'play_loop "decode-error";
                        }
                    }
                }
                if inputs.iter().any(|input| matches!(input, PlayerInput::Respawn { .. }))
                    && let Some(dh) = &dh
                {
                    dh.respawn();
                }
                for mut input in inputs.drain(..) {
                    // Mutes block communication, not unrelated command rights.
                    if input.is_communication()
                        && !server.hub.session_locked(id)
                        && server
                            .admin
                            .uuid_of(id)
                            .is_some_and(|uuid| server.admin.muted(uuid))
                    {
                        if let Err(error) = server.feedback(id, "You are muted.") {
                            warn!(%peer, connection = id.0, %error, "mute feedback undeliverable; connection closed");
                            break 'play_loop "mute-feedback";
                        }
                        continue;
                    }
                    if let PlayerInput::Command { command, permission_level, .. } = &mut input {
                        // A locked session keeps no edge-cached permission: no
                        // username or op-list state may escalate it. The fence
                        // refuses admin roots and the native gate admits only
                        // login/register roots at level 0.
                        *permission_level = if server.hub.session_locked(id) {
                            0
                        } else {
                            server.admin.session_level(id)
                        };
                        let completed = tokio::select! {
                            ended = &mut *writer_task => {
                                writer_finished = true;
                                match ended {
                                    Ok((stage, _)) => {
                                        writer_recorded = ConnectionRegistry::close_cause_counts(stage);
                                        break 'play_loop stage;
                                    }
                                    Err(_) => break 'play_loop "writer-panicked",
                                }
                            }
                            completed = await_play_operation(
                                server.execute_admin_command(id, command, *permission_level),
                                &mut reader,
                                &keepalive_tx,
                                &mut pending_frames,
                                &mut packet_limiter,
                            ) => completed,
                        };
                        let completed = match completed {
                            Ok(completed) => completed,
                            Err(error) if error.is::<PendingPlayOverflow>() || error.is::<PendingPlayRateLimit>() => {
                                warn!(%error, connection = id.0, "administrative input rejected; disconnecting");
                                server.kick(id, serde_json::json!({"text": error.to_string()}))?;
                                if let Ok((stage, _)) = (&mut *writer_task).await {
                                    writer_recorded = ConnectionRegistry::close_cause_counts(stage);
                                }
                                writer_finished = true;
                                break 'play_loop "admin-input-overflow";
                            }
                            Err(error) => {
                                warn!(%error, connection = id.0, "administrative wait read failed");
                                break 'play_loop "admin-wait-read";
                            }
                        };
                        match completed {
                            Ok(true) => continue,
                            Ok(false) => {}
                            Err(error) => {
                                warn!(%error, connection = id.0, "administrative command failed");
                                break 'play_loop "admin-command-error";
                            }
                        }
                        // A locked session always reaches the native gate, which
                        // answers every non-login command with the login hint.
                        if !server.hub.session_locked(id)
                            && !crate::command_tree::permitted(
                            command,
                            *permission_level,
                            server.hub.plugin_commands(),
                        ) {
                            if server.feedback(id, "Unknown or incomplete command").is_err() {
                                break 'play_loop "command-feedback-overflow";
                            }
                            continue;
                        }
                    }
                    let submitted = match server.hub.admit_build(input).await {
                        Ok(input) => server.hub.submit(input),
                        Err(refusal) => server.hub.resync_build(refusal),
                    };
                    if submitted {
                        sheds = 0;
                    } else {
                        sheds += 1;
                        if sheds >= MAX_SUBMIT_SHEDS {
                            warn!(%peer, connection = id.0, stage = "play-submit", name = %outcome.name, "hub queue full; connection closed");
                            break 'play_loop "submit-shed";
                        }
                    }
                }
            }
        }
    };
    if !writer_finished {
        // Wait for the cancelled writer to drop its socket half, so the
        // session's end (which re-opens accept after fd exhaustion) really
        // means the socket is released.
        if !*server.stop.borrow() {
            writer_task.abort();
        }
        if let Ok((stage, _)) = writer_task.await {
            // The writer finished before the abort: it may have counted its own
            // abnormal stage, so the loop must not add a second cause.
            writer_recorded = ConnectionRegistry::close_cause_counts(stage);
        }
    }
    lifecycle.writer.take();
    if !writer_recorded {
        server.connections.record_close_cause(exit_stage);
    }
    warn!(%peer, connection = id.0, stage = "play", exit = exit_stage, name = %outcome.name, "connection closed");

    Ok(())
}

/// Account frame overhead too, so empty packets cannot grow the queue unbounded.
const PENDING_PLAY_BYTES: usize = 1024 * 1024;

#[derive(Default)]
pub(super) struct PendingPlayFrames {
    frames: std::collections::VecDeque<Serverbound>,
    bytes: usize,
}

#[derive(Debug, thiserror::Error)]
#[error("Too much pending input while an administrative command is running (1 MiB limit)")]
struct PendingPlayOverflow;

#[derive(Debug, thiserror::Error)]
#[error("Too many packets of this type")]
struct PendingPlayRateLimit;

impl PendingPlayFrames {
    fn cost(frame: &Serverbound) -> usize {
        std::mem::size_of_val(frame)
            + match frame {
                Serverbound::Frame(frame) => frame.body.len(),
                Serverbound::LegacySwing(_) => 0,
            }
    }

    fn push(&mut self, frame: Serverbound) -> Result<(), PendingPlayOverflow> {
        let cost = Self::cost(&frame);
        if cost > PENDING_PLAY_BYTES - self.bytes {
            return Err(PendingPlayOverflow);
        }
        self.bytes += cost;
        self.frames.push_back(frame);
        Ok(())
    }

    pub(super) fn pop_front(&mut self) -> Option<Serverbound> {
        let frame = self.frames.pop_front()?;
        self.bytes -= Self::cost(&frame);
        Some(frame)
    }

    #[cfg(test)]
    pub(super) fn is_empty(&self) -> bool {
        self.frames.is_empty()
    }
}

fn forward_keepalive(body: &[u8], replies: &mpsc::Sender<i64>) -> Result<(), &'static str> {
    let mut body = body;
    let reply = mc_protocol::packets::play::ServerboundKeepAlive::decode(&mut body)
        .map_err(|_| "keepalive-malformed")?;
    if !body.is_empty() {
        return Err("keepalive-malformed");
    }
    replies
        .try_send(reply.id)
        .map_err(|_| "keepalive-reply-overflow")
}

/// Keep reading control frames while ordered administrative completion is pending.
pub(super) async fn await_play_operation<F: Future>(
    operation: F,
    reader: &mut crate::connection::PlayReader,
    keepalive: &mpsc::Sender<i64>,
    pending: &mut PendingPlayFrames,
    limiter: &mut PacketLimiter,
) -> anyhow::Result<F::Output> {
    tokio::pin!(operation);
    loop {
        tokio::select! {
            biased;
            completed = &mut operation => return Ok(completed),
            frame = reader.read_frame() => {
                let frame = frame?;
                if !limiter.allow(&frame) {
                    return Err(PendingPlayRateLimit.into());
                }
                if let Serverbound::Frame(frame) = &frame
                    && frame.id == mc_protocol::packets::play::ServerboundKeepAlive::ID
                {
                    forward_keepalive(&frame.body, keepalive).map_err(anyhow::Error::msg)?;
                } else {
                    pending.push(frame)?;
                }
            }
        }
    }
}

pub(super) struct PlayReceivers {
    pub(super) reliable: mpsc::Receiver<bytes::Bytes>,
    pub(super) world: WorldReceiver,
    pub(super) dh: mpsc::Receiver<crate::dh::Outbound>,
    pub(super) keepalive: mpsc::Receiver<i64>,
}

/// What one keepalive-channel event means for the writer.
pub(super) enum KeepaliveReply {
    /// The session ends with this stage.
    End(&'static str),
    /// A reply to the outstanding challenge (its value is the challenge).
    Reply,
}

/// Classify one `keepalive_rx.recv()` result against the outstanding challenge.
///
/// A dropped sender is the play loop ending (it dropped its half on cancel or after
/// its own exit): that is a normal session end, never an invalid reply, so a
/// cancelling session is not counted as a protocol fault. A reply that is not the
/// outstanding challenge is the protocol fault it always was.
pub(super) fn keepalive_reply(reply: Option<i64>, pending: Option<i64>) -> KeepaliveReply {
    match reply {
        None => KeepaliveReply::End("keepalive-closed"),
        Some(reply) if Some(reply) != pending => KeepaliveReply::End("keepalive-invalid-reply"),
        Some(_) => KeepaliveReply::Reply,
    }
}
pub(super) fn smooth_latency(previous: i32, rtt: i32) -> i32 {
    ((i64::from(previous) * 3 + i64::from(rtt)) / 4) as i32
}

/// Play writer task: keepalive first, then reliable before world, so a
/// reliable frame never waits behind a world backlog. Frames already queued
/// go out together in one write (one syscall instead of one per frame),
/// taken in the same priority order and bounded by [`WRITE_BATCH_BYTES`].
/// Returns the exit stage and, for a core-ordered kick, its reason.
pub(super) async fn play_writer(
    writer: crate::connection::PlayWriter,
    net_counters: Arc<NetCounters>,
    connections: Arc<ConnectionRegistry>,
    id: ConnectionId,
    profile_id: uuid::Uuid,
    receivers: PlayReceivers,
) -> (&'static str, Option<String>) {
    let ended = write_play(
        writer,
        net_counters,
        Arc::clone(&connections),
        id,
        profile_id,
        receivers,
    )
    .await;
    // A socket write failure is known here and nowhere else: record it before
    // the stage becomes a log line (PERF-RECEIPT-HAS-NO-ERROR-COUNTER-ROLLUP).
    // The play loop reads this stage from the join handle and decides with
    // `ConnectionRegistry::close_cause_counts` whether it was counted here, so
    // the session's end enters the rollup once.
    connections.record_close_cause(ended.0);
    ended
}

async fn write_play(
    mut writer: crate::connection::PlayWriter,
    net_counters: Arc<NetCounters>,
    connections: Arc<ConnectionRegistry>,
    id: ConnectionId,
    profile_id: uuid::Uuid,
    receivers: PlayReceivers,
) -> (&'static str, Option<String>) {
    let PlayReceivers {
        reliable: mut reliable_rx,
        world,
        dh: mut dh_rx,
        keepalive: mut keepalive_rx,
    } = receivers;
    let mut world_rx = world.for_play();
    let stopping = writer.stop.take();
    let stop = async move {
        if let Some(mut stop) = stopping {
            let _ = stop.wait_for(|stopping| *stopping).await;
        } else {
            std::future::pending::<()>().await;
        }
    };
    tokio::pin!(stop);
    // Vanilla Play KeepAlive: the server pings every 15 s and the client
    // kicks after ~30 s of silence. Without this a parked-but-live
    // connection looks dead to vanilla even while the pump is healthy.
    let mut keepalive = tokio::time::interval(std::time::Duration::from_secs(15));
    keepalive.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
    // Skip the immediate first tick: the join burst just spoke.
    keepalive.reset();
    let mut challenge = 0_i64;
    let mut pending = None;
    let mut reply_deadline = tokio::time::Instant::now();
    let mut sent_at = tokio::time::Instant::now();
    let mut latency = 0_i32;
    let mut batch: Vec<u8> = Vec::with_capacity(WRITE_BATCH_BYTES);
    loop {
        let mut reliable = false;
        tokio::select! {
            biased;
            _ = &mut stop => {
                // Finish the finite reliable prefix (including /stop feedback),
                // not stale world traffic. The terminal write does not need
                // queue credit and cannot be overtaken by a new publication.
                let result = async {
                    for _ in 0..reliable_rx.len() {
                        let bytes = reliable_rx.try_recv()?;
                        writer.write_bytes(&bytes).await?;
                        net_counters.bytes_written.fetch_add(bytes.len() as u64, Ordering::Relaxed);
                    }
                    writer.send_packet(&shutdown_packet()?).await
                }.await;
                if let Err(error) = result {
                    warn!(%error, connection = id.0, "shutdown disconnect write failed");
                    return ("reliable-write-failed", None);
                }
                return ("core-disconnect", Some(shutdown_reason().to_string()));
            }
            _ = tokio::time::sleep_until(reply_deadline), if pending.is_some() => {
                return ("keepalive-timeout", None);
            }
            reply = keepalive_rx.recv(), if !keepalive_rx.is_closed() => {
                if let KeepaliveReply::End(stage) = keepalive_reply(reply, pending) {
                    return (stage, None);
                }
                let rtt = i32::try_from(sent_at.elapsed().as_millis()).unwrap_or(i32::MAX);
                latency = smooth_latency(latency, rtt);
                // Vanilla does not broadcast per keepalive reply: PlayerList
                // sends one UPDATE_LATENCY listing every player per 601 ticks.
                // Record here; the pump broadcasts (pump.rs `broadcast_latencies`).
                connections.set_latency(id, profile_id, latency);
                pending = None;
                continue;
            }
            _ = keepalive.tick() => {
                if pending.is_some() {
                    continue;
                }
                challenge = challenge.wrapping_add(1);
                sent_at = tokio::time::Instant::now();
                pending = Some(challenge);
                reply_deadline = tokio::time::Instant::now() + std::time::Duration::from_secs(30);
                let packet = mc_protocol::packets::play::ClientboundKeepAlive {
                    id: challenge,
                };
                if let Err(error) = writer.send_packet(&packet).await {
                    warn!(%error, connection = id.0, "keepalive write failed");
                    return ("keepalive-write-failed", None);
                }
                continue;
            }
            // Observe the world head first, without claiming it. The same
            // ordered drain below applies to wakeups and subsequent frames.
            ready = world_rx.ready() => {
                if (!ready || reliable_rx.is_closed()) && reliable_rx.is_empty() {
                    return ("pump-closed", None);
                }
            }
            msg = reliable_rx.recv() => {
                let Some(bytes) = msg else { return ("pump-closed", None) };
                batch.extend_from_slice(&bytes);
                reliable = true;
            }
            msg = dh_rx.recv(), if !dh_rx.is_closed() || !dh_rx.is_empty() => {
                if let Some(message) = msg {
                    if !message.valid() { continue; }
                    // Never batch DH ahead of queued ordinary gameplay.
                    if let Err(error) = writer.write_bytes(&message.bytes).await {
                        warn!(%error, connection = id.0, "dh write failed");
                        return ("dh-write-failed", None);
                    }
                    net_counters.bytes_written.fetch_add(message.bytes.len() as u64, Ordering::Relaxed);
                }
                continue;
            }
        }
        while batch.len() < WRITE_BATCH_BYTES {
            let Some(control) = world_rx.append_next(&mut reliable_rx, &mut batch) else {
                break;
            };
            reliable |= control;
        }
        if batch.is_empty() {
            // Only stale world groups were ready.
            continue;
        }
        if let Err(error) = writer.write_bytes(&batch).await {
            warn!(%error, connection = id.0, reliable, bytes = batch.len(), "play write failed");
            return (
                if reliable {
                    "reliable-write-failed"
                } else {
                    "world-write-failed"
                },
                None,
            );
        }
        net_counters
            .bytes_written
            .fetch_add(batch.len() as u64, Ordering::Relaxed);
        batch.clear();
        // The queue check shares the publication lock with edge-ordered kicks.
        let terminal_reason = if reliable {
            let mut inner = connections.inner.lock();
            if reliable_rx.is_empty() {
                inner.disconnect_reasons.remove(&id)
            } else {
                None
            }
        } else {
            None
        };
        if let Some(reason) = terminal_reason {
            return ("core-disconnect", Some(reason));
        }
    }
}
