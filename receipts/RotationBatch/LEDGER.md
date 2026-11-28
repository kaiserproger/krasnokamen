# Rotation batch handoff

Base: `4d6c584cde7df2b3e1f188dbfa4add8235f58de3`. All four ledger rows remain open. Scoped runs below used the inherited dirty cavalry candidate; they are not live-client proofs.

## BATTLE-CAVALRY-HORSE-YAW-SWAY

The historical MotionYaw drive probe reports 61,816 horse turns >=45 degrees, 37,767 with drive direction changing <=15 degrees (`/run/media/kaiserroman/games/solaris-work/receipts/MotionYaw/cavalry-attribution2.txt`). That is a historical take, not a current-tree reproduction. The pre-fix battle legacy-facing path uses resolved velocity in `crates/mc-core/src/entity_motion.rs` at the `look` call (candidate lines 688–694). The inherited candidate changes clipped no-target battle steps to use the drive direction; it is not restricted to horses.

`control-red.log` records the inherited product-only patch reversed: the added synthetic fence test fails because clipped yaw is 0 rather than -45 degrees. `restore-green.log` records that test green after restoration; `git apply --reverse --check receipts/RotationBatch/cavalry-product.patch` also succeeds against the candidate. This establishes a flip for one artificial clipped tick, **not** the row's alternating gallop-sway assertion: the free and clipped examples are independent steps, and neither demonstrates a real horse's alternating sequence. The inherited diff had also changed the old wall-facing assertion from 0 to -45; on Main's instruction the old wall assertion and the grid's original expected rule have been restored. They conflict with the inherited product candidate, which remains uncommitted and must not be integrated. Whether that existing contract should change requires a live A/B; no fix commit is claimed.

`replay.log` is not candidate proof: the inherited `replay_cavalry.py` matches only 634,536 of 935,386 recorded pre-fix ticks, with 300,850 mismatches. Its candidate and alternation totals must not be used as measurements. The retained probe stores float32 values and does not directly store the physics collision flag; the script infers clipping from float differences. An exact-current live gallop A/B with a row-specific reversal and the agreed rotation/packet bounds is still required; the previous full-drive A/B had material traffic and M3 consequences (row source).

## MOB-YAW-FACES-POST-COLLISION-VELOCITY

Already fixed at base by ancestor `789097be5`, for the non-legacy path: `crates/mc-core/src/entity_motion.rs:402-424,705-713` uses wanted drive for body yaw, resolved velocity only for pitch. On this candidate tree `entity_motion_tests::move_facing` passes 9/9, exit 0 (`scoped-tests.log`); in particular the wall and impulse regressions pass. This is not proof that a live client reproduces the old bug or that every battle legacy path is fixed. The row records the failed zombie and TNT client fixtures and the need for a no-look-target push and curated control.

## BATTLE-FOOT-STEERING-REVERSALS

The held-slot mechanism is already fixed at base by ancestors `7ddfcc5612` and `2f2c1baea3`: `crates/mc-core/src/battle/ground.rs:591-607,623-666` checks whether a bypass of an obstructed held slot would undo itself. On this candidate tree `battle::tests::held_foot_soldier_does_not_undo_each_terrain_step` passes 1/1, exit 0 (`scoped-tests.log`). Historical row evidence cites the product-only red/green control under `/run/media/kaiserroman/games/solaris-work/receipts/D145Gameplay/BATTLE-FOOT-STEERING-REVERSALS/`. This does not cover the row's other reversal classes. The exact-current real-client discriminator and reverted-product control described in that directory's `client-discriminator.md` remain unrun.

## BATTLE-RESTING-ROWS-TRACKING-TARGETS-INFLATE-ROTATION-PACKETS

Historical A1 evidence (`/run/media/kaiserroman/games/solaris-work/receipts/BattleRest/BOUNDS-REST-TAKES.md:167-190` and the row source) reports the target-tracking and payload cost; it is not a current-tree measurement. The current `look` target path in `crates/mc-core/src/entity_motion.rs:381-399,705-706` turns toward target position, while the admission guard bounds small errors. No current-scene packet reproduction, rate-limiting fix, flipping regression, or fix commit was produced. A comparable pinned live battle and packet-attribution measurement is needed; reducing target tracking without that measurement risks undoing the existing target-facing fix.

## Scoped execution

`scoped-tests.log` records each command's own exit: `cargo test -p mc-core --lib entity_motion_tests::battle` 10/10, `entity_motion_tests::move_facing` 9/9, and `battle::tests::held_foot_soldier_does_not_undo_each_terrain_step` 1/1; all exit 0 under Main's `mem-run.sh -m 12G`. These ran before the old wall and grid expectations were restored, and are not a green result for the resulting worktree. No live scene was run.
