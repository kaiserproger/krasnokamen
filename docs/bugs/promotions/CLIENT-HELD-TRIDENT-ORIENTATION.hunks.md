# CLIENT-HELD-TRIDENT-ORIENTATION — hunk map and measurement (path present at base)

Row: `docs/bugs/rows/CLIENT-HELD-TRIDENT-ORIENTATION.toml` (`client`, source: the ClientQ04
paired 26.3 third-person frames and the retained `TridentModel.createLayer` javap).

## Verdict first

The createLayer rig is **present and green at client `main` `a1edd9ff`**: the shared asset carries
one `1x25x1` shaft at Y 2..27 and the base plus three spikes under the neutral-pivot `pole` bone,
and `special_item` leaves the trident's orientation to the resource item graph (identity conversion,
no second half-turn). This is **measured-no-defect on this tree**; the row's geometry, grip-frame
and thrown-axis assertions pass at `a1edd9ff` (5 passed, 0 failed).

## The real fix and its pair

Real fix: `client:f4bd26d4` ("vanilla 26.3 … held trident models", 2026-11-11). Its trident hunk is
the whole asset rewrite; `client:f0a6abf6` (the Solaris→Krasnokamen rename) moved the file, and the
blob is unchanged across the rename.

- original path `assets/solaris/models/entity/trident.json`, HEAD equivalent
  `assets/krasnokamen/models/entity/trident.json`;
- pre-image blob `e778a3ba057f76d8bcd024a8de7776f83af80f1d` = `f4bd26d4^`'s blob;
- fix blob `948799873659cb97900ee479ed739b65e534289d` = `f4bd26d4`'s blob = `a1edd9ff`'s blob;
- control `client:b32b3839e93c` restores the pre-image bytes exactly (a-side taken from Git, not
  written for the control); re-land `client:bb5b65d94f12` restores HEAD's bytes;
- `git rev-parse b32b3839:…/trident.json` = `e778a3ba…`, `git rev-parse bb5b65d9:…/trident.json` =
  `94879987…`, so the pair's net diff equals the real fix byte for byte (`fix_commit` = the re-land).

The original commit's `` @@ `` headers on the file (`git show f4bd26d4 -U0 -- …/trident.json`):
`@@ -14,5 +13,0 @@`, `@@ -22,5 +17 @@`, `@@ -28,39 +19 @@`, `@@ -69,3 +22,3 @@`,
`@@ -75,28 +28,2 @@`, `@@ -104,8 +30,0 @@`, `@@ -113 +32 @@`, `@@ -115,52 +34,19 @@`,
`@@ -169,52 +55,19 @@`, `@@ -223,53 +76,19 @@`, `@@ -278,52 +97,20 @@`.

## Omitted hunks of `f4bd26d4`

| hunk | reason |
|---|---|
| `src/entities/presentation.rs` `@@ -301,6 +301,13 @@` (wither skull material) | (a) another row's behaviour |
| `src/entities/presentation.rs` `@@ -2321,20 +2328,6 @@` (bed special item removed) | (a) CLIENT-BED-DEFAULT-TEXTURE-PATH / 26.3 has no bed block entity |
| `src/entities/presentation.rs` `@@ -2437,8 +2430,8 @@` (banner/trident comment only) | (c) documentation; the trident code line is identity in both trees |
| `src/entities/presentation.rs` `@@ -2851,28 +2844,32 @@` and `@@ -2890,6 +2887,19 @@` (tests) | test hunks stay out of a production patch; the kept tests are the row's refs |
| every other asset in the commit (baby zombie armour, chicken, climate cow/pig, warm nautilus, bed, bell, decorated pot) | (a) other rows of the same bulk commit |
| `src/entities/render_blocks.rs`, `village_tests.rs`, `resources.rs`, `asset_model_regression_tests.rs`, `solaris_models/tests.rs`, `docs/ENTITY_MODELS.md`, `tools/entity_models.py`, `tools/test_entity_models.py` | (a) other rows' behaviour or tooling; `resources.rs`'s additions are the schema fields the whole bulk commit's models use |

No a/-side adaptation: the control is a byte-for-byte pre-image asset, and the kept tests read the
embedded asset, so nothing had to be reconstructed to compile.

## Proving refs and the numbers (model space, the rig's own frame)

Control `client:b32b3839` (unit, `receipts/PoseModels/units-trcontrol.txt`): 2 passed, 3 failed —

| ref | red assertion | control → authored |
|---|---|---|
| `entities::presentation::tests::held_trident_preserves_coordinates_for_the_resource_item_graph` | `presentation.rs:6155` "held shaft keeps the local layer's grip frame" | `(-1.375, 0.5)` → `(0.125, 1.6875)` |
| `entities::presentation::tests::trident_and_arrow_authored_axes_follow_same_projectile_orientation` | `presentation.rs:5077` "thrown shaft uses the source grip frame" | same pair |
| `entities::presentation::tests::authored_trident_prongs_join_crossbar_at_shaft_tip` | `presentation.rs:4818` `assert_eq!(pole.cubes.len(), 1)` | 2 → 1 (the planar asset's split pole/head) |

Re-land tip `client:bdfbc97d` (unit, `units-restore.txt`): 8 passed, 0 failed.

Real client (frame, `harness:scene-shot:native-use-pose`, run
`20261128T153848-native-use-pose-4n7iihtz`, client pin `bdfbc97d6d7b`, server pin
`pins/6c3cffa70506-0302d77f-server-…`, core tree `f9f59e99460a` clean): passed;
`use_pose_trident_raised_changed` 36 / 1809 px, `use_pose_drawn_vs_spyglass_changed` 6477 px, and the
held trident's own `ItemCutout` layer reports `trident_held_aabb_diagonal` = **1.979** blocks.

That frame number is **reported, not asserted**: the AABB diagonal is only a lower bound on the
rig's diameter (createLayer spans Y -4..27 = 31/16 = 1.9375; the pre-image spans -22..8 = 30/16 =
1.875), and the box's rotation slack (1.979 − 1.9375 = 0.04) is wider than the 0.0625-block
difference between the two rigs. The frame therefore cannot separate them honestly, and the row's
proof stays in the rig's own coordinates, which is what the three unit refs measure.

**Not a defect on this tree.** The held-grip frame and the shaft are the createLayer data at
`a1edd9ff`; nothing here reproduces the baseline planar approximation.
