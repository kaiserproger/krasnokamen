//! The same socket and admission limits span startup, play and shutdown.

use super::*;
use std::time::Duration;
use tokio::task::JoinSet;

pub(super) struct Incoming {
    pub(super) listener: TcpListener,
    addresses: Arc<crate::conn_limit::AddressLimiter>,
    pub(super) tasks: JoinSet<()>,
    accept_blocked: bool,
    last_refusal_log: Option<Instant>,
}

impl Incoming {
    pub(super) fn new(listener: TcpListener, server: &EdgeServer) -> Self {
        Self {
            listener,
            addresses: Arc::new(crate::conn_limit::AddressLimiter::new(
                server.cfg.network.connection_throttle_ms,
                server.cfg.network.max_connections_per_ip,
            )),
            tasks: JoinSet::new(),
            accept_blocked: false,
            last_refusal_log: None,
        }
    }

    /// While services start, answer valid Login handshakes without opening
    /// gameplay. Once stopping, the stop watch takes precedence over startup.
    pub(super) async fn during<T>(
        &mut self,
        server: &Arc<EdgeServer>,
        operation: impl Future<Output = T>,
    ) -> anyhow::Result<T> {
        tokio::pin!(operation);
        loop {
            tokio::select! {
                biased;
                result = &mut operation => return Ok(result),
                result = self.next(server, true) => result?,
            }
        }
    }

    pub(super) async fn next(
        &mut self,
        server: &Arc<EdgeServer>,
        starting: bool,
    ) -> anyhow::Result<()> {
        let accepted = tokio::select! {
            _ = self.tasks.join_next(), if !self.tasks.is_empty() => {
                self.accept_blocked = false;
                return Ok(());
            }
            accepted = self.listener.accept(), if !self.accept_blocked => accepted,
        };
        let (stream, peer) = match accepted {
            Ok(accepted) => accepted,
            Err(error) => {
                match accept_failure(&error, self.tasks.len()) {
                    AcceptFailure::Transient => debug!(%error, "transient accept failure"),
                    AcceptFailure::WaitForSession => {
                        warn!(%error, sessions = self.tasks.len(), "accept exhausted resources; admission paused until a session ends");
                        self.accept_blocked = true;
                    }
                    AcceptFailure::Fatal => {
                        return Err(anyhow::anyhow!(error).context("listener accept failed"));
                    }
                }
                return Ok(());
            }
        };
        if let Err(error) = tune_game_socket(&stream) {
            warn!(%peer, %error, "could not set TCP_NODELAY; connection closed");
            return Ok(());
        }
        // Refuse saturation before reading a byte. Take the server-wide
        // permit first so a refusal cannot consume an address slot.
        let Some(pre_play) = server.pre_play.try_acquire() else {
            let now = Instant::now();
            if self
                .last_refusal_log
                .is_none_or(|last| now.duration_since(last) >= Duration::from_secs(1))
            {
                self.last_refusal_log = Some(now);
                warn!(%peer, cap = server.pre_play.cap(), live = server.pre_play.live(),
                    "pre-play connections at the server-wide cap; connection closed");
            }
            return Ok(());
        };
        if !self.addresses.admit(peer.ip()) {
            debug!(%peer, "connection refused by the per-address limit");
            return Ok(());
        }
        debug!(%peer, "accepted connection");
        let server = Arc::clone(server);
        let addresses = Arc::clone(&self.addresses);
        self.tasks.spawn(async move {
            let result = if starting {
                handle_transition(stream, server, pre_play).await
            } else {
                handle_connection(stream, server, pre_play).await
            };
            if let Err(error) = result {
                debug!(%error, "connection closed");
            }
            addresses.release(peer.ip());
        });
        Ok(())
    }

    /// New handshakes can still reach the bound socket during the final
    /// checkpoint. They only receive a refusal, never extend the active set,
    /// and share its absolute drain deadline. Never time out the checkpoint.
    pub(super) async fn shutdown(mut self, server: &Arc<EdgeServer>) -> anyhow::Result<()> {
        let deadline = tokio::time::Instant::now() + Duration::from_secs(10);
        let active = std::mem::take(&mut self.tasks);
        self.accept_blocked = false;
        let finish = async {
            drain(active, deadline).await;
            let hub = Arc::clone(&server.hub);
            tokio::task::spawn_blocking(move || hub.shutdown()).await
        };
        tokio::pin!(finish);
        // Even a listener failure cannot cancel the final checkpoint.
        let result = self.during(server, &mut finish).await;
        drop(self.listener);
        if result.is_err() {
            finish.await?;
        }
        drain(self.tasks, deadline).await;
        result??;
        Ok(())
    }
}

async fn drain(mut tasks: JoinSet<()>, deadline: tokio::time::Instant) {
    if tokio::time::timeout_at(deadline, async {
        while tasks.join_next().await.is_some() {}
    })
    .await
    .is_err()
    {
        warn!(
            remaining = tasks.len(),
            "shutdown socket drain deadline reached"
        );
    }
    // Dropping the set aborts only the remaining, stalled sessions.
}
