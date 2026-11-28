# Behaviour 1 control (ecdcb2269, source d5123e2e1)

Control tree: behaviour 1's own source hunks reversed (`construction_liquid.rs`,
`construction_preparation.rs`, `construction_site_refusals.rs`, `forestry.rs`),
its tests kept, with only the new `Reason::TerrainBeyondReach` variant kept so
the test file compiles. `control-b1.log` holds the full run.

`cargo nextest run -p mc-core --lib <the five behaviour tests>` → 5 run,
5 failed:

| test | red at |
|---|---|
| `the_fill_below_the_floor_and_the_roof_block_are_levelled_within_reach` | `construction_terrain_tests.rs:438` `assertion left == right failed: a fill column 12 blocks deep is levelled inside the territory`, `left: Err(SurfaceUnavailable)`, `right: Ok(12)` |
| `a_fill_twelve_blocks_deep_is_paid_from_storage_and_completed` | `construction_tests.rs:235` "a queued owner order still waits for its site after 64 planning passes" |
| `a_fill_thirty_blocks_deep_is_paid_from_storage_and_completed` | `construction_tests.rs:235` same |
| `a_hillside_far_above_the_roof_is_cut_into_storage_and_the_building_completes` | `construction_tests.rs:235` same |
| `the_builder_walks_to_a_stand_that_reaches_a_deep_fill_cell` | `construction_tests.rs:235` same |
