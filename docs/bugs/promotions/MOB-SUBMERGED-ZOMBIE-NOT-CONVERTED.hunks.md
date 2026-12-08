# MOB-SUBMERGED-ZOMBIE-NOT-CONVERTED — dispatch control

Forward patch: `docs/bugs/fix-patches/MOB-SUBMERGED-ZOMBIE-NOT-CONVERTED.patch`,
`patch:79d9450b6540b64b7dc2cb464fd749ffe05b3a67014922b3ccbf1914dd8aa285`.
The patch is the unmodified `crates/mc-core/src/tick/dimension.rs` diff from
`c3076bbab802adfb5b15deb1fc372cdc223c25b4` to
`3b31eb0d276da1fbb020eb026bcf784eeb1ae5b9`. Its removed-side context is the
real pre-fix tick dispatch; reversing it disables the conversion path without
inventing an implementation or modifying the witness. The isolated packaging
commits are not claimed as the historical origin of the fix.

| Original conversion change | Control disposition |
|---|---|
| `tick/dimension.rs`: dispatch `drowning::tick` | Included: the only activation of the conversion path in the dimension tick. |
| `entity_life_drowning.rs`, `entity_life.rs`, `journal/replay.rs`: conversion state, clock, NBT and journal/recovery integration | Kept: tests and recovery depend on these APIs and state; without dispatch they do not run the conversion tick. |
| `mc-blueprint/src/lib.rs`: species conversion targets | Kept: shared blueprint data read by retained conversion and recovery code. |
| `contact_hazards.rs`: eye-height visibility | Kept: the retained conversion helper uses the existing eye-height function. |
| `fluids.rs`: water-plant immersion | Kept: `water_at_point` is shared with player movement, swimming and vehicle motion, not solely the conversion tick. |
| `entity_life_conversion_regression.rs`, `entity_life_drowning_tests.rs`, `core_checkpoint_drowning_tests.rs`, `core_checkpoint_custody_tests.rs` | Kept unchanged as witnesses and their test registration. |
| `fauna_drowning.py`, `fauna_float.py`, `scenarios.py`, row metadata | Kept as the maintained mixed-client witness and registration. |

The proving assertions are the native-tick conversion assertion at
`crates/mc-core/src/entity_life_conversion_regression.rs:47`, the checkpoint
countdown assertion at `crates/mc-core/src/core_checkpoint_drowning_tests.rs:98`,
and `submerged_zombie_replaced_with_equipment` in the registered
`harness:fauna-float:drowned-conversion` scenario.

The original work also included natural-spawn changes, which are not part of
this isolated package or this row. The inverse must fail the registered
conversion assertion with the same witnesses, and the restore must pass; the
patch and its provenance alone do not prove that outcome.
