# MODEL-OPUS-N5 — hunk map for the committed reversal pair

Row: *with boots on, baby leggings are hidden or nearly hidden*. Area `client`, repro `source`.
Scene: `native-baby-armor-shells` (`tools/harness/baby_armor_shells_scene.json`), proving assertion
`baby_leggings_band_is_the_jars`, plus the client regression
`baby_leggings_stay_visible_above_boots_in_every_family`.

The production fix is **already published**: `client:da704d9b` re-authored the twenty baby armour
shells to the jar's `HumanoidBabyArmor` boxes. The row stayed `open` because its only client
assertion was the overtight floor `band >= 1 px`, which the hand-fitted pre-image passes (measured
1.0 px on zombie/husk/drowned/piglin), so nothing could witness it. This pair adds that witness and
leaves the shells exactly as published.

| half | client commit | content |
|---|---|---|
| row test (first) | `client:89a56056` | the band assertion becomes the jar's exact 1.9 px / 1.5 px (piglins), with the pre-image's layout still measurable instead of `unwrap()` panicking on a missing foot part; `docs/AGENT_TESTING.md` stops claiming a 1:1 texel density and a test name that does not exist |
| control | `client:7c3c72e9` | the twenty `armor_baby_*` shells replaced by their bytes before `da704d9b` (`git show da704d9b^:<path>`); nothing else |
| restore | `client:6fc12acb` | the twenty files restored to `89a56056`'s bytes; `git diff 89a56056 6fc12acb` is empty, and those bytes are the published tip's (`git diff 8a54bdaa 89a56056 -- assets/krasnokamen/models/entity` is empty) |

## What the pair carries

`git diff 7c3c72e9 6fc12acb -- assets/krasnokamen/models/entity` — one whole-file hunk per shell
(the files are hand-fitted pre-images, not edited fragments):

| file (under `assets/krasnokamen/models/entity/`) | hunk | HEAD equivalent (restore bytes, = published tip) |
|---|---|---|
| `armor_baby_drowned_chest.json` | `@@ -1,217 +1,59 @@` | same file, 59 lines |
| `armor_baby_drowned_feet.json` | `@@ -1,152 +1,56 @@` | same file, 56 lines |
| `armor_baby_drowned_head.json` | `@@ -1,83 +1,52 @@` | same file, 52 lines |
| `armor_baby_drowned_legs.json` | `@@ -1,217 +1,59 @@` | same file, 59 lines |
| `armor_baby_piglin_chest.json` | `@@ -1,217 +1,59 @@` | same file, 59 lines |
| `armor_baby_piglin_feet.json` | `@@ -1,152 +1,56 @@` | same file, 56 lines |
| `armor_baby_piglin_head.json` | `@@ -1,83 +1,52 @@` | same file, 52 lines |
| `armor_baby_piglin_legs.json` | `@@ -1,217 +1,59 @@` | same file, 59 lines |
| `armor_baby_zombie_chest.json` | `@@ -1,217 +1,59 @@` | same file, 59 lines |
| `armor_baby_zombie_feet.json` | `@@ -1,152 +1,56 @@` | same file, 56 lines |
| `armor_baby_zombie_head.json` | `@@ -1,83 +1,52 @@` | same file, 52 lines |
| `armor_baby_zombie_legs.json` | `@@ -1,217 +1,59 @@` | same file, 59 lines |
| `armor_baby_zombie_villager_chest.json` | `@@ -1,217 +1,59 @@` | same file, 59 lines |
| `armor_baby_zombie_villager_feet.json` | `@@ -1,152 +1,56 @@` | same file, 56 lines |
| `armor_baby_zombie_villager_head.json` | `@@ -1,83 +1,52 @@` | same file, 52 lines |
| `armor_baby_zombie_villager_legs.json` | `@@ -1,217 +1,59 @@` | same file, 59 lines |
| `armor_baby_zombified_piglin_chest.json` | `@@ -1,217 +1,59 @@` | same file, 59 lines |
| `armor_baby_zombified_piglin_feet.json` | `@@ -1,152 +1,56 @@` | same file, 56 lines |
| `armor_baby_zombified_piglin_head.json` | `@@ -1,83 +1,52 @@` | same file, 52 lines |
| `armor_baby_zombified_piglin_legs.json` | `@@ -1,217 +1,59 @@` | same file, 59 lines |

Pair patch id: `523031123c1545a5a18098ca55538161e190ea34` — `git diff 7c3c72e9 a8d34e7d -- assets | git patch-id` (N7: `c410861d
a8d34e7d`) equals the restore commit's own non-test patch id, which is what
`ledger._check_client_control_delta` requires.

## Omissions

* (a) test hunks — `src/entities/krasnokamen_models/tests.rs` is the row's regression, not production
  geometry; the pair's first commit carries it and both halves contain it unchanged. `da704d9b`'s own
  test hunk is its rewritten fixture block, also omitted.
* (b) other subjects of the same real commit — `da704d9b` also rebakes the six baby **body** rigs
  (`zombie_baby`, `husk_baby`, `drowned_baby`, `drowned_outer_baby`, `zombie_villager_baby`,
  `piglin_baby`, `zombified_piglin_baby`) and edits `src/entities/krasnokamen_models.rs`. Those carry
  MODEL-OPUS-N1 and the rig-key mapping; the leg band depends only on the armour shells, so the pair
  excludes them (`git diff 25a210cb …` for the wider N1 pair is recorded in
  `MODEL-OPUS-N1.hunks.md`).
* (c) documentation — `docs/AGENT_TESTING.md` in `89a56056` is prose, not a shell byte.

## What the pair shows

Measured on the pair's own pins at one server pin (`253d8955…`, `964d7f628927-server`), same scene,
same drowned:

| half | client | bands (zombie/husk/drowned/villager/piglin/zombified) | receipt |
|---|---|---|---|
| control | `7c3c72e9` (`593dc97d…`) | 1.0 / 1.0 / 1.0 / 1.5 / 1.0 / 1.0 px | `20261128T164422-native-baby-armor-shells-m0olun6v` |
| restore | `a8d34e7d` (= `89a56056` tree, binary `45199320…`) | 1.9 / 1.9 / 1.9 / 1.9 / 1.5 / 1.5 px | `20261128T164540-native-baby-armor-shells-2r78q2a_` |

The jar's own band, from `javap` on the installed 26.3 client archive: the chestplate's drawn bottom
is `18 - 3.5 + 6 = 20.5` px (piglin `18 - 3.7 + 6.4 = 20.7`) and the boot's drawn top `20 + 2.9 -
0.5 = 22.4` (piglin `22.2`). The client regression fails on the control with
`drowned right_leg: leggings band 1 px (chest bottom 19, boot top 20) is not the jar's 1.9 px`
(`receipts/ArmourBaby/logs/N5-control-7c3c72e9.log`) and passes on the restore
(`N5-restore-a8d34e7d.log`).

The fixture is a baby drowned (a zombie is drawn by the GPU crowd renderer and reports no layer
geometry) wearing a diamond helmet and chestplate, golden leggings and iron boots; the frame
(`receipts/ArmourBaby/restore/shells.png`) shows the gold band between chestplate and boots.
