# FALL-001 — dragon-egg dispatch control

`FALL-001.patch` (`007f538d4b7f3e2b96c6b88ccb3f89b47d709403af4f11609775efec400c13f3`) carries the two teleport dispatches introduced by `35308579c93ab0313e0366d1d0975957a4ff9eb0`. The pre-image is `git show 35308579c9^:crates/mc-core/src/tick/input/interact.rs` (parent `7fe4905282fca09d7e0a6d133b9db08e7dad5835`, blob `a9e96c8edb2e12f03190b75ce79f7f294ba9cf04`). An independent rebuild from these Git blobs reproduced the already-retained dispatch patch byte for byte.

| Original hunk in `tick/input/interact.rs` | Current equivalent |
|---|---|
| `@@ -78,6 +79,12` — `dig` | Remove the non-creative start-dig call to `dragon_egg`; the air guard once again goes directly to the finish-dig check. Only the wrapping of the added condition changed. |
| `@@ -166,6 +173,8` — `use_item_on` | Remove the `dragon_egg` call; retain the sibling painting branch from the mixed hunk (a). The historical chain had neither call. |

The `vanilla_interact` module and teleport helper stay (b): the conservation and cold-target regressions call the kept API. The original `tick.rs::use_intercepts_build` hunk (`@@ -3716,7 +3730,7`) stays with build-preview classification (a), not teleport: its current equivalent treats an interaction with a clicked egg, pot or shelf as a non-placement, even without the teleport dispatch. The rest of the bulk fix implements other interaction behavior or its shared plumbing (a): spawn protection, painting, axe, sponge, brushing and special storage. No test or corrected pad, gravity and block-scan fixture from `e560a87189` is reverted.

Proving refs: `interact_parity_dragon_egg_use_teleports` (origin-cell assertion at `crates/mc-core/src/interact_parity_tests.rs:79`) and `harness:entities:native-v2-ledger-dragon-egg` (`egg_left_original_cell`). The Rust control failed at line 79 with the egg still at the origin (`Some(11212)` on both sides). The direct-helper conservation check stayed green on the control and remains registered as a regression guard. Both Rust checks passed on the candidate.
