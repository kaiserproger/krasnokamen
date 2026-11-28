//! One cancellation-safe owner for a connection's admission and native session.
use super::{ConnectionId, ConnectionRegistry};

pub(super) struct ConnectionLifecycle<'a> {
    registry: &'a ConnectionRegistry,
    admin: &'a crate::admin::Admin,
    /// Login profile properties registered for this player, dropped with the session.
    profiles: &'a crate::profile_store::ProfileProperties,
    id: ConnectionId,
    /// The admitted UUID once login finished; `None` when the login never completed.
    pub(super) uuid: Option<uuid::Uuid>,
    pub(super) cancelled: Option<tokio::sync::oneshot::Receiver<&'static str>>,
    pub(super) native: Option<mc_core::core::PlayerSession>,
    pub(super) writer: Option<tokio::task::JoinHandle<(&'static str, Option<String>)>>,
}

impl<'a> ConnectionLifecycle<'a> {
    pub(super) fn new(
        registry: &'a ConnectionRegistry,
        admin: &'a crate::admin::Admin,
        profiles: &'a crate::profile_store::ProfileProperties,
        id: ConnectionId,
    ) -> Self {
        let (close, cancelled) = tokio::sync::oneshot::channel();
        registry.inner.lock().closers.insert(id, close);
        Self {
            registry,
            admin,
            profiles,
            id,
            uuid: None,
            cancelled: Some(cancelled),
            native: None,
            writer: None,
        }
    }

    /// Normal and delivery-policy exits wait for the socket half to be released
    /// before the accept loop can treat this connection as completed.
    pub(super) async fn stop_writer(&mut self) {
        if let Some(writer) = self.writer.take() {
            writer.abort();
            let _ = writer.await;
        }
    }
}

impl Drop for ConnectionLifecycle<'_> {
    fn drop(&mut self) {
        if let Some(writer) = self.writer.take() {
            writer.abort();
        }
        // The native session owns a reserved FIFO Leave credit: no await,
        // retry loop, or full-queue failure is possible during cancellation.
        drop(self.native.take());
        if let Some(uuid) = self.uuid {
            self.profiles.remove(uuid);
        }
        self.admin.remove(self.id);
        self.registry.finish(self.id);
    }
}
