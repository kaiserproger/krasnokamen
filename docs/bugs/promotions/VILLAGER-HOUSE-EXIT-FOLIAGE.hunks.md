# VILLAGER-HOUSE-EXIT-FOLIAGE — control mapping

The combined forward patch has SHA-256
`0df63abcd46a243da5ea27c1e9905a9a4b5bf832ffb10071ced4d3c761ca7394`.
Its old side is the original geometry pre-image plus the public POI pre-image,
not a constructed obstruction or a modified client fixture.

| Source | Production hunks on `fb2f3c66bf60` | Behavior reverted |
| --- | --- | --- |
| `4e6874ded`, existing [door geometry control](CIVILIZATION-GENERATED-DOOR-TREE.hunks.md) | `terrain/trees.rs` `@@ -84,7 +84,15` and `@@ -204,7 +212,15` | Foliage can again occupy reserved doorway headroom. |
| `8a985b8b` + `996aab72`, net port `fb2f3c66` | `settlements/allocator.rs` `@@ -91`, `@@ -263`, `@@ -1632`, `@@ -1639`, `@@ -1949` | A home lookup can choose an indexed alternate while a nearby scan is pending; the old scheduling and claim-validation path remains. |
| `996aab72`, port `fb2f3c66` | `villager/brain/poi_cache.rs` `@@ -521`, `@@ -801`, `@@ -838`; `villager/return_home.rs` `@@ -211` | No wake at POI completion/removal and no invalidation of obsolete return-home evidence. |

The geometry control keeps the village-plan input and headroom metadata
(reason b: shared API), exactly as the existing geometry patch does.
The POI portion is the complete production delta from `fb2f3c66^` to
`fb2f3c66`; both test files stay unchanged in the control. The intermediate
one-tick retry from `8a985b8b` was removed by `996aab72` and is not the pre-image.
There are no constructor adaptations or additional production omissions.

The geometry witness is the generated upper approach block at `(124,73,-276)`.
The registered movement witness is an adult sleeping in the original generated
house after opening the same door. The allocator test distinguishes premature
alternate-bed admission from a claim after indexing; the return-home test
distinguishes consuming outdated empty-home evidence from clearing it.
