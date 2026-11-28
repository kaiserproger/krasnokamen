//! Login profile properties (the signed `textures` payload) kept per player.
//!
//! Vanilla's `ServerPlayer.getGameProfile()` carries every property the login
//! produced and `ServerPlayer` enumerates it into `ClientboundPlayerInfoUpdate`
//! (`PlayerInfoEntry.fromPlayer`), so a skin, cape or elytra published by the
//! session service reaches the tab list. The core is a simulation and keeps no
//! transport profile, so the edge owns that row: registered from the admitted
//! [`crate::login::LoginOutcome`], read by the roster planner, dropped when the
//! session ends.
use mc_protocol::packets::login::GameProfileProperty;
use parking_lot::Mutex;
use std::collections::BTreeMap;
use std::sync::Arc;

#[derive(Debug, Default)]
pub(crate) struct ProfileProperties(Mutex<BTreeMap<uuid::Uuid, Arc<[GameProfileProperty]>>>);

impl ProfileProperties {
    /// Store the admitted profile's properties. An empty list stores nothing:
    /// offline logins without forwarding keep the previous shape (no entry).
    pub(crate) fn set(&self, uuid: uuid::Uuid, properties: Vec<GameProfileProperty>) {
        let mut rows = self.0.lock();
        if properties.is_empty() {
            rows.remove(&uuid);
        } else {
            rows.insert(uuid, Arc::from(properties));
        }
    }

    pub(crate) fn get(&self, uuid: uuid::Uuid) -> Option<Arc<[GameProfileProperty]>> {
        self.0.lock().get(&uuid).cloned()
    }

    pub(crate) fn remove(&self, uuid: uuid::Uuid) {
        self.0.lock().remove(&uuid);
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
    fn an_admitted_profile_is_replaced_on_rejoin_and_removed_on_leave() {
        let store = ProfileProperties::default();
        let uuid = uuid::Uuid::from_u128(7);
        assert!(store.get(uuid).is_none());
        store.set(uuid, vec![texture("first")]);
        assert_eq!(store.get(uuid).unwrap()[0].value, "first");
        store.set(uuid, vec![texture("second")]);
        assert_eq!(store.get(uuid).unwrap()[0].value, "second");
        store.set(uuid, Vec::new());
        assert!(store.get(uuid).is_none(), "an empty profile clears the row");
        store.set(uuid, vec![texture("third")]);
        store.remove(uuid);
        assert_eq!(store.len(), 0);
    }
}
