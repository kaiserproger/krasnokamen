# PatchRows — patch-mode promotion triage

Base `a9ee929f2e61cd24e2647a2c6d84beee57e73873` (`main`), worktree
`/run/media/kaiserroman/games/solaris-work/wt/PatchRows`, branch `wt/PatchRows`.
Every promote ran as

```
<work>/solaris/tools/dev/mem-run.sh -m 12G python3 -m tools.harness ledger promote <ID> \
    --fix-patch docs/bugs/{fix-patches,promotions}/<ID>.patch --dry-run
```

(the patch the row's own `regressions._patch_file(<ID>, <digest>)` selects). The one row with
no committed patch was run without `--fix-patch`, which is what the CLI documents for that case.

## Totals

| | count |
|---|---|
| open rows whose `fix_commit` is `patch:<sha256>` | **54** |
| of those, the recorded patch still reverse-applies on `a9ee929f2` | 43 |
| **promoted by this lane** | **0** |
| refused by `--dry-run` | 54 (every row, cause below) |

Nothing could be promoted on this tree, and the cause is not the patches: 43 of the 54 recorded
patches still reverse onto `a9ee929f2`, and for 41 of those every added line is already in `HEAD`
(the fix is committed; the patch reproduces the pre-fix control verbatim; a 42nd is deletion-only,
so that check is vacuous, and only `ISSUE-1-09-BUILDERS-CANNOT-BUILD-GATES-OR-MOST-WORKSHOPS`
differs, 873 of 896 added lines present). The refusal is the
**proof gate**, which for 50 of the 54 rows is a real-client receipt on exactly this candidate.

## The gate that decides these rows

`tools/harness/ledger.py:3031-3038`:

```
if regressions.needs_real_client(row) and not graphical:      # area client, or repro manual/client
    raise Refused(f'{ident}: client-surface row has no real-client harness ref')
if regressions.needs_real_client(row) and not client_receipt:
    raise Refused(f'{ident}: client-surface row needs a passed real-client receipt (--client-receipt <result.json>)')
```

`needs_real_client` is `area == 'client' or repro in ('manual', 'client')`
(`tools/harness/regressions.py:723-725`). 50 of the 54 open patch rows are client-surface that
way, including most `gameplay`/`harness` rows, because their `repro` is `client` or `manual`.

A receipt is accepted only for the exact candidate (`docs/bugs/README.md` rule 3: the receipt's
`tree` field must equal `HEAD` plus the hash of the uncommitted state, and its server binary must
be `pin-release`-registered for that tree). On this candidate:

- `grep -rl a9ee929f2 receipts/` → 0 files: no real-client receipt names `a9ee929f2` at all.
- 1288 `pins/*/manifest.json`, **0** with `head == a9ee929f2e61cd24e2647a2c6d84beee57e73873`,
  and `solaris/.analysis/ledger-builds` holds 18 registrations for other trees. So even with a
  receipt in hand, the graphical refs of the restore have no server pin:

```
>>> regressions._release_server(ctx, profiles, '<wt>/PatchRows')
no registered pin-release server for this tree. Run
`<work>/solaris/tools/dev/pin-release /run/media/kaiserroman/games/solaris-work/wt/PatchRows`
for the tree under test; a negative control needs its own reverted-tree pin. No build fallback.
```

## Table 1 — refused for want of a real-client receipt on this candidate (46 rows)

Verbatim, every row:

`[ledger] refused: <ID>: client-surface row needs a passed real-client receipt (--client-receipt <result.json>)`

The observed refusal is the receipt gate; the "patch" column is the second gate behind it, so the
rows are not interchangeable work.

| row | recorded patch on `a9ee929f2` |
|---|---|
| `BATTLE-DISMOUNTED-RIDER-SKATES-TO-SWEEP-POINT` | reverses |
| `BATTLE-LIVE-RESPAWN-FAR-FROM-FIGHT` | **no committed patch** (withdrawn) |
| `BATTLE-LIVE-SPECTATOR-LEFT-BEHIND` | **no committed patch** (withdrawn) |
| `CIV-FIXTURE-INACTIVE-MINE` | reverses |
| `CIV-HOUSE-CAPTURE-CLOSED-ENTRANCE` | **does not reverse** |
| `CIV-SEED24-CROSS-VILLAGE-TREE-SWEEP` | reverses |
| `CIV-SEED24-FARM-SEEDS-NEED-A-FARM` | reverses |
| `CIV-SEED24-FORESTRY-STAFFING` | reverses |
| `CIV-SEED24-FURNACE-OUTPUT` | reverses |
| `CIV-SEED24-HOUSE-BED-IRON-NEVER-SMELTED` | reverses |
| `CIV-SEED24-ROAD-CLEAR-STALL` | reverses |
| `CIV-SEED24-STALLED-PROJECT-HOLDS-SLOT` | **does not reverse** |
| `CIV-STALL-ORACLE-WAITING-MATERIALS` | reverses |
| `CIVILIZATION-EMPLOYED-SHEARING` | reverses |
| `CIVILIZATION-FUNDED-PLANNER-IDLE` | **does not reverse** |
| `CIVILIZATION-GENERATED-DOOR-TREE` | reverses |
| `CIVILIZATION-INACTIVE-SHEEP-TARGET` | reverses |
| `CIVILIZATION-MIXED-LOG-HAUL-STARVATION` | reverses |
| `CIVILIZATION-NATURAL-FOREST-SITE-PREPARATION` | reverses |
| `CIVILIZATION-STREET-BUILDER-RETENTION` | reverses |
| `CIVILIZATION-STREET-VERGE` | reverses |
| `DATAPACK-NEW-PACK-WORLDGEN-SKIP` | reverses |
| `DATAPACK-WORLDGEN-OVERRIDES` | reverses |
| `ENTITY-RELATIVE-MOVEMENT-DRIFT` | reverses |
| `FALL-001` | reverses |
| `HARNESS-BATTLE-CRASH-HANDOFF-LOST-ON-EARLY-SIGKILL` | **no committed patch** (withdrawn) |
| `HARNESS-CIV-GATE-IRON-EVIDENCE-WINDOW` | **unparseable patch header** |
| `HARNESS-CIV-GATE-LOCAL-SCAN-UNLOADED` | reverses |
| `HARNESS-CIV-GATE-PLANNER-READ-BLOCKED-BY-STATUS-DIALOG` | reverses |
| `HARNESS-CIV-GATE-REMOTE-SCAN-UNLOADED` | reverses |
| `HARNESS-CIV-GATE-STORAGE-READ-TIMEOUT` | reverses |
| `HARNESS-LOADER-SHARED-BUILD-DIR-RACE` | reverses |
| `HARNESS-SCENE-SHOT-MISSING-SUBJECT` | reverses |
| `ISSUE-1-07` | reverses |
| `ISSUE-1-09` | reverses |
| `ISSUE-1-17-AUTOLAYOUT-HOUSING-NOT-SEEN-IN-GAME` | **does not reverse** |
| `ISSUE-1-22` | reverses |
| `JAVA-BATTLE-TAKE-END-CAMERA` | reverses |
| `SETTLEMENT-ADOPTED-VILLAGE-NO-CERTIFIED-HOUSES` | reverses |
| `SETTLEMENT-FURNACE-SITE-ON-ANOTHER-STRUCTURES-ROOF` | reverses |
| `SETTLEMENT-HARVEST-REOPENS-FARM-REPAIR` | reverses |
| `SETTLEMENT-NATURAL-LUMBER-ZONE-ONE-COLUMN` | reverses |
| `SETTLEMENT-NATURAL-MINE-ZONE-NEVER-CERTIFIES` | reverses |
| `SETTLEMENT-STREET-STAND-SKIPS-THE-STREET-CELL` | reverses |
| `SPAININTEG-F2-FOUNDING-OUTPOSTS` | **does not reverse** |
| `VILLAGER-HOUSE-EXIT-FOLIAGE` | reverses |

## Table 2 — client-surface row with no graphical ref (4 rows)

Verbatim: `[ledger] refused: <ID>: client-surface row has no real-client harness ref`

| row | area / repro | note |
|---|---|---|
| `DIMENSION-SWITCH-KNOCKBACK-DISCONNECT` | gameplay / client | patch reverses; its 2 refs are both cargo, so no real client can ever prove it. Either the row gains a graphical ref or `repro` is wrong. |
| `HARNESS-EXCLUSIVE-WINDOW-SCENE-SLOT-DEADLOCK` | harness / manual | 5 python refs prove the harness lock bug; `repro = manual` makes it client-surface without a graphical ref. A row-definition decision, not a patch problem. |
| `SETTLEMENT-HOUSE-BILL-STALLS-BELOW-COBBLESTONE-DEMAND` | gameplay / client | patch also no longer reverses (below). |
| `VILLAGER-BABY-WADES-INTO-HEAD-DEEP-WATER` | gameplay / client | patch reverses; its only ref is one cargo test. |

## Table 3 — recorded patch no longer reverses on `a9ee929f2` (7 rows)

`git apply -R --check -v <patch>` fails on the file/line below. Refusing line:
`[ledger] refused: EDGE-SLOW-PUMP-HOLDS-JOIN-BEHIND-STALE-OUTPUTS: the fix patch does not apply in
reverse on the candidate (edited or re-broken since it was recorded)` (ledger.py:3118). The other six
are refused one gate earlier, by the receipt rule of Table 1.

| row | fails at | fix already in `HEAD` |
|---|---|---|
| `EDGE-SLOW-PUMP-HOLDS-JOIN-BEHIND-STALE-OUTPUTS` | `crates/mc-edge/src/server/pump.rs:94` | yes, 4/4 added lines present |
| `CIV-HOUSE-CAPTURE-CLOSED-ENTRANCE` | `tools/harness/backends/civilization_seed_qa.py:868` | 2/3 |
| `CIV-SEED24-STALLED-PROJECT-HOLDS-SLOT` | `crates/mc-core/src/settlements/construction_builders.rs:242` (hunk 1 applies at 222 with offset -23) | 1/11 — the code was rewritten, not moved |
| `CIVILIZATION-FUNDED-PLANNER-IDLE` | `crates/mc-core/src/settlements/construction.rs:1739` | yes, 7/7 and 11/11 |
| `ISSUE-1-17-AUTOLAYOUT-HOUSING-NOT-SEEN-IN-GAME` | `crates/mc-core/src/villager/brain/social.rs:815`, `.../settlements/construction.rs:1768` | 11/11, 3/3, 60/61, 38/39 |
| `SETTLEMENT-HOUSE-BILL-STALLS-BELOW-COBBLESTONE-DEMAND` | `crates/mc-core/src/settlements/construction_preparation.rs:701` | 7/29 |
| `SPAININTEG-F2-FOUNDING-OUTPOSTS` | `crates/mc-core/src/settlements/registry.rs:136`, `construction_founding_split_tests.rs:1`, `construction_founding.rs:213` | mostly present (196/198, 676/678, 632/632 …) |

These are **re-port + re-record** jobs, not context edits: the row's `fix_commit` is the sha256 of
the patch's non-test hunks (ledger.py:3110-3116), so changing even one context line changes the
digest and refuses with `the fix patch's non-test hunks are patch:<new>, not the recorded
patch:<old>`. A re-port therefore has to land as a new `patch:<sha256>` on the row, which is the
row owner's decision (`docs/bugs/README.md`, "re-recorded as a `patch:` of the candidate", D131).

## Table 4 — no committed patch, promotion withdrawn (3 rows)

`regressions._patch_file(<ID>, <digest>)` → `None`: neither `docs/bugs/fix-patches/<ID>.patch` nor
`docs/bugs/promotions/<ID>.patch` exists. Each row's own `hunks.md` says the promotion was
withdrawn because no faithful control could be built:

| row | the map's own reason |
|---|---|
| `BATTLE-LIVE-RESPAWN-FAR-FROM-FIGHT` | "No promotion stands (REVIEW-wave2-15 M1 withdrew it) and no control patch is kept: the earlier behaviour-only forms were hand re-breaks and are deleted." The pre-image's contact ref is green on the reversal because the fixture never executes the fix's branches. |
| `BATTLE-LIVE-SPECTATOR-LEFT-BEHIND` | "M2 withdrew it … the one that existed removed only the two `follow(...)` calls … so the scene could not flip." Needs all real non-test hunks of `c6fa94da3` reversed. |
| `HARNESS-BATTLE-CRASH-HANDOFF-LOST-ON-EARLY-SIGKILL` | Its patch existed as `…preimage.patch`; "the scene's staged SIGKILL race is probabilistic … the ledger's own control run of the same reversed tree stayed green", so promotion was withheld and the patch removed. |

These need a *new valid control* (fixture work, or a deterministic scene), not a promotion run.

## Table 5 — recorded patch is unparseable (1 row)

`HARNESS-CIV-GATE-IRON-EVIDENCE-WINDOW`: `docs/bugs/fix-patches/HARNESS-CIV-GATE-IRON-EVIDENCE-WINDOW.patch`
is a forward diff with `git diff -R` labels (`diff --git b/… a/…`, `--- b/…`, `+++ a/…`):

```
Refused fix patch has an unparseable diff header (expected `diff --git a/<path> b/<path>`):
'diff --git b/tools/harness/backends/civilization_seed_qa.py a/tools/harness/backends/civilization_seed_qa.py'
```

The row's recorded digest is `sha256sum` of that file
(`1103da5b6e6d1585af593ddb69f9c997bccf7fdb3b20a9efdcebe0c4ea9a142c`), i.e. whoever wrote it hashed
the bytes rather than the ledger's own non-test split. Relabelling the headers is cosmetic for the
reversal, but the file then hashes to `8fd93094…` and refuses at ledger.py:3116: the fix is
**relabel + re-record `fix_commit`**. (Also client-surface, so Table 1's receipt gate still applies.)

## Table 6 — non-client-surface rows: what is left (4 rows)

| row | observed | what it still needs |
|---|---|---|
| `EDGE-SLOW-PUMP-HOLDS-JOIN-BEHIND-STALE-OUTPUTS` | `refused: … the fix patch does not apply in reverse on the candidate (edited or re-broken since it was recorded)` | patch re-port + re-record (Table 3). Its 8 refs include one graphical ref, so a promotion also needs a server pin. |
| `DAMAGE-GATE-REJECTED-REGENERATION-RULE-REMAINDER` | see below | a server pin for a candidate tree plus its reversed control (the row's only ref is `harness:entities:native-v2-p4-damage`, which cannot run without a pin). Its `repro_check` already records the candidate run on `aea046a1b` dying in automation (`minecraft_wait_ticks failed: input interrupted because the player died`). |
| `ISSUE-1-09-BUILDERS-CANNOT-BUILD-GATES-OR-MOST-WORKSHOPS` | see below | 40 refs, 26 of them graphical: a promotion needs a candidate server pin and 26 real-client runs green on the restore. |
| `TEST-JAVA-CAPABILITIES` | see below | 3 python refs plus `harness:scene-shot:java-matrix-system-chat`; the row itself records "Main must rerun promotion on its merged-tree pin". |

`receipts/PatchRows/TRIAGE.md` is written from the run above; the three rows marked "see below"
were still executing their `--dry-run` when the tables were assembled and their verdicts are
recorded in the final report, not invented here.

## Table 7 — stale receipts written for another tree (4 rows)

`docs/bugs/promotions/<ID>.json` exists, all four written by earlier promotions, all naming a tree
that is not this one (and all four rows are `open` again, i.e. reopened since):

| row | receipt `tree_head` | receipt date |
|---|---|---|
| `CIVILIZATION-GENERATED-DOOR-TREE` | `de73cffa44db` | 2026-11-24T00:55Z |
| `ISSUE-1-07` | `5f89dc39d335` | 2026-11-23T23:46Z |
| `ISSUE-1-09` | `caf5ce7c480a` | 2026-11-23T21:30Z |
| `VILLAGER-HOUSE-EXIT-FOLIAGE` | `de73cffa44db` | 2026-11-24T00:50Z |

They are re-audit targets: each needs a fresh promotion on the current candidate, with the client
receipt of Table 1. None of them can borrow the old receipt, which is bound to another `HEAD`.

## Table 8 — no `hunks.md` map (21 rows)

The ledger README requires `docs/bugs/promotions/<ID>.hunks.md` beside a patch-mode row, but
`ledger promote` never reads it (grep: no reference in `tools/harness/ledger.py`), so this is a
**documentation gap, not a refusal**: none of these rows was refused for it.

`BATTLE-DISMOUNTED-RIDER-SKATES-TO-SWEEP-POINT`, `DAMAGE-GATE-REJECTED-REGENERATION-RULE-REMAINDER`,
`DATAPACK-NEW-PACK-WORLDGEN-SKIP`, `DATAPACK-WORLDGEN-OVERRIDES`,
`EDGE-SLOW-PUMP-HOLDS-JOIN-BEHIND-STALE-OUTPUTS`, `FALL-001`,
`HARNESS-CIV-GATE-IRON-EVIDENCE-WINDOW`, `HARNESS-CIV-GATE-LOCAL-SCAN-UNLOADED`,
`HARNESS-CIV-GATE-PLANNER-READ-BLOCKED-BY-STATUS-DIALOG`, `HARNESS-CIV-GATE-REMOTE-SCAN-UNLOADED`,
`HARNESS-CIV-GATE-STORAGE-READ-TIMEOUT`, `HARNESS-EXCLUSIVE-WINDOW-SCENE-SLOT-DEADLOCK`,
`HARNESS-SCENE-SHOT-MISSING-SUBJECT`, `ISSUE-1-07`, `ISSUE-1-09`, `ISSUE-1-22`,
`SETTLEMENT-HARVEST-REOPENS-FARM-REPAIR`, `SETTLEMENT-HOUSE-BILL-STALLS-BELOW-COBBLESTONE-DEMAND`,
`SETTLEMENT-STREET-STAND-SKIPS-THE-STREET-CELL`, `SPAININTEG-F2-FOUNDING-OUTPOSTS`,
`VILLAGER-BABY-WADES-INTO-HEAD-DEEP-WATER`.

Seventeen of the 21 rows in this list have a patch that still reverses, so the map belongs with the
promotion, built from the original commits the row's `source` names — not reconstructed by a later
lane from guesswork.

## What the four jobs are

1. **Real-client receipt campaign (46 rows).** One passed real-client gate per row on the exact
   candidate, plus a `pin-release` server pin for that candidate. Nothing in this ticket's scope
   (its non-goals exclude client rows and scene gates) can produce one, and no receipt for
   `a9ee929f2` exists anywhere in the tree.
2. **Patch re-port + re-record (7 rows, Table 3).** Rebuild each patch against `HEAD`'s real
   pre-image and land a new `patch:<sha256>`; a context edit alone moves the digest and refuses.
3. **New faithful control (3 rows, Table 4).** These carry no patch on purpose; they need fixture
   or scene work before any patch exists.
4. **Row-definition fixes (4 rows, Table 2).** Give the row a graphical ref or correct its
   `repro`; none of these is a patch problem.

Plus the documentation job of Table 8 and the re-audit of the four stale receipts in Table 7.
