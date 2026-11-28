# MODEL-OPUS-1 hunk map (zombie)

The real fix is `client:433629185a18bc5d58695dc1f9a9aa9c6f0de3a9` ("Integrate
Solaris client rc4 candidate", 2026-11-03), written before the
Solaris→Krasnokamen rename: the hunks sit under `assets/solaris/models/entity/`
and the same bytes live at `assets/krasnokamen/models/entity/` today.

The commit changes six lines across three rigs. This row is the **zombie**: the
pair `client:d8541701` (control) → `client:b820caaa` (re-land, the row's
`fix_commit`) changes exactly these two lines on `zombie.json`.

| original file | hunk | HEAD equivalent |
| --- | --- | --- |
| `assets/solaris/models/entity/zombie.json` | `@@ -31,7 +31,7 @@` left arm `uv [32,48]` → `uv [40,16], mirror` | `assets/krasnokamen/models/entity/zombie.json:34`, byte-identical pre-image |
| `assets/solaris/models/entity/zombie.json` | `@@ -43,7 +43,7 @@` left leg `uv [16,48]` → `uv [0,16], mirror` | `assets/krasnokamen/models/entity/zombie.json:46`, byte-identical pre-image |

## Omitted hunks and why

| original file | hunk | class |
| --- | --- | --- |
| `giant.json` arm and leg | `@@ -31,7 +31,7 @@`, `@@ -43,7 +43,7 @@` | (a) another row's behaviour: `MODEL-OPUS-1-GIANT`, whose own pair and map carry them |
| `husk.json` arm and leg | `@@ -31,7 +31,7 @@`, `@@ -43,7 +43,7 @@` | (a) another row's behaviour: `MODEL-OPUS-1-HUSK`, whose own pair and map carry them |
| the rest of the commit | 400+ model, equipment, animation and UI files | (a) other rows and other subjects; none of them touches the zombie rig |

## The a/-side

No adaptation is needed: the pre-rename a/-side lines are byte-identical to the
rename-era pre-image, so `git diff d8541701 b820caaa` equals the two production
lines above, verbatim.

The earlier version of this map said "nothing is omitted: no (a), (b) or (c)
class applies", which was wrong once the row was split into three: the husk and
giant hunks are omitted here and carried by their own rows.
