# MODEL-OPUS-10-HOGLIN — hunk map for the pinned pair

Promotion: `docs/bugs/promotions/MODEL-OPUS-10-HOGLIN.json` (written by `ledger promote`; Main runs it).
Scene: `native-rig-hoglin` (`tools/harness/rig_hoglin_scene.json`), proving assertion
`hoglin_ears_and_tusks_are_the_vanilla_layer` (with its fixture assertions first).

| half | client commit | content |
|---|---|---|
| control | `client:3be8d9698fd5e7dc90f1150b2b7be9cb0f25566e` | the whole-file reverse of the rig fix: `hoglin.json` restored from `4092ac53^` at the published tip `95d3e340` |
| restore (= `fix_commit`) | `client:f4486f7eda7b4bc904e60c742ef25756a0db44dc` | `hoglin.json` back to the tip tree; `git diff f4486f7e 95d3e340` is empty |

Both commits are on `wt/RigHoofHoglin` in the client checkout (Main merges them; neither is pushed).

## What the pair carries

`git diff 3be8d969 f4486f7e --stat` = one file, `assets/krasnokamen/models/entity/hoglin.json`,
23 insertions / 29 deletions, a single hunk `@@ -3,83 +3,77 @@`. That hunk is the fix commit's own diff
against its parent (control -> restore); the control commit's diff against the published tip is
its mirror, `@@ -3,77 +3,83 @@`.

| file | hunk | disposition |
|---|---|---|
| `assets/krasnokamen/models/entity/hoglin.json` | the whole body of the file between the header (lines 1-2: `schema`/`id`) and the closing brace, `@@ -3,77 +3,83 @@` at the tip / `@@ -3,83 +3,77 @@` on the pair delta | **this row** — the rig rewrite |
| — | no `src/` hunk | nothing to omit by class (b) or (c): the pair touches no test, no shared engine and no other row's file |

The rig is the only production surface this row has. `4092ac53` also rewrote seventeen other rigs
and added the unit tests; none of those hunks are in this pair, so the control cannot pass or fail
through them.

## What the scene separates

The client mesher emits six quads per cube and six indices per face (an authored `faces` map selects
UV rects only), so a rig's own `EntityCutout` slice is `36 * cubes` over every bone, nested bones
included. Walking both sides' JSONs (`receipts/RigHoof/vanilla-26.3-rig-extents.py`):

| arm | cubes | indices | quads | bbox blocks (x, y, z) |
|---|---|---|---|---|
| control `3be8d969` | 15 | 540 | 90 | 1.0521, 1.4000, 1.9838 |
| restore `f4486f7e` | 11 | 396 | 66 | 1.4049, 1.9376, 2.5157 |

The vanilla 26.3 jar's `HoglinModel.createBodyLayer` authors exactly the restore's eleven cubes
(`receipts/RigHoof/VANILLA-263-RIGS.md`), and the published client already measures 396 indices and
1.406 x 1.937 x 2.517 blocks on a real frame
(`.analysis/validation/20261125T134025-native-rig-parity-mjl3a0al/screenshots/hoglin.json`, client
pin `0eb3e0ea1eec`).

The count alone would not carry the row's symptom ("ears and tusks keep the pre-26.3 shape"): the
two extra ear/tusk cubes are only four of the fifteen. So the same assertion also requires the
frame's bbox to sit in the dump's authored windows, each the analytic value scaled by the
client's idle breathing (`motion::breathing`: height x(1 +- 0.011), x/z x(1 -+ 0.0055)) plus 0.002
of three-decimal rounding:

- x span 1.3952..1.4146 — the ears at -+40 degrees reach x = -+11.2389 px; the control's +-24
  degrees reach 1.0521, outside the window;
- height 1.9143..1.9609 — the mane's dorsal fin is the highest geometry at 31.0010 px; the
  control's whole rig is 1.4000 tall, outside the window.

The horns' front reach (z 2.5157 vs the control's 1.9838) is reported, not asserted: it is the same
kind of authored number but no window is needed to separate the arms.

## The pair's runs

Both arms ran on the same server pin `pins/13eeb5a3e3e4-9de5f846-server-x86_64-unknown-linux-gnu-incr`
(the core tree `13eeb5a3` plus this lane's harness diff, tree sha256 `db0f1c24…`), one fixed camera
(1000.5, 160, 1000.5, yaw 0, pitch 0), one `NoAI:1b` hoglin at 1000.5 160 1003.5 `Rotation:[180f,0f]`,
and an `empty` frame before the summon:

| arm | client pin | receipt | row assertion | indices / quads | spans (x, y, z) |
|---|---|---|---|---|---|
| control `3be8d969` | `pins/3be8d9698fd5-client-…-incr` | `.analysis/validation/20261128T160343-native-rig-hoglin-pnp6xqu1` | **FAIL** at `hoglin_ears_and_tusks_are_the_vanilla_layer` | 540 / 90 | 1.052, 1.399, 1.985 |
| restore `f4486f7e` | `pins/f4486f7eda7b-client-…-incr` | `.analysis/validation/20261128T160224-native-rig-hoglin-3ja79q2l` | **PASS** (15/15) | 396 / 66 | 1.410, 1.922, 2.526 |

Every fixture assertion passes on both arms (the `empty` frame carries no rig layer, the dump lists
one `minecraft:hoglin`, `crowd == 0`, `submitted == 1`, rendered), so the control's red is the row's
own term and not a leaked or missing entity. Both terms separate the arms: the count 540 vs 396, and
both asserted spans (x 1.052 vs the 1.3952 window, height 1.399 vs the 1.9143 window).

An earlier pair of runs (`20261128T155853`, and `20261128T160114` after the count check was folded
into the row assertion) is superseded: the first check kept the count in a separate `rig_layer_indices`
check, so the control's red named that check and not the row's; the second still asserted fixed
windows and went red on the restore because the client's idle breathing (`motion::breathing`,
`sin * 0.011` about the feet) moves the rig's height by up to 1.1 %. The final windows carry that
constant, and three restore frames (`1.406 x 1.936`, `1.412 x 1.916`, `1.410 x 1.922`) sit inside
them.
