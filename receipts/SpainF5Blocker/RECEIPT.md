# SpainInteg F5 paid-resident construction — verdict and evidence

Row: `docs/bugs/rows/SPAININTEG-F5-BREAKS-PAID-RESIDENT-CONSTRUCTION.toml`
(open, blocker). Worktree `/run/media/kaiserroman/games/solaris-work/wt/SpainF5Blocker`,
branch `wt/SpainF5Blocker`, base `d3b459f55210056d70dc17625555fed742f042f7` (main).

## Verdict: STALE — repaired on main before this row was re-read

The row's report is from `20261128T123240-correctness-khpnxrth` on `cd2cd586f`, a
tree that still carried the F5 merge `1ec664a89`. The repair already landed on
main in two steps, both ancestors of the base:

| step | commit | what |
|---|---|---|
| reland | `c31777b9b` | `git revert 7893475b7`: brings F5 back, byte-identical to `1ec664a89` in `villager/building.rs` and `plugin_structures/settlement_builds.rs` |
| fix | `102ed9d6a` | "fix(settlements): plan the builder route from the caller's load" — plans the route against `VillagerState::carry_slots()` the caller holds and loads the canonical carry only in `fetch` (row attached); restores the bank refusal's stall reason |
| merge | `65daf2324` | "Merge the F5 reland: carry threading and the bank refusal the drop erased" |

`git log -S carry_slots -- crates/mc-core/src` after `102ed9d6a` shows no later
change, and `git log --format=%h --ancestry-path 65daf2324..HEAD` is docs only,
so current main's code for these paths is exactly the fix tree.

Cause (from `receipts/SpainF5/RELAND.md`, fixed by `102ed9d6a`):
`building::work` runs with the villager detached from its entity row
(`brain.rs:1052` takes it), F5's bank probe loaded `VillagerCarry` through the
row (`inventory::load`), got `NotFound`, dropped the bank route, so the builder
never walked back to its chest after the carry ran out — the church stalled at
85% with remaining materials.

## The reported red, read back from its own junit

`20261128T123240-correctness-khpnxrth` (`solaris/.analysis/validation/<run>/test-junit.xml`):
`mc-core` 5431 tests, **92 failures**; 74 of them under
`settlements::construction::*` (founding 13, planner_tests 13, tests 9,
preparation 7, site_tests 7, growth_tests 5, terrain_tests 4, fortification_tests 3,
parallel_tick_tests 3, storage 3, fencing_tests 2, provenance_tests 2,
culture_tests 1, relayout 1, stall_tests 1) and 18 more that share the same
detached-builder stall (`plugin_structures::settlement_builds::preparation_tests`
2, `settlements::forestry::tests` 3, `settlements::ui::tests` 1,
`villager::building*_tests` 11, `settlements::migration::return_tests` 1).
The row's "66" is the construction count from a different tally; the first entry
is the registered one, `culture_tests::spanish_blueprints_finish_through_paid_resident_construction`.

## Scoped runs on `d3b459f55` (current main when the worktree was cut)

Main has since advanced to `725615b1f4`; over that range
`git log --oneline d3b459f55..HEAD -- crates/mc-core/src/villager
crates/mc-core/src/plugin_structures/settlement_builds.rs
crates/mc-core/src/settlements/construction_tests.rs
crates/mc-core/src/settlements/construction_culture_tests.rs
crates/mc-core/src/settlements/construction_carry_release_tests.rs` is empty
(docs only), so these runs still describe current main's code for this row.

Worktree `wt/SpainF5Blocker` (clean at `d3b459f55`), every command through
`tools/dev/mem-run.sh -m 12G`.

### 1. The row's registered regression, current main

```
cd /run/media/kaiserroman/games/solaris-work/wt/SpainF5Blocker
/run/media/kaiserroman/games/solaris-work/solaris/tools/dev/mem-run.sh -m 12G \
  cargo test -p mc-core --lib \
  settlements::construction::culture_tests::spanish_blueprints_finish_through_paid_resident_construction
```

```
running 1 test
test settlements::construction::culture_tests::spanish_blueprints_finish_through_paid_resident_construction ... ok

test result: ok. 1 passed; 0 failed; 0 ignored; 0 measured; 5565 filtered out; finished in 3.07s
```

### 2. The whole construction module, current main

```
/run/media/kaiserroman/games/solaris-work/solaris/tools/dev/mem-run.sh -m 12G \
  cargo test -p mc-core --lib settlements::construction
```

```
test result: ok. 506 passed; 0 failed; 1 ignored; 0 measured; 5059 filtered out; finished in 291.28s
```

The filter is a substring over test paths, so it also runs
`settlements::construction_crafting::*` (44 tests) beside the 462
`settlements::construction::*` ones the reland receipt counted; the 1 ignored
is pre-existing (`settlements::construction_site_tests::probe_retained_village_site_supply`,
`#[ignore]` because it needs `D123_CIV_ARTIFACT`), and none of the 74 names from
the reported run is in the failure list.

### 3. Negative control — the fix's own hunks reversed

`receipts/SpainF5Blocker/controls/fix-102ed9d6a-crates.patch` =
`git diff 102ed9d6a^ 102ed9d6a -- crates/` (sha256
`6d35770c4c9e77c81a408a743d4e6cecd496d33c3f96a8116a63bc775fb0e27c`),
applied with `git apply -R` on the clean candidate, the one test above re-run,
then `git apply` back. The patch includes the fix's own test-file updates
(`construction_carry_release_tests.rs`), because the kept HEAD tests call the
7-argument `executor::pickup_point` the fix introduced: reversing production
hunks alone (`controls/fix-102ed9d6a-prod.patch`, sha256 `0de9d0b2bb…`, the
three production files) does not compile —

```
error[E0061]: this function takes 6 arguments but 7 arguments were supplied
   --> crates/mc-core/src/settlements/construction_carry_release_tests.rs:683:18
```

— which is the first promotion prerequisite below. `controls/fix-102ed9d6a.patch`
(sha256 `8ae8586841…`) is the whole commit; its docs hunks (`PITFALLS.md`,
`architecture/settlements.md`) no longer apply on main and are not needed for
the control.

```
running 1 test
test settlements::construction::culture_tests::spanish_blueprints_finish_through_paid_resident_construction ... FAILED

thread '...spanish_blueprints_finish_through_paid_resident_construction' panicked at
crates/mc-core/src/settlements/construction_tests.rs:447:5:
construction did not finish: ["spanish_church · level 1 · 85%", "Blocks: 268/314 · Running",
"Site: 3, 200, 3", "Remaining materials (including site preparation):", ...]

test result: FAILED. 0 passed; 1 failed; 0 ignored; 0 measured; 5565 filtered out; finished in 7.16s
```

Restored with `git apply` of the same patch; `git status --short` empty, `HEAD` still
`d3b459f55210056d70dc17625555fed742f042f7`. Green in 3.07 s, red in 7.16 s, same
assertion at `construction_tests.rs:447` that the row quotes.

## Promotion prerequisites found

1. `ledger promote` reverses a fix commit's **non-test** hunks and keeps HEAD's
   test files (`tools/harness/ledger.py:1109` `non_test_patch` splits the fix;
   `:3147` applies only that patch's reverse to the control tree; `:3152` runs
   the refs on it). For `fix_commit = "102ed9d6a"` that is the tree that just
   failed to compile above, so control A would report a build failure instead
   of a red assertion and the promote refuses. The compiling control is the
   whole commit (section 3). Main must either promote from a fix commit whose
   production hunks reverse against unchanged HEAD tests, or keep the test-file
   update inside the controlled patch (`patch:` mode with
   `docs/bugs/fix-patches/<ID>.patch` carrying it).
2. `fix_commit = "102ed9d6a"` and the current re-run evidence are recorded on
   the row in this branch's commit; `status` stays `open` and only
   `ledger promote` may close it. My control run is evidence for that gate, not
   the gate itself.

