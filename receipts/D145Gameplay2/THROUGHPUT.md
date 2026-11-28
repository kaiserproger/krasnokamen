# D145Gameplay2 throughput

Rule (D149/D152): count only rows that became provably fixable in the window; name
what is in flight and what went back to the pool. No row is promoted by this lane;
Main runs `ledger promote`.

## Window 1 (start 2026-11-28 ~15:4x, +30 min)

- Newly `fixed-ready`: **0**.
- In flight: `ISSUE-1-17-AUTOLAYOUT-HOUSING-NOT-SEEN-IN-GAME` control rebuild
  (its `patch:cae7712f` no longer reversed on main); release pin for the lane head
  and the two cheap client gates (`village-qa`, `scene-shot`).
- Returned to the pool: none.

## Window 2 (+60 min)

- Newly `fixed-ready`: **0**.
- Completed:
  - `ISSUE-1-17` control regenerated as `patch:d796f10a`; red at its own two
    assertions (`construction_site_tests.rs:1261`, `blueprints_tests.rs:186`),
    restored 5/5 green. Cargo half of the row is now provable on main.
  - Candidate `village-qa` **passed** `20261128T092012` (rows 2) and candidate
    `scene-shot native-settlement-buildings-upgrade` **passed** `20261128T092236`
    (row 3), both on `503e95bd03`, both receipts kept.
  - Rows 4/5 cargo refs green: 16/16 (`ROWS-4-5-CARGO/green.log`).
- In flight: the reversed-tree control gates for rows 2/3 (control pins built for
  `503e95bd03` + their patches reversed; the host scene-slot queue delayed them).
- Blocked, not returned: rows 1, 4, 5 need a **passed** civilization-seed-qa
  receipt. The 44-minute candidate run (`CIV-GATE/`) shows
  `adopted_houses_certified: true` and `iron_smelted: true` but is aborted by the
  stall oracle: every project waits on `birch_planks` (0 in storage,
  `crafting_table 0/1`) for one full game day. That plank stall is a separate
  defect on `503e95bd03`; it is not owned by these rows and no passed receipt can
  exist until it is fixed.
- Rows 2/3 remain non-promotable for a non-ledger reason: `docs/QA_AGENT_PROTOCOL.md`
  forbids `fixed` without an independent qa-breaker verdict
  (`receipts/Issue1Breaker/REPORT.md`); the gaps are filed as
  `ISSUE-1-07-BREAKER-GAPS` / `ISSUE-1-09-BREAKER-GAPS`.
- Returned to the pool: none.
