# SPAININTEG-F6-PERIMETER-ROUTE — control run (measured 2026-11-29)

Tree: `wt/CorePromote4` at `42c2bb8fb` with
`docs/bugs/fix-patches/SPAININTEG-F6-PERIMETER-ROUTE.patch` applied in reverse
(`git apply -R`). No promotion was run: `repro = "client"` with no graphical ref
refuses at rule 3 (CivReceipts owns that receipt).

Command (under `mem-run.sh -m 12G`):

```
cargo test -p mc-core --lib villager::building::site_reach_tests::a_builder_does_not_wait_beneath_a_neighbours_roof_stand
```

Result: `0 passed; 1 failed`, red at the row's own assertion:

```
test villager::building::site_reach_tests::a_builder_does_not_wait_beneath_a_neighbours_roof_stand ... FAILED
thread ... panicked at crates/mc-core/src/villager/building_site_reach_tests.rs:188:5:
  assert!(walks(...), "the goal {:?} is a footing no route reaches, ...")
```

The six python refs are green on both sides: they import the kept harness modules
(`gathering_audit`, `gathering_natural`, `growth_accounting`, `growth_io`,
`journal_witness`, `retained_storehouse`), which the patch keeps; they are
excluded from `proving_refs` as structurally non-proving.

Restore: the same patch applied forward; worktree clean, patch `-R --check`
passes on HEAD.

Graphical ref still owed by CivReceipts (candidate, unproven):
`buildings-qa:perimeter.wall_built`.
