# PLACE-001 — spawn-protection dispatch control

`PLACE-001.patch` (`36b1e249e75bd9235dab7e92bbb1c0c6ea6e0535dcd76520db571e40dd6e83d3`) carries the original break and place dispatch barriers from `35308579c93ab0313e0366d1d0975957a4ff9eb0`. Both pre-images are from `git show 35308579c9^:<path>` (parent `7fe4905282fca09d7e0a6d133b9db08e7dad5835`).

| Original hunk | Current equivalent |
|---|---|
| `crates/mc-core/src/tick/input/interact.rs` (`a9e96c8edb2e12f03190b75ce79f7f294ba9cf04`), `@@ -60,7 +60,8` | `dig`: restore the exact original `) \|\| crate::plugin_inventories::has_reservations_for_block(state, *position)` line. |
| `crates/mc-core/src/tick.rs` (`ae7dcddc6ba90b5e0c9aeb10482573c6bb1fc9bb`), `@@ -3664,6 +3673,7` | `tick/build.rs::client_build_refused`, `Dig`: remove the clicked-cell spawn check. |
| same original `tick.rs`, `@@ -3676,6 +3686,9` | same current function, `UseItemOn`: restore direct entry to public-use handling, without the clicked-cell spawn refusal. |
| same original `tick.rs`, `@@ -3688,6 +3701,7` | same current function, `UseItemOn`: remove the adjacent-cell spawn check. |

`db1dc0403b5a7f81cd0262dd27e7f7f7750e5957` moved `client_build_refused` to `tick/build.rs`. The neighboring placement face lookup is now `mc_placement::Face`; it is unchanged by this control. Reversing only `dig` would leave the native placement guard enabled and would not control the other path used by the Rust test.

Keep `spawn_protection::protected`, the tick fields/config, operator update input, auth admission and edge/operator plumbing (b): the current test calls the helper directly and sets the operator set through the public input. The graphical fixture still uses the same `setworldspawn` and named `deop` setup. Later helper calls for other gameplay stay intact. Other original functionality and its common plumbing belong to other rows (a): dragon egg, painting, axe, sponge, brushing and special storage. No test or corrected client fixture from `e560a87189` is reverted.

Proving refs: `interact_parity_spawn_protection_with_operator` and `harness:entities:native-v2-ledger-spawn-protection` (`nonop_break_refused_inside_spawn_radius`). The Rust control failed at `crates/mc-core/src/interact_parity_tests.rs:516`: the non-operator's use-on-block was no longer refused. The standalone finish-dig in that test still leaves stone without established mining progress; it is not an independent break control. The live scene drives a real mining attempt and also checks placement and the operator exemption on the fixed side.
