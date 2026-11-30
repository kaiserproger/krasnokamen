# New worldgen pack skip control

Fix: `1d8e57dd8943e8d41797c0edd04cf6f674b27950`; its parent
`4b97c22f605aa3eb303072845ba08fbe3de6006b` is an ancestor of the
candidate `2d504192e9be5b12b6280d3a63731bb0b42c5d52`.
The stored patch's SHA-256 is `1addda259c7ce90796ede193820e42bbeeb4754e0593aa4e615cb7d4c09213e2`.
The older patch in `fix-patches/` is historical only: its changed error arm
is not the preimage and is not used by this promotion.

| Historical production hunk | Reversal on the candidate |
| --- | --- |
| `crates/mc-core/src/core/recovery.rs` `@@ -429,31 +429,23` and `crates/mc-core/src/native_checkpoint.rs` `@@ -448,29 +448,19`: replace the two pack-only opens and their one post-selection worldgen preparation with a shared helper | The old preparation order is restored in the shared `crates/mc-core/src/datapacks_worldgen.rs` `@@ -944,32 +944,33`. Start and export both use this helper. No call-site or storage interfaces are reverted. |
| `crates/mc-core/src/datapacks_worldgen.rs` `@@ -918,7 +938,7`, `@@ -929,6 +949,60`: change selection visibility and add shared caller-trial admission | Keep the shared `Opened` and `open` API (b): the later clock upgrader and existing startup/export callers use it. Inside that API, restore the parent order: pack-only load plus content install (`datapacks.rs` parent `usable` closure), then the parent's `prepare_worldgen`, identity staging, replay baseline validation, catalog binding, worldgen validation and content install. The parameter names and the `Opened` return retain the current interface; they do not add a different pre-fix decision. |
| `crates/mc-core/src/datapacks.rs` `@@ -589,30 +589,34`, `@@ -623,7 +627,8`, `@@ -632,17 +637,24`: generic callback admission and returned warnings | Keep the generic API (b), but both restored call sites pass exactly the old `usable` body, under the kept `Result` parameter, so `PackSet::open` only selects packs whose content installs before the fallible worldgen operations run. The generic skip branch is left untouched: it was already a skip in the parent. |
| `crates/mc-core/src/datapacks.rs` `@@ -1228,19 +1261,23`, `@@ -1257,7 +1294,7`, `@@ -1297,15 +1334,18`, `@@ -1321,7 +1361,9`: check immutable running generators inside the reload admission | `@@ -1427,13 +1427,10` restores pack-only selection followed by `prepare_packs`. The split `running_identity` and the return fields are the current interface for the same check and completion; explicit enable/disable is unchanged (a). |
| Remaining production hunks in `datapacks.rs` and `datapacks_worldgen.rs`: aggregate unsupported resources and forget missing disabled packs | Different behavior (a); left intact. No test hunks were reversed. |

The Cargo assertion is `crates/mc-core/src/datapacks_worldgen_tests.rs:422`
(`recovered.is_ok()`), through the retained recovery path. The graphical
assertion is `new_worldgen_pack_skipped_and_named`, on the retry-free restart
of the server after introducing an empty structure set. The fixture observes
both reload and restart; the startup check is the first proving assertion in
this scene. A server with the real cache names the missing placement; the
Cargo fixture without a cache names the missing cache.

On the reversal the native client received the reload refusal instead of the
named skip, and the restarted server exited with the missing-placement error
before listening. On restore the client received `Reloading!` and the named
skip, the server logged the missing-placement warning and listened, and the
client rejoined and listed the pack as available. The promotion JSON points
to the retained runs.
