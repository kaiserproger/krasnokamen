# MODEL-OPUS-11-RABBIT-FOX-PANDA-VEX — hunk map for the tip-reversal pair

Promotion receipt: Main writes `promotions/MODEL-OPUS-11-RABBIT-FOX-PANDA-VEX.json` at promotion
time. Client pair: reversal `client:5265f31fb1` → re-land `client:066763a910` (tree equal to the
published client main `client:a1edd9ff`; `git diff a1edd9ff 066763a910` is empty). The re-land's own
patch is the pair's delta (`git patch-id --verbatim` `a10b22083554dc4b3e83fa2eea7b0022cba7b09e`),
and it is the row's production change: the four rig files and nothing else.

`fix_commit` is the re-land `client:066763a910`, not `4092ac53`: `4092ac53` re-authors eighteen
entity rigs (guardian, allay, bee, cod, camel and others), so its non-test patch is wider than this
row; the pair's delta is exactly the four rigs below.

## What the pair carries

| file | hunk (control → re-land) | content |
|---|---|---|
| `rabbit.json` | `@@ -9,61 +9,81 @@` | the 11-cube invented rabbit (head, two ears, torso, a two-cube pair per hind leg, a front leg pair, a tail on the body) becomes `minecraft:rabbit#main`: the crouched 8x6x10 torso at 22.5 degrees, head and ears nested under it, two 2x1x6 haunches under the hind legs and two front legs, 9 cubes |
| `fox.json` | `@@ -9,53 +9,67 @@` | the 15-cube invented fox becomes `minecraft:fox#main` (10 cubes: head with nested nose and two ears, the 6x11x6 body at 90 degrees, a single tail cube, four one-cube legs) |
| `panda.json` | `@@ -9,49 +9,42 @@` | the 11-cube invented panda (a two-cube body and a tail cube) becomes `minecraft:panda#main` (9 cubes: 19x26x13 body at 90 degrees, 13x10x9 head with muzzle and two ears, four legs) |
| `vex.json` | `@@ -11,40 +11,47 @@` | the flat root-authored boxes, with the wings baked spread, become `minecraft:vex#main`: the nested head/body/arms and the two 0-thickness wing planes (7 cubes, the same 42 quads the pre-image submitted) |

No Rust or harness hunk is in the pair: the row's production change is data only. The scene that
reads it (`native-rig-fauna`, `tools/harness/rig_fauna_scene.json` + `check_rig_fauna`) is a core
commit and is not part of the client delta.

## Proving ref

`harness:scene-shot:native-rig-fauna` → `fauna_rigs_match_vanilla`
(`tools/harness/backends/scene_shot_checks.py`, `check_rig_fauna`, scene
`tools/harness/rig_fauna_scene.json`), with the per-species `<species>_rig_spans_are_vanilla`
and `<species>_rig_cube_count` checks in the same receipt.

The fixture is a private native client, one NoAI mob per shot at a fixed pad and camera. Each shot
asserts the framed entity's own `EntityCutout` slice (CM-4, cloud-free) against the vanilla 26.1.2
layer dump, in blocks:

| species | cubes | authored spans (px) | authored spans (blocks) | control `5265f31fb1` | fix `066763a910` |
|---|---|---|---|---|---|
| rabbit | 9 | 11.675 x 17.127 x 15.311 | 0.7297 x 1.0704 x 0.9569 | 0.278 x 0.504 x 0.408, 396 indices (red) | 0.726 x 1.081 x 0.953, 324 |
| fox | 10 | 8.0 x 11.501 x 29.197 | 0.5 x 0.7188 x 1.8248 | 0.374 x 0.702 x 1.508, 540 indices (red) | 0.5 x 0.72 x 1.823, 360 |
| panda | 9 | 19.0 x 20.5 x 36.0 | 1.1875 x 1.28125 x 2.25 | 1.076 x 1.236 x 2.437, 396 indices (red) | 1.194 x 1.267 x 2.262, 324 |
| vex | 7 | 5.8 x 11.0 x 11.5 | 0.3625 x 0.6875 x 0.71875 | 0.928 x 0.695 x 0.758 at the same 252 indices | 0.364 x 0.684 x 0.721, 252 |

The vex is the reason the spans are the assertion: both trees submit 42 quads (252 indices), so its
`<species>_rig_cube_count` passes on the control and only `_rig_spans_are_vanilla` separates the
baked-spread wings (14.303 px across against 5.8 px). The tolerance is 0.06 block: a bound on the client's own
idle pose (the same binary's spans move by up to 0.041 block between runs) plus the 1/1000-block
rounding, not a separator; the control's deviations are 0.45 / 0.13 / 0.11 / 0.57 block (and 396/540/396 indices for rabbit/fox/panda).

## What the row's rigs are, against vanilla

Every one of the four published rigs is the dump's geometry exactly: bone names and nesting, every
cube's origin/size/UV/inflate/mirror, and every pivot/rotation (the dump has no root scale for these
four). The comparison was made by walking both trees in the client's own transform order
(`resources::transform` = T * Rz * Ry * Rx * S) and diffing the bones and cubes; the only differences
found were the four files' own pre-image contents. So this row's fix was already the vanilla rig,
and what was missing was the frame that witnesses it.
