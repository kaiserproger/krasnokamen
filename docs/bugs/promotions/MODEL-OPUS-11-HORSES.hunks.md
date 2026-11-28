# MODEL-OPUS-11-HORSES — hunk map for the pair that actually turns the row's assertion

Promotion receipt: Main writes `promotions/MODEL-OPUS-11-HORSES.json` at promotion time, after the
fix commit lands on client main (see "Why the fix is a new commit").
Client pair: control `client:195b0b93f8` → fix `client:ec325b2942`.

The control is the published client main re-landed: `git diff a1edd9ff 195b0b93f8` is empty, so the
control tree IS published `client:a1edd9ff`. The delta is the fix's own patch
(`git patch-id --verbatim` `058a543800c0341ca138db28ffbb3b82a2e03efa`): seven rig files plus two
test hunks.

## Why the fix is a new commit, not the published shape

The published client draws the adult horse 10 % oversize. `presentation::renderer_scale` applies the
26.3 `MeshTransformer.scaling(1.1F)` (about the feet) for an adult horse — the same 1.1 that
`LayerDefinitions` bakes into `HORSE`, `HORSE_ARMOR` and `HORSE_SADDLE` — and `92dcb25d` had also
folded that 1.1 into `horse.json`'s top bones (pivot = -2.4016 + 1.1 * pivot, scale 1.1). The rig
therefore renders 1.1 x 1.1 of the dump. Measured on the published pin (`native-rig-horses`, receipt
`20261128T162137-native-rig-horses-xg4sgsya`): horse spans 0.76 x 2.58 x 3.086 blocks against the
dump's 0.6944 x 2.3201 x 2.8206, i.e. exactly 1.1x on every axis. The pre-image horse (the old
unbaked rig) rendered 0.696 x 2.312 x 2.826 — the right size — so the "small rhino" fix introduced
the oversize while it corrected the shape.

The pair `client:f24b4c24d2` (nine rigs reverted to `92dcb25d^`) → `client:195b0b93f8` is therefore
NOT an assertion pair: the control is red on the four invented rigs (donkey 0.746 x 1.893 x 1.493,
mule the same, skeleton/zombie 0.748 x 1.698 x 1.495, and 720/684 indices), and the fix is red on the
horse's 1.1. Both arms miss `horse_rigs_match_vanilla`; the two commits stay on the lane branch as
the exploration that found the oversize, and are not part of the pair.

## Hunks the pair carries

| file | hunk (control → fix) | content |
|---|---|---|
| `horse.json` | `@@ -9,7 +9,7 @@`, `@@ -23,25 +23,25 @@`, `@@ -49,13 +49,13 @@`, `@@ -63,25 +63,25 @@` | the bones go back to the layer's *pre-transformer* pivots (body `[0,11,5]`, head_parts `[0,4,-12]`, legs 14 px) with no per-bone scale; `renderer_scale` supplies the 1.1 |
| `horse_body_equipment.json` | whole file `@@ -1,89 +1,366 @@` | unbaked frame (same as the base rig, so `horse_overlay_joints_follow_authored_horse_pose` holds), body inflate 0.3 → 0.05, head_parts 0.25 → none, the other ten cubes unchanged (0.1, ears -0.001): `LayerDefinitions` maps `HORSE_ARMOR` to `AbstractEquineModel.createBodyMesh(new CubeDeformation(0.1f))`, and that method gives the body cube its own 0.05 and head_parts none |
| `horse_saddle_equipment.json` | whole file `@@ -1,27 +1,195 @@` | unbaked frame plus the two vanilla `*_saddle_line` stirrup planes (`addBox(±3.1,-6,-8, 0,3,16)`, rotation -30 about x, texOffs 32,2) that `EquineSaddleModel.createSaddleLayer` adds and the published rig never had |
| `donkey_saddle_equipment.json`, `mule_saddle_equipment.json` | whole file `@@ -1,23 +1,207 @@` each | the invented 4-cube saddles (8x1x8 top, two 0.4x10x2 flaps, a 6.4x0.5x0.5 head strip) become the vanilla 7-cube saddle layer (`DonkeyModel.createSaddleLayer(scale)` = `EquineSaddleModel.createSaddleLayer()` through `DONKEY_TRANSFORMER` then `scaling(scale)`) in the 0.87 / 0.92 frames the donkey and mule rigs already use |
| `skeleton_horse_saddle_equipment.json`, `zombie_horse_saddle_equipment.json` | whole file `@@ -1,23 +1,197 @@` each | the same invented shape becomes the same 7 cubes at scale 1.0 (the undead equine layers carry no transformer) |
| `src/entities/asset_model_regression_tests.rs` | `@@ -692,10 +692,12 @@`, `@@ -703,11 +705,11 @@`, `@@ -723,7 +725,7 @@` | test-only: `adult_horse_rig_has_vanilla_equine_proportions` now asserts the unbaked numbers (body 10.1 x 10.1 x 22.1, back height 2.95 px, legs 11 px) and its comment names `renderer_scale`; `adult_horse_renders_at_the_vanilla_layer_scale` already pins the 1.1 |
| `src/entities/equipment.rs` | `@@ -1094,12 +1094,26 @@` | test-only: `horse_overlay_joints_follow_authored_horse_pose` lets the vanilla-only stirrup bones hang from `head_parts` (their parent joint must still match the base rig) instead of indexing a base bone that does not exist |

The five whole-file hunks re-indent their file to one key per line (the editing tool's JSON output);
apart from the values named above the content is unchanged. `horse.json` keeps the compact style
because it was restored from the repository's own revision.

The two undead saddle files are not in the row's nine-file list (they were never touched by
`92dcb25d`); they are the same invented shape and the same vanilla layer, so the fix carries them
and this map names them.

## Proving ref

`harness:scene-shot:native-rig-horses` → `horse_rigs_match_vanilla`
(`tools/harness/backends/scene_shot_checks.py`, `check_rig_horses`, scene
`tools/harness/rig_horses_scene.json`), with the per-species `<species>_rig_spans_are_vanilla`
and `<species>_rig_cube_count` checks in the same receipt.

The fixture is a private native client with `KRASNOKAMEN_CLIENT_CROWD=0` (scene `client_env`), so a
horse/skeleton_horse/zombie_horse stays on the CPU path and reports its own `EntityCutout` geometry
(the parity scene's horses report `crowd: 1`, `submitted: 0`, no layers). One NoAI mob per shot at a
fixed pad and camera; the assertion is the framed entity's own cube count and per-axis spans in
blocks against the vanilla 26.1.2 layer dump:

| species | cubes | authored (px) | authored (blocks) | control `195b0b93f8` | fix `ec325b2942` |
|---|---|---|---|---|---|
| horse | 12 | 11.11 x 37.122 x 45.129 | 0.6944 x 2.3201 x 2.8206 | 0.76 x 2.58 x 3.086 (1.1x, red) | 0.698 x 2.295 x 2.836 |
| donkey | 14 | 13.92 x 31.602 x 35.693 | 0.87 x 1.9751 x 2.2308 | 0.872 x 1.97 x 2.234 | 0.87 x 1.975 x 2.231 |
| mule | 14 | 14.72 x 33.418 x 37.744 | 0.92 x 2.0886 x 2.359 | 0.918 x 2.096 x 2.354 | 0.916 x 2.108 x 2.349 |
| skeleton_horse | 12 | 10.1 x 33.747 x 41.026 | 0.6313 x 2.1092 x 2.5641 | 0.634 x 2.086 x 2.578 | 0.628 x 2.132 x 2.551 |
| zombie_horse | 12 | 10.1 x 33.747 x 41.026 | 0.6313 x 2.1092 x 2.5641 | 0.629 x 2.088 x 2.576 | 0.629 x 2.124 x 2.555 |

Tolerance 0.06 block: a bound on the client's own idle look, which moves the topmost part by up to
0.041 block between runs of the same binary (donkey y 1.955..1.996 across four runs), plus the
1/1000-block rounding; it is not a separating threshold. The control's horse is off by 0.066 / 0.26 /
0.265 block, and the pre-image pair's four invented rigs by 0.1..1.06 block (and 720/684 indices).

## What remains outside this pair

The fixture does not equip a saddle (`SaddleItem`) or horse armour (`ArmorItem`), so the four saddle
overlays and the armour layer are verified against the dump/javap by construction and by the client's
joint test, not by a frame. A saddle/armour shot would need the server's horse equipment NBT path
plus a second assertion (the overlay's own layer) and is not part of this pair.
