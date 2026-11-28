# MODEL-OPUS-N4 — hunk map for the tip reversal pair

Promotion receipt: Main writes `promotions/MODEL-OPUS-N4.json` at promotion time.
Client pair: reversal `client:8da9f54a` → re-land `client:910406e8` (the published tip
`client:fc7868a4`, restored byte-for-byte).

The pair re-scopes the row's `fix_commit` to the re-land commit `client:910406e8`, as
MODEL-ITEM-BARS did: `ledger promote` diffs the two receipts' client heads and requires that
patch to equal the fix commit's own non-test patch, and `ee258651` fixes three rows at once
(vindicator, camel family, baby happy ghast), so its non-test patch is wider than this row. The
re-land commit's non-test patch *is* the two camel rig files below.


Verified on the pair: `git diff 910406e8 fc7868a4` is empty, and `git diff 8da9f54a 910406e8`
equals `git diff ee258651^ ee258651` restricted to the two camel rig files (716 lines each,
88 insertions / 1344 deletions).

## Original commit

`client:ee258651` ("fix(client): vanilla 26.3 vindicator, camel family and baby happy ghast
rigs") fixes three rows at once. MODEL-OPUS-N4's behaviour is the two camel rigs; the vindicator
(MODEL-OPUS-12) and baby happy ghast (MODEL-OPUS-16) assets belong to their own rows.

## Hunks

| file | original hunk | content | disposition |
|---|---|---|---|
| `assets/krasnokamen/models/entity/camel.json` | `@@ -1,716 +1,189 @@` (whole-file rewrite) | the invented camel (8 bones, 12 cubes: separate `neck`, `humps`, compound head) becomes `camel#main` (body + ears/hump/tail nested under the body and head, 12 cubes) | REVERSED — `git checkout ee258651^ --` in `8da9f54a`; `910406e8` restores the fix bytes |
| `assets/krasnokamen/models/entity/camel_husk.json` | `@@ -1,716 +1,189 @@` (whole-file rewrite) | the same rewrite for the husk; before it the file is byte-identical to `camel.json`, which is the row's finding | REVERSED — same byte restore |
| `src/entities/animation_tests.rs` `@@ -2620,7 +2620,10 @@` | `camel_back_and_saddle_carry_the_received_standing_and_sitting_seat`: `for bone in ["neck", "humps"]` → `for bone in ["hump"]` with the vanilla-hump comment | the row's regression ref now measures the vanilla hump | OMITTED — test hunk, kept unchanged on both arms: on the control it reads the old rig's bones and fails by assertion, not by compile |
| `src/entities/krasnokamen_models/tests.rs` `@@ -936,18 +936,25 @@` | vindicator silhouette rows (MODEL-OPUS-12) | not this row | OMITTED — (a) another row's behaviour |
| `assets/krasnokamen/models/entity/vindicator.json`, `assets/krasnokamen/models/entity/happy_ghast_baby.json` | see `MODEL-OPUS-12.hunks.md` / `MODEL-OPUS-16.hunks.md` | not this row | OMITTED — (a) another row's behaviour |

## a/-side adaptation

None: both files are JSON data restored byte-for-byte from `ee258651^`, so the reversal is
`git checkout ee258651^ -- <the two files>` and the re-land is its revert. No Rust hunk of the
fix is reversed (the test hunks stay), and nothing else in the two files is touched.

## Proving ref

`harness:scene-shot:native-entity-camel-husk` → `rig_layer_x_span_at_least`
(`tools/harness/backends/scene_shot_checks.py`, `check_entity_camel_husk`, scene
`tools/harness/camel_husk_scene.json`): the framed `camel_husk`'s own `EntityCutout` layer
x-span. Model units are 1/16 block, so the vanilla camel body's `-7.5..7.5` is 0.9375 blocks
wide and the invented rig's `-6..6` is 0.75; the floor is 0.85. Both rigs hold 12 cubes (72
quads, 432 indices), so `rig_layer_indices` documents composition only — the span is the
separating assertion. Measured on this pair: x-span 0.942 with the fix against 0.75 without
it (`rig_layer_spans` carries it), 432/72 indices on both arms.
