# MODEL-OPUS-14: no pair carried — the subject was deleted, not corrected

Row title: *Hanging signs have incorrect bar, chains, board UV and wall brackets.*

## Real commit

`client:7df8dd6e` deleted `assets/solaris/models/entity/hanging_sign_ceiling.json` and
`hanging_sign_wall.json` (bar `28×6×2 uv[4,0]`, chains `5×6×1 uv[14,6]` mirrored, board
`16×10×2 uv[0,14]`, bracket `3×2×8 uv[8,4]`) and moved sign bodies to the resource block models.
Published client main `a1edd9ff` carries it by ancestry.

## Carried: nothing

Same argument as `MODEL-SIGN-UV.hunks.md`: since 7df8dd6e the ceiling hanging sign is
`template_hanging_sign_rot_0` (board element `[1,0,7]–[15,10,9]`, bar element
`[2.96447,10,4.46447]–[5.96447,16,4.46447]` with its 45° chains) and the wall hanging sign is
`template_wall_hanging_sign` (board plus the `[0,14,6]–[16,16,10]` bracket and its two chain
elements), all drawn by the terrain mesher. The deleted rigs are not in the embedded catalog, no key
requests them, and their texture (`entity/signs/hanging/oak.png`) is absent from 26.3. A reversal
pair would render identically, so no pins and no scene arms are recorded.

- Omitted by class (a): no other row's bytes.
- Omitted by class (b): no API kept for these rigs.
- Omitted by class (c): no later commit rewrote the deletion.

## What replaces the control

`receipts/SignModels/evidence.md` + `sign_uv_analysis.json`:

- the row's numbers reproduce on the deleted rigs against 26.1.2
  `textures/entity/signs/hanging/oak.png`: 457 transparent texels on the ceiling rig (bar back
  160/168, bar down 52/56, board front 32/160, chains 15/30) and 130 on the wall rig (board back
  64/160, bracket up 10/24, down 12/24);
- the current path is Mojang's own file: `template_hanging_sign_rot_0` and
  `template_wall_hanging_sign` (plus all four `template_attached_hanging_sign_rot_*`) are
  byte-identical to the 26.3 client jar; the board/bar/bracket faces cover `1.0` opaque texels, and
  the only transparent samples are Mojang's chain-link cutout on the chain elements.

## Regression guards (client `wt/SignModelsClient`)

- `client:krasnokamen-client:protocol::models::tests::sign_board_uv_rects_map_without_a_vertical_shift`
  — covers the shared bake path; the mirrored chain rect `[12.5,3.5,11,6.5]` is one of its cases
  (`src/protocol/models.rs:1128–1132`, assertion at `:1139–1143`).
- `client:krasnokamen-client:entities::krasnokamen_models::tests::no_sign_body_rig_is_embedded`
  — `src/entities/krasnokamen_models/tests.rs:426`; prevents a second hanging-sign body rig.

## The real commit's hunks (for reference)

Same commit; the hanging-sign side of it:

```
diff --git a/assets/solaris/models/entity/hanging_sign_ceiling.json b/...  @@ -1,26 +0,0 @@
diff --git a/assets/solaris/models/entity/hanging_sign_wall.json    b/...  @@ -1,19 +0,0 @@
diff --git a/src/entities/render_blocks/signs.rs                   b/...  @@ -11,21 +11,13 @@
                                                                          @@ -35,46 +27,14 @@
```

Whole-file deletions plus the text-only `signs.rs` rewrite; nothing in it is carried by a pair.
