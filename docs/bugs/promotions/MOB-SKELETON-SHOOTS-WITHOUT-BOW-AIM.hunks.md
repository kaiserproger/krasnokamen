# MOB-SKELETON-SHOOTS-WITHOUT-BOW-AIM: archer pose wire control

Draft base: `e9ed57c7479c400861e3246ef62d6e6b1668c96a`.
Original fix: `b4c05b197ca6a7d945f909044305d40f0ccae69b`, parent `0d72b13342043e53e6e3b12e9c748fc411afb7df`.
Patch: `b4-archer-wire-forward.patch`, ledger SHA-256 `ff85298d0b5497c60bb599a1c3ec245bbdc32c9036a0c263a1dc4e9f45c5db41`.

The patch is the original commit's exact full-index forward diff for `crates/mc-edge/src/plan/entity_appearance.rs`. It passed `git apply -R --check` on the draft base; the ledger's `_split_non_test` retained exactly that production file and no test file. No substituted pre-image lines or compile adaptations.

| Original hunk | Draft-base equivalent |
|---|---|
| `@@ -2,6 +2,10 @@` | Same imports of `MobBowPose` and living-use constants. |
| `@@ -161,6 +165,32 @@` | Same `push_appearance_with` block at `mob_bow_pose` (line 168). The pre-image goes directly from ordinary metadata to player extra data; it does not emit the mob draw bits. |
| `@@ -251,6 +281,17 @@` | Same `overlay_byte` helper (line 284); only the carried dispatch uses it. The pre-image has no helper. |

Scope of this control: the reported armed actor fires before the client receives any aiming pose for that actor. Core is deliberately still capable of an ordinary armed shot and sends its real owner on the arrow. This is not a control of all changes in the bundled commit, nor a recreated deployed binary.

- `boundary.rs` `@@ -733,6 +733,8 @@` and `@@ -758,6 +760,12 @@`: keep the `EntityAppearance` field and `MobBowPose` API used by the retained planner test and the live core producer. No constructor or test adaptations.
- `hostile.rs` first eight hunks (`-9`, `-64`, `-75`, `-248`, `-304`, `-541`, `-551`, `-599`) and `tick/entity_phase/step.rs` `@@ -356,21 +356,30 @@`: retain the server archer goal, held-weapon gate, draw/cadence and unarmed pursuit/melee. Reverting these would also reintroduce the separate disarmed actor path and could change shot cadence before the transport assertion. The two `mc-core` archer refs still cover the producer and disarm on restore. The old deployed disarm observation is not an exact pin for this narrow wire control.
- All remaining `b4` changes are outside this witness or are retained tests. This includes `hostile.rs` `-700` (ignite wear), the last two `boundary.rs` hunks, the `EntityEvent` routing and player changes, projectile payloads, player custody, loot, acoustics and motion. No native client or renderer edits.

Canonical graphical ref: `harness:entities:mob-skeleton-bow`; `armed_skeleton_aims_before_its_arrow` at `tools/harness/backends/mob_skeleton_bow.py:256`. A setup, wire decode, missing tracked actor, missing armed arrow, or frame-order failure is not a canonical red. The red must contain the same real arrow UUID on both client streams, the exact armed skeleton wire owner and no earlier held-hand-use/aggressive pair for that owner on an affected stream. The specific auxiliary witness is `cargo:mc-edge:plan::plan_tests::skeletal_bow_pose_reaches_new_trackers_and_clears_on_disarm` at `crates/mc-edge/src/plan_tests.rs:2823`.

The canonical control artifact (`20261208T172057-mob-skeleton-bow-png7on6k`, promotion `20261208T171659-ledger-promote-faco_4tv`) showed armed skeleton id 3 owning arrow `792e3dab-72e1-4999-9374-d4329cd8008c` on both streams without any earlier draw flags. The planner also went red at the expected byte assertion: `[]` vs `[Byte { index: 8, value: 3 }]`. The two `mc-core` gameplay regressions both passed under the narrow reversal; all three Rust refs passed on restore. `proving_refs` names the two flipping refs; all four regressions are kept. The separate deployed-versus-stock disarm result is retained in `receipts/D83NativeSkeletonGate/retained-disarm-comparison.json`; this inverse does not reintroduce that server-side defect.

The exact restore `20261208T170218-mob-skeleton-bow-4tx6qm9a` passed all three assertions. Both streams tie arrow `aa5bbbaa-35b9-4856-af39-d75d3b5dd6dc` to armed skeleton id 3. The frame held at tick 426 and completed at least 3.363 seconds before its arrow on either stream. Both later observed empty equipment and cleared pose, with no additional arrow in ticks 446–536 and the same living actor still in reach of Java. Main independently inspected the original Horizon pixels and confirmed the aiming bow and raised arms, then the living skeleton's lowered empty hands. See `restore-witness.json`, `restore-evidence.sha256`, and `restore-visual-review.md` under `receipts/D83NativeSkeletonGate`. This is the controlled encounter, not the owner's unidentified spawn location.
