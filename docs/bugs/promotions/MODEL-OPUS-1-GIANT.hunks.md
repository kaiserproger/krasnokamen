# MODEL-OPUS-1-GIANT hunk map

The real fix is `client:433629185a18bc5d58695dc1f9a9aa9c6f0de3a9`, written
before the Solaris→Krasnokamen rename. This row is the **giant**, and its pair
`client:d8541701` (control) → `client:b820caaa` (re-land, the row's
`fix_commit`) carries **four** lines: the giant's two and the zombie's two. Both
are listed below.

| original file | hunk | HEAD equivalent |
| --- | --- | --- |
| `assets/solaris/models/entity/giant.json` | `@@ -31,7 +31,7 @@` left arm `uv [32,48]` → `uv [40,16], mirror` | `assets/krasnokamen/models/entity/giant.json`, byte-identical pre-image |
| `assets/solaris/models/entity/giant.json` | `@@ -43,7 +43,7 @@` left leg `uv [16,48]` → `uv [0,16], mirror` | `assets/krasnokamen/models/entity/giant.json`, byte-identical pre-image |
| `assets/solaris/models/entity/zombie.json` | `@@ -31,7 +31,7 @@` left arm `uv [32,48]` → `uv [40,16], mirror` | `assets/krasnokamen/models/entity/zombie.json:34`; carried by this pair, proved by `MODEL-OPUS-1` |
| `assets/solaris/models/entity/zombie.json` | `@@ -43,7 +43,7 @@` left leg `uv [16,48]` → `uv [0,16], mirror` | `assets/krasnokamen/models/entity/zombie.json:46`; same pair, same other row |

## Omitted hunks and why

| original file | hunk | class |
| --- | --- | --- |
| `husk.json` arm and leg | `@@ -31,7 +31,7 @@`, `@@ -43,7 +43,7 @@` | (a) another row's behaviour and **not** in this pair: `MODEL-OPUS-1-HUSK` carries them with its own reversal |
| the rest of the commit | 234 files by `git show 43362918 --name-only \| wc -l` | (a) other rows and subjects |

No a/-side adaptation: the rename-era pre-image equals the original a/-side.

Witness: scene `native-giant-limb-uv` at core `9f45fe10e`, giant the only
submitted entity, restore digest 14977400266946880582 against control
8371836660126928960.
