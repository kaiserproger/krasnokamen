# SpainInteg family 2 — founding outposts

Row: `SPAININTEG-F2-FOUNDING-OUTPOSTS` (`docs/bugs/rows/`).
Source branch: `wt/SpainInteg` `99b3bf0154da`. Base: `origin/main` `3511c5e81`.
Branch: `wt/SpainF2`, head `25866bf11c` (four ports plus one rustfmt commit;
nothing pushed).

Owner D142/D143: port feature by feature, no wholesale merge. Each port is one
commit with its own tests and its own fix-hunk-reversed control.

## Ported (one commit per source commit, in source order)

| Source | Branch commit | Behaviour | Row tests |
|---|---|---|---|
| `7e9ad6c24` | `dccd36366` | Lateral survey of neighbouring loaded lots on the existing founding ring; the outpost's own bounded walking graph from the future plaza's west apron to each authored entrance (no extension of civil/forest permission); paid preparation routed through that claim | `founding::tests::founding_surveys_neighbouring_lots_after_all_four_compass_sites_refuse`, `founding::tests::forested_outpost_uses_its_own_access_and_conserves_felled_logs` |
| `2195981eb` | `b952c7543` | Survey position in per-settlement runtime scratch instead of `record.construction_cursor`; all seven supported west-apron columns seed the access graph | `founding::tests::access_tests::survey_reaches_a_lateral_site_during_funded_autonomous_site_search`, `...::one_blocked_apron_column_after_admission_keeps_other_sites_startable`, `...::forestless_outpost_requires_a_route`, `...::player_touched_corridor_log_is_avoided_and_preserved`, `...::outpost_corridor_trees_restart_credits_each_log_once` |
| `98eab23e3` | `8f9d2b3a8` | D68 large-household daughter split: whole eligible household first, else the largest household that keeps an adult; two lowest-id unreserved non-wandering non-Builder adult walkers; `detach`/`form` published in the same native tick as admission | `founding::split_tests::*` (10 tests) |
| `a0ae2b282` | `e00161aeae` | One survey advance per site (obsolete household divisor removed); exclusion and cross-dimension coverage; lexical tie and cancellation documentation | `founding::split_tests::founding_split_surveys_each_site_once_with_multiple_households`, `...::founding_split_skips_wandering_builders_and_outbound_walkers`, `...::founding_split_counts_the_adult_staying_in_another_dimension`, `...::founding_split_hungry_pair_without_bread_cannot_change_civil_state` |

Code patch (`origin/main..25866bf11c`, `crates` + `docs`):
`patch:8b2d7bd448d6539fe827771acba9196485d4ff1afffd3de5cdad4b93b1eddce3`.

`25866bf11c` is `cargo fmt -p mc-core` output for the two ported hunks (import
order in the split tests, wrapped refusal call in preparation); no behaviour
change. It exists because the ports were committed before the fmt check ran.

## Controls (fix hunks reversed, one per port)

Each control reverses only that port's production hunk on the final tree, runs
the row's own test, and restores the file. Logs: `control-01a`, `control-01b`,
`control-02a`, `control-02b`, `control-03`, `control-04` in this directory.

| Control | Reversed hunk | Test | Red at |
|---|---|---|---|
| 1a | Four fixed compass sites instead of the lateral sweep | `founding_surveys_neighbouring_lots_after_all_four_compass_sites_refuse` | `construction_founding_tests.rs:330` admission expectation (`None` vs admitted expedition) |
| 1b | Parent street lattice instead of `outpost_access::route` | `forested_outpost_uses_its_own_access_and_conserves_felled_logs` | `construction_founding_tests.rs:390` outpost plan `Err(Preparation)` |
| 2a | Survey position read from `record.construction_cursor` | `survey_reaches_a_lateral_site_during_funded_autonomous_site_search` | `construction_founding_access_tests.rs:88` admission expectation |
| 2b | Single apron anchor column as the only seed | `one_blocked_apron_column_after_admission_keeps_other_sites_startable` | `construction_founding_access_tests.rs:107` route `None` |
| 3 | Pre-D68 cursor-chosen household admission (`split = None`) | `founding::split_tests` | 5/10 red, e.g. `construction_founding_split_tests.rs:321` split admission, `:350` no admission, `:308` no admission |
| 4 | Household cursor divisor restored | `founding_split_surveys_each_site_once_with_multiple_households` | `construction_founding_split_tests.rs:308` admission expectation |

Green baseline for every control: `cargo nextest run -p mc-core --lib founding`
= 85 passed (job `bg_11066`, before the last evidence commit; the same 85 tests
are the branch's founding suite).

## Adaptations where current main differs (no behaviour change)

- `crate::boundary::EntityId` → `mc_domain::EntityId` in `split_members` and its
  test import: current main does not re-export `EntityId` from `boundary`
  (`BlockPos`/`ChunkPos` still are).
- `JournalWriter::open(dir, 1)` → `JournalWriter::open_test(dir, 1)` in
  `outpost_corridor_trees_restart_credits_each_log_once`: `open` now takes a
  `WalIdentity`; `open_test` opens with the world's own identity, which is what
  the source's two-argument call did implicitly.
- `construction_preparation.rs` now names refusal stages through its `stage(..)`
  closure; the ported `founding_cells` path passes `stage("forestry_cells")`
  instead of the source's bare `Preparation`, and `forestry::cells` gained the
  `expedition` argument at its one existing refusal site.
- The source's `docs/settlements/OWNER_DECISIONS.md` hunk is already on current
  main (D68 is recorded there), so only `docs/architecture/settlements.md` was
  updated.
- Call-site-only edits in `construction_preparation_tests.rs`,
  `construction_growth_tests.rs`, `forestry_tests.rs`,
  `forestry_followup_tests.rs` and `settlement_builds_preparation_tests.rs` pass
  the new `expedition` argument (`None`); they travel with port 1.
- `construction_founding_tests.rs` helper visibility (`flat_site`, `prepared`,
  `members`, `civil_image` → `pub(super)`) travels with port 3, where the split
  suite becomes a sibling module; `migration::tests` becomes
  `pub(in crate::settlements)` and gains the test-only `mark_outbound` fixture
  with port 4, exactly as the source does.

## Owner decisions needed

None. No current-main rule changed the ported behaviour; the differences above
are mechanical (crate split, WAL identity, stage naming) and named here.

## What did not survive

Nothing was dropped. The only source hunk not carried is textual: the
`OWNER_DECISIONS.md` D68 paragraph (already present on main).

## Known gaps outside this row

- No live client run: the row's `repro = "client"`, and the behaviour is
  tick-level planner/executor state. All proof here is `cargo` unit tests; a
  graphical control would need Main's shared client stand and a release pin,
  which this lane does not own (main runs one L2 per batch).
