# CLIENT-HOLY-CHEST-STATIC-EFFECT-PLANES — reversal pair map

Real fix: `client:55d8b2c6` ("drop the static effect planes from the holy chest battle rig",
2026-11-14). The client tip is `92d47175`, so the row is proved by a committed reversal on it:

- control `client:f7d08f8b8467c430b83e7c441422c0ca37ae1904` restores the rig's pre-image;
- re-land `client:b5fe4514ca246f7a717b2eaf8dc55b2f7b50957c` restores the fixed rig and is the
  row's `fix_commit`.

## Original hunks and HEAD equivalents

| original file | hunk | HEAD equivalent | carried |
|---|---|---|---|
| `assets/krasnokamen/models/entity/battle_holy_chest.json` | one file-level hunk: 12 effect-plane bones removed (32 cubes → 20; measured frame: 1152 → 720 indices, 1.937 → 0.995 blocks tall) | same path, unchanged between `55d8b2c6` and `92d47175` | yes, verbatim |
| `src/entities/equipment.rs` | +24 lines, all inside `mod tests` (`holy_chest_omits_static_effect_planes_but_keeps_armor`) | unchanged | no — test hunk; test hunks stay out of a production patch by rule |
| `BUGS.md` | +24 | unchanged | no — `docs/`, and the row lives in the ledger now |
| `assets/battle_video/ATTRIBUTION.md` | +4/−1 | unchanged | no — `docs/`, an attribution note |

No other hunk exists in the commit, so no (a)/(b)/(c) omission reasons are needed: the only
production change is the rig data file.

## a/-side adaptation

None. The pair is a plain restore of one data file; nothing had to be reconstructed for the
kept tests to compile.

## Proving ref and assertion

`harness:scene-shot:native-cminor-holy-chest` →
`holy_chest_layer_is_the_armour_set` (the armour layer's own slice is 720 indices = 20 six-face
cubes). The control also trips `holy_chest_has_no_effect_cloud` (its height is 1.937 blocks); the
registered proving assertion is the index count.
