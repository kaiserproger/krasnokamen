# MODEL-SIGN-UV: no pair carried — the subject was deleted, not corrected

Row title: *Standing and wall signs: board UV v=2 instead of 0 → bottom 2 of 12 front rows are
transparent holes; post is 4×12×4 at uv(2,14) → half transparent.*

## Real commit

`client:7df8dd6e` (`fix(client): render sign text and reveal creative tab titles`, 2026-10-29)
deleted `assets/solaris/models/entity/sign_standing.json` and `sign_wall.json` and reduced
`render_blocks/signs.rs` to the text-only block-entity pass. Published client main `a1edd9ff`
carries it by ancestry. The rigs' numbers are the row's numbers (see below), so the row's subject is
exactly what the commit removed.

## Carried: nothing

A reversal pair needs two trees whose **rendered** sign geometry differs. Since 7df8dd6e the mesher
draws standing/wall sign bodies from the resource-pack block models (`template_sign_rot_0`,
`template_wall_sign`); `render_blocks::signs::append` emits text only, and `docs/ENTITY_MODELS.md`
§"Sign text belongs to the block-entity pass" / §"Signs and beds follow the 26.3 resource-model
boundary" require that split. Restoring the rig JSON files (even with corrected UVs) changes no
vertex: they are not in `EMBEDDED`, not requested by any key, and their `texture.path`
(`entity/signs/oak.png`) does not exist in the 26.3 client jar at all. That is why no pins, no scene
arms and no symptom control are recorded here; a pair built from those files would be two identical
renders and would prove nothing.

- Omitted by class (a): no other row's bytes are involved.
- Omitted by class (b): no API is kept for the rigs; nothing references them.
- Omitted by class (c): no later commit rewrote the deletion.

## What replaces the control (numbers, same model-space footing)

`receipts/SignModels/evidence.md` + `sign_uv_analysis.json`:

- the row's numbers reproduce on the deleted rigs: board `24×12×2 uv[0,2]` front
  `px [2,4,26,16]`, rows `y=14,15` are 20/24 transparent each (bottom 2 of 12); post `4×12×4
  uv[2,14]` front `px [6,18,10,30]`, 2 of 4 columns transparent on every row;
- the current path samples Mojang's own file: 11 sign templates + 4 blockstates +
  `block/oak_sign.png` are byte-identical to the 26.3 client jar, and every board face covers
  `1.0` opaque texels (`uv16 [0,8,12,14]` = `px x 0..24, y 16..28`).

## Regression guards (client `wt/SignModelsClient`)

- `client:krasnokamen-client:protocol::models::tests::sign_board_uv_rects_map_without_a_vertical_shift`
  — `src/protocol/models.rs:1100`, assertion at `:1139–1143`; bakes `[0,8,12,14]`, `[0,0,12,1]`,
  `[0,14,12,15]` and the mirrored chain rect `[12.5,3.5,11,6.5]` through the production
  `bake_elements` and compares the quad corners. Negative control: shifting the template `v` by 2
  texels inside `bake_elements` fails it at the `want` assertion — `receipts/SignModels/negative-control.log` records the
  panic at `src/protocol/models.rs:1130:21` (pre-rustfmt tree) with the shifted corners
  `[[0,0.625],[0,1],[0.75,1],[0.75,0.625]]` against `[[0,0.5],[0,0.875],[0.75,0.875],[0,0.5]]`.
- `client:krasnokamen-client:entities::krasnokamen_models::tests::no_sign_body_rig_is_embedded`
  — `src/entities/krasnokamen_models/tests.rs:426`, assertion at `:428–431`; fails if a sign body rig
  returns to the embedded catalog.

## The real commit's hunks (for reference)

`git show 7df8dd6e --format='' -- 'assets/solaris/models/entity/*sign*' src/entities/render_blocks/signs.rs`
in the client repo:

```
diff --git a/assets/solaris/models/entity/sign_standing.json b/...  @@ -1,19 +0,0 @@
diff --git a/assets/solaris/models/entity/sign_wall.json     b/...  @@ -1,13 +0,0 @@
diff --git a/src/entities/render_blocks/signs.rs              b/...  @@ -11,21 +11,13 @@
                                                                       @@ -35,46 +27,14 @@
```

The model hunks are whole-file deletions; the `signs.rs` hunks remove the body-rig request and
leave the text-only block-entity pass. No hunk of this commit is carried by a pair.
