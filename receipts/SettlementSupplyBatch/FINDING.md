# Settlement supply batch

Base: `be8222005c982f4983df3dc40af22145fb361fb7`. Both row selectors ran on that exact tree before source or test edits. There is no gameplay fix in this batch: the haul stall is a missing-loot fixture failure, and the house's open porch belongs outside the enclosure. Both rows remain open for disposition; a test-only evidence commit is not a `fix_commit` for either reported gameplay defect.

## SETTLEMENT-UPGRADE-HAUL-STALLS-WITH-LOGS-IN-STORE

- Exact selector: `cargo:mc-core:settlements::construction::tests::a_lumber_camp_upgrade_spends_crafted_planks_at_an_existing_floor_cell`.
- Base: **1/1 passed** with canonical loot (`20261129T093005-test-smwqd726/test.log`). The owner-admitted level-two upgrade replaces the double oak slab with oak planks at `[9,200,4]` and consumes or carries more than the two initially stocked planks. Stock was 140 oak logs, 2 planks and 16 torches; no bypass of autonomous stock-only admission.
- Fixture contrast: **0/1 passed**, wrapper exit 1 (Nextest 100), when only the canonical-loot install was omitted in `construction_tests.rs:962–968` on the base (`20261129T093229-test-ospl2zyc/test.log`). The unchanged assertion `the upgrade must place the plank beyond its first two cells` failed at `2/104 · Running`, with state `15182` (double slab) instead of `15` (oak planks). This is a fixture contrast, not a product-hunk negative control. It isolates the same cause as D145's original adopted-village probe at `[9,200,14]`.
- Mechanism: `crates/mc-core/src/registry.rs:460–475` loads only built-in loot in `CoreRegistry::load(None)`; the full-data branch loads canonical block loot at `registry.rs:811–821`. `crates/mc-core/src/plugin_structures/settlement_builds.rs:1036` asks `portions::village_drops` for credit before writing. `portions.rs:321,394–405` refuses the replacement with `Failure::Blocked` when the old block has neither a parsed loot table nor a static drop rule. The canonical `data/vanilla/data/minecraft/loot_table/blocks/oak_slab.json:12–22` supplies two slabs for `type=double`. Bypassing the refusal would destroy inventory value; this is not a haul-admission or crafting failure.
- The extended guard now observes the intact slab at 2/104, installs **only** the canonical loot in that already-stalled fixture, then retains both original placement and crafted-plank assertions on the same project and builder. No gameplay or admission code was changed.

## SETTLEMENT-HOUSE-LEVEL3-CERT-BOX-ONE-SHORT

- Exact base selector: `cargo:mc-core:settlements::buildings::tests::the_house_certificate_boxes_match_the_footprints_they_inspect`. **1/1 passed** (`20261129T093153-test-8rbccl6f/test.log`). The one-row difference exists, but the row did not demonstrate a failed certificate.
- Mechanism: `crates/mc-core/src/settlements/blueprints.rs:107–111,142–149` gives the placed extent and certificate box separate meanings; `construction.rs:2926–2945,3038–3054` certifies and upgrades the project using the authored box. `settlements/buildings.rs:326–350,767–780` requires solid perimeter cells and inspects that box for the new level. `crates/mc-core/assets/blueprints/house.json:224–283` declares `[11,5,7]` for the `11×9×8` level. The wall at local `z=6` is `LccDccLcccL` at `y=1`; `z=7` has a cobblestone step, stairs, shutters, lights and an eave, with gaps instead of a wall. Expanding the box would put open air on the required perimeter.
- Additional exact selector: `cargo:mc-core:settlements::buildings::tests::the_level_three_house_certifies_its_hull_but_not_its_open_porch`. It composes the three authored levels in a world, checks the actual level-three inspector on the hull, and checks that extending the box onto the porch is refused specifically for enclosure. This is a comparison of two bounds on one tree, not a red/green product reversal. No blueprint or certificate code was changed.

## Commands and results

Run from the batch worktree, once per listed base selector and once for the lightweight contrast:

```sh
<main>/tools/dev/mem-run.sh -m 12G python3 -m tools.harness run test -p mc-core --lib <full-test-path> -- --exact --nocapture
```

Harness artifact IDs are relative to `.analysis/validation/` in the batch worktree. No civilization gate was run.

Candidate Rust checks (runner cap 12 GiB, `RUST_TEST_THREADS=4` for the scoped suite and code-health):

```sh
python3 -m tools.harness run test -p mc-core --lib -E 'test(/^(settlements::(buildings|construction|construction_crafting)::|villager::(building|building_autonomy_tests|building_tests|building_preparation_tests|building_worksite_tests)::)/) | test(=villager::brain::tests::loaded_resource_workers_go_home_at_night_instead_of_hauling_to_storage)'
python3 -m tools.harness run fmt
python3 -m tools.harness run code-health
```

- Scoped suite: **595/595 passed**, including both retained guards (`20261129T093449-test-bdhq3f3d/test.log`).
- `fmt`: **exit 1**, with only pre-existing differences in `settlements/construction.rs:1865` and `settlements/construction_planner_tests.rs:265,275`; the lines match the base. Neither touched test file was flagged (`20261129T093418-fmt-8q6n1hjy/fmt.log`).
- `code-health`: **exit 0** (`20261129T094102-code-health-t50c_n_1/code-health.log`).
