# DIMENSION-SWITCH-KNOCKBACK-DISCONNECT — fix-hunk map

Fix commit `5810902c7` (2026-11-15). The production patch is the behaviour half only,
`patch:383a4233a210b3ee010c8360f98ddbbe77ffafb24dba2c0441860ad01e924632`
in `docs/bugs/fix-patches/`, with the 14 deleted lines from `5810902c7^1`.

| file | what it does |
|---|---|
| `crates/mc-edge/src/server/pump.rs` | `close_skipped_knockback` no longer raises `dimension-switch-explosion-knockback` when a viewer's queued explosion is not in *his* current dimension: the writer already fences queued explosions by dimension (`explosion_queue`'s dimension reset), so the pump's cross-check disconnected a traveler for an old-world blast that was correctly discarded. The `skipped-explosion-knockback` counter test stays. |

Not changed by the patch: the tests (`crates/mc-edge/src/explosion_queue_tests.rs`, where the row's
two refs live — the row's module paths were stale and now name the file), the dimension-reset fencing
itself, and the docs commits that came with `5810902c7`.

## Control

The pump hunk reverses cleanly on HEAD (`git apply -R --check` passes). Reversing it restores the old
disconnect branch: the same-tick edge test fails its connection-survival assertion. The real writer's
old-world fence remains a preservation check, green on both trees.

## Real-client scene

`native-v2-dimension-switch-knockback` drives one native player through the prewarmed Nether return.
From a frozen setup, the first simulated tick opens the return portal and the last tick of the
default Survival contact window detonates TNT. The player is within damage range but the portal
is outside block-destruction range. Pass: same player in Overworld Play, reduced but positive
health, the exact simulated tick budget, and a fresh chat echo. The red control must log
`dimension-switch-explosion-knockback` for the closed connection.
