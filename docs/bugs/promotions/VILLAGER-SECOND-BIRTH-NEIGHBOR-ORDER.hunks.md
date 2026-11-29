# VILLAGER-SECOND-BIRTH-NEIGHBOR-ORDER: patch-mode control

The initial promotion used `villager::breeding_tests::sixth_resident_can_initiate_the_second_birth`, which omits `brain::tests::` and does not select the test (`.analysis/validation/20261129T085529-ledger-promote-3wsai1x_/ledger-4-list.log:1`). The refusal did not establish that the reversal passed. Main corrected the selector by `d277de9df`.

## Carried hunk

`docs/bugs/fix-patches/VILLAGER-SECOND-BIRTH-NEIGHBOR-ORDER.patch` is byte-identical to `git diff eb3df754^ eb3df754 --full-index -- crates/mc-core/src/villager/brain/social.rs`. Its non-test SHA-256 is `f15a77dcadefcf902c2e5bde64017415964addfc447b9faa4486dba551623018`. It carries the sole production hunk (`social.rs` `@@ -887,8 +887,11 @@`): reversal restores the greater-slot predicate and removes its replacement's comment. The regression and the user-facing breeding documentation are not reversed. `git apply -R --check` passed on integrated main `379b99d93cf2385a6be4bc715cb31c82942a7161`; the production and test blobs are unchanged at `d277de9df`.

## Exact red and green

`cargo test -p mc-core --lib villager::brain::tests::breeding_tests::sixth_resident_can_initiate_the_second_birth -- --exact`, run through Main's `mem-run.sh -m 12G` in `wt/CourtshipControl` based on `379b99d93`:

- **Reversed:** The reversed `social.rs` compared byte-for-byte equal to `git show eb3df754^:crates/mc-core/src/villager/brain/social.rs`. One test ran. Exit **101** at `crates/mc-core/src/villager/breeding_tests.rs:284`: `the sixth resident can start the second birth`, actual 6, expected 7.
- **Restored:** The restored `social.rs` compared byte-for-byte equal to integrated HEAD. Same exact test, exit **0**, one passed.

Raw receipts: `wt/CourtshipControl/.analysis/courtship-control/{red,green}.{log,exit}`. This run did not promote the row or retry the civilization scenario.
