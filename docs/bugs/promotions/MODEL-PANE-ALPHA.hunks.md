# MODEL-PANE-ALPHA — hunk map for the tip reversal pair

Promotion receipt: Main writes `promotions/MODEL-PANE-ALPHA.json` at promotion time.
Client pair: reversal `client:aeff2b4b` → re-land `client:a7d204d8` (the published tip
`client:fc7868a4`, restored byte-for-byte).

The pair re-scopes the row's `fix_commit` to the re-land commit `client:a7d204d8`, exactly as
MODEL-ITEM-BARS did (`fix_commit` became its re-land `10a9c5dee5`): `ledger promote` diffs the
two receipts' client heads and requires that patch to equal the fix commit's own non-test patch,
and `83994480` is a bulk 85-file integration commit whose non-test patch is far wider than this
row. The re-land commit's non-test patch *is* this row's hunk set below, so promotion on it is
the same proof scoped to this row.


Verified on the pair: `git diff a7d204d8 fc7868a4` is empty, and `git diff aeff2b4b a7d204d8`
is the forward-ported fix below (`src/ui/state.rs`, 11 insertions / 2 deletions).

## Original commit

`client:83994480` ("feat(client): integrate ClientNext slices on RC5") is a bulk integration
commit (85 files). This row's behaviour is the rear-face cull in `ui::state::append_item` and
the regression test that names it; the pair forward-ports only those hunks.

## Hunks

| file | original hunk | content | disposition |
|---|---|---|---|
| `src/ui/state.rs` | `@@ -4147,13 +4148,22 @@ fn append_item(` | the two comment lines that replace the pre-fix pair (`// Preserve layered/cutout and translucent models' original composition. Opaque` / `// item faces need painter ordering because the overlay discards depth.` → `// Opaque item faces need painter ordering because the overlay discards depth.` / `// Other layers retain their original composition order.`) plus the 8-line cull: `if q.entity_material.is_none() && (q.layer != RenderLayer::Opaque \|\| q.alpha < 1.) { let [a, b, c, _] = positions.map(Vec3::from_array); if (b - a).cross(c - a).z > 0. { continue; } }` | REVERSED — `aeff2b4b` restores the pre-fix comment bytes and deletes the cull block; `a7d204d8` restores both verbatim |
| `src/ui/state.rs` | `@@ -4559,6 +4569,35 @@ mod item_projection_tests` — `gui_blended_item_draws_only_the_facing_side_after_rotation` | the row's regression test (asserts 6 indices, one viewer-facing quad) | OMITTED — test hunk, kept unchanged on **both** arms: it is the row's own `regression` ref, so each arm states the row's assertion instead of failing to compile, and `cargo test -p krasnokamen-client --lib item_projection_tests::gui_blended_item_draws_only_the_facing_side_after_rotation` reads 6 indices on the re-land and 12 on the reversal |
| every other file of `83994480` | per-hunk map in `receipts/ClientSourceNextIntegrationMap` | 84 other files: mob assets, presentation routing, world effects, maps, input | OMITTED — (a) another row's behaviour |

## a/-side adaptation

`9a645aa9` (the rustfmt/clippy pass) reflowed the `if model.quads.iter().all(|q| q.layer ==
RenderLayer::Opaque && q.alpha == 1.) { … }` condition into its multi-line form after the fix
landed. That reflow is **not** part of `83994480`'s hunk, so the reversal keeps the reflowed
condition and touches only the comment bytes and the cull block. No other adaptation was needed:
both arms compile-rustfmt identically outside those lines.

## Proving ref

`harness:scene-shot:native-pane-gui` → `pane_icon_single_facing_quad`
(`tools/harness/backends/scene_shot_checks.py`, `check_pane_gui`, scene
`tools/harness/pane_gui_scene.json`): the pane icon's own pixels over the unchanged hotbar
background, measured against the same-dye opaque `red_wool` icon in the next slot, give the
icon's effective opacity. Measured on this pair: the wool reference reads the same 54.122
chroma on both arms, the pane icon 37.949 with the cull (ratio 0.7012) and 57.403 without it
(ratio 1.0606) — 1.512x, the `2 - a` of a double blend at `a = 0.47`, i.e. the audit's
"≈1.5x too opaque". The ceiling is 0.86. `pane_icon_visible`, `wool_icon_visible` and
`paper_icon_visible` hold the fixture (the third slot's paper is the pipeline check);
`cells_camera_unchanged` holds the frame.
