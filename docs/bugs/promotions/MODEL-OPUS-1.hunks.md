# MODEL-OPUS-1 hunk map (zombie)

The real fix is `client:433629185a18bc5d58695dc1f9a9aa9c6f0de3a9` ("Integrate
Solaris client rc4 candidate", 2026-11-03), written before the
Solaris→Krasnokamen rename: the hunks sit under `assets/solaris/models/entity/`
and the same bytes live at `assets/krasnokamen/models/entity/` today.

The commit changes six lines across three rigs. This row is the **zombie**, and
its pair `client:d8541701` (control) → `client:b820caaa` (re-land, the row's
`fix_commit`) carries **four** lines: the zombie's two and the giant's two. Both
are listed below — a map that named only the zombie's would misdescribe its own
pair.

| original file | hunk | HEAD equivalent |
| --- | --- | --- |
| `assets/solaris/models/entity/zombie.json` | `@@ -31,7 +31,7 @@` left arm `uv [32,48]` → `uv [40,16], mirror` | `assets/krasnokamen/models/entity/zombie.json:34`, byte-identical pre-image |
| `assets/solaris/models/entity/zombie.json` | `@@ -43,7 +43,7 @@` left leg `uv [16,48]` → `uv [0,16], mirror` | `assets/krasnokamen/models/entity/zombie.json:46`, byte-identical pre-image |
| `assets/solaris/models/entity/giant.json` | `@@ -31,7 +31,7 @@` left arm `uv [32,48]` → `uv [40,16], mirror` | `assets/krasnokamen/models/entity/giant.json`, byte-identical pre-image; carried by this pair, proved by `MODEL-OPUS-1-GIANT` |
| `assets/solaris/models/entity/giant.json` | `@@ -43,7 +43,7 @@` left leg `uv [16,48]` → `uv [0,16], mirror` | `assets/krasnokamen/models/entity/giant.json`, byte-identical pre-image; same pair, same other row |

## Omitted hunks and why

| original file | hunk | class |
| --- | --- | --- |
| `husk.json` arm and leg | `@@ -31,7 +31,7 @@`, `@@ -43,7 +43,7 @@` | (a) another row's behaviour and **not** in this pair: `MODEL-OPUS-1-HUSK` carries them with its own reversal |
| the rest of the commit | 234 files by `git show 43362918 --name-only \| wc -l` | (a) other rows and other subjects; none of them touches the zombie rig |

## The a/-side

No adaptation is needed: the pre-rename a/-side lines are byte-identical to the
rename-era pre-image, so `git diff d8541701 b820caaa` carries the four line
replacements above, verbatim: two in `zombie.json` and two in `giant.json`.

Two corrections to earlier versions of this map: it first said "nothing is
omitted", which was false once the row was split; it then claimed the giant's
hunks were omitted, which misdescribed the pair — they are carried here and
proved by `MODEL-OPUS-1-GIANT`.
