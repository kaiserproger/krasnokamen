# MODEL-PLAYER-HEAD-PROFILE — client control map

Control: `client:5abb479ceb56922b76f22f8a43013cd22296238c`. Restore: `client:55359db760ec7725b8efcfc5dd5ce85a9d3949d7`.

The original `4380b088^` item renderer chose Steve regardless of the stack's profile. The restored client uses one `ItemModels::model_with` / `special_item` path for first-person, GUI, ground, frame and worn items. Evidence from the registered graphical scenario observes held items specifically; the common bake and profile lookup are exercised by the registered layer unit test.

- `4380b088`, `src/entities/presentation.rs @@ -2280,6 +2280,7 @@`, `@@ -2289,6 +2290,7 @@`, `@@ -2355,15 +2357,31 @@`, `@@ -2384,7 +2402,10 @@`: remove the head skin choice and region match only, keeping the original Steve arm and texture load. Keep the current signature for the callers and unit tests (rename the now-unused parameter to `_profiles`). The shared match hunk's statue pose is another row.
- `78fb611f`, `src/entities/presentation.rs @@ -3266,11 +3266,10 @@`: the HEAD-equivalent lookup also sees standalone profile textures. The control removes the lookup rather than changing unrelated placed-head resolution. The adjacent dragon-skin hunk is not this row.
- Keep the profile snapshot/caching, loading and invalidation interfaces and their callers, the later standalone resolver, and test code in both arms. Reversing these would alter fixture prerequisites and other item/profile behavior. Potion size, item transform, and animation speed are independent changes in `4380b088`.

No test or fixture is reversed. The registered gate requires a pixel difference corresponding to the listed profile's blue hood and then an unchanged idle re-shot.

Proving ref: `harness:scene-shot:native-player-head-item-listed` → `player_head_item_listed_skin`.
