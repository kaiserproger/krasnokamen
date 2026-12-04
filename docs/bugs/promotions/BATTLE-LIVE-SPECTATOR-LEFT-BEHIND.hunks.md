# BATTLE-LIVE-SPECTATOR-LEFT-BEHIND — fix-hunk map

[Exact patch](BATTLE-LIVE-SPECTATOR-LEFT-BEHIND.patch) ·
[Promotion receipt](BATTLE-LIVE-SPECTATOR-LEFT-BEHIND.json), tree `d54bf8bb1af5c`.
This supersedes the withdrawn control that removed the immediate `follow` calls
but left continuous rebinding active.

| Original hunk | Equivalent at the promoted tree |
|---|---|
| `c6fa94da3` `live_players.rs`, `@@ -151,9 +160,16 @@` — rebind after respawn | `@@ -292,6 +292,8 @@` — name lookup and immediate `follow` in `update` |
| `c6fa94da3` `live_players.rs`, `@@ -525,22 +618,26 @@` — rebind on rearm | `@@ -944,6 +946,7 @@` — immediate `follow` in `live` |
| `c6fa94da3` `live_players.rs`, `@@ -665,16 +765,75 @@` — `follow`, ported to native bind in `baba074623` at `@@ -918,13 +912,10 @@` and `@@ -932,59 +923,60 @@` | `@@ -1098,6 +1101,21 @@` — battle-specific immediate-follow helper |
| `baba074623` `live_players.rs`, `@@ -932,59 +923,60 @@` — `follow_cameras`, amended by `e659f47d8` at `@@ -1090,13 +1076,13 @@` to retain absent/dead viewer intent | `@@ -1110,6 +1128,37 @@` — battle-specific continuous rebinding |
| `baba074623` `tick/spectator.rs`, new module `@@ -0,0 +1,270 @@` — the dispatch from `tick` | `@@ -260,6 +260,7 @@` — one call into the battle-specific rebinder |

The control carries no invented pre-image lines. It removes both rebind authorities
without removing the named binding itself or the underlying native camera authority.

| Omitted original changes | Reason |
|---|---|
| `c6fa94da3` `live_players.rs` hunks at old lines 1, 23, 61, 151, 378, 469, 525, 577, 611 and 642, except the two mapped call sites | **(a)** formation, contact placement, death tracking and kit behavior remain the same in both arms. |
| `c6fa94da3` `live_players.rs` at old lines 69 and 665 excluding `follow` | **(b)** the named state and initial spectator bind are needed for the control to start with a working camera. |
| `c6fa94da3` `live_players.rs` at old lines 665 and 683 — legacy `place_behind` and its move of the mode transition | **(c)** superseded by native binding in `baba074623`; the original teleport path no longer exists. |
| `baba074623` remaining hunks in `live_players.rs` and `tick/spectator.rs`; other production hunks in `boundary.rs`, `command_execution.rs`, `commands.rs`, `tick.rs`, `tick/input/movement.rs`, `mc-edge` and `mc-protocol` | **(a)/(b)** generic camera input, initial bind, viewer release, tracking and packet order are separate behaviors, also exercised by retained positive guards. |
| `baba074623` `tools/battle/run-battle.py` hunk | **(a)** runner setup remains identical in both arms. |
| `e659f47d8` other `live_players.rs` hunks and `tick/input/session.rs` | **(a)** kit recovery and session departure remain unchanged. |

Tests and documentation from those commits are retained. The control is red at
`crates/mc-core/src/battle/live_players_tests.rs:1409` and the native assertion
`spectator_camera_followed_the_respawn`. Both generic camera guards stay green.
The exact candidate has green Rust and native restore receipts. The stamp is one
matched native control and restore; it is not evidence of three repeated runs.
