# MODEL-OPUS-1-GIANT hunk map

The real fix is `client:433629185a18bc5d58695dc1f9a9aa9c6f0de3a9`, written
before the Solaris→Krasnokamen rename. This row is the **giant**: the pair
`client:d8541701` (control) → `client:b820caaa` (re-land, the row's
`fix_commit`) changes exactly these two lines on `giant.json`.

| original file | hunk | HEAD equivalent |
| --- | --- | --- |
| `assets/solaris/models/entity/giant.json` | `@@ -31,7 +31,7 @@` left arm `uv [32,48]` → `uv [40,16], mirror` | `assets/krasnokamen/models/entity/giant.json`, byte-identical pre-image |
| `assets/solaris/models/entity/giant.json` | `@@ -43,7 +43,7 @@` left leg `uv [16,48]` → `uv [0,16], mirror` | `assets/krasnokamen/models/entity/giant.json`, byte-identical pre-image |

## Omitted hunks and why

| original file | hunk | class |
| --- | --- | --- |
| `zombie.json` arm and leg | `@@ -31,7 +31,7 @@`, `@@ -43,7 +43,7 @@` | (a) another row's behaviour: `MODEL-OPUS-1` |
| `husk.json` arm and leg | `@@ -31,7 +31,7 @@`, `@@ -43,7 +43,7 @@` | (a) another row's behaviour: `MODEL-OPUS-1-HUSK` |
| the rest of the commit | 400+ other files | (a) other rows and subjects |

No a/-side adaptation: the rename-era pre-image equals the original a/-side.

Witness: scene `native-giant-limb-uv` at core `9f45fe10e`, giant the only
submitted entity, restore digest 14977400266946880582 against control
8371836660126928960.
