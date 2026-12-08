# SPAININTEG-F1-TERRAIN-REACH — paid return-stair control

Patch: [SPAININTEG-F1-TERRAIN-REACH.patch](../fix-patches/SPAININTEG-F1-TERRAIN-REACH.patch), SHA-256 `a0045aa57dec9af95fe6eb3e8a3820418fc0d3eeae36776c4fa62513bc0b3b26`. The [canonical receipt](SPAININTEG-F1-TERRAIN-REACH.json) records clean candidate `374bf114f6ddff4ab3e0a6ce133f24e04a474367` and its own reversed tree `311ee3d066585c7b38cd844e47e9e4b33e7d3907472fe9e6847f6a10e56bdca1`.

## Origin and exact reversal

`42596a45a29198dcbedb047535ebb1b641749b8e` fixed a retained paid fill that placed a shallow cap on its live return stair before the builder finished going back for dirt. `git show 1cba4bc6865c0165222665ec504bd518d9083d9f:crates/mc-core/src/settlements/construction_terrain.rs` is the entire restored file. Between the fix and the tested candidate the only change in this file was the line wrapping of the `visits` computation in `finish_fill`. The patch projects the exact old file onto current post-image context; it restores no invented lines, unrelated terrain rules, or synthetic assertions.

| Forward patch hunk in `construction_terrain.rs` | What reversing it restores |
| --- | --- |
| `@@ -601,16 +601,15` and `@@ -640,8 +639,7` | `arrange` returns only its ordered ramp-served cells, not a separately bounded ramp-work prefix; restores the prior `placed`/`taken` set construction. |
| `@@ -658,10 +656,63` | Drops `finish_fill` and restores the old completeness gate. The old plan does not defer the rest of the dry fill by return-step headroom, so an upper-band placement can close the stair while work remains. The restored source also retains the old billing and fluid-check placement in this operation. |
| `@@ -888,15 +939,10` and `@@ -905,7 +951,7` | Restores the caller’s original single-order contract, pre-ramp liquid refusal and territory check over the whole returned order. These hunks belong to the same change, not a separate terrain permission reversal. |

## Kept port and tests

The original branch changes `d5123e2e1`, `ccc408d56`, `83e97e4e8` are represented on the target by the existing deep-terrain port and its follow-ups: `de28aabb166d3511fcfa7bda0744ddd443f2adb7` (ramp/stand dispatch), `cc3c9b697b9feb556736c64c348913e98db0a646` (executor-rule admission, live guard against unsafe cuts and liquid replacement), and `17db2318367c7fcd11f7897244cbfd79e5bcfc1b` (bounded real planning work and billing). Those guards, route/lot APIs, storage capacity check, and their 14 existing refs remain on both arms. They all stayed green on the return-order control; they are compatibility evidence, not 14 additional red controls. The original `42596a45a` also added separate test coverage; no test hunk was reversed. In particular the ordering oracle and the native backing scene are unchanged across the arms.

## Checked outcome

`construction_terrain_tests.rs:837` turns red on `trench_fill_leaves_the_return_step_open_until_the_end`. The native client initially sees air at both `[1005,181,1003]` and `[1006,199,1007]`. The restored candidate reads dirt at both by 1,400 sprinted ticks. The reversed server reads dirt at the lower cell but air at the upper cell after the full 20,000-tick budget, failing only `f1_paid_trench_fills_both_depths` after setup. The block observations are MCP reads from the native client, not a claim that screenshots prove both coordinates or visual rendering parity. All 15 Rust refs are green on restore.
