# VILLAGER-BABY-WADES-INTO-HEAD-DEEP-WATER — fix-hunk map

The stored [`fix patch`](../fix-patches/VILLAGER-BABY-WADES-INTO-HEAD-DEEP-WATER.patch)
(`2cfa1d18cfbf0e7604a5356c71dc2b59613d87cb197bcb721d9098ca2ad1cb1f`)
reverses cleanly on `2dc46ce0ac26` and on the pinned test candidate
`c45f3aa8f70b`. The original fix `615ca4045f5d` is an ancestor of the base.
The hunk body is identical to the Git diff of that commit, with no omitted
hunks; only its line offset and blob IDs moved. The original preimage is
`d7f98cd44dc4:crates/mc-core/src/settlements/allocator.rs` (blob `209168ead1f7`,
lines 641–648).

| File | Stored hunk | Behavior restored by reversing it |
|---|---|---|
| `crates/mc-core/src/settlements/allocator.rs` | `@@ -657,8 +657,11 @@ fn body_clear` | Wading checks only as high as the body's head row. The baby's head is in its foot row, so a second water row above its feet does not disqualify the pond floor. |

## Candidate

The native client first saw the tagged, bound baby (`entity_id: 143`) at
`(1017.5, 200, 1002.5)` and then asleep at its home at
`(1002.5, 200.6875, 1002.5)`. From the same dry start after the corridor was
flooded, it stayed on the bank at `(1014.6499, 200, 1002.5)`. The client read a
source water block in each of the two pond rows and air in the two bank rows.
The glass roof rules out a surface route; the dry leg rules out a stuck baby or
unreachable home. This scene checks entry, not the later zombie death.

Candidate bundle, relative to the `BabyWaterPromote` worktree:
`.analysis/validation/20261130T174806-native-village-baby-water-_vra5kwu/`.
`result.json` reports `in_play` and `baby_avoids_pond_floor_max` true;
`baby_walks_home_over_dry_floor.json` and `baby_avoids_pond_floor.json` carry the
received positions. The inspected `screenshots/baby-pond-route.png` shows the
baby just outside the flooded corridor.

## Reversal and restore

The [generated dry-run receipt](VILLAGER-BABY-WADES-INTO-HEAD-DEEP-WATER.dry-run.json)
binds both runs to `c45f3aa8f70b` and the same pinned native client,
`c879f0ae38b7` (`b9acdc363f21`). The reversal's tree hash is `2653ddfa6f7f`;
the only dirty file was `allocator.rs`, and only the stored hunk was reversed.
The candidate and matching control server pins were both registered in the
candidate's `.analysis/ledger-builds/`.

Under `.analysis/validation/20261130T175259-ledger-promote-4bnupwrz/`:

- **Red** — `client-artifacts/20261130T180017-native-village-baby-water-o8l3ax_h/`.
  `result.json` reports the named assertion failure. `scene-shot/scenario.json`
  records `in_play: true`, both water rows present, and
  `baby_avoids_pond_floor_max: false`. `baby_avoids_pond_floor.json` records the
  same baby that started on the bank (`entity_id: 140`) now inside the
  two-block-deep pond at `(1010.5, 201.0249, 1002.5)`. The native frame shows
  the baby in the water; the sampled feet have already floated above the floor.
- **Green** — `client-artifacts/20261130T180150-native-village-baby-water-4ka6zc06/`.
  The restored `result.json` reports the same assertion true.
  `baby_avoids_pond_floor.json` records zero matches in the pond and the baby
  on the dry bank at `(1014.6499, 200, 1002.5)`.
- **Cargo** — `ledger-5-run.log:22` records `head-deep water is a barrier:
  (0.15, 0.975)` at `allocator_tests.rs:586` on the reversal;
  `ledger-8-run.log` passes the same test after restore. The test-list guard
  passed.

`ledger promote --dry-run` ran the full transaction without stamping the row.
The row stays open for the independent breaker.
