# MODEL-OPUS-N2 — client control map

Control: `client:19f67cdb960e2c78f49d73c01686b00b4013a034`. Restore: `client:58277e6db4e02a7aba80dba7b1423f6e8728d67e`.

The audited split-eye blob (SHA-256 `d3f3c39b6503800b508585e11197febd3dd7e11ddca311aa68c37613aa09cf7b`) matches `43362918^:assets/solaris/models/entity/magma_cube.json` byte-for-byte. In that blob the two texture slices with the eye colors are separated by a different UV layer. The asset in `4092ac53^` already contains the 43362918 order, so using it to reproduce the split is invalid.

- `43362918`, `assets/solaris/models/entity/magma_cube.json @@ -1,60 +1,246 @@`: exact original blob in control, adapted only by the directory rename. This is the eye-layer ordering fix.
- `4092ac53`, `assets/krasnokamen/models/entity/magma_cube.json @@ -1,246 +1,60 @@`: exact published blob in restore, including the subsequent four-pixel core and explicit layer coordinates. No tests changed; the bundled changes for other entity families are not part of this row.

The rendered cube precondition remains; the registered probe then checks the positions, dimensions and UV order of all layers from the exact rig embedded in the running pin.

Proving ref: `harness:scene-shot:native-magma-eye-geometry` → `magma_eye_layers_match`.
