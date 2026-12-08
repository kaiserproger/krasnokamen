# SPAININTEG-F5-RELEASED-CARRY — future-bill reservation control

Patch: [SPAININTEG-F5-RELEASED-CARRY.patch](../fix-patches/SPAININTEG-F5-RELEASED-CARRY.patch), SHA-256 `3e62f4fd7f0d30eedcdf67edcab5a0cf33c0fb16466def30b58a7b0980442a80`. The [canonical receipt](SPAININTEG-F5-RELEASED-CARRY.json) binds source `fb2abdb8882432186c1d4ed3869414b5c2dedc7a` and changed control tree `19bf0870f6ef8c8fd27350bdd9e32295b5fb37798b587a56be6a72d454a56845`.

## Origin and only hunk

`3ebf01d11baf2b82f4126eca04f110530269310b` introduced the released-stock deduction; its real parent `3d5dd3f402f4091e213525ab9274e2a720459f65` sends the future bill to the wood-reservation proof without `released_carry::deduct`. At the candidate, `settlement_builds.rs:1884` still performs that deduction immediately before the wood-specific reservation check. The hunk `@@ -1874,6 +1881,7` reverses this one call: the old bill demands fences from the full bank even while an addressable resident is holding the already-owed fences. No new pre-image text is inserted. The current context and transaction APIs are retained.

## Kept port and tests

The original family is `18ea1a5c3`/`33554901a`; the target path runs through `3ebf01d11`, typed-source selection `0e10fea7e`, reland `c31777b9b`, and detached caller carry `102ed9d6a`. The typed bank/debtor pickup, exact reach checks, debit identity, partial duty, other item components, and WAL handoff remain on both sides of this one-hunk comparison. Nine refs stayed green on the control, including both WAL cuts; the control does not prove a WAL defect. The separate paid-prefix fixture transfers and restores the same seven filler stacks, pays 26 plank placements and retains its exact donor/body/Blocked/duty assertions. The historical nonexact-target and cell-centre-only distance reversals were also replayed independently: they fail `target.exact` and the uncleared duty, respectively, not the reservation comparison.

## Checked outcome

Three full-bank/real-duty assertions report `InsufficientItems` instead of a successful paid haul (test lines 190, 226 and 391). The native control reaches every setup check including the paid floor, leaves the fence position as air after 8,000 sprinted ticks, and fails only `f5_fence_placed_from_released_carry`. Restore passes all 12 Rust refs and the same native client sees the oak fence by 680 ticks. A fresh donor read shows exactly three diamonds and no fence. The full older bank-only reversal could not reach the WAL test’s replay assertion and is not this promotion’s control.
