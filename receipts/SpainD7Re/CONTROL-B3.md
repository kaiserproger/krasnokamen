# Behaviour 3 control (a08c0b214, source 83e97e4e8)

Control tree: behaviour 3's own hunks reversed one by one, its tests kept.
`control-b3.log` holds the first run (the seven `terrain_tests` cases).

Reversals applied for the recorded run:

| hunk | reversal |
|---|---|
| `terrain::plan` fluid-source check | condition disabled |
| `terrain::plan` territory check for every ramp step and edit | condition disabled |
| `terrain::serves` | reverted to `works` (a fill served from any stand in reach) |
| `terrain::cut_unsafe` (executor re-read before a cut) | returns `false` |
| debit's late-lava fill clause | condition disabled |
| `Survey::spent` accumulation (accepted and refused) | removed |
| `Registry::terrain_stage` memo | cache lookup removed (every ask scans) |

`cargo nextest run -p mc-core --lib <the seven behaviour tests>` → 7 run, 7 failed:

| test | red at |
|---|---|
| `a_fluid_source_that_needs_the_ramp_is_a_named_refusal` | `construction_terrain_tests.rs:1896` `left: None`, `right: Some(NoAccess)` ("a source at the bottom would fill first, out of reach") |
| `a_ramp_step_outside_the_territory_is_refused` | `:1927` `left: None`, `right: Some(FillBeyondTerritory)` |
| `the_terrain_plan_reports_its_work_even_when_it_refuses` | `:1966` (`spent > 0` for an accepted and for a refused plan) |
| `the_terrain_stage_is_scanned_once_per_stage` | `:1995` `left: 2`, `right: 1` ("the second decision reads the kept answer") |
| `a_cut_under_the_builders_feet_is_refused_without_debit` | `:2057` `left: Ok(false)`, `right: Err(Blocked)` |
| `a_cut_under_a_late_falling_block_is_refused_without_debit` | `:2085` `left: Ok(false)`, `right: Err(Blocked)` |
| `late_lava_in_a_dry_fill_cell_is_refused_without_debit` | `:2115` `left: Err(InsufficientItems)`, `right: Err(Blocked)` |

Separate run, its own hunk reversed only:

- `terrain::unit_tests::a_fill_is_served_only_from_above` with `serves`
  reverted to `works`: red at `construction_terrain.rs:909`
  "but a fill is not placed upward", `left: []`, `right: [[3, 104, 0]]`.

Coverage-only (no C hunk owns them): `a_swapped_cobblestone_in_a_cut_cell_is_cut_and_credited`
and `a_swapped_dirt_in_a_cut_cell_is_cut_and_credited` pass with every C hunk
above reversed, because the swapped-block cut is main's live re-derivation
(`portions` evidence re-derives on mismatch), which predates this family and
which C's lava clause only narrows. They pin that the lava clause does not
over-refuse; their negative sibling is `late_lava_in_a_dry_fill_cell...`.
