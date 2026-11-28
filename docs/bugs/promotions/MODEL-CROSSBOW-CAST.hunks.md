# MODEL-CROSSBOW-CAST — hunk map and measurement (pose path present at base)

Row: `docs/bugs/rows/MODEL-CROSSBOW-CAST.toml` (`client`, source `REPORT.md` §4 A3: "crossbow-charging
and spell-casting arms: pillager/piglin crossbow, evoker/illusioner casting").

## Verdict first

The pose path is **present and green at client `main` `a1edd9ff`**: `ArmAction::CrossbowCharge`,
`ArmAction::CrossbowHold`, the charged-crossbow hold detection, the
`IS_CHARGING_CROSSBOW` / `DATA_IS_CHARGING_CROSSBOW` gate and the `DATA_SPELL_CASTING_ID`
SPELLCASTING override all live in `src/entities/presentation.rs`. The angles follow the decompiled
26.3 `AnimationUtils.animateCrossbowHold/Charge` and `IllagerModel.setupAnim`
(`receipts/ClientQ04Variants/javap-*`, local only). So this is
**measured-no-defect on this tree**, not a missing code path; the row's 2026-11-02 finding was
fixed by `client:83994480`.

## The commits on this path

| commit | part of the path | hunk |
|---|---|---|
| `client:83994480` (2026-11-09, "integrate ClientNext slices on RC5") | adds the whole path: `enum ArmAction` with `CrossbowCharge`/`CrossbowHold`, `use_action`'s crossbow mappings, the `IS_CHARGING_CROSSBOW` term in the arm-use gate, the charged-crossbow hold detection, the two-handed charge/hold arms, and the SPELLCASTING override with `arm_pivot_z_zero` | `src/entities/presentation.rs` `@@ -1097,10 +1125,223 @@` and `@@ -1174,21 +1422,20 @@` of that commit |
| `client:9a645aa9` (2026-11-14) | no behaviour: rustfmt reflow of the same expressions (blame at `a1edd9ff` names it for `let progress`, the `Vec3::new` argument layout and `arms = [...]`) | the same regions |
| `client:2563ce9514` (2026-11-24, MODEL-USE-POSE's re-land) | rewrote the other actions of `equipped_arm_rotations` (spear/spyglass/horn/brush); the charge/hold/cast lines still blame `83994480` | `equipped_arm_rotations`' other arms |
| `client:86c06377` (+ style-only `client:bdfbc97d`, this branch) | replaces the hand-fitted degrees with the source constants: charge `-0.97079635` lerping to `-PI/2`, yaw `∓0.8` / `lerp(0.4, 0.85)`; hold `-PI/2 + head.x + 0.1` and `-1.5`; cast `±2.3561945`, `cos(ageInTicks * 0.6662) * 0.25`. The tests now assert the evaluated arm matrices against those radians | `equipped_arm_rotations` and `animation_tests.rs` |

## Reversal pair on the tip

- control `client:d78a5866254f` deletes exactly the row's production lines from `86c06377`;
- re-land `client:61a45252` restores them (`git diff 86c06377 61a45252 -- src/entities/presentation.rs`
  is empty; `fix_commit` for any promotion is the re-land);
- `client:bdfbc97d` is formatting only (rustfmt of the two `Vec3` literals), and the branch tip
  that merged with a clean `cargo fmt --check` on these files.

Carried hunks of the pair (`git diff d78a5866 61a45252 -U0`, `src/entities/presentation.rs`):

| hunk header | content |
|---|---|
| `@@ -2068,0 +2069,2 @@ enum ArmAction` | `CrossbowCharge`, `CrossbowHold` variants |
| `@@ -2079,0 +2082 @@ fn use_action` | `Some("minecraft:crossbow") => return ArmAction::CrossbowCharge` |
| `@@ -2090,0 +2094 @@ fn use_action` | the consumable `"crossbow" => ArmAction::CrossbowCharge` arm |
| `@@ -2129 +2133 @@ fn equipped_arm_rotations` | `_age` → `age` (see adaptation below) |
| `@@ -2136 +2140,2 @@` | `let charging = flag_at(ids.charging[0]) || flag_at(ids.charging[1]);` and `let using = flags & 1 != 0 \|\| charging;` |
| `@@ -2146,0 +2152,11 @@` | the charged-crossbow hold detection in `use_action`'s caller |
| `@@ -2220,0 +2237,23 @@` | the `CrossbowHold` and `CrossbowCharge` two-handed arms |
| `@@ -2223,0 +2263,6 @@` | the SPELLCASTING override (`wave = (age * 0.6662).cos() * 0.25`, `±2.3561945`) |
| `@@ -2533,0 +2579 @@ role_pose` | `let spell = int_at(e, ids.spell).is_some_and(\|spell\| spell != 0);` |
| `@@ -2547,0 +2594,3 @@ role_pose` | `if spell { map = AxisMap::set(gait[arm]); }` |
| `@@ -2600 +2649 @@ role_pose` | `arm_pivot_z_zero: spell` |

## a/-side adaptation

- `age: f32` → `_age: f32` in the control: the SPELLCASTING term is the only reader of `age` in
  `equipped_arm_rotations`, so the control renames the parameter instead of leaving a warning. The
  pre-image line does not exist (the parameter arrived with `83994480`); this is the accepted
  `_`-parameter class and changes no behaviour.
- `arm_pivot_z_zero: spell` → `arm_pivot_z_zero: false` in the control: `RolePose` is the shared
  entity/crowd pose type, so the field stays and the control holds it false. The field was only
  ever true for the removed spell branch; no other reader branches on it.

## Omitted hunks

| hunk | reason |
|---|---|
| `83994480`'s `@@ -1126,8 +1367,11 @@` (`arms`/`age`/`head` locals and the wing flap) | (b) the kept bow/spyglass/trident arms and the wing rows read these locals; deleting them stops the control from compiling |
| `83994480`'s `@@ -1198,19 +1445,30 @@` (zombie arms) | (a) MODEL-ZOMBIE-ARMS, promoted on its own pair |
| `83994480`'s other `presentation.rs` hunks and every other file | (a) other rows' behaviour |
| `9a645aa9`'s reflow | (c) formatting only; it is inside the carried lines |
| `2563ce9514`'s other actions | (a) MODEL-USE-POSE |
| `resources.rs`'s `spell`/`charging` accessor resolution | (b) `Ids` is one struct for every kind and `src/entities/render_living/state.rs::update_item_use` reads `ids.charging`; reversing the schema field would be a different subject |

## Proving refs and the numbers

Model space (the authored value, `client:krasnokamen-client:entities::animation_tests::…`):

- `animation_crossbow_charge_hold_release_and_identity_reset` asserts the evaluated matrices for a
  charging player, target `authored_rotation(0., -0.8, -0.97079635)` for the holding arm and
  `authored_rotation(0., 0.4..0.85, -0.97079635 + t * (0.97079635 - PI/2))` for the pulling arm, then
  the hold's `authored_rotation(0., -0.3, -PI/2 + 0.1)` and `authored_rotation(0., 0.6, -1.5)`.
- `animation_casting_is_distinct_from_crossbow_and_clears_on_received_spell_end` asserts
  `authored_rotation(2.3561945, 0., cos(10 * 0.6662) * 0.25)` and its mirror about z.

Control `client:d78a5866` (unit, `receipts/PoseModels/units-cbcontrol.txt`): 1 passed, 2 failed —
`animation_crossbow_charge_hold_release_and_identity_reset` panics at `animation_tests.rs:2412`
(`start[2]` = the idle `-18°` y-rotation instead of the charge matrix) and
`animation_casting_is_distinct_from_crossbow_and_clears_on_received_spell_end` at
`animation_tests.rs:2486` (`casting[2]`'s Y axis x is 0: no 135° roll). Re-land tip
`client:bdfbc97d` (unit, `units-restore.txt`): 8 passed, 0 failed.

Frame (real client, `harness:scene-shot:native-crossbow-pose`, floors at half the hand's authored
motion: 0.145 of 0.290 rise, 0.19 of 0.388 forward):

| tree | client pin | run | `crossbow_charge_rise_blocks` | `..._forward_blocks` | result |
|---|---|---|---|---|---|
| control `d78a5866254f` | `pins/d78a5866254f-…` | `20261128T153308-native-crossbow-pose-d80t7bms` | **-0.001** | 0.004 | **FAILED** at `crossbow_charge_arm_rises` |
| re-land tip `bdfbc97d6d7b` | `pins/bdfbc97d6d7b-…` (`087416cf…`) | `20261128T153827-native-crossbow-pose-domqo0lu` | 0.606 | 0.360 | passed |

Both runs: server pin `pins/6c3cffa70506-0302d77f-server-…`; the control ran on core tree `32a791d0defe` and the re-land on `f9f59e99460a`, both clean. The
corner deltas are a bracket, not an equality (the item's own corners rotate with the hand under
0.657 rad); the exact authored angle is the model-space assertion above, which is why the row's
proving ref is the unit test and the scene only proves the pose is applied.

**Not a defect on this tree.** The 2026-11-02 finding (no pose for A3's subjects) is closed by
`83994480`; nothing here reproduces a missing pose at `a1edd9ff`.
