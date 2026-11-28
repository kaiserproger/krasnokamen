//! Login profile properties (the signed `textures` payload) kept per session.
//!
//! Vanilla's `ServerPlayer.getGameProfile()` carries every property the login
//! produced and `ServerPlayer` enumerates it into `ClientboundPlayerInfoUpdate`
//! (`PlayerInfoEntry.fromPlayer`), so a skin, cape or elytra published by the
//! session service reaches the tab list. The core is a simulation and keeps no
//! transport profile, so the edge owns that row: registered when the session is
//! admitted, read by the roster planner, dropped with the connection.
//!
//! Keyed by [`ConnectionId`], never by UUID: a refused duplicate login, or an
//! earlier connection's late teardown, must not touch the active player's row
//! (`verifyLoginAndFinishConnectionSetup` refuses a duplicate profile before the
//! session is created, and the roster entry names the connection, not just the
//! profile).
use mc_domain::ConnectionId;
use mc_protocol::packets::login::GameProfileProperty;
use parking_lot::Mutex;
use std::collections::BTreeMap;
use std::sync::Arc;

#[derive(Debug, Default)]
pub(crate) struct ProfileProperties(Mutex<BTreeMap<ConnectionId, Arc<[GameProfileProperty]>>>);

impl ProfileProperties {
    /// Store one admitted session's properties. An empty list stores nothing:
    /// offline logins without forwarding keep the previous shape (no entry).
    pub(crate) fn set(&self, connection: ConnectionId, properties: Vec<GameProfileProperty>) {
        let mut rows = self.0.lock();
        if properties.is_empty() {
            rows.remove(&connection);
        } else {
            rows.insert(connection, Arc::from(properties));
        }
    }

    pub(crate) fn get(&self, connection: ConnectionId) -> Option<Arc<[GameProfileProperty]>> {
        self.0.lock().get(&connection).cloned()
    }

    pub(crate) fn remove(&self, connection: ConnectionId) {
        self.0.lock().remove(&connection);
    }

    #[cfg(test)]
    pub(crate) fn len(&self) -> usize {
        self.0.lock().len()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn texture(name: &str) -> GameProfileProperty {
        GameProfileProperty {
            name: "textures".into(),
            value: name.into(),
            signature: Some("signature".into()),
        }
    }

    #[test]
    fn rows_are_per_connection_so_a_duplicate_or_stale_drop_cannot_cross_them() {
        let store = ProfileProperties::default();
        let (first, second) = (ConnectionId(1), ConnectionId(2));
        assert!(store.get(first).is_none());
        store.set(first, vec![texture("first")]);
        // A second session with the same profile keeps its own row.
        store.set(second, vec![texture("second")]);
        assert_eq!(store.get(first).unwrap()[0].value, "first");
        assert_eq!(store.get(second).unwrap()[0].value, "second");
        // The earlier connection's teardown removes only its own row.
        store.remove(first);
        assert!(store.get(first).is_none());
        assert_eq!(store.get(second).unwrap()[0].value, "second");
        // A re-admission replaces the same connection's row; an empty list clears it.
        store.set(second, vec![texture("third")]);
        assert_eq!(store.get(second).unwrap()[0].value, "third");
        store.set(second, Vec::new());
        assert!(store.get(second).is_none());
        assert_eq!(store.len(), 0);
    }
}
