# MODEL-OPUS-N6 — hunk map for the committed reversal pair

Row: *baby armour shells resample the texture at non-1:1 texel density on almost every face*. Area
`client`, repro `source`. Scene: `native-baby-armor-shells`, proving assertion
`baby_armor_shell_faces_sample_the_jar_rects`, plus the client regression
`baby_armor_shells_match_the_vanilla_baby_armor_meshes`.

**What is actually wrong against vanilla.** The jar's baby armour mesh is drawn at
`box + 2 * grow` with the box's own texture rectangle, so a vanilla face is *not* 1:1 either: its
density is `rect / (box + 2 * grow)`, 0.42..1.15 on these shells. The row's defect was the shells
being fitted to the authored 1.3-1.75x oversized baby bodies, which moved both the box and its
rectangles away from the jar. `client:da704d9b` replaced them with the jar's boxes, deformation,
texOffs and joints; this pair proves it and nothing else changes. The published claim of "1:1 texel
density" (and a test name that never existed) was wrong and is corrected in `89a56056`.

| half | client commit | content |
|---|---|---|
| row test + docs (first) | `client:89a56056` | `docs/AGENT_TESTING.md` names the real test and states the jar's density, deformation included; the band test's assertion becomes the jar's numbers (shared with N5) |
| control | `client:7c3c72e9` | the twenty `armor_baby_*` shells at their pre-`da704d9b` bytes |
| restore | `client:6fc12acb` | the same twenty files at `89a56056` bytes = the published tip's (`git diff 8a54bdaa 89a56056 -- assets/krasnokamen/models/entity` is empty) |

## What the pair carries

The same twenty whole-file hunks as `MODEL-OPUS-N5.hunks.md` (the two rows share one production fix;
each proves its own claim with its own assertion). Restated for this row:

| file (under `assets/krasnokamen/models/entity/`) | hunk |
|---|---|
| `armor_baby_{drowned,piglin,zombie,zombie_villager,zombified_piglin}_chest.json` (5) | `@@ -1,217 +1,59 @@` each |
| `..._feet.json` (5) | `@@ -1,152 +1,56 @@` each |
| `..._head.json` (5) | `@@ -1,83 +1,52 @@` each |
| `..._legs.json` (5) | `@@ -1,217 +1,59 @@` each |

HEAD equivalents: restore bytes, identical to published client tip `8a54bdaa`.

Pair patch id: `523031123c1545a5a18098ca55538161e190ea34` — `git diff 7c3c72e9 a8d34e7d -- assets | git patch-id` (N7: `c410861d
a8d34e7d`) equals the restore commit's own non-test patch id, which is what
`ledger._check_client_control_delta` requires.

## Omissions

* (a) test hunks — `src/entities/krasnokamen_models/tests.rs` (the fixture and the shell test) is
  the regression, carried unchanged by both halves.
* (b) other subjects of `da704d9b` — the six baby body rigs and `src/entities/krasnokamen_models.rs`
  (MODEL-OPUS-N1 and the rig-key mapping). Texel density is a property of the shells alone.
* (c) documentation — `docs/AGENT_TESTING.md`.

## Promotion-shaped receipts (`ledger probe --client`, HEAD `1e09e245af4f`)

Taken by `python3 -m tools.harness ledger probe MODEL-OPUS-N5 MODEL-OPUS-N6 MODEL-OPUS-N7 --client`
from this worktree on the clean candidate (`tree.head = 1e09e245af4f0eaf93de39eefb7d4c74a11f53fe`,
`tree.sha256 = e3b0c442…`, so the dirty diff is empty) with the ledger-registered server
`a892b2e8b774b0a9…` (`pins/1e09e245af4f-server`, registered in `.analysis/ledger-builds`). All three
receipts carry that same core fingerprint and server, and differ only in the pinned client:

| role | client | receipt | row assertions |
|---|---|---|---|
| restore | `a8d34e7d` | `.analysis/validation/20261128T165822-native-baby-armor-shells-m14trdbq/result.json` (passed) | all true |
| control (`N5/N6 shell control`) | `7c3c72e9` | `.analysis/validation/20261128T165855-native-baby-armor-shells-ad794kzg/result.json` (failed) | ``baby_leggings_band_is_the_jars` and `baby_armor_shell_faces_sample_the_jar_rects`` false |

The probe's coarse row verdict is `red` on every row for either control (the scene fails as a whole);
the promotion reads the named assertion, which is false only on this row's own control receipt.

### Promote at this HEAD

Promote from HEAD `1e09e245af4f` with the tree otherwise clean — `docs/bugs` edits (these maps, the
row files) are excluded from `tree_fingerprint`, so do not commit them before the probe/promote.

## What the pair shows

The check compares all 20 shells (270 faces) against `javap`-verified jar numbers
(`HumanoidModel.createBabyArmorMesh`, `LayerDefinitions.<clinit>`): drawn origin = jar origin -
`CubeDeformation`, drawn size = jar size + `2 * grow`, texOffs, mirror, and each face's rectangle =
the jar's box unwrap.

| half | client | jar cubes found / faces compared (the check demands 45 / 270) | density range | receipt |
|---|---|---|---|---|
| control | `7c3c72e9` | 30 of 45 cubes, 180 of 270 faces — the pre-image has no `waist` cube at all and hangs both boots on the leg joints instead of the jar's foot parts (5 families x 3) | 0.50..0.89 | `20261128T164422-native-baby-armor-shells-m0olun6v` |
| restore | `a8d34e7d` | 45 of 45, 270 of 270 | 0.4167..1.1538 (the jar's own) | `20261128T164540-native-baby-armor-shells-2r78q2a_` |

The control's first deviation is
`zombie/head/head: joint [0, 14.5, 0] != (0.0, 15.0, 0.0)` (the hand-fitted head sat 0.5 px up with a
7.5^3 box instead of the jar's 9x8x8); the full list is in the receipt's
`baby_armor_shell_deviations`. The client regression fails on the control at the jar's bone list
(`zombie head bones: left ["head"], right [...]`, `logs/N6-control-7c3c72e9.log`) and passes on the
restore (`logs/N6-restore-a8d34e7d.log`). Frames: `receipts/ArmourBaby/{N5N6-control,restore}/shells.png`
show the oversized pre-image against the jar shells.

The dump used for cross-checking is `receipts/XHarnessGates/models/vanilla_layers_26_3.json`
(sha256 `0f16da914cb2a51ef49ef0fd603df88c1a44df64f928151b0bcae0bcc98f95bd`); the constants were read
again from the installed jar
(`deploy-rc1/client/profile/xdg/solaris-client/mojang/versions/26.3/client.jar`, sha256
`4508d006323f24fa02876310c192d739af56516eb259000ac50f0909a68c9a2d`).
