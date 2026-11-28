# SpainInteg family 1 — D7 territory terrain port (row `SPAININTEG-F1-TERRAIN-REACH`)

Base `89fdcc7f5` (main). Branch `wt/SpainD7Re`. Source branch `wt/SpainInteg`
head `99b3bf0154da`; source commits `d5123e2e1`, `ccc408d56`, `83e97e4e8`.
No ledger row was edited; nothing pushed.

| behaviour | commit | source | ported tests | control |
|---|---|---|---|---|
| 1. one reach rule builds deep fill and hillside cut | `ecdcb2269` | `d5123e2e1` | `the_fill_below_the_floor_and_the_roof_block_are_levelled_within_reach`, `a_fill_twelve_blocks_deep_is_paid_from_storage_and_completed`, `a_fill_thirty_blocks_deep_is_paid_from_storage_and_completed`, `a_hillside_far_above_the_roof_is_cut_into_storage_and_the_building_completes`, `the_builder_walks_to_a_stand_that_reaches_a_deep_fill_cell`, `terrain_shape_limits_hold_outside_the_territory_only` (expectation: inside the territory 12/30-deep is `Ok`) | `CONTROL-B1.md` (5/5 red) |
| 2. terrain ramps for deep fills and high cuts | `de28aabb1` | `ccc408d56` | `a_pit_deeper_than_the_reach_is_ramped_and_filled_by_a_walking_builder`, `a_hillside_far_above_the_roof_is_cut_by_a_stair_the_builder_climbs`, `a_sealed_shaft_deeper_than_the_reach_is_a_named_refusal`, `a_lot_within_the_old_limits_costs_the_terrain_plan_nothing`, `a_lot_whose_only_approach_runs_under_a_low_ceiling_is_refused`, `lava_that_appears_beside_a_stand_ends_it`, `a_seventy_high_reservation_survives_a_restart`, `a_credited_cut_survives_a_journal_reopen`, `a_late_edited_cut_above_the_roof_survives_a_journal_reopen`, `a_reserved_volume_may_be_far_taller_than_wide` (mc-script) | `CONTROL-B2.md` (7 red in the main reversal, 2 red under their own narrow reversal) |
| 3. admit by the executor's rules, check live cuts, bill real work | `a08c0b214` | `83e97e4e8` | `a_fill_is_served_only_from_above`, `a_fluid_source_that_needs_the_ramp_is_a_named_refusal`, `a_ramp_step_outside_the_territory_is_refused`, `the_terrain_plan_reports_its_work_even_when_it_refuses`, `the_terrain_stage_is_scanned_once_per_stage`, `a_cut_under_the_builders_feet_is_refused_without_debit`, `a_cut_under_a_late_falling_block_is_refused_without_debit`, `late_lava_in_a_dry_fill_cell_is_refused_without_debit`, `a_swapped_cobblestone_in_a_cut_cell_is_cut_and_credited`, `a_swapped_dirt_in_a_cut_cell_is_cut_and_credited` | `CONTROL-B3.md` (7/7 red plus the unit test; the two swapped tests are coverage-only, reason in the receipt) |

Sources of the disposition table's missing symbols, all present on the branch now:

- `TERRAIN_REACH` — behaviour 1's 64-block stand reach (`construction_reach.rs`);
  behaviour 2 replaces it with the executor reach (`terrain::REACH`, placement
  reach minus arrival tolerance) and the `SPAN` ground-discovery bound.
- `MAX_BLUEPRINT_RESERVED_HEIGHT` — `mc-script`'s reserved-volume Y bound
  (world bounds axis; X/Z keep `MAX_BLUEPRINT_FOOTPRINT_AXIS` = 64).
- `UNITS_PER_LOT` — the site budget's per-lot divisor for the terrain plan's
  work units.

## Main-side modules touched

- `crates/mc-core/src/settlements/construction_liquid.rs` — ground discovery
  widens by bands up to `terrain::SPAN` inside the territory (`ground_y_for_lot`).
- `crates/mc-core/src/settlements/construction_preparation.rs` — per-column
  discovered ground (`tops`), above-roof hillside cuts, the terrain plan's ramp
  order first in the stage, `mod terrain`.
- `crates/mc-core/src/settlements/construction_terrain.rs` (new) — the one
  walkable plan: stands, walk, ramp search, order, `serves`, `cut_unsafe`,
  `beyond_window`, `Why`/`Denied`, `Verdict::units`.
- `crates/mc-core/src/settlements/construction_site_refusals.rs` —
  `TerrainNoAccess`, `Cost::units`, `Survey::{door,spent}`, `UNITS_PER_LOT`,
  deep fill and above-roof cut admission, fluid-beside-cut scan, work volume up
  to the highest cut, the plan call as the acceptance rule, budget debit.
- `crates/mc-core/src/settlements/forestry.rs` — `Clearance::territory`, the
  lot-path ground discovery widened in both places main split `cells` into
  (`lot_has_tree` and `cells`' per-column scan).
- `crates/mc-core/src/settlements/layout.rs` — `door_outside`.
- `crates/mc-core/src/settlements/allocator.rs` — `walk_edge` extracted from
  the router so the plan proves the graph the router searches.
- `crates/mc-core/src/settlements/registry.rs` — the bounded per-stage memo.
- `crates/mc-core/src/villager/building.rs` — terrain lot/stand targeting,
  `serves`-based reach, fill-from-above, footing exemption for terrain fills.
- `crates/mc-core/src/plugin_structures/settlement_builds.rs` — `other_sites`,
  `stage_holds`, live cut/lava re-read in `debit`.
- `crates/mc-script/src/world_structure_operations.rs` — reserved-volume height.
- Docs: `docs/settlements/construction.md` (terrain is no refusal reason),
  `docs/architecture/persistence.md` (reserved-volume height note).

## Reconciliation to main (not text-following)

- `forestry::cells` was split by main into `lot_has_tree` + a per-column scan;
  upstream changed one loop, so the widened discovery is applied to both.
- `construction::preparation` on main names each refusal stage
  (`stage("…")`); the ported refusals keep that convention, and main's
  `Survey::storage` capacity check keeps its place before the terrain plan.
- Main's parametrised journal-reopen helper asserts the pillar's own name
  (main hard-coded `"sand"` before the helper took a `name`).
- `settlement_builds::debit` on main re-derives live state on a mismatch; the
  cut `expected` is compared by `portions::identity`, and the ported lava clause
  only narrows that for lava (the two swapped-block tests pin it).

## Not ported

Nothing from the three source commits is left out. Villager founding,
construction supply, builder shun, released-carry and perimeter code were not
touched (later families).

## Validation (this tree, through `tools/dev/mem-run.sh`)

| command | result |
|---|---|
| `cargo check -p mc-core --tests` | green |
| `cargo nextest run -p mc-core --lib settlements::construction::terrain_tests` (+`…::preparation::terrain::unit_tests`) | 36/36 pass |
| `cargo nextest run -p mc-core --lib settlements::construction::site_refusal_tests settlements::construction::site_tests settlements::allocator settlements::registry_tests` | 62/62 pass |
| `cargo nextest run -p mc-core --lib plugin_structures:: villager::building` | 126/126 pass |
| `cargo nextest run -p mc-script --lib reserved_volume` | 1/1 pass |
| `python3 -m tools.harness run fmt` | pass (`exit=0`) |
| `python3 -m tools.harness run code-health` | pass (`exit=0`) |

Heavy runs went through `tools/dev/mem-run.sh` (`-m 8G`/`12G`). No live client
run was needed: every ported behaviour is a server-side settlement test.
