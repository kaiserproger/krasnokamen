# CapeHead — MODEL-OPUS-CAPES and MODEL-PLACED-HEAD-PROFILE

Two `client`-area rows that both turned out to share one server-side root cause: the edge
admitted a login's profile properties and then dropped them, so every roster
`PlayerInfoUpdate` carried `properties: []`.

## Root cause (traced, not inferred)

- Vanilla `ServerPlayer.getGameProfile()` keeps the `textures` property a login produced
  (online-mode session service, or a Velocity forwarder) and `ClientboundPlayerInfoUpdate`
  enumerates it; the client decodes skin, cape and elytra from exactly that property.
- Sol: `crates/mc-edge/src/login.rs` builds `LoginOutcome.properties` (verified Mojang
  property, or `ForwardedPlayer.properties`); `rg -n "\.properties" crates/mc-edge/src`
  showed no consumer — `crates/mc-edge/src/server/connection.rs` used only `uuid`/`name`,
  and `crates/mc-edge/src/plan/player_changes.rs` hardcoded `properties: Vec::new()`.
- Client side (the rows' subject): `src/entities/profiles.rs::apply_player_info` requests a
  resolution only for a profile carrying a `textures` property; with none, `ProfileTextures`
  stays `None`, so `append_player_back` takes neither the cape branch
  (`profile.and_then(|p| p.cape)`) nor the wings' player-texture line, and `head_skin` falls
  through `listed_head_profile(...).textures.skin` to the default skin.
- The cape rig and the head rig are not missing: `assets/krasnokamen/models/entity/cape.json`
  (id `cape`, one cube, six quads) resolves through `model_id("minecraft:cape#main")`, and the
  client's `equipment_tests::wearables::player_back_uses_wings_asset_profile_priority_gliding_and_cape_exclusion`
  already covers the draw branch. Vanilla 26.3 ships no cape texture
  (`dist/resources/assets/minecraft/textures/entity/equipment/wings/elytra.png` exists,
  no `cape.png`); the cape's pixels come from the profile CDN by design.

## Fix (core, one row of transport state)

`crates/mc-edge` only — the client was correct.

| file | change |
|---|---|
| `src/profile_store.rs` (new) | `ProfileProperties`: **ConnectionId** → admitted `GameProfileProperty` list |
| `src/lib.rs` | `pub(crate) mod profile_store;` |
| `src/server.rs` | `EdgeServer.profile_properties` field + construction |
| `src/server/connection.rs` | `outcome.properties` passed into `admit_native_session`, which registers the row **after** the server-full/same-profile refusal, inside the operator fence |
| `src/server_lifecycle.rs` | drop the row by its own connection id |
| `src/plan/viewer.rs` | `ViewerState.profile_properties` (None keeps the test shape) |
| `src/server/pump.rs` | `configured_viewer` attaches the server store |
| `src/plan/player_changes.rs` | roster `PlayerInfoEntry.properties` from the store |
| `src/plan_tests.rs` | `roster_player_info_forwards_the_admitted_login_properties` (incl. the duplicate-login isolation case) |

## Review finding (advisor, 2026-11-28) and its fix

The first version keyed the store by UUID and wrote it right after login, i.e. **before** the
server-full/same-profile refusal in `connection.rs`, and `Drop` removed by that UUID. Two
real faults: a refused duplicate login could clear the active player's properties, and a
stale `Drop` from an earlier connection with the same UUID could erase a newer login's row.

Fixed in `8df1d51e5`:

- store keyed by `ConnectionId` (`RosterPlayer.connection` already exists);
- registration moved into `admit_native_session` (after the refusal, under the operator
  fence; a failed join removes the row);
- `Drop` removes `self.id` only, `lifecycle.uuid` is gone;
- the roster planner looks up `player.connection`;
- `profile_store::tests::rows_are_per_connection_so_a_duplicate_or_stale_drop_cannot_cross_them`
  and the duplicate half of the roster regression pin both directions.

## Evidence fixture

Without Mojang credentials the only supported way a login carries a `textures` property is
Velocity modern forwarding. `tools/harness/backends/velocity_forwarder.py` is a
modern-forwarding stand-in: it logs the private native client in, answers
`velocity:player_info` with a **real, Mojang-signed** profile fetched from
`sessionserver.mojang.com?unsigned=false`, and splices the rest. Fixtures:
`tools/harness/fixtures/velocity_jeb.json` (SKIN+CAPE) and
`tools/harness/fixtures/velocity_deadmau5.json` (SKIN, opaque hat overlay).

## Rows

### MODEL-OPUS-CAPES

- Trace: `ProfileTextures.cape` ← `textures.CAPE` ← roster property (missing). Asset:
  `cape.json`; vanilla has no cape texture (elytra only).
- Scene `native-cape` (cape_scene.json): third-person bare-chested avatar whose login carried
  jeb_'s signed property. Assertion: the entity pass has exactly one `ArmorCutoutNoCull` slice
  with 36 indices / 6 quads and the authored 0.625-block x-span.
- State: see receipts below.

### MODEL-PLACED-HEAD-PROFILE

- Trace: placed head → `head_skin` → `listed_head_profile(name|id).textures.skin` ← roster
  property (missing) → default skin. Hat shell: the same 12-quad `player_head` rig in both
  paths (`village_tests::listed_player_head_profile_renders_skin_with_hat_layer`), so the
  real-client gap was the published skin, not the shell.
- Scene `native-placed-head-listed` (player_head_listed_scene.json): one head at one block,
  unlisted name then `deadmau5` (a listed entry with the admitted property). Assertions: the
  listed frame's head ROI is the published palette and differs from the default frame; the
  idle re-shot is stable.
- State: see receipts below.

## Pins

| role | pin | identity |
|---|---|---|
| candidate server (scene runs) | `pins/d1a5ed1143d5-server-…/krasnokamen` | head `d1a5ed1143`, clean, sha256 `522e9088…` |
| candidate server (final tip) | `pins/f3afceb19847-server-…/krasnokamen` | head `f3afceb198`, clean, **byte-identical** to the run pin (`522e9088…`) |
| control server | `pins/87aa84478058-server-…/krasnokamen` | head `87aa84478` (parent, pre-fix), clean, sha256 `253d8955…` |
| unit control tree | `wt/CapeHeadCtl` = tip with `plan_roster`'s `properties` line reversed | one-file diff |
| client | `pins/ff677dfca12f-client-…/krasnokamen-client` | client main `ff677dfc`, sha256 `efde6b90…` |

`tools/dev/pin-release` rebuilt the tip in 0.28 s from the same inputs and produced the same
binary hash, so the early scene receipts hold for the final tree.

## Receipts — candidate (both green)

- `native-cape` `20261128T165559-native-cape-hdrypb_4` PASS on the candidate:
  `cape_layer_count=1`, `cape_layer_indices=36`, `cape_layer_quads=6`,
  `cape_layer_spans=[0.643, 0.986, 0.269]` (authored 10x16x0.3 px cube),
  `cape_layer_uv_digest=15140568562959421909`, `cape_texture_layer=9`,
  `cape_back_changed_pixels=13270` against the elytra frame, whose ArmorCutoutNoCull
  slice is the 12-quad wings rig (no 6-quad cape slice).
- `native-placed-head-listed` `20261128T165732-native-placed-head-listed-n5rra1p2` PASS:
  `head_shell` = 1 block entity / 72 indices (head + hat cubes) in the default and listed
  frames, `head_listed_changed_pixels = {default_vs_empty: 10750, listed_vs_default: 12657,
  listed_idle: 0}`, `head_listed_hood_pixels = 8361` (differential blue hood; the sky
  behind the head cancels because the count is per-coordinate).

## Receipts — control (pre-fix)

- `native-cape` `20261128T170328-native-cape-_svgxu0e` **FAIL `cape_layer_present`**:
  `cape_layer_count=0`, the avatar draws only its `EntityCutout` body (432 indices, 72
  quads, default Steve at texture layer 5) — no cape rig and no published skin.
- `native-placed-head-listed` `20261128T170543-native-placed-head-listed-phr9rk6a`
  **FAIL `head_listed_published_skin`**: `listed_vs_default = 0` (pixel-identical to the
  unlisted default-skin frame), `head_listed_hood_pixels = 0`; the shell is still 72
  indices in both frames.

## Unit negative control

The assertion the fix owns is `plan_roster`'s `properties` line. Two controls:

- **Whole feature absent** — the parent tree `87aa84478` (`wt/CapeHeadCtl` first checkout):
  the test does not exist there, so `cargo nextest -p mc-edge --lib roster_player_info`
  exits 4 (`--no-tests=fail`). That is absence, not a red assertion; kept only as the
  scene control's pin.
- **Only the roster hunk reversed** — the tip with `properties: Vec::new()` restored
  (`wt/CapeHeadCtl`, one-file diff): `20261128T170935-test-1bec9d6u` **FAIL**
  `mc-edge plan::plan_tests::roster_player_info_forwards_the_admitted_login_properties` at
  `crates/mc-edge/src/plan_tests.rs:156`: `left: []`, `right: [GameProfileProperty {
  name: "textures", value: "eyJ0ZXh0dXJlcyI6e30=", signature: Some("c2ln") }]`.
- Candidate (same command, tip `0b296be995` tree): green — see the test receipt below.

## Test receipts

- Candidate `mc-edge --lib roster_player_info` on the tip tree: `20261128T171015-test-k87kbyu8`
  **PASS**.
- Control (roster hunk reversed) `20261128T170935-test-1bec9d6u`: FAIL, assertion text above.

## Artifacts

| what | path |
|---|---|
| candidate cape PASS | `.analysis/validation/20261128T165559-native-cape-hdrypb_4` |
| control cape FAIL `cape_layer_present` | `.analysis/validation/20261128T170328-native-cape-_svgxu0e` |
| candidate head PASS | `.analysis/validation/20261128T170507-native-placed-head-listed-v9sedhe7` |
| control head FAIL `head_listed_published_skin` | `.analysis/validation/20261128T170543-native-placed-head-listed-phr9rk6a` |
| old default-skin head scene PASS | `.analysis/validation/20261128T170841-native-placed-head-lcrtdgxj` |
| unit candidate PASS | `.analysis/validation/20261128T171015-test-k87kbyu8` |
| unit control FAIL | `wt/CapeHeadCtl/.analysis/validation/20261128T170935-test-1bec9d6u` |
| fmt | `.analysis/validation/20261128T170312-fmt-1x6e1hro` |
| code-health | `.analysis/validation/20261128T170800-code-health-_qbgkq65` |

## State

- MODEL-OPUS-CAPES: root cause fixed (`4639520e3`), candidate green, control red at the
  row's own assertion; ready for Main's `ledger promote`.
- MODEL-PLACED-HEAD-PROFILE: same fix, candidate green, control red at the row's own
  assertion; ready for `ledger promote`. The hat shell was never the gap (72 indices on
  both pins), the published skin was.

