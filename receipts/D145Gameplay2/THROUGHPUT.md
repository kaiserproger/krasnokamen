# D145Gameplay2 throughput

Rule (D149/D152): count only rows that became provably fixable in the window; name
what is in flight and what went back to the pool. No row is promoted by this lane;
Main runs `ledger promote`.

## Window 1 (start 2026-11-28 ~15:4x)

- Newly `fixed-ready`: **0**.
- In flight:
  - `ISSUE-1-17-AUTOLAYOUT-HOUSING-NOT-SEEN-IN-GAME` — its recorded control patch
    `patch:cae7712f…` **no longer reverses on main** (`git apply -R --check` fails at
    `construction.rs:1868` because `plan_pass` gained the wall/gate/well admission
    since `b67e1b0612`). Rebuilt the HEAD pre-image by a 3-way reverse: dropped only
    this row's `meadow_site` admission and its helper, kept the neighbouring
    `fortification_site` block (a different row's fix). New forward patch
    `patch:d796f10ada3792d5b5046bacc72c4e98ba813f3d4a4654e909081fa20e8cc77b`
    reverses on `3511c5e81`. Running the five registered cargo refs on the reversed
    and restored tree for the red/green pair.
  - Release server pin for `3511c5e81` via `tools/dev/pin-release` (needed by every
    client receipt this lane produces).
- Returned to the pool: none yet.

## Window 2

- Pending the cargo pair and the pin.
