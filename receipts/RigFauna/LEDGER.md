# RigFauna — MODEL-OPUS-11-HORSES and MODEL-OPUS-11-RABBIT-FOX-PANDA-VEX

Lane `RigFauna`. Core worktree `/run/media/kaiserroman/games/solaris-work/wt/RigFauna` (branch
`wt/RigFauna`, base `ecdcb757f`), client worktree
`/run/media/kaiserroman/games/solaris-work/wt/RigFaunaClient` (branch `wt/RigFaunaClient`, base
published main `a1edd9ff`). Both pins built by `tools/dev/pin-release`; every scene run through
`tools/dev/scene-slot.sh … mem-run.sh -m 12G … --client native --windowed`.

## State

| row | what a frame can read now | assertion | pair |
|---|---|---|---|
| MODEL-OPUS-11-RABBIT-FOX-PANDA-VEX | `harness:scene-shot:native-rig-fauna` | `fauna_rigs_match_vanilla` | control `client:5265f31fb1` → fix `client:066763a910` (fix tree = published `a1edd9ff`) |
| MODEL-OPUS-11-HORSES | `harness:scene-shot:native-rig-horses` (`KRASNOKAMEN_CLIENT_CROWD=0`) | `horse_rigs_match_vanilla` | control `client:195b0b93f8` (tree = published `a1edd9ff`) → fix `client:ec325b2942` (a NEW fix, not on client main yet) |

The fauna row's fix is published-shape: `git diff a1edd9ff 066763a910` is empty in the client
worktree. The horses row could not use the published shape: the published client draws the adult
horse 1.1x vanilla (below), so its control is red on the row's own subject and a published-shape
pair cannot pass. The fix unbakes the horse and corrects the overlays; Main has to merge it before
`ledger promote` can name a published-shape fix.

## What the rigs are against vanilla

Method: walk each published rig and the dump's tree in the client's transform order
(`resources::transform` = T * Rz * Ry * Rx * S) and compare every bone's pivot/rotation/scale and
every cube's origin/size/inflate/UV/mirror. Vanilla source: `vanilla-26.1.2-layers.json` under
`scenarios/terra-armada-20261101/model-audit/opus-review/` (`minecraft:rabbit|fox|panda|vex|horse|
donkey|mule|skeleton_horse|zombie_horse#main`, `horse_armor#main`, `horse#saddle`, `donkey#saddle`,
`mule#saddle`) plus `javap -p -c` on the local 26.1.2 client jar (`.analysis/decompile/client.jar`,
Mojang names, never committed).

- Rabbit, fox, panda, vex: the published rigs ARE the dump, bone for bone and cube for cube (these
  four carry no root scale). The row's fix was already the vanilla rig; what it lacked was a frame
  (a vex keeps 42 quads on both trees, so counts never separated them).
- Horse, donkey, mule, skeleton_horse, zombie_horse main rigs: cubes identical, pivots identical
  once the dump's root transform is folded the way the client folds it (horse translate -2.4016 +
  scale 1.1; donkey/mule 0.87/0.92). The pre-image horse was the undead-sized equine
  (10.1 x 33.747 x 41.026 px) and the pre-image donkey/mule/skeleton/zombie were invented
  19/20-cube rigs; both re-lands are the vanilla geometry.

## Found: the published adult horse renders 1.1x vanilla

`presentation::renderer_scale` applies the 26.3 `MeshTransformer.scaling(1.1)` (about the feet) for
an adult horse — the same transform `LayerDefinitions` bakes into `HORSE`, `HORSE_ARMOR` and
`HORSE_SADDLE` — and `92dcb25d` had ALSO folded it into `horse.json` (pivot = -2.4016 + 1.1 * pivot,
scale 1.1). The published client therefore renders the horse at 1.1 x 1.1 of the dump:
`native-rig-horses` measured 0.76 x 2.58 x 3.086 blocks against 0.6944 x 2.3201 x 2.8206, exactly
1.1x on every axis, while the pre-image horse measured 0.696 x 2.312 x 2.826, i.e. the right size —
the "small rhino" fix introduced the oversize along with the shape.

The fix `client:ec325b2942` unbakes `horse.json`, the armour and the saddle overlay; sets the armour
body/neck inflates to the vanilla 0.05/0 (`HORSE_ARMOR` = `createBodyMesh(CubeDeformation(0.1))`, in
which the body cube takes its own 0.05 and head_parts none); and gives all five equine saddles
`EquineSaddleModel.createSaddleLayer`'s seven parts — including the two `*_saddle_line` stirrup
planes the published rig never had — under `head_parts`, in the donkey/mule/undead frames
(`DonkeyModel.createSaddleLayer` = the same layer through `DONKEY_TRANSFORMER` and `scaling`; the
undead saddle overlays were never touched by `92dcb25d` and carried the same invented shape).

## Measurement

Per shot: one NoAI mob on a private pad at a fixed camera; the frame's own `EntityCutout` slice
(CM-4, cloud-free) gives the cube count and the per-axis spans, asserted against the dump's authored
extents in blocks. Tolerance 0.06 block is a bound on the client's own idle look, which moves the
topmost part by up to 0.041 block between runs of the SAME binary (donkey y 1.955..1.996 across four
runs), plus the 1/1000-block rounding — not a separator: the control arms miss by 0.45 / 0.53 (fauna)
and 0.066..0.265 (horse), and the pre-image donkey/mule/skeleton/zombie by 0.1..1.06 block and
720/684 indices.

The horse fixture sets `KRASNOKAMEN_CLIENT_CROWD=0` through the scene's new `client_env` (a
`KRASNOKAMEN_CLIENT_*`-only map): a horse, skeleton horse and zombie horse are `crowd::KINDS`
members that otherwise report `crowd: 1`, `submitted: 0` and no layer geometry. The assertion then
reads the CPU pass the crowd composite is built from; it does not draw through the instanced
renderer itself.

## Pins

| arm | pin | sha256 (from the receipt) |
|---|---|---|
| server (all arms) | `dda628d51cd2-server-x86_64-unknown-linux-gnu-incr` | — |
| fauna control | `5265f31fb1de-client-x86_64-unknown-linux-gnu-incr` | in the receipt |
| fauna fix | `066763a91041-client-x86_64-unknown-linux-gnu-incr` | in the receipt |
| horses control | `195b0b93f81a-client-x86_64-unknown-linux-gnu-incr` | in the receipt |
| horses fix | `ec325b294267-client-x86_64-unknown-linux-gnu-incr` | in the receipt |

## Receipts (final four-arm run, 2026-11-28)

| arm | receipt | status | the assertion's numbers |
|---|---|---|---|
| fauna control | `20261128T162024-native-rig-fauna-ca2fd8_w` | failed at `fauna_rigs_match_vanilla` | rabbit 0.278 x 0.504 x 0.408 at 396 indices; fox 15 cubes / 540; panda 11 cubes / 396; vex 0.8939 x 0.7 x 0.7119 at 252 |
| fauna fix | `20261128T162102-native-rig-fauna-fkz1w8xh` | passed | rabbit 0.726 x 1.081 x 0.953, fox 0.5 x 0.72 x 1.823, panda 1.194 x 1.267 x 2.262, vex 0.364 x 0.684 x 0.721; 324/360/324/252 indices |
| horses control | `20261128T162137-native-rig-horses-xg4sgsya` | failed at `horse_rigs_match_vanilla` | horse 0.76 x 2.58 x 3.086 (1.1x); donkey 0.872 x 1.97 x 2.234, mule 0.918 x 2.096 x 2.354, skeleton 0.634 x 2.086 x 2.578, zombie 0.629 x 2.088 x 2.576 |
| horses fix | `20261128T162219-native-rig-horses-w0g8dfr7` | passed | horse 0.698 x 2.295 x 2.836, donkey 0.87 x 1.975 x 2.231, mule 0.916 x 2.108 x 2.349, skeleton 0.628 x 2.132 x 2.551, zombie 0.629 x 2.124 x 2.555; 432/504/504/432/432 indices |

The full run directories (server/client logs, screenshots, `scene-shot.toml`) stay in
`/run/media/kaiserroman/games/solaris-work/wt/RigFauna/.analysis/validation/<receipt>/`; each
receipt's `result.json` is copied beside this file.

Earlier runs kept as history: `20261128T160547-native-rig-horses-vzx9k1sd` (the published pin's
first horses attempt, the 1.1x measurement), `20261128T160502-native-rig-horses-k371mrs3` (the
pre-image control: horse correct, four invented rigs red), `20261128T160034-native-rig-fauna-fojf3kg9`
(the idle-pose spread measurement).

## Client commits on `wt/RigFaunaClient`

| sha | role |
|---|---|
| `5265f31fb1` | control: rabbit/fox/panda/vex at `4092ac53^` |
| `066763a910` | fauna re-land (tree = published `a1edd9ff`), the row's fix |
| `f24b4c24d2` | exploration: the nine horse rigs at `92dcb25d^` (control of a pair that cannot pass) |
| `195b0b93f8` | horse re-land (tree = published), the horses control |
| `ec325b2942` | the horses fix: unbaked horse + overlays, vanilla armour inflates, vanilla saddle layer |

## Gaps (outside this lane's reach)

1. `client:ec325b2942` is not on client main. Main must merge it before `ledger promote` can pin a
   published-shape fix for MODEL-OPUS-11-HORSES; the hunk map
   (`docs/bugs/promotions/MODEL-OPUS-11-HORSES.hunks.md`) names every hunk.
2. No fixture equips a saddle (`SaddleItem`) or horse armour (`ArmorItem`), so the four saddle
   overlays and the armour layer are verified against the dump/`javap` and by
   `horse_overlay_joints_follow_authored_horse_pose`, not by a frame. A saddle/armour shot needs the
   server's horse equipment NBT path plus an overlay-layer assertion.
3. Found while comparing (NOT fixed, outside this row): the donkey, mule, skeleton_horse and
   zombie_horse rigs map the `head` role to their `head` bone, while the horse maps it to
   `head_parts` and vanilla `AbstractEquineModel.setupAnim` animates `headParts` — so a look rotates
   the neck differently for those four. Their overlays here name `head_parts` (vanilla), so the
   saddle rides the neck correctly regardless.
4. The two rigs' idle pose (head look, rabbit/fox timers) makes the spans move by up to 0.041 block
   between runs; the 0.06 tolerance absorbs it, and no assertion depends on a fitted threshold.

## Checks for Main

- `python3 -m tools.harness run fmt`, `code-health` on the core worktree (harness change).
- `cargo test -p krasnokamen-client --lib entities::asset_model_regression_tests` and
  `… entities::equipment` on the client fix (both green here, 29 and 19 tests).
- After merging `ec325b2942`: `ledger promote MODEL-OPUS-11-HORSES` with the two receipts above.
- `ledger promote MODEL-OPUS-11-RABBIT-FOX-PANDA-VEX` with its two receipts.
