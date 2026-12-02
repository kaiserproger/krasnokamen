# MODEL-OPUS-5 — client control map

Control: `client:e589a32eff3a6285193e5bbdc69c75ce5da8e91c`. Restore: `client:7c181dac18abf167a75f9d788c71500b4f1a59f8`.

The audited slime asset (SHA-256 `a260405b5210fc526a759564234c325dc2b2f5bcf79d56f3ef47c93e5cf36264`) matches `43362918^:assets/solaris/models/entity/slime.json` byte-for-byte. It has both the inner assembly and opaque outer cube in one rig. `4092ac53^` is **after** the separation and translucent dispatch and does not reproduce the missing face.

- `43362918`, `assets/solaris/models/entity/slime.json`: restore the original blob in the control under the current asset namespace. The corresponding `slime_outer.json` addition stays dormant to preserve the asset unit-test input; no control draw calls it.
- `43362918`, `src/entities/presentation.rs`, `@@ -632,46 +969,124 @@`: reverse only the slime-specific shell dispatch. Its real pre-image has no secondary slime draw; other entity effects in the same hunk are unchanged.
- `4092ac53`, `slime.json @@ -1,86 +1,30 @@`: retain the exact modern face parts on restore. `slime_outer.json @@ -1,38 +1,12 @@` is the kept shell input already described. All other rigs and tests in `4092ac53` are out of scope, as are non-slime changes in `43362918`.

The original absence is tested by first establishing an actually drawn slime, then requiring the separate translucent submission; the green scene must also pass the unchanged exact face/shell geometry and embedded-binary checks.

Proving ref: `harness:scene-shot:native-slime-face-geometry` → `slime_face_and_shell_drawn`.
