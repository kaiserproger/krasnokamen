# CIVILIZATION-STREET-VERGE — the recorded control (narrowed), row still open

Row fix identity `patch:5312ac4e8ca387b3caaf2fb2d6794615043dc40994edd57ea1dbda74fa34c959`
(`promotions/CIVILIZATION-STREET-VERGE.patch`). One patch only: the earlier full-slice patch
was deleted (it removed `Network::street_index`, which a later commit's call site still uses, so
it could never build a control at HEAD); this narrowed reversal is the one the row keeps.

## Why the narrowed hunk is the whole control

One hunk: the walk's expansion filter at `layout.rs` goes back to
`Cell::Road | Cell::Plaza`, i.e. roads and the plaza again without walkable verges.
The a/-side is the whole `!matches!` line from `898af4725^1` (`0952e74645`),
including its original formatting; the formatter-expanded add side is the current
walk with `| Cell::Verge`.

- `street_index` and the caller at layout.rs:951 — **(c) later commit's use**: the guard body at
  HEAD (`matches!(cell(...), Cell::Road | Cell::Plaza).then(|| self.index.get(...))`) and the
  caller are HEAD code a later commit added; the original patch's removal of them has no HEAD
  equivalent that builds, so they are identical on both sides here.
- The slice's other production files are other rows — **(a)**: `construction.rs` =
  STREET-BUILDER-RETENTION, `shepherd.rs`/`brain` = EMPLOYED-SHEARING,
  `construction_availability.rs` = INACTIVE-SHEEP-TARGET.

## Reverse-apply evidence

The older token-only form of the same reversal applied and built on its
committed tree (`pins/a8667a74ae84-c6c9232c-server-…`).

## Result: a real reversed-tree run exists and it is GREEN (2026-11-24)

Correction (Main, 2026-11-24; confirmed by D123CivGatesF): the earlier quoted run
`20261124T035833-settlement-map-qa-moan3xgz` is **not** a reversed-tree control. Its
`result.json` records `tree.head = a8667a74a`, `tree.dirty = false` and
`tree.sha256 = e3b0c442…` (the empty diff), the same clean tree and client binary as the
candidate pass `…T035325`; an earlier draft of this file and the row called it "tree
a8667a74a + the reversed hunk", which was wrong.

A real reversed-tree run was then made here: this patch reversed on `a57a56706e`
(`wt/D123Civ-ctl-verge`, fingerprint `5123419d…`, server pin
`a57a56706e85-5123419d-server-…`) and `settlement-map-qa --scenario verge` run against it —
**PASSED**, `verge_connected = true` and
`verge_project_admitted_on_the_status_page = true`
(`wt/D123Civ-ctl-verge/.analysis/validation/20261124T113936-settlement-map-qa-oali0iw_`,
tree dirty, diff sha `5123419dcb6f`).

The previous scene let the Mine route around the wall through the street grid. It did not
reproduce the Cargo fixture's `street_plateau`: the registered Cargo check leaves only the
requested workshop footprint open and cuts off the next road crossing at its loaded edge.
The old candidate and control are historical observations, not proof for the corrected scene.

## Corrected live fixture

`settlement-map-qa --scenario verge` now leaves only the Mine footprint at bell-relative
`x = 3..13, z = 8..18` and puts the three-wide, three-high road wall at `z = 5`. The
24-block claim ends before the next crossing, as the loaded chunks do in the Cargo fixture;
the road edge at `(1, 14)` can only be reached from the plaza via a verge. Stone starts at
standing level on every other lot column and extends above the claim, so there is no other
lot or levelable hill. Funding storage is on the plaza side of the obstruction.

Both arms visit Construction → Status. The reverted arm must reach
`verge_project_admitted_on_the_status_page` with no Mine card at the target origin and
no cobblestone in the target floor. The restored arm must show an active Mine card at that
origin and new Mine foundation blocks there (`verge_lot_worked`). The gate reads all
nine wall blocks in both arms and requires each to remain stone (`verge_obstacle_stands`).
The `verge_connected` verdict requires all three assertions. A setup failure is not a red
control. Keep the row open until `ledger promote` has real red/green receipts.

On the current fixed server, `20261205T003115-settlement-map-qa-j0o1b1py` could
not start fixture setup due to a Buildings QA import cycle. With that separate
harness fix, `20261205T003654-settlement-map-qa-5e_8tg7r` shows Mine `131 200 8`,
two new foundation columns and nine intact stone blocks. Neither is the
production negative control.
