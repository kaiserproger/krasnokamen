# SPAININTEG-F2-FOUNDING-OUTPOSTS — must-fix closure

Branch `wt/SpainF2Fix`, based on `wt/SpainF2` head `04911e5570`.
Review being answered: `receipts/SpainF2Review/REPORT.md` (verdict: changes).
This file fills in below after every check has run; placeholders never ship.

## 0. Shape of the fix

- New test modules (`split_tests`, `access_tests`) are declared from kept test
  files, and the ported tests use only symbols that already exist on the
  pre-image, so the ledger's production-hunk reversal still compiles.
- The survey position is a durable side row (`founding/<id>` in the native
  checkpoint, `JournalEntry::FoundingSurvey` in the WAL), not a field of the
  civil `SettlementRecord`.
- `forestry::cells` keeps its four arguments; the outpost claim rides
  `Clearance::founding`.

## 1. Cross-dimension household (must-fix 1)

Change:
- `crates/mc-core/src/dimensions_globals.rs:57-60` — `household_composition`,
  counted once across every world.
- `crates/mc-core/src/settlements/households.rs:209-245` — `measure_composition`.
- `crates/mc-core/src/dimensions_tick.rs:180-184` — counted before the sibling
  worlds are taken; `:122-126` clears it for a single-dimension tick; `:73-78`
  swaps it with each local world.
- `crates/mc-core/src/settlements/construction_founding.rs:148-189` —
  `household_elsewhere`; a whole family must be together in this world.
- `crates/mc-core/src/settlements/construction_founding.rs:228-250` —
  split eligibility counts adults in every world.

Test: `founding::tests::split_tests::founding_refuses_a_family_whose_child_is_in_another_world`
(real `crate::tick::run_tick` with a Nether world holding the child).
Red without the fix: _(filled after the control run)_
Green with the fix: _(filled after the run)_
File:line: _(filled after the run)_

## 2. Cursor and route (must-fix 2)

Change:
- `construction_founding.rs:282-296` — `lateral_offset`: interleaved near-first
  order over the half-open side `[-span, span)`, so one sweep visits every ring
  column and the corners once.
- `construction_founding.rs:376-397` — the sweep; the advance goes through
  `Registry::set_founding_cursor`.
- `registry.rs:829-854` — `set_founding_cursor`, `apply_founding_cursor`,
  `founding_surveys`, `take_founding_cursor_changes`.
- `journal.rs:539-545`, `journal/replay.rs:1189-1195`,
  `settlements/persistence_tail.rs:21-22,48-50`, `settlements/persistence.rs:70-80,134-141,165-181,238-258`
  — the durable side row.
- `layout.rs:441-448` — the corridor floor and cleared head must stay inside
  the reserved volume in Y, not just X/Z.

Tests:
- `founding::tests::access_tests::founding_survey_sweeps_every_ring_position_exactly_once`
  (full sweep equals the geometric ring; no repeats).
- `...::founding_survey_continues_after_replay_without_a_civil_change`
  (three refusals, checkpoint + WAL replay, the fourth ring position admits;
  civil image unchanged).
- `...::outpost_corridor_stays_inside_the_reserved_volume_height`
  (a one-block rise inside the volume plans; two blocks below refuses).

Red/green/file:line: _(filled after the runs)_

## 3. Controls as Git pre-images (must-fix 3)

Each control is a real `git diff` hunk of the fix, stored under `controls/`,
reverse-applied on the branch with `git apply -R`, with the row's own test run
red and then green. 02a reverts both the read and the write of the old cursor.

| Control | Delta file | sha256 | Red (test, assertion) | Green |
|---|---|---|---|---|

The ledger reversal (production hunks only) is verified to compile on the
reversed tree.

## 4. Graphical check (repro=client)

Row `regression` gains `harness:buildings-qa:house.settlement_founded` (a real
native client founds a settlement with a real Builder), described in
`repro_check`. Running it needs Main's pinned client stand.

## 5. Tests that passed on a default (must-fix 5)

- `founding_split_hungry_pair_without_bread_cannot_change_civil_state`: the same
  fixture now feeds the pair and admits the split.
- `founding_split_refused_site_has_no_household_or_membership_effect`: the same
  fixture now clears the block and admits at the next compass face.
- `forestless_outpost_requires_a_route`: a dry corridor plans first; the water
  barrier then refuses on the same fixture.
- `player_touched_corridor_log_is_avoided_and_preserved`: a wall of trunks, one
  crossed; the executor's `completed_work_units > 0` and a credited detour
  trunk prove work advanced while the protected trunk stays whole.

## 6. Row

`docs/bugs/rows/SPAININTEG-F2-FOUNDING-OUTPOSTS.toml`: `regression` filled with
the proven refs, module paths fixed for the new test nesting, `fix_commit`
re-pointed at the new non-test digest; `status` untouched.
