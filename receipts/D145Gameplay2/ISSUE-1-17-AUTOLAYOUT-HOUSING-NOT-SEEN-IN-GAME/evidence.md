# ISSUE-1-17-AUTOLAYOUT-HOUSING-NOT-SEEN-IN-GAME — HEAD control regeneration

Tree: `wt/D145Gameplay2` at `3511c5e815e8` (origin/main, clean for the green run).
Patch: `docs/bugs/promotions/ISSUE-1-17-AUTOLAYOUT-HOUSING-NOT-SEEN-IN-GAME.patch`
(`patch:d796f10ada3792d5b5046bacc72c4e98ba813f3d4a4654e909081fa20e8cc77b`).

## Why the patch changed

The recorded `patch:cae7712f…` no longer reverses on main: `git apply -R --check`
fails at `construction.rs:1868` because `plan_pass` gained the wall/gate/well
`fortification_site` admission after `b67e1b0612`. Rebuilt the pre-image with
`git apply -R --3way`, resolving the one conflict by dropping **only** this row's
`meadow_site` admission and its helper and keeping the neighbouring
`fortification_site` block, which belongs to `ISSUE-1-17-NO-PERIMETER-WALL-GATE-OR-WELL`
and must not be part of this row's control. Four files reverse:
`farm.json`, `blueprints.rs`, `construction.rs`, `villager/brain/social.rs`.
No test hunks; digest recomputed with the ledger's own `_split_non_test`.

`git apply -R --check <patch>` on `3511c5e815e8` → rc 0.

## Red (fix reversed), `control-red.log`

Command: `mem-run.sh -m 12G cargo nextest run -p mc-core -E '<five registered refs>' --ignore-default-filter --no-fail-fast`

- `settlements::construction::site_tests::a_town_short_of_wheat_seeds_clears_a_meadow_for_its_first_farm`
  → FAIL, `construction_site_tests.rs:1261`: `left: Some("road")`, `right: Some("meadow")`
  ("no building is funded, so the free time gathers seeds").
- `settlements::blueprints::tests::the_first_farm_costs_no_dirt`
  → FAIL, `blueprints_tests.rs:186`: "farm level 1 must not bill dirt".
- `a_town_with_the_farms_wheat_seeds_in_stock_clears_no_meadow`,
  `a_house_short_of_unproducible_wool_does_not_hide_the_farms_extraction`,
  `fed_residents_with_no_spare_bed_keep_their_bread` → PASS on the control; they are
  not evidence for the red, recorded as such (the courtship hunk's own ref does not
  witness it, unchanged from the earlier audit).

## Green (restored), `control-green.log`

Same five refs on the clean tree: `5 tests run: 5 passed`.

## Remaining gap (outside this patch)

`harness:civilization-seed-qa:births` still needs a **passed** real-client
`result.json` on the candidate tree; a civ-seed pass requires all four milestones.
This control pair closes the cargo half of the row's proof only.
