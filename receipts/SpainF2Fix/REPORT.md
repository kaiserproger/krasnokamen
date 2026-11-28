# SPAININTEG-F2-FOUNDING-OUTPOSTS — must-fix closure

Branch `wt/SpainF2Fix`, based on `wt/SpainF2` head `04911e5570`, fork point
`3511c5e815` (the port's own base; `origin/main` has since advanced 130
commits, so Main re-points the digest when it integrates). Review answered:
`receipts/SpainF2Review/REPORT.md` (verdict: changes).

## 0. Shape of the fix

- New test modules are declared from kept test files (`construction_founding_tests.rs`),
  and every ported test uses only symbols that exist on the pre-image, so the
  ledger's production-hunk reversal still compiles.
- The survey position is a durable side row (`founding/<id>` in the native
  checkpoint, `JournalEntry::FoundingSurvey` in the WAL), not a field of the
  civil `SettlementRecord`.
- `forestry::cells` keeps its four arguments; the outpost claim rides
  `Clearance::founding`.
- The outbound-walker fixture lives in an inline `#[cfg(test)]` module in
  `migration.rs`, so it is a test hunk and survives the reversal.

## 1. Cross-dimension household (must-fix 1)

Change:
- `crates/mc-core/src/dimensions_globals.rs:57-60` — `household_composition`.
- `crates/mc-core/src/settlements/households.rs:209-245` — `measure_composition`
  counts every world's living members and adults once.
- `crates/mc-core/src/dimensions_tick.rs:180-184` — counted before the sibling
  dimensions are taken; `:122-126` clears it for a single-dimension tick;
  `:73-78` swaps it with each local world.
- `crates/mc-core/src/settlements/construction_founding.rs:148-189` —
  `household_elsewhere`; a whole family must be together in this world.
- `crates/mc-core/src/settlements/construction_founding.rs:228-250` — split
  eligibility counts adults in every world.

Test: `founding::tests::split_tests::founding_refuses_a_family_whose_child_is_in_another_world`
(`construction_founding_split_tests.rs:639`), two real `crate::tick::run_tick`
planning ticks with the child in a Nether world.
- Red without the fix (production-hunk reversal): panicked at
  `construction_founding_split_tests.rs:642` — the pair is admitted as a whole
  family while the child is abroad (receipt `reversal-founding-suite.log`).
- Green with the fix: 89/89 founding tests (`validation-founding-suite.log`).
- Same rule in the ported direct test:
  `founding_split_counts_the_adult_staying_in_another_dimension`.

## 2. Cursor and route (must-fix 2)

Change:
- `construction_founding.rs:282-296` — `lateral_offset`, near-first order over
  the half-open side `[-span, span)`: one sweep visits every ring column and
  each corner exactly once (at `radius = 96` the old east `+136` and south
  `-136` offsets collided).
- `construction_founding.rs:376-397` — the sweep; the advance goes through
  `Registry::set_founding_cursor`.
- `registry.rs:829-854` — `set_founding_cursor`, `apply_founding_cursor`,
  `founding_surveys`, `take_founding_cursor_changes`.
- `journal.rs:539-545`, `journal/replay.rs:1189-1195`,
  `settlements/persistence_tail.rs:21-22,48-50`,
  `settlements/persistence.rs:70-80,134-141,174-181,238-258`,
  `mc-world/src/native/checkpoint.rs:344-362,486` — the durable side row.
- `layout.rs:441-448` — the corridor floor and cleared head must stay inside
  the reserved volume in Y, not just X/Z.

Tests (all in `founding::tests::access_tests`):
- `founding_survey_sweeps_every_ring_position_exactly_once`
  (`construction_founding_access_tests.rs:485`): a full sweep equals the
  geometric ring, corners included, with no repeats.
- `founding_survey_continues_after_replay_without_a_civil_change` (`:528`):
  three refusals change no civil state; after checkpoint + WAL replay the fourth
  ring position (north) admits, so the survey continued instead of repeating.
- `outpost_corridor_stays_inside_the_reserved_volume_height` (`:594`): a
  one-block rise inside the volume plans; two blocks below it refuses.

Red/green: all three red under the reversal at `:513`, `:547`, `:628`
(`reversal-founding-suite.log`) and green on the branch.

## 3. Controls as Git pre-images (must-fix 3)

Each control rewrote the production code to its pre-fix form on the committed
tree and recorded that exact delta as a Git diff (`fix → pre-image` direction:
`git apply` gives the control tree, `git apply -R` restores the fix), then ran
the row's own test red and restored by rewriting the saved bytes.

| Control | Delta (`controls/`) | sha256 | Red (assertion) |
|---|---|---|---|
| 01a four compass sites | `01a-four-compass-sites.patch` | `4ecb17ea9afdd381…` | `founding_surveys_neighbouring_lots_…` at `construction_founding_tests.rs:334` |
| 01b parent street lattice | `01b-parent-street-lattice.patch` | `e3791f8b9f10a253…` | `forested_outpost_uses_its_own_access_…` at `construction_founding_tests.rs:395` |
| 02a old record cursor (read **and** write) | `02a-old-record-cursor.patch` | `d5f65b3000e6acdb…` | `survey_reaches_a_lateral_site_…` at `construction_founding_access_tests.rs:88` |
| 02b single apron seed | `02b-single-apron-seed.patch` | `66de452ea0a36ecd…` | `one_blocked_apron_column_…` at `construction_founding_access_tests.rs:107` |
| 03 pre-D68 admission | `03-pre-d68-admission.patch` | `2d8e3e57e630eefa…` | `founding_split_admission_preserves_…` at `construction_founding_split_tests.rs:378` |
| 04 household divisor | `04-household-divisor.patch` | `f282f918e97f05d0…` | `founding_split_surveys_each_site_once_…` at `construction_founding_split_tests.rs:365` |

Logs: `controls/<name>.log` (command, red output, restore). 02a reverts both
the read (`founding_cursor` → `record.construction_cursor`) and the write back
into `construction_cursor`, so the ordinary funded site search overwrites it.

### Ledger reversal

`git diff 3511c5e815..HEAD -- crates` split by
`tools/harness/ledger._split_non_test` (test hunks kept, as promotion does):
`git apply -R` on the fix tree succeeds; `cargo nextest run -p mc-core --lib
founding` compiles and 21 tests fail at assertions
(`reversal-founding-suite.log`, summary 68 passed / 21 failed). Every registered
cargo ref is among the red ones except
`one_blocked_apron_column_after_admission_keeps_other_sites_startable`, which
stays green under the whole-port reversal (the parent lattice reaches that flat
lot): the row names it outside `proving_refs` and says why. The crash test was
re-measured on its own (`reversal/reversal-sigkill.log`): red inside the child at
`founding_split_sigkill_recovers_whole_admission_or_unsplit_parent`
(`construction_founding_split_tests.rs:490`) and at the parent's crash-boundary
assertion (`:561`), green on the fix tree. The canonical fix
patch is `docs/bugs/fix-patches/SPAININTEG-F2-FOUNDING-OUTPOSTS.patch`
(`git diff 3511c5e815..HEAD -- crates`), whose non-test hunks hash to
`patch:6aa595b8ee31cd9af2302acc9be1938c75bd376d5ecf3ccf40c994360852f447`.

## 4. Graphical check (repro=client)

Row `regression` gains `harness:buildings-qa:house.settlement_founded` — a real
native client founds a settlement with a real Builder; `repro_check` says so.
Running it needs Main's pinned client stand, so it is attached, not claimed as
run here; `ledger graphical-control` is Main's step.

## 5. Tests that passed on a default (must-fix 5)

- `founding_split_hungry_pair_without_bread_cannot_change_civil_state`: the same
  fixture now feeds the pair and admits the split (`split_tests.rs:281`).
- `founding_split_refused_site_has_no_household_or_membership_effect`: the same
  fixture clears the block and admits at the next compass face (`:415`).
- `forestless_outpost_requires_a_route`: a dry corridor plans first; the water
  barrier then refuses on the same fixture (`access_tests.rs:133`).
- `player_touched_corridor_log_is_avoided_and_preserved`: the fixture probes the
  seven apron seeds for a trunk that is genuinely on the walk; after the
  protected trunk is marked, the plan detours, `executor::status(...)
  .completed_work_units > 0` proves work advanced, the trunk's four blocks stay
  and no log is credited (`access_tests.rs:213`).

## 6. Row

`docs/bugs/rows/SPAININTEG-F2-FOUNDING-OUTPOSTS.toml`: `regression` holds the
proven refs with the new module paths, `proving_refs` the 20 flipping cargo refs
plus the graphical ref, `fix_commit` the digest above; `status` untouched
(`open`).

## 7. Result

- Head: `4e38acab99` + the docs/receipts commit (final head in the hand-off).
- Validation: `fmt` PASS, `code-health` PASS, founding suite 89/89, household
  filter and persistence filter green; six controls red/green as tabled; the
  reversal compiles and flips every proving ref.
- Not run here: the graphical check (needs Main's client stand), the full
  `correctness` batch (Main's per-batch gate), and integration with the 130
  newer `origin/main` commits (Main's rebase/merge; digest re-recorded there).
