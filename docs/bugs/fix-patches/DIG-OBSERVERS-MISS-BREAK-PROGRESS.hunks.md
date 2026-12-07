# Mining progress delivery control

`DIG-OBSERVERS-MISS-BREAK-PROGRESS.patch` SHA-256:
`03f103647b04ab2b51ddf4483f3e5eb4ce6c949e243deb74f429e3a2c36429d8`.
The source fix is `0990cce806e0e8b070481a38af47abdaf1a509ec`, whose parent
is `69f2f6ead8ac5f42c73310c3e259ea7d2bfbbbbd`. The candidate is
`939ca283476ce9865de97bcd799710b8abad0547`; the source fix is its parent.

The patch combines the two adjacent insertions in
`crates/mc-core/src/dimensions_travel.rs`, old lines 827 and 833 → new lines
834–835 and 842 (`finish`). It removes the final publication of active crack
stages and clears from both the local and sibling worlds before their outboxes
are drained. There are no `-` lines; the pre-image called neither publisher.

The retained mining state, boundary and wire types, event planning, and input
handling are exercised by the unchanged tests. Reverting those interfaces
would not compile those tests. The independent swing/audio and item-use paths
are not reversed. Neither the registered scene nor the published observer
client is changed on the control; this is not a control for client expiry when
no clear arrives.

The reversal fails both Rust observer progress checks and the registered live
assertion `observer_received_crack_progress`; the equipped-punch guard still
passes. The restore has stages `0, 1, 2, -1` and renders the intact block after
abort. See the [promotion](../promotions/DIG-OBSERVERS-MISS-BREAK-PROGRESS.json).
