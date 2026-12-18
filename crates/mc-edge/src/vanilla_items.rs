//! Per-viewer item presentation. The server stack always keeps its identity.
//! Only negotiated exceptions to vanilla need a registry entry; close removes it.

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, LazyLock};

use bytes::BufMut;
use mc_domain::ConnectionId;
use mc_protocol::CodecError;
use mc_protocol::packets::Packet;
use mc_protocol::packets::play::ItemModelPolicy;
use parking_lot::RwLock;
use rustc_hash::FxHashMap;

static POLICIES: LazyLock<RwLock<FxHashMap<ConnectionId, ItemModelPolicy>>> =
    LazyLock::new(RwLock::default);
static POLICY_COUNT: AtomicUsize = AtomicUsize::new(0);

pub(crate) fn presentation(
    pack: &crate::config::ResourcePackSection,
    loaded: bool,
    loader: bool,
) -> ItemModelPolicy {
    match (pack.item_models.is_empty(), loaded, loader) {
        (false, true, _) => ItemModelPolicy::LoadedPack {
            models: Arc::clone(&pack.item_models),
            allow_unlisted: loader,
        },
        // A Loader session still resolves its own items, not an unloaded ZIP.
        (false, false, true) => ItemModelPolicy::ExceptPack(Arc::clone(&pack.item_models)),
        (true, _, true) => ItemModelPolicy::All,
        _ => ItemModelPolicy::Vanilla,
    }
}

pub(crate) fn mark(connection: ConnectionId, policy: ItemModelPolicy) {
    if matches!(policy, ItemModelPolicy::Vanilla) {
        unmark(connection);
        return;
    }
    let mut policies = POLICIES.write();
    policies.insert(connection, policy);
    POLICY_COUNT.store(policies.len(), Ordering::Release);
}

pub(crate) fn unmark(connection: ConnectionId) {
    if POLICY_COUNT.load(Ordering::Acquire) == 0 {
        return;
    }
    let mut policies = POLICIES.write();
    if policies.remove(&connection).is_some() {
        POLICY_COUNT.store(policies.len(), Ordering::Release);
    }
}

fn with_policy<R>(connection: ConnectionId, f: impl FnOnce(&ItemModelPolicy) -> R) -> R {
    if POLICY_COUNT.load(Ordering::Acquire) == 0 {
        return f(&ItemModelPolicy::Vanilla);
    }
    let policies = POLICIES.read();
    f(policies
        .get(&connection)
        .unwrap_or(&ItemModelPolicy::Vanilla))
}

/// A projection needing a specific resource-pack asset cannot rely on Loader alone.
pub(crate) fn can_present_model(connection: ConnectionId, model: &str) -> bool {
    with_policy(
        connection,
        |policy| matches!(policy, ItemModelPolicy::LoadedPack { models, .. } if models.contains(model)),
    )
}

/// Encode `packet` for `connection` under its item-model presentation.
pub(crate) fn encode<P: Packet, B: BufMut>(
    connection: ConnectionId,
    packet: &P,
    body: &mut B,
) -> Result<(), CodecError> {
    // Release the registry lock before encoding, including recursive templates.
    with_policy(connection, Clone::clone).encode(packet, body)
}

#[cfg(test)]
pub(crate) fn mark_loaded(connection: ConnectionId, names: &[&str]) {
    let models = names
        .iter()
        .map(|name| mc_data::Identifier::parse(*name).unwrap())
        .collect();
    mark(
        connection,
        ItemModelPolicy::LoadedPack {
            models: Arc::new(models),
            allow_unlisted: false,
        },
    );
}

#[cfg(test)]
#[path = "vanilla_items_tests.rs"]
mod tests;
