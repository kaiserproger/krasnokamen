# Behaviour 2 control (de28aabb1, source ccc408d56)

Control tree: behaviour 2's own hunks reversed, its tests kept. `control-b2.log`
holds the full run.

## Reverse of the ramp plan (`terrain::plan` returns no plan for any lot that
needs terrain work; API kept so the ported tests compile)

`cargo nextest run -p mc-core --lib settlements::construction::terrain_tests`
→ 26 run, 19 passed, 7 failed:

| test | red at |
|---|---|
| `a_pit_deeper_than_the_reach_is_ramped_and_filled_by_a_walking_builder` | `construction_terrain_tests.rs:788` `expect("the pit lot is accepted")` |
| `a_hillside_far_above_the_roof_is_cut_by_a_stair_the_builder_climbs` | `:845` `expect("the hillside lot is accepted")` |
| `a_lot_whose_only_approach_runs_under_a_low_ceiling_is_refused` | `:901` `expect("the pit lot is accepted in the open")` |
| `the_fill_below_the_floor_and_the_roof_block_are_levelled_within_reach` | `:438` `left: Err(TerrainNoAccess)`, `right: Ok(12)` |
| `lava_that_appears_beside_a_stand_ends_it` | `construction_tests.rs:235` "a queued owner order still waits for its site after 64 planning passes" |
| `a_late_edited_cut_above_the_roof_survives_a_journal_reopen` | `construction_tests.rs:235` same admission panic |
| `a_seventy_high_reservation_survives_a_restart` | `:1809` |

The two negative tests are red only under their own hunk's reversal, run separately:

- `a_sealed_shaft_deeper_than_the_reach_is_a_named_refusal`: with the plan's
  denial removed (admitted without a ramp) it fails at `:871`
  `left: None`, `right: Some(TerrainNoAccess)`.
- `a_lot_within_the_old_limits_costs_the_terrain_plan_nothing`: with the
  perimeter-rule shortcut removed (the lot is planned) it fails at `:888`
  "within the old limits the plan is not run", `left: 260`, `right: 0`.
