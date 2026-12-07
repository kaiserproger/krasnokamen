# ISSUE-1-17-AUTOLAYOUT-HOUSING-NOT-SEEN-IN-GAME — HEAD re-break control patch

## Current seed-24 control at `744c852f8573`

The forward patch is [`fix-patches/ISSUE-1-17-AUTOLAYOUT-HOUSING-NOT-SEEN-IN-GAME.patch`](../fix-patches/ISSUE-1-17-AUTOLAYOUT-HOUSING-NOT-SEEN-IN-GAME.patch), SHA-256 `18cff91ac11ff02566cfde6efdf7b202eba451f85471769ccfcc74ee185ad74c`.

- `farm.json` and `blueprints.rs`: all 15 deleted lines are from `491844f77^`. The older Farm bills dirt for the field border and farmland.
- `construction.rs`: remove the current meadow admission and its private helper from `8b1477f78`, leaving the later construction cursor, fortification admission and diagnostics for other projects. The retained `missing_town_after_upgrade` lookup still serves fortifications.
- `social.rs`: remove the spare-bed check that `8b1477f78` added, including diagnostics inside that branch. Keep the current compatible-pair and courtship-start diagnostics outside it, as well as the choice and commit of a partner. No added baseline code.
- The original gatherer, UI and walking omissions below still apply. The control does not reverse job allocation or change the legal lot reservation.

The unchanged fresh native-client gate saw the bed in House `4294967311` at sprint 42,000; checkpoint 77,878 retained the second audited newborn with its home at that bed head, `[98,64,-292]`. The reversed server, with the same pinned native client, reached the 96,000-sprint bound with no new House and only one audited birth (population 5 → 6 instead of 5 → 7). The registered Rust meadow and dirt checks failed (`road` versus `meadow`, and `farm level 1 must not bill dirt`); the other three registered Rust checks stayed green, and all five passed restored. [Canonical promotion](ISSUE-1-17-AUTOLAYOUT-HOUSING-NOT-SEEN-IN-GAME.json).

## Historical control at `3511c5e815e8`

Patch: `docs/bugs/promotions/ISSUE-1-17-AUTOLAYOUT-HOUSING-NOT-SEEN-IN-GAME.patch`
(`patch:d796f10ada3792…`, 2026-11-28), the row's then-current `fix_commit`. It reverses on the
clean committed tree at `3511c5e815e8` (`git apply -R --check`, plain context) and
is what a promotion passes as `--fix-patch`. The former `patch:cae7712f8d8e8973…`
reversed only up to `b67e1b0612`: `plan_pass` later gained the wall/gate/well
`fortification_site` admission, so its `construction.rs` hunk no longer applied.
The rebuild is a `git apply -R --3way` whose one conflict was resolved by removing
**only** this row's `meadow_site` admission and helper; the neighbouring
`fortification_site` block belongs to `ISSUE-1-17-NO-PERIMETER-WALL-GATE-OR-WELL`
and is deliberately kept.

## What the fix is (origin `patch:5f50f42f…`, kept whole in `promotions/ISSUE-1-17-AUTOLAYOUT-HOUSING-NOT-SEEN-IN-GAME.origin.patch`)

The settlement planned storage, workshops, roads and lamps by itself but never
completed a new house or grew: the first Farm billed 30 dirt while the quarry
yielded 9-14, so it was never funded; the seed-short town had no free meadow
clearing; and a settlement's stored rations were spent on courtships that no
spare bed could take. The fix:

1. `farm.json` — the field's dirt border becomes air and `farmland` is the soil
   already in place (the palette's `g`/dirt entry is dropped);
2. `blueprints.rs::block_cost` — `farmland` costs nothing (and is not `dirt`);
3. `construction.rs` — a `meadow_site` admission before street work, so the
   first Farm's wheat seeds are gathered by clearing seed-bearing grass;
4. `villager/brain/social.rs` — a resident courts only while a spare bed is
   reachable, searched on the ration cadence;
5. `settlements/ui.rs` — a `meadow` label;
6. `villager/building.rs` — a meadow column is walked on while worked.

## HEAD equivalents (included)

- `farm.json` hunks 1-3: the two field rows get their `g` dirt ring and the
  palette its `"g": "dirt"` again (the asset is unchanged since the fix; the
  reverse is exact).
- `blueprints.rs` hunks 4-5: `farmland` leaves the free list and maps to `dirt`
  in the item table again.
- `construction.rs` hunk 6-7: the `meadow_site` admission removed from
  `plan_pass` and the (then un-called) `meadow_site` function deleted, exactly
  the pre-fix site pass.
- `villager/brain/social.rs` hunk 8: the spare-bed courtship guard deleted
  again (a settlement's rations are spent like vanilla's).

## Omissions

- `construction.rs`'s `gatherer_demand` rewrite — **(c)**: later commits
  rewrote it (`record.pending_order` became `access::head_order`, the catalog
  is per-settlement and `selected_bill` gates it), so the origin's pre-image has
  no HEAD equivalent.
- `settlements/ui.rs` (the `meadow` label) — **(c)**: the label match at HEAD
  has no `meadow` arm (a later commit dropped it), so there is no HEAD
  equivalent to reverse.
- `villager/building.rs` (the meadow stand rule) — **(c)**: HEAD's `in_reach`
  routes infrastructure kinds through `layout::stand`, so the origin's
  `ROAD`-only expression has no HEAD equivalent.

## Reverse-apply evidence

`git apply -R --check docs/bugs/promotions/ISSUE-1-17-AUTOLAYOUT-HOUSING-NOT-SEEN-IN-GAME.patch`
on the committed tree `3511c5e815e8` (2026-11-28) succeeds. The older receipts
below were taken on `b67e1b0612`; the 2026-11-28 pair supersedes them because
that is the tree the patch now reverses on.

Control runs on `3511c5e815e8` (`wt/D145Gameplay2`), logs under
`receipts/D145Gameplay2/ISSUE-1-17-AUTOLAYOUT-HOUSING-NOT-SEEN-IN-GAME/`:

- red (`control-red.log`, reversed tree): `a_town_short_of_wheat_seeds_clears_a_meadow_for_its_first_farm`
  fails at `construction_site_tests.rs:1261` — `left: Some("road")`, `right: Some("meadow")`;
  `the_first_farm_costs_no_dirt` fails at `blueprints_tests.rs:186` — "farm level 1 must not bill dirt".
- green (`control-green.log`, restored tree): the same five refs, `5 tests run: 5 passed`.
- `a_town_with_the_farms_wheat_seeds_in_stock_clears_no_meadow`,
  `a_house_short_of_unproducible_wool_does_not_hide_the_farms_extraction` and
  `fed_residents_with_no_spare_bed_keep_their_bread` stay green on the control; the row
  names the two flipping refs plus the graphical `births` in `proving_refs`.

Older receipts (superseded, kept on record):

- `settlements::construction::site_tests::a_town_short_of_wheat_seeds_clears_a_meadow_for_its_first_farm`
  → `.analysis/validation/20261123T201419-test-5h5f7z3b` (`status: failed`):
  `construction_site_tests.rs:1210` — `left: Some("road")`, `right: Some("meadow")`
  ("no building is funded, so the free time gathers seeds").
- `settlements::blueprints::tests::the_first_farm_costs_no_dirt`
  → `.analysis/validation/20261123T202002-test-ze6ddyre` (`status: failed`):
  `blueprints_tests.rs:186` — "farm level 1 must not bill dirt".
- `villager::brain::tests::breeding_tests::fed_residents_with_no_spare_bed_keep_their_bread`
  → `.analysis/validation/20261123T201802-test-e6ofktkf` (`status: passed`):
  the courtship hunk is a fix hunk but this ref does not witness it (the bread
  stays because the no-bed path at `free_bed`/`nodes_exhausted` still holds);
  recorded as **not evidence** for the control, and the graphical
  `harness:civilization-seed-qa:births` red is the integrated sweep's.

The first receipt was taken before the un-called `meadow_site` function was
deleted; deleting an uncalled function cannot change admission, and the second
and third receipts were taken on the final control tree (which compiles).

## a/-side audit (B5, 2026-11-24)

Mechanical check: `git show <origin>^:<file>` vs the file after `git apply -R`
of this patch at the audit head; script and full output in
`receipts/D123/D123CivGates/a-side-audit.md`. Every line outside the origin
commit's own change, with the commit that last changed it and whether the
line is in `origin^:file`:

- `crates/mc-core/assets/blueprints/farm.json` `@@ -314,7 +314,6 @@` (adapted; origin `18f715367`, discovered origin):
  - HEAD `"W": "wheat[age=0]"` — 18f715367 feat(settlements): Millénaire-style construction, autonomy, army and village fixes (issue #1); in origin^: no
  - a/-side `"W": "wheat[age=0]",` — 491844f77 settlements: the first Farm bills no dirt (farmland is hoed in place, border dirt dropped); in origin^: no
  - a/-side `"g": "dirt"` — 491844f77 settlements: the first Farm bills no dirt (farmland is hoed in place, border dirt dropped); in origin^: no
- `crates/mc-core/src/settlements/construction.rs` `@@ -1868,6 +1868,9 @@ fn plan_pass(state: &mut TickState, id: SettlementId, budget: &mut site_turn::Si` (adapted; origin `5701e7159`, discovered origin):
  - HEAD `if let Some(site) = meadow_site(state, record, residents, &images) {` — 7f89f04c5 settlements: seed meadow runs while a priority material worker is out; in origin^: yes
- `crates/mc-core/src/settlements/construction.rs` `@@ -1931,6 +1934,64 @@ fn fortification_site(` (adapted; origin `8b1477f78`, discovered origin):
  - HEAD `let mut catalog = catalog(state, record);` — 23aad8f43 feat(settlements): build Spanish owner culture and extract run chronicles; in origin^: no
  - HEAD `builder: None,` — 68052755a feat(settlements): PrepRollover R1 fixes + D27 territory rule in the upgrade fence; in origin^: no
  - HEAD `order_seq: None,` — 68052755a feat(settlements): PrepRollover R1 fixes + D27 territory rule in the upgrade fence; in origin^: no

HEAD-side lines whose last change is another commit are that later commit's
form: reversing them is the HEAD drift a control must reverse to reach the
pre-fix decision (rule (c)), not part of the fix. An a/-side line that is not
in `origin^` is an adaptation this control relies on; each such line is named
in the list above and changes no behaviour beyond the pre-fix decision.
