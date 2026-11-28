# MODEL-OPUS-10-STRIDER — hunk map for the pinned pair

Promotion: `docs/bugs/promotions/MODEL-OPUS-10-STRIDER.json` (written by `ledger promote`; Main runs it).
Scene: `native-rig-strider` (`tools/harness/rig_strider_scene.json`), proving assertion
`strider_bristles_and_proportions_are_the_vanilla_layer` (with its fixture assertions first).

| half | client commit | content |
|---|---|---|
| control | `client:65ddad2399a43fae7be0177fe5f1a7de08d44168` | the whole-file reverse of the rig fix: `strider.json` restored from `4092ac53^` at the published tip `95d3e340` |
| restore (= `fix_commit`) | `client:502573364c99ba51fc34c1be5626193f9e6604a4` | `strider.json` back to the tip tree; `git diff 50257336 95d3e340` is empty |

Both commits are on `wt/RigHoofStrider` in the client checkout (Main merges them; neither is pushed).

## What the pair carries

`git diff 65ddad23 50257336 --stat` = one file, `assets/krasnokamen/models/entity/strider.json`,
18 insertions / 122 deletions, a single hunk `@@ -2,165 +2,61 @@`. That hunk is the fix commit's own diff
against its parent (control -> restore); the control commit's diff against the published tip is
its mirror, `@@ -2,61 +2,165 @@`.

| file | hunk | disposition |
|---|---|---|
| `assets/krasnokamen/models/entity/strider.json` | the whole body of the file between the header (line 1: `{`) and the closing brace | **this row** — the rig rewrite |
| — | no `src/` hunk | nothing to omit by class (b) or (c) |

`strider_baby.json`, which `4092ac53` also touched, is not in this pair: the row and its scene frame
the adult strider only, and the baby rig keeps its own row.

## What the scene separates

The client mesher emits six quads per cube and six indices per face (an authored `faces` map selects
UV rects only), so a rig's own `EntityCutout` slice is `36 * cubes` over every bone, nested bones
included. Walking both sides' JSONs (`receipts/RigHoof/vanilla-26.3-rig-extents.py`):

| arm | cubes | indices | quads | bbox blocks (x, y, z) |
|---|---|---|---|---|
| control `65ddad23` | 21 | 756 | 126 | 1.2317, 1.7000, 0.8750 |
| restore `50257336` | 9 | 324 | 54 | 1.9642, 1.8125, 1.0000 |

The vanilla 26.3 jar's `AdultStriderModel.createBodyLayer` authors exactly the restore's nine cubes
(`receipts/RigHoof/VANILLA-263-RIGS.md`): a 16x14x16 body with no head bone, six flat 12x0x16 fans
at -70/-65/-50 degrees per side, and two legs.

The row is "the bristles and proportions are not the vanilla ones", so the same assertion also
requires the frame's bbox to sit in the dump's authored windows, each the analytic value scaled
by the client's idle breathing (`motion::breathing`: x/z x(1 -+ 0.0055)) plus 0.002 of
three-decimal rounding:

- x span 1.9514..1.9770 — the fans' outer tips reach x = -+15.7132 px; the control's bristle chains
  reach 1.2317, outside the window;
- z depth 0.9925..1.0075 — the body's own 16 px depth is exactly 1.0000 block; the control's body
  is 14 px deep (0.8750), outside the window.

The height (1.8125 vs the control's 1.7000) is reported, not asserted.

## The pair's runs

Both arms ran on the same server pin `pins/13eeb5a3e3e4-9de5f846-server-x86_64-unknown-linux-gnu-incr`
(the core tree `13eeb5a3` plus this lane's harness diff, tree sha256 `db0f1c24…`), one fixed camera
(1000.5, 160, 1000.5, yaw 0, pitch 0), one `NoAI:1b` strider at 1000.5 160 1003.5
`Rotation:[180f,0f]`, and an `empty` frame before the summon:

| arm | client pin | receipt | row assertion | indices / quads | spans (x, y, z) |
|---|---|---|---|---|---|
| control `65ddad23` | `pins/65ddad2399a4-client-…-incr` | `.analysis/validation/20261128T160442-native-rig-strider-rdw8zyiy` | **FAIL** at `strider_bristles_and_proportions_are_the_vanilla_layer` | 756 / 126 | 1.236, 1.690, 0.878 |
| restore `50257336` | `pins/502573364c99-client-…-incr` | `.analysis/validation/20261128T160244-native-rig-strider-80357p2t` | **PASS** (15/15) | 324 / 54 | 1.958, 1.823, 0.998 |

Every fixture assertion passes on both arms (the `empty` frame carries no rig layer, the dump lists
one `minecraft:strider`, `crowd == 0`, `submitted == 1`, rendered), so the control's red is the row's
own term. Both terms separate the arms: 756 vs 324 indices, x 1.236 vs the 1.9514 window, and the
body depth 0.878 vs the 0.9925 window.
