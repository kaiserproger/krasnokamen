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
| `src/profile_store.rs` (new) | `ProfileProperties`: uuid → admitted `GameProfileProperty` list |
| `src/lib.rs` | `pub(crate) mod profile_store;` |
| `src/server.rs` | `EdgeServer.profile_properties` field + construction |
| `src/server/connection.rs` | store `outcome.properties` after login; `lifecycle.uuid` |
| `src/server_lifecycle.rs` | drop the store row with the session |
| `src/plan/viewer.rs` | `ViewerState.profile_properties` (None keeps the test shape) |
| `src/server/pump.rs` | `configured_viewer` attaches the server store |
| `src/plan/player_changes.rs` | roster `PlayerInfoEntry.properties` from the store |
| `src/plan_tests.rs` | `roster_player_info_forwards_the_admitted_login_properties` |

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

## Receipts

(filled from the pins below)
