# MODEL-PLACED-HEAD-PROFILE — hunk map

Row: `docs/bugs/rows/MODEL-PLACED-HEAD-PROFILE.toml` (client area; the unresolved half is
`MODEL-PLACED-HEAD-UNRESOLVED`). Same pair as `MODEL-OPUS-CAPES`: one missing transport row
— the edge dropped `LoginOutcome.properties` — left every listed profile without `textures`.

## Trace

| step | file | fact |
|---|---|---|
| block entity | `src/entities/render_blocks.rs` (`"minecraft:skull"`) | a player head with a profile calls `profiles::head_skin` |
| resolve | `src/entities/profiles.rs::head_skin` | own `textures` property first, else `listed_head_profile(profiles, profile)` by name or four-int id, then `.textures.skin` |
| fail closed | same | no skin → default skin, `EntityCutoutZOffset`, the head stays visible |
| listed profile | `crates/mc-edge/src/plan/player_changes.rs` | `PlayerInfoEntry { properties: Vec::new(), .. }` — the listed profile never had a `textures` property, so `textures` stayed `None` |
| shells | `assets/krasnokamen/models/entity/player_head.json` | head cube (`uv 0,0`) + hat cube (`uv 32,0`, inflate 0.5) = 12 quads / 72 indices; unchanged by the fix, covered by `village_tests::listed_player_head_profile_renders_skin_with_hat_layer` |

## Fix commits

`fix: 4639520e3` (+ `dab70b449`) on `wt/CapeHead`, parent `87aa84478`; the hunk table is the
`MODEL-OPUS-CAPES` map's (identical files and hunks — the roster property hunk is the fix for
both rows). This row's own evidence is scene `native-placed-head-listed`.

## Proving ref and line

- Scene: `harness:scene-shot:native-placed-head-listed` → `head_listed_published_skin`,
  `head_listed_published_palette` (`check_placed_head_listed`: the same placed block replaced
  in place, unlisted name → `deadmau5`, must draw the published skin's palette and differ from
  the default-skin frame; the idle re-shot stays stable).
- Rust: `mc-edge:plan_tests::roster_player_info_forwards_the_admitted_login_properties`.
- Client unit (unchanged, still the shell proof):
  `client:entities::render_blocks::village_tests::listed_player_head_profile_renders_skin_with_hat_layer`.

## What the scene does not assert

The hat cube is the same 12-quad rig in both frames and `deadmau5`'s published overlay is
opaque only in parts, so the hat shell stays unit-covered rather than pixel-asserted; the real
-client gap the row named was the published skin reaching the head at all.

## Receipts

Same pair as `MODEL-OPUS-CAPES` (control server `87aa84478` = the fix's parent, candidate
`d1a5ed1143`, client `ff677dfc`).

- Candidate `20261128T170507-native-placed-head-listed-v9sedhe7` **PASS**:
  `head_shell` = 1 block entity / 72 indices (head + hat cubes) in both the default and the
  listed frame; `head_listed_changed_pixels = {default_vs_empty: 10750, listed_vs_default:
  12657, listed_idle: 280}`; `head_listed_hood_pixels = 8361`.
- Control `20261128T170543-native-placed-head-listed-phr9rk6a` **FAIL
  `head_listed_published_skin`**: `listed_vs_default = 0` — the listed frame is
  pixel-identical to the unlisted default-skin frame — and `hood = 0`; the shell still
  reports 72 indices in both frames, which is why the row needed the skin evidence and not
  a shell assertion.
- `listed_idle` is reported, not asserted (280 on both pins: the same frames, 20 ticks
  apart; it is scene noise below the horizon, not the row's subject).
- The pre-existing default-skin scene still passes on the candidate:
  `20261128T170841-native-placed-head-lcrtdgxj` PASS (`native-placed-head`, the
  unresolved-owner half, untouched by the property forwarding).
