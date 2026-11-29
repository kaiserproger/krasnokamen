# F3 fix-only control: blocked

Row `SPAININTEG-F3-CONSTRUCTION-SUPPLY` remains open. Frozen starting
commit: `735d4ea9b75c03b40e50d694d7a43a3533a8d4ad` on `wt/F3Control`.
No product files, scene assertions, or ledger row were changed.

The requested `b359c78fb` object is not present in this repository. The
ancestral port identifiable by its commit message and
`receipts/SpainF3Port/RECEIPT.md` is
`bb064e097c542b80553624bc04a27a77194323f4`, whose parent is
`05bd511fda091bf3d59467dc49f9be58977597b2`. The subsequent review
amendments are `4aa929ace` and `99d20c67f`, followed by the extraction
`b1457157c`.

The full production diff cannot be reversed alone while preserving current
main's later charcoal feature. In particular, the `registry.rs` hunk of
`bb064e097` replaces `resolve_iron_smelting` and introduces `Product`,
`SmeltingRecipe`, and the per-product registry table. Later commit
`c207b67d4130f0f4268dd81d5ece6915b593a520` extends `Product` with
`Charcoal`, extends that table's recipe selection, and adds numerous
`Product::Charcoal` uses in `villager/smelting.rs`. Restoring that hunk's
real pre-image would remove the type and table still required by the charcoal
feature. Keeping those additions or fabricating a replacement would not be a
reversal of the full production diff; reverting charcoal would not be a
fix-only control. This is a semantic dependency, not just patch context drift.

`git apply -R --check docs/bugs/fix-patches/SPAININTEG-F3-CONSTRUCTION-SUPPLY.patch`
failed at `registry.rs`, `villager/smelting.rs`, `villager/smelting_cache.rs`,
`settlements/construction_supply.rs`, `settlements/construction_crafting.rs`,
`settlements/construction.rs`, and several test files. The existing patch
includes tests and is not the requested production-only control.

Additionally, scene commit `04beb151bd2fd7f8b7fe7136496324cb0354a9a6` is on
`wt/F3Scene`, not an ancestor of the frozen main. The requested
`native-f3-construction-supply` backend and registration are absent from the
frozen tree. No scene pair was run; the earlier whole-tree comparison in
`wt/F3Scene/receipts/F3Scene/LEDGER.md` is not a fix-only control. The patch,
patch digest, per-hunk provenance, and red/green run IDs therefore cannot be
honestly recorded as complete.
