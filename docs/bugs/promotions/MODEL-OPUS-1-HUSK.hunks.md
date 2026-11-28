# MODEL-OPUS-1-HUSK hunk map

The real fix is `client:433629185a18bc5d58695dc1f9a9aa9c6f0de3a9`, written
before the Solaris→Krasnokamen rename. This row is the **husk**, and its pair is
the one built for it: `client:6fc731b2` (control, reverses two lines on current
main) → `client:cc64c897` (re-land, the row's `fix_commit`, whose tree equals
published main).

| original file | hunk | HEAD equivalent |
| --- | --- | --- |
| `assets/solaris/models/entity/husk.json` | `@@ -31,7 +31,7 @@` left arm `uv [32,48]` → `uv [40,16], mirror` | `assets/krasnokamen/models/entity/husk.json`, byte-identical pre-image |
| `assets/solaris/models/entity/husk.json` | `@@ -43,7 +43,7 @@` left leg `uv [16,48]` → `uv [0,16], mirror` | `assets/krasnokamen/models/entity/husk.json`, byte-identical pre-image |

## Omitted hunks and why

| original file | hunk | class |
| --- | --- | --- |
| `zombie.json` arm and leg | `@@ -31,7 +31,7 @@`, `@@ -43,7 +43,7 @@` | (a) another row's behaviour (`MODEL-OPUS-1`) and present on both sides of this pair, so not part of its delta |
| `giant.json` arm and leg | `@@ -31,7 +31,7 @@`, `@@ -43,7 +43,7 @@` | (a) another row's behaviour (`MODEL-OPUS-1-GIANT`) and present on both sides of this pair, so not part of its delta |
| the rest of the commit | 234 files by `git show 43362918 --name-only \| wc -l` | (a) other rows and subjects |

The historical commit `43362918` cannot itself be the row's `fix_commit`: one of
its hunks (`launcher/src/main.rs`) straddles a `#[cfg(test)]` boundary and the
ledger refuses to split it, so this row uses the documented reversal-pair route
and its `fix_commit` is the re-land.

No a/-side adaptation: the control's pre-image equals the original a/-side, and
`git diff 6fc731b2 cc64c897` equals the two production lines above.

Witness: scene `native-zombie-limb-uv` at core `9f45fe10e`, zombie as subject and
the husk's own layer digest as the assertion; restore passed with husk
1040946790008290406, control failed at `husk_reference_uv_digest`.
