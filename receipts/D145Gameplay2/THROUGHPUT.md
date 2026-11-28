# D145Gameplay2 throughput

Rule (D149/D152): count only rows that became provably fixable in the window; name
what is in flight and what went back to the pool. Main runs `ledger promote`.

## Windows 1-2 (2026-11-28 ~15:4x-17:0x)

- Newly `fixed-ready`: **0**.
- `ISSUE-1-17`: its `patch:cae7712f` had stopped reversing on main; rebuilt as
  `patch:d796f10a` and proved red at `construction_site_tests.rs:1261` and
  `blueprints_tests.rs:186`, 5/5 green restored.
- Client pairs produced at `af014f2d77`: village-qa candidate green (`20261128T103954`),
  its reversed-tree control red at `miner_deposit`/`lumberjack` (`20261128T104817`);
  scene-shot pair for row 09, later superseded by the extended scene.
- Rows 4/5 cargo refs green 16/16 (`ROWS-4-5-CARGO/green.log`).
- Blocked: rows 1/4/5 need a **passed** civilization-seed-qa receipt; the 44-minute
  run (`CIV-GATE/`) has `adopted_houses_certified` and `iron_smelted` true but is
  aborted by the stall oracle - every project waits on `birch_planks` (0 in storage,
  `crafting_table 0/1`) for a full game day.

## Window 3 (2026-11-28 ~17:0x-19:4x)

- Newly `fixed-ready`: **1 ledger pair for row 09 on the extended gate**, plus row
  07's pair refreshed; neither row is promotable until the qa-breaker verdict
  (`docs/QA_AGENT_PROTOCOL.md`), which this lane cannot give itself.
- Delivered:
  - `ISSUE-1-09` extended `native-settlement-buildings-upgrade`: mason workshop,
    clean server restart between certify and upgrade, explicit
    `/settlement building upgrade` order verified in `/settlement building list`.
    Candidate green `20261128T123516` (23/23 assertions, one restart); reversed-tree
    control red at the row's own `wall_upgraded_to_level_2` with the reply
    `to level 1` (`20261128T123237`). Both on `2e6dd09c8b`.
  - `ISSUE-1-07` pair on `af014f2d77` (candidate green `20261128T103954`, control
    red `20261128T104817`).
- Returned to the pool: none.
- Gaps outside this lane: rows 1/4/5 blocked by the plank stall (product bug, Main
  ruled); rows 2/3 blocked by the independent breaker verdict; the fallback rows
  have no cargo-only closing path (client rows without a graphical ref).
