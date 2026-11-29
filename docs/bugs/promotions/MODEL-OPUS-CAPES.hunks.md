# MODEL-OPUS-CAPES — hunk map

Row: `docs/bugs/rows/MODEL-OPUS-CAPES.toml`. Area `client`, root cause in the edge: the
admitted login profile was dropped, so the client's `ProfileTextures.cape` was always
`None` and `append_player_back` never took its cape branch.

The same pair also serves `MODEL-PLACED-HEAD-PROFILE` (the same missing property is what a
listed placed head skins from); each row keeps its own scene and its own assertion.

## Trace (why the cape is not a client defect)

| step | file | fact |
|---|---|---|
| texture request | `src/entities/profiles.rs::apply_player_info` | a request exists only for a profile carrying a `textures` property |
| resolve | `src/profile_textures.rs::resolve` | decodes `textures.CAPE`, host must be `textures.minecraft.net`, remote players need a verified signature |
| install | `src/session/profile_textures.rs` | `set_profile_texture(..., cape, ...)` |
| draw | `src/entities/equipment.rs::append_player_back` | `profile.and_then(\|p\| p.cape)` → `minecraft:cape#main` |
| rig | `assets/krasnokamen/models/entity/cape.json` | id `cape`; `model_id("minecraft:cape#main")` → `cape`; one cube, six quads |
| vanilla assets | `dist/resources/assets/minecraft/textures/entity/equipment/wings/elytra.png` | the only back texture in the 26.3 pack; no `cape.png` exists — the cape's pixels come from the profile CDN by design |
| missing link | `crates/mc-edge/src/plan/player_changes.rs` | `PlayerInfoEntry { properties: Vec::new(), .. }` — `LoginOutcome.properties` had no consumer |

## Fix commits

`wt/CapeHead` (core worktree), parent `87aa84478`:

| commit | content |
|---|---|
| `dab70b449` | the fix (store, wiring, roster hunk, regression test) + harness fixtures |
| `4639520e3` | the lifecycle drop hunk (its own commit: the file was not journaled with the first batch) |
| `d1a5ed1143` | harness: identity pass-through in the forwarder |
| `f0ed54707a` | harness: authored-geometry assertions |
| `aea90f0da1` | harness: the fake backend's request framing |

Pair: **control = `87aa84478`** (the parent tree, i.e. every hunk below absent — the pin
`87aa84478058`), **restore = `d1a5ed1143`** (the pin `d1a5ed1143d5`). The server diff between
them is exactly the hunks in the next table; the harness commits only change how the scene
observes, never what the server sends.

## Hunks (`git diff 87aa84478 4639520e3`, `-U0`)

| file | hunk | content | role |
|---|---|---|---|
| `crates/mc-edge/src/profile_store.rs` | `@@ -0,0 +1,71 @@` (new file) | `ProfileProperties` uuid → admitted `GameProfileProperty` list, `set`/`get`/`remove` | the row of state vanilla keeps on `ServerPlayer` |
| `crates/mc-edge/src/lib.rs` | `@@ -60,0 +61 @@ mod plugin_loader;` | `pub(crate) mod profile_store;` | module |
| `crates/mc-edge/src/server.rs` | `@@ -263,0 +264,4 @@` | `EdgeServer.profile_properties` field | server-owned store |
| `crates/mc-edge/src/server.rs` | `@@ -495,0 +500 @@ impl EdgeServer` | construct it | wiring |
| `crates/mc-edge/src/server/connection.rs` | `@@ -158 +158,6 @@` | pass the store to `ConnectionLifecycle` | teardown |
| `crates/mc-edge/src/server/connection.rs` | `@@ -284,0 +290,7 @@` | `lifecycle.uuid = Some(..)`; `profile_properties.set(outcome.uuid, outcome.properties.clone())` | **the fix**: the admitted property is kept |
| `crates/mc-edge/src/server_lifecycle.rs` | `@@ -6,0 +7,2 @@`, `@@ -7,0 +10,2 @@`, `@@ -16,0 +21 @@`, `@@ -23,0 +29 @@`, `@@ -24,0 +31 @@`, `@@ -48,0 +56,3 @@` | `profiles`/`uuid` fields, constructor parameter, drop hook | no leak per session |
| `crates/mc-edge/src/plan/viewer.rs` | `@@ -111,0 +112,4 @@`, `@@ -213,0 +218 @@` | `ViewerState.profile_properties: Option<Arc<..>>` | the planner's view; `None` keeps the old test shape |
| `crates/mc-edge/src/server/pump.rs` | `@@ -379,0 +380 @@` | `configured_viewer` attaches the store | pump wiring |
| `crates/mc-edge/src/plan/player_changes.rs` | `@@ -805 +805,8 @@` | `properties: viewer.profile_properties ... map_or_else(Vec::new, ..)` | **the fix**: the roster entry carries it |
| `crates/mc-edge/src/plan_tests.rs` | `@@ -102,0 +103,64 @@` | `roster_player_info_forwards_the_admitted_login_properties` | regression |
| `crates/mc-edge/src/admin_tests.rs`, `auth_edge_fence_tests.rs`, `transfer_tests.rs` | one line each | `profile_properties: Arc::new(Default::default())` in the test `EdgeServer` literals | fixture plumbing |
| `crates/mc-edge/src/server_lifecycle_tests.rs` | 6 small hunks | pass a `ProfileProperties` to `ConnectionLifecycle::new` | fixture plumbing |

Harness (both rows): `tools/harness/backends/velocity_forwarder.py` (new),
`tools/harness/backends/scene_shot_scenario.py` (`forwarder` stanza, `[proxy]` section,
proxy start), `tools/harness/backends/scene_shot_checks.py` (`check_cape`,
`check_placed_head_listed`), `tools/harness/scenarios.py` (two entries),
`tools/harness/{cape,player_head_listed}_scene.json`, `tools/harness/fixtures/velocity_*.json`,
`tools/harness/test_velocity_forwarder.py`.

## Proving ref and line

- Rust: `mc-edge:plan_tests::roster_player_info_forwards_the_admitted_login_properties`
  (decodes the planned `PlayerInfoUpdate`; red when the `player_changes.rs` hunk is reversed).
- Scene: `harness:scene-shot:native-cape` → `cape_layer_present` / `cape_layer_indices`
  (`check_cape`: the entity pass must hold one `ArmorCutoutNoCull` slice with 36 indices,
  6 quads and the cape cube's 0.625 x-span).

## Receipts

Pins: candidate server `pins/d1a5ed1143d5-server-…/krasnokamen` (head `d1a5ed1143`), control
server `pins/87aa84478058-server-…/krasnokamen` (head `87aa84478`, the fix's parent — the
pair's "reversal" is the parent tree, so its content is exactly the fix lines removed),
client `pins/ff677dfca12f-client-…/krasnokamen-client` (client main `ff677dfc`).

- Candidate `20261128T165559-native-cape-hdrypb_4` **PASS**: one `ArmorCutoutNoCull`
  slice, `indices=36`, `quads=6`, `spans=[0.643, 0.986, 0.269]`,
  `uv_digest=15140568562959421909`, texture layer 9, `back_changed=13270` against the
  elytra frame (whose slice is the 12-quad wings rig, no 6-quad cape).
- Control `20261128T170328-native-cape-_svgxu0e` **FAIL `cape_layer_present`**:
  `cape_layer_count=0`; the avatar's only pass is one `EntityCutout` slice of 432 indices
  (72 quads, the default Steve body at layer 5 — the published skin and cape both absent).
- The avatar's own skin layer also proves the property: layer 5 (default) on the control vs
  layer 9 (published) on the candidate.
