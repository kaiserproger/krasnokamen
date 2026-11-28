# RigHoof — MODEL-OPUS-10-HOGLIN and MODEL-OPUS-10-STRIDER

Lane: worker `RigHoof`, 2026-11-28. Core worktree `wt/RigHoof` (base `13eeb5a3e3e4`, harness diff
not committed), client worktree `wt/RigHoofClient` (base = published client tip `95d3e340`, trees
`ec5c9841` = the same tree `a1edd9ff` had).

## What the 26.3 jar says (both rows' premise)

Both rows call the rigs "pre-26.3 shape". The client rig is *already* the 26.3 layer: the 26.3
client jar's `HoglinModel.createBodyLayer` and `AdultStriderModel.createBodyLayer` decompile, bone
for bone and cube for cube, to the published `hoglin.json` / `strider.json` (11 and 9 cubes), and
the same classes' 26.1.2 bytecode is identical (so the `vanilla-26.1.2-layers.json` dump the rows
cite is not stale either). The "pre-26.3 shape" is the rig the *fix commit* `4092ac53`
(2026-11-15) replaced — an invented 15-cube hoglin and a 21-cube strider. Details, commands and
hashes: `receipts/RigHoof/VANILLA-263-RIGS.md`.

What was missing for both rows is the thing the ledger asked for: a scene of their own and a pinned
pair whose control really reverts that rig. The MODEL-OPUS-10 pair never touched either file, which
is why it measured `396 -> 396` and framed no strider.

## MODEL-OPUS-10-HOGLIN

State: **pair built, both arms run, row left open for `ledger promote`** (not set to `fixed`).

- Scene: `native-rig-hoglin` (`tools/harness/rig_hoglin_scene.json`), assertion
  `hoglin_ears_and_tusks_are_the_vanilla_layer`, registered in
  `tools/harness/scenarios.py` and `tools/harness/backends/scene_shot_scenario.py`.
- Pair (client): control `client:3be8d9698fd5e7dc90f1150b2b7be9cb0f25566e` →
  restore/fix `client:f4486f7eda7b4bc904e60c742ef25756a0db44dc` (tree equals the published tip
  `95d3e340`; branch `wt/RigHoofHoglin`).
- Pins: `pins/3be8d9698fd5-client-x86_64-unknown-linux-gnu-incr`,
  `pins/f4486f7eda7b-client-x86_64-unknown-linux-gnu-incr`, server
  `pins/13eeb5a3e3e4-9de5f846-server-x86_64-unknown-linux-gnu-incr` (sha256 `253d895543da8558…`).
- Receipts: control `.analysis/validation/20261128T160343-native-rig-hoglin-pnp6xqu1` (FAIL at
  `hoglin_ears_and_tusks_are_the_vanilla_layer`; 540 indices / 90 quads; spans 1.052, 1.399, 1.985),
  restore `.analysis/validation/20261128T160224-native-rig-hoglin-3ja79q2l` (PASS, 15/15; 396 / 66;
  spans 1.410, 1.922, 2.526).
- Hunk map: `docs/bugs/promotions/MODEL-OPUS-10-HOGLIN.hunks.md` (one file, one hunk,
  `@@ -3,83 +3,77 @@`; no test or shared-engine hunks, so nothing is omitted by class (b)/(c)).

## MODEL-OPUS-10-STRIDER

State: **pair built, both arms run, row left open for `ledger promote`** (not set to `fixed`).

- Scene: `native-rig-strider` (`tools/harness/rig_strider_scene.json`), assertion
  `strider_bristles_and_proportions_are_the_vanilla_layer`, registered the same way.
- Pair (client): control `client:65ddad2399a43fae7be0177fe5f1a7de08d44168` →
  restore/fix `client:502573364c99ba51fc34c1be5626193f9e6604a4` (tree equals the published tip
  `95d3e340`; branch `wt/RigHoofStrider`).
- Pins: `pins/65ddad2399a4-client-x86_64-unknown-linux-gnu-incr`,
  `pins/502573364c99-client-x86_64-unknown-linux-gnu-incr`, the same server pin.
- Receipts: control `.analysis/validation/20261128T160442-native-rig-strider-rdw8zyiy` (FAIL at
  `strider_bristles_and_proportions_are_the_vanilla_layer`; 756 / 126; spans 1.236, 1.690, 0.878),
  restore `.analysis/validation/20261128T160244-native-rig-strider-80357p2t` (PASS, 15/15; 324 / 54;
  spans 1.958, 1.823, 0.998).
- Hunk map: `docs/bugs/promotions/MODEL-OPUS-10-STRIDER.hunks.md` (one file, one hunk,
  `@@ -2,165 +2,61 @@`; `strider_baby.json` is deliberately not in the pair — the row frames the
  adult only).

## How the assertion is anchored (no fitted threshold)

Every number is evaluated from the vanilla 26.3 cube list with the client's own bone convention
(`receipts/RigHoof/vanilla-26.3-rig-extents.py`): a rig submits 36 indices per cube, so hoglin is
11 x 36 = 396 (control 15 x 36 = 540) and strider 9 x 36 = 324 (control 21 x 36 = 756). The bbox
windows are the same authored extents scaled by the client's idle-breathing constant
(`motion::breathing`, `sin(*)*0.011` about the feet: height x(1 ± 0.011), x/z x(1 ∓ 0.0055)) plus
0.002 of three-decimal rounding: hoglin x 1.3952..1.4146 and height 1.9143..1.9609; strider x
1.9514..1.9770 and depth 0.9925..1.0075. The control's own frames read 1.052 / 1.399 and 1.236 /
0.878 — outside on both terms, so the flip is not carried by the count alone.

## Superseded runs (kept, not cited)

- `20261128T155806-native-rig-hoglin-5i5ttucb` and `20261128T155741-…`: the first two attempts
  failed before launch because `KRASNOKAMEN_CLIENT_DATA_DIR` pointed at the client checkout's
  incomplete `dist/`; the shared stand content (`qa-armada/template-data`) fixed it. Not evidence.
- `20261128T155853` / `20261128T155917`: first green fix arms, but the check kept the count in a
  separate `rig_layer_indices` assertion, so the control's red named that check instead of the
  row's. Superseded.
- `20261128T160114-native-rig-hoglin-39uqxki9`: the restore arm failed because the span windows
  ignored the idle breathing (it read y 1.916 against a 1.9176 floor). Superseded; the final
  windows carry the breathing constant.

## Gaps (outside this lane)

- `ledger promote` is Main's; the two rows stay `open` with the pair recorded in `repro_check`.
- The receipts' tree fingerprint is this lane's core tree (`13eeb5a3` + harness diff, sha256
  `db0f1c24…`); `ledger promote` re-runs the gate at the tree it promotes.
- The scenarios are a new harness surface in this lane's core diff; they are uncommitted here.
