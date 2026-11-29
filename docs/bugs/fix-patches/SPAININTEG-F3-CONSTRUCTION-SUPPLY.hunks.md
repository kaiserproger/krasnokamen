# F3 construction-supply control hunk

Patch `SPAININTEG-F3-CONSTRUCTION-SUPPLY.patch`, SHA-256
`98ca096bc4d56b141849a80c4692c72500bcffddcaf00daccc945f0daf1f685a`.

| File and hunk | Origin | Pre-image and purpose |
|---|---|---|
| `crates/mc-core/src/settlements/construction_crafting.rs`, `Index::build`, stone-recipe initialization | `bb064e097c542b80553624bc04a27a77194323f4`, hunk `@@ -300,6 +536,11 @@` | The five lines are exactly the added block in that commit. The pre-fix parent `05bd511fda091bf3d59467dc49f9be58977597b2` had no such block: the ingredient-index loop was followed by `index`. There are no removed (`-`) lines. The current context also contains the later charcoal-specific `index.torch_fuel` initialization, retained unchanged. |

This isolated reversal leaves the shared per-product smelting infrastructure
and later charcoal feature intact. It removes the construction recipe chain
used to derive stone demand for stone-brick and stair bills; it does not claim
to reverse every F3 behaviour, including direct stone demand or fuel
reservation. Main approved this narrower control after the later charcoal
change made full reversal inseparable from shared infrastructure.
