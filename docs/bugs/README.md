# Bug regression ledger

One symptom, one `[[bug]]` table in `docs/bugs/rows/<ID>.toml`. The filename
must match `id`. [File](#filing-a-bug), [probe](#probing-rows-before-assignment),
then [promote](#the-fixed-rule-single-home). Only promotion sets `fixed`;
history is not current-candidate proof.

Use the tool or edit one row, never reassemble the ledger:

```sh
python3 -m tools.harness ledger show <ID>               # the row file
python3 -m tools.harness ledger show <ID> --field status
python3 -m tools.harness ledger list [--area gameplay] [--status open]
python3 -m tools.harness ledger edit <ID> --set 'title = "..."' [--set ...]
```

`ledger edit` rejects unknown fields, `id`, `status` and `promotion`, and
reparses the row before writing.

## Filing a bug

Copy the nearest row file, rename it to the new `id`, and fill in every
required field (or start from this block):

```toml
[[bug]]
id = "AREA-SHORT-SYMPTOM"
title = "Describe the observable failure"
area = "gameplay"
severity = "major"
status = "open"
source = "Repo-relative report or plain description"
repro = "manual"
regression = []
failing_first = "not recorded"
```

- `id`: unique, stable uppercase hyphenated symptom identifier; `title`: concise symptom.
- `area`: `gameplay`, `client`, or `harness`, assigned at filing and not changed by fixers.
- `severity`: `blocker`, `major`, or `minor`; `status`: file as `open`.
- `source`: repo-relative location or plain description, not an owner-local path.
- `repro`: `manual`, `client`, `command`, `script`, `cargo`, or `source`, according to the original report
  (`command`: an offline product CLI; `script`: a repository tooling command with no client-visible symptom).
- `regression`: required list of green checks (initially `[]`). Add a check
  for each fix. Never weaken or delete checks to pass.
- `repro_check` (optional): nonempty string or list of nonempty strings for
  known-red reproducers outside the green gate.
- `ingress_proof` (optional): nonempty string or list of strings naming
  `file:line` and validation at each write path.
- `failing_first` (optional): `reported` or `not recorded`. Record observed
  pre-fix evidence when available; never infer it from green.
- `fix_commit`: optional until [promotion](#the-fixed-rule-single-home).
  Only `ledger promote` writes `promotion`.

### Registering checks

| Ref | Selector and evidence |
|---|---|
| `cargo:<crate>:<test>` | Exact non-ignored function. [`regressions.py`](../../tools/harness/regressions.py) uses `test(=name)`, not a module wildcard. More than one runnable nextest target matching package and path makes `probe`/`promote` unrunnable; ignored targets do not count. |
| `harness:<profile>:<scenario>` | Existing runnable scenario; require the assertion matching the symptom. |
| `harness:<profile>:<verdict>` | One profile run across all citing rows. Require passing child receipt and named behaviour (below). |
| `python:<dotted module>:<TestClass.test_method>` | Harness/tooling itself; `promote` uses `unittest` in the candidate. |
| `loader:python:<dir>:<module>.<TestClass.test_method>` | `unittest` from `<loader>/<dir>` for sibling imports. See [Loader fixes](#loader-fixes-loadersha). |
| `loader:gradle:<module>:<Java test class>` | One Gradle `:module:test --tests` selector judged by JUnit. |
| `client:<crate>:<test>` | In `KRASNOKAMEN_CLIENT_ROOT` or sibling `solaris-client`, use `cargo metadata --no-deps --format-version 1`, then `cargo test -p <crate> --lib -- <test>` or `--bin <name>` for a bin-only package with one testable binary. Unknown/ambiguous targets fail naming the package. The filter must execute ≥1 test with none failed. |

Discovery never proves execution. Unknown or ignored tests are unrunnable.
Cargo source ownership accepts same-line `#[cfg(test)] mod name;`, but refuses
path-changing `cfg_attr` and multiple external declarations of one module.
Execution alone cannot identify the compiled file.

**Profile verdicts.** Use windowed native except `settlement-map-qa:localized_text`
(vanilla Java, Russian locale, `--language ru_ru`) and
`settlement-map-qa:starter_chest_race` (vanilla Java, `--scenario quickwins-c1-race`).
Unknown profiles/verdicts fail. Require `details.verdicts[key]` exactly `true`,
or `PASS` in legacy behaviour maps. `all` means the whole profile; without a
boolean map require a passing profile receipt. No partial/resumed overrides.

- `village-qa`: `door_walk`, `sleep_return`, `night_door`, `farmer_harvest`,
  `miner_deposit`, `lumberjack`; autonomy, claim and army expose named behaviours.
- `buildings-qa`: `<blueprint>.<behaviour>` (e.g. `wall.L1_built`).
  `perimeter.<behaviour>` (`well_built`, `gates_built`, `wall_built`,
  `enclosed`, …) selects the settlement wall, gates and well, not a blueprint
  (`BUILDINGS_QA_SELECT=perimeter`).

**Graphical Loader.** `harness:loader-live:<scenario>` needs a registered
`loader-live` entry, Fabric, the tree's `pin-release` server via `--server-bin`,
empty `--plugins-dir`, private audio wrapper, `KRASNOKAMEN_LOADER_ROOT`,
`GRADLE_USER_HOME` and `KRASNOKAMEN_CLIENT_JAR`. Missing inputs are unrunnable.
Record the harness Xvfb display. Use `data/vanilla` for matching Loader Minecraft
version, versioned translation caches for older releases.
`loader-fabric-mixed-version-build` counts red at `first_classes_preserved` only
with a reported overlap failure and that assertion false in `mixed-version.json`.

**Server pins.** `regressions-client` never builds. Run
`<work>/solaris/tools/dev/pin-release <tree>` first. The gate searches
`<work>/pins/` or uses explicit `KRASNOKAMEN_SERVER_BINARY`. Match manifest
HEAD and `diff_sha256`, executable SHA-256 and, independently, ledger
`tree_fingerprint` in `.analysis/ledger-builds/<sha256>-<head>-<diff>.json`.
`KRASNOKAMEN_LEDGER_ROOT` selects the registry root for a control registered
there. Missing, unregistered or mismatched pins fail with the exact pin command.
Control and restore need separate manifests for their own trees even with
identical binaries. Retain manifest path, binary path, SHA-256 and tested tree.
Pin any supplied client separately.

### Matching the repro

Require the same or stricter repro and assert vanilla or owner-accepted behaviour,
not current output. Split distinct symptoms and gaps without weakening proof.
The phase reviewer checks symptom match and the required failing control per
promotion batch; seeing the failure before editing is optional.

| Original symptom | Required evidence |
|---|---|
| Owner/manual, real-client or any client surface | Real-client check at the affected assertion, recorded review for visual scenarios. No unit-test substitute, even for a script-launched client. |
| Source/test | Cargo through the same real tick/gameplay path or TCP/native scenario. |
| Unreachable state in a manual/source row | Real tick-path Cargo check plus `ingress_proof` covering every validating write path (importer, commands, WAL replay, plugins, structure placement). |
| Offline product `command` (`world prune`, `world census`, …), no client surface | `cargo:` ref driving the same command path on equivalent input (required for `fixed`); rerun original command on fixed build, cite receipt in `source` for review. |
| Internal harness `source`, no client symptom | Python refs, production-hunk reversal and green restore. Record original observation, why invisible to clients and any reclassification rationale in `source`. Never reclassify manual/client bugs just because the script has tests. |
| Repository `script` failure (shell/Python command, e.g. scene-slot admission or offline promotion refusal) | `area = "harness"` only. Exact `python:` refs exercising that path and observable result, production-hunk reversal and green restore. No waiver for product commands or graphical symptoms. |

Every integration runs green Cargo refs, even for open rows.
`python3 -m tools.harness run regressions` is part of L2 (`correctness`);
run separately only after integration without L2. Client checks run in the
client tier: use `python3 -m tools.harness run regressions-client` at client
promotion and before release. Require the independent
[breaker](../QA_AGENT_PROTOCOL.md) before player-visible acceptance and release.

## Write-ups for blockers, data loss, dupes and agent incidents

For `blocker`, data loss, duplication or agent-caused incidents, list contributing
factors and which defenses (tests, gates, reviews, guards) held or failed.
Explain how causes combined and what was known at each action, not who
"should have" acted differently. Judge fixes by factors removed or defenses
added ([Cook](https://how.complexsystems.fail/), points 3, 7, 8).

## The `fixed` rule (single home)

Only `python3 -m tools.harness ledger promote <ID>` sets `status = "fixed"`
and `promotion`. `run regressions` requires a receipt matching `id` and
`fix_commit`, except rows already fixed at `ffd52010` in
`tools/harness/ledger_base_fixed.py`. Remove reopened rows from that frozen
list in the same edit.

**Workers** record refs, `repro_check`, `failing_first` evidence and
`fix_commit`, never the verdict. Use the fixing commit's lowercase hex ID
(test in that commit or earlier, never only later). For a forward port, several
commits or an older guard, use `patch:<sha256>` (step 1) and commit
`docs/bugs/fix-patches/<ID>.patch` so promotion needs no external patch.
The tool runs the negative control: passing without the fix proves nothing.

For a plugin-repository manifest-only fix, set `fix_repo = "plugins"` and
`fix_commit` to its Git commit. The selected plugins checkout is
`KRASNOKAMEN_DEFAULT_PLUGINS_ROOT` or the sibling plugins repository. Pass
the failed and passed real-client `result.json` files as
`--client-control-receipt` and `--client-receipt`. Each must record the staged
plugin-pack file hashes; the pack delta must be exactly the fix's production
manifest files, with the control bytes equal to its Git parent. The receipts
must use the same pinned server and client and the candidate core tree.

**What `ledger promote` checks**, all of which must hold:

1. **Bind the fix to the candidate.** Require `fix_commit` in the current tree.
   For uncommitted production changes use `patch:<sha256>` of non-test git diff
   hunks via `--fix-patch`. Mismatch prints the required digest. Hunks must
   still reverse on the candidate; later edits or regressions can invalidate them.

   The candidate fingerprint covers HEAD, uncommitted diff and untracked files
   except `docs/bugs/`. Require clean index and working tree for test files,
   inline and conditional Rust tests and Cargo/build/toolchain/nextest inputs.
   `promote` names refusals. Verify control and restore reproduce the candidate
   by fingerprint before applying the control.

   **Client fixes:** resolve `client:<sha>` in `KRASNOKAMEN_CLIENT_ROOT`
   (default sibling `solaris-client`); unknown commits refuse. If only a unit
   test can observe the change, use
   [`client-test:<sha>`](#client-fixes-proved-by-a-unit-test-reversal-client-testsha).
   For client behaviour use real-client `result.json` pairs, not server reversal:

   - `--client-control-receipt`: candidate client with only the fix's non-test
     hunks reversed. `--client-receipt`: `passed` restore containing `<sha>`.
     Repeat options for separate profiles. Each proving graphical ref needs
     its own red and green observations. A passing control can only supplement
     the set for a non-proving ref that stayed green. Run all non-proving
     registered refs green on the candidate. Unit-only rows cannot use this form.
   - Require one clean control head and one clean restore head across receipts.
     Compare these heads once: the exact non-test patch (verbatim patch ID)
     only, no unrelated change even on the same path. Control may be a descendant
     with a committed reversal. Both sides require the promoted core tree and
     server registration of rule 3.
   - Bind the running client, not a nearby checkout. Each receipt must record
     `client_binary` at launch: executable SHA-256 hashed then, `manifest.json`,
     `head` and `dirty`. Reject absent records, mismatched binaries, dirty pins
     and missing heads.
   - Red means `status = "failed"` and the registered symptom assertion false.
     Map named scenarios inline, e.g.
     `proving_assertions = { "harness:entities:native-v2-craft-drag" = "initial_drag_keeps_server_cursor" }`.
     Missing mappings, setup failures, timeouts, launch errors and crashes do not count.

   **Patch mode (D131)** is mandatory when a commit no longer reverses on
   the candidate. Never control it at its historical tree. Forward-port only
   the original production hunks to HEAD. Commit `promotions/<ID>.patch` beside
   the receipt (re-audit with `--fix-patch`). In `promotions/<ID>.hunks.md`
   map every original commit and hunk to its HEAD equivalent or one omission:

   - (a) it is another row's or owner's behaviour (its reversal would turn
     the control red on someone else's assertion);
   - (b) it is API the kept tests call (reversing it stops the control from
     compiling);
   - (c) a later commit rewrote that code, so no HEAD equivalent exists.

   Any other omission refuses the patch. Further rules:

   - **a/-side adaptation.** Leaving out a (b) hunk can force the reversed
     code to construct the kept API (for example an empty field). That line
     is the only a/-side text allowed outside the original pre-image. It must
     not change behaviour, and `hunks.md` names it. Accepted classes (D123
     review rounds, 2026-11-24): the kept-API constructor above; an
     instrumented kept type that stays structurally identical to the
     pre-image (for example an admission part); a surviving half of a mixed
     hunk after an (a) split; a type annotation that only lets the reversed
     tree compile; and a kept helper whose callers are all among the
     carried hunks. **Accepted kept-helper class:** a whole module or helper
     the fix created (for example `mounts/menus.rs` or `lectern.rs`) may stay
     in the control tree, unreferenced by the reversed dispatch, when every
     caller of it is inside the carried hunks; the control then proves the
     dispatch is what the row lacked, not that the module is absent. Nothing else is
     an adaptation: an invented stub or
     guard is refused. **A hand re-break is not a control**: an a/-side line
     that invents the assumed pre-fix outcome (a counter, a comment, a branch
     the original code never ran, or a behaviour the pre-image did not have)
     proves only the hand edit. Every a/-side line is either the real
     pre-image (the base blob, or its exact HEAD equivalent) or a named
     constructor line that changes no behaviour. When no real pre-image
     exists (the fix created the function or file), the row has no faithful
     control and stays `open` with the reason recorded, as
     TIME-LEGACY-FROZEN-CLOCK-CONVERSION does (its conversion module has no
     value-level pre-image; every reversal of the remaining wiring refuses
     before an assertion, which is a fixture panic, not a control).
   - **Proving ref.** `promote.json` records every red ref as plain `FAIL`.
     So `hunks.md` names the ref and `file:line` whose assertion is the row's
     symptom. A ref that goes red only on an assertion of the kept API
     (emptied by the adaptation) is listed as not evidence.
   - **Fix in several commits.** When the path the row describes was closed
     by more than one commit (a later commit completing it), the patch
     carries the non-test hunks of each of them. `hunks.md` lists every
     commit, says which part of the row's path each one closes, and records
     the control of any commit reversed on its own.
   - **Guard older than the finding.** When the code that keeps the bug out
     predates the row (the finding was a missing test, not a missing fix),
     there is no fix commit. `hunks.md` says so and names the commit that
     introduced the guard (`git blame -C -C`). The patch is exactly the
     guarding hunks at HEAD. The control must go red on the row's own
     loss/panic assertion, not on a refusal or a precondition.
   - **No test-side reversal exception.** Patch mode reverses production
     hunks only. Reversing a matching test call-site update as well can change
     the fixture or the call path that supplies an assertion, even when the
     assertion expressions themselves are pinned verbatim; the resulting red
     can then come from the edited test rather than the production reversal.
     For `SPAININTEG-F5-BREAKS-PAID-RESIDENT-CONSTRUCTION`, a full production
     reversal removed the seven-argument `pickup_point` used by retained tests.
     The [narrow control](fix-patches/SPAININTEG-F5-BREAKS-PAID-RESIDENT-CONSTRUCTION.hunks.md)
     keeps the interface, restores the historical carry read and bank routing,
     and leaves all callers and fixtures unchanged.
2. The row has at least one registered check.
3. **Graphical evidence:** `area = "client"` or `repro` in `manual`/`client`
   needs a graphical harness ref and `--client-receipt <result.json>`.
   Repeat for separate runs. Each receipt must independently pass and cover
   at least one requested ref: `named_scenario.id` for scenarios, profile plus
   verdict for profile refs. A named scenario never proves profile `:all`.
   Require the run-start `tree` fingerprint (HEAD and uncommitted state)
   and the release server registered for that same candidate under
   `.analysis/ledger-builds/` (legacy `<sha256>.json` still readable).
   Reject absent, stale or foreign identities; rerun on the candidate after
   any later edit.

   **Client rows whose real fix predates the client rename** (`f0a6abf6`,
   2026-11-12) have no buildable pre-fix client, because `pin-release --client`
   builds the crate name of the tree. Their control is a committed **reversal**
   on the current tip: one commit removes exactly the guarded behaviour the real
   fix added - `git apply -R` of that fix's non-test hunks as far as they still
   apply, and where the code moved, the same deletion hand-ported with the
   original lines named by `git blame -C -C` - and the next commit re-lands it,
   becoming the row's `fix_commit`. The reversal must be that deletion, never an
   invented stub or an early return: the two commits' diff has to equal the
   forward-ported real fix. **The same `promotions/<ID>.hunks.md` map as patch
   mode is mandatory here**: the real commit (a bulk one such as
   `client:e8fe40c2` is usual), every one of its non-test hunks with the file,
   the `@@` header and its HEAD equivalent or the (a)/(b)/(c) omission reason,
   and the a/-side adaptation (for example `_`-parameter renames when the
   reversed function keeps its signature because kept tests call it). A client
   reversal promotion without that map is refused. The promotions record the
   re-landing sha, which must reach the client main without squash or rebase so
   `fix_commit` stays resolvable.
   The same reversal pair is also the route for a fix made AFTER the rename
   when the ledger cannot compute the fix commit's non-test patch because one
   hunk straddles a `#[cfg(test)]` boundary (`QA5-FAST-CLICK`, client fix
   `a2d0c81d`: the `actions.rs` hunk crosses it): the pair splits the fix into
   its production lines, the map names the real commit and every omitted test
   hunk, and the pair's diff must equal those production lines verbatim
   (decided by Main under D123, owner may veto).
4. **Automatic control:** reverse only production hunks in a temporary
   candidate worktree (`control_tree: head` in `promote.json`). Keep tests,
   `docs/`, inline `#[cfg(test)]` modules and the API regressions need.
   Refuse straddling hunks or ambiguous deletions at inline module boundaries.
   Use `patch:` if hunks no longer apply. Run graphical refs on real clients.
   Every proving ref (all by default, else `proving_refs`) must fail at its
   own assertion; excluded refs must stay green. Failure to build or run is
   `unrunnable`, not red.
5. **Restore:** require every ref green on the exact candidate, never at
   `fix_commit`. Reuse a supplied client pass for that fingerprint and
   registered server, including as the green half of a control pair. Recheck
   HEAD and working state before writing; movement refuses promotion. Rerun on
   the settled tree (`LEDGER-PROMOTE-STAMPS-A-ROW-WHILE-MAIN-MOVES`).

**Graphical reds.** Require a failed receipt and an explicit negative outcome.
Timeout, absent prerequisites, failure to reach Play or another setup failure
is unrunnable.

- **Profile:** read `details.scenario` from `<artifact>/<probe>/scenario.json`.
  A failing verdict before aggregate failure counts (e.g. `village-qa`
  `miner_deposit` before `all_behaviours_pass`).
- **Scenario:** match `details.named_scenario.id` and the receipt's own
  `error` (`<id> assertion failed: <name>`, not child argv). Exclude connection
  checks (`in_play`, `*_entered_play`, join) and startup/join phases. Apply
  the same assertion rule to `all` without a verdict map (`autocraft-qa`,
  `village-autonomy-qa`).
- **`buildings-qa`:** run one blueprint with `BUILDINGS_QA_SELECT=<blueprint>`
  in argv, deadline 1800 s (the 20-blueprint default shares 600 s and cannot
  pass). An unrecorded `<blueprint>.L<n>_<behaviour>` counts red only for an
  observed server/client outcome at the same blueprint and level in
  `NEGATIVE_CONTROL_STEPS` (`order_available`, `upgrade_available`, `project`,
  `built`, `blocks`). Stocking, planner fences, races, unknown steps and other
  levels are unrunnable. `perimeter.project_named` needs `Unknown blueprint`
  displayed on Construction status. No layout project fails but is not red.

**Control worktrees.** Under `<work>/wt/`, take the first free of three
`ledger-control-pool-<k>.lock` sets (k=1..3), waiting on all if busy. Each
owns `ledger-control-p<k>-candidate` and `ledger-control-p<k>-fix`. Fixed
paths reuse slots. Build/test via `mem-run.sh` with `cwd=<tree>`, no inherited
`CARGO_TARGET_DIR` or incremental cache. Runner marks slots and touches on
tree switch; release builds check the marker. Copy `data/vanilla`, never link
to the source.

Before removing temporary trees, copy real-client reports, logs, `result.json`
and screenshots (not worlds or binaries) to `client-artifacts/<run>/` in the
promotion directory. Each `promote.json` ref's `receipt` points there even
for red or unrunnable results. The pool does not remove pre-pool leftovers or
killed set 2/3 trees when a lone promotion uses set 1. Manual cleanup requires
no old lane running and normal evidence/ownership safeguards.

On success it writes `docs/bugs/promotions/<ID>.json` (commit, files reversed,
per-ref control and restore results, client receipt) and sets
`status = "fixed"` and `promotion = "docs/bugs/promotions/<ID>.json"` in
`docs/bugs/rows/<ID>.toml`; commit both. `--dry-run` runs everything and writes only its receipts under
`.analysis/validation/<stamp>-ledger-promote-*/` (`promote.json`), never the
ledger; on an already `fixed` row it re-audits the fix (a reopened-row check).
A refusal prints the reason and exits 1.

```
python3 -m tools.harness ledger promote ID [--client-receipt PATH] [--fix-patch PATH] [--dry-run]
python3 -m tools.harness ledger graphical-control ID (--receipt PATH | --control-tree DIR) [--dry-run]
```

Owner host: use Main's absolute `mem-run.sh -m 12G python3 -m tools.harness
ledger promote ...`. Nested build stages reuse its scope. Under `<work>/wt/`
the tool refuses without `KRASNOKAMEN_HARNESS_CPU_SCOPE` and holds one
[control pool set](../../tools/harness/ledger.py) throughout.

### Test-only fixes (`test_only_fix`)

Some rows are test-oracle defects: the product already matches vanilla and the guard is the corrected
test. When **every** hunk of `fix_commit` is in a test file (no production hunk, and no inline
`#[cfg(test)]` hunk in a production file), a row may set `test_only_fix = true` and name a committed
defect-injection patch in `control_b_patch` (repo-relative, normally
`docs/bugs/test-only/<ID>-defect.patch`). Promotion runs two controls and records both in
`promote.json` (`control: "test_hunks"`, `control_b`):

- **A, the old oracle**: reverse the fix's test-file hunks onto the candidate. For each proving ref,
  `control_a_assertions` names the expected `path:line` in that reversed tree. The observed failure
  must match it, and that source line must contain one unambiguous assertion. Another assertion in
  the same test is not evidence; a fixture failure or a removed test never counts.
- **B, the defect injection**: apply `control_b_patch` — a minimal mutation of the production behaviour
  the test claims to guard — to the restored candidate, require a registered ref red, then restore and
  require every ref green. A control that stays green refuses promotion.

`control_a_assertions = { "cargo:<crate>:<test>" = "crates/<crate>/src/<test>.rs:82" }`
uses control A's coordinates. A named `proving_assertions` location uses candidate coordinates for
control B; the actual control diff maps the observed line back to the candidate. A and B can name
different assertions. New promotion or reproof of a test-only row needs an A location for every
proving ref. Historical rows and receipts remain readable and unchanged; add current bindings when
reproving them.

The gate also refuses the flag when the fix commit changes any production file, when a changed test file
holds no test one of the row's refs runs, when the defect patch is missing or does not apply, and when
the row lacks a nonblank `repro_check`. The check requires the field, not proof
that the prose is correct: the reviewer checks the old assertion and the
independent source. Stricter still:

- **The defect patch is the committed one.** It is read with `git show HEAD:<control_b_patch>`, its
  worktree copy must be identical (an uncommitted edit refuses), and the row records
  `control_b_sha256`, which `regressions.run` checks against the committed bytes and
  `_promotion_errors` checks against `control_b.sha256` in the receipt.
- **It mutates production behaviour only.** Split like a fix patch, it may not touch a test file, an
  inline `#[cfg(test)]` module, a `docs/` path other than `docs/bugs/`, a `*.md`, or build
  configuration (`Cargo.toml`, `build.rs`, `.cargo/`, `.config/`); a hunk it would leave out refuses.
- **Red means an observed assertion failure in a changed test file.** Cargo's `panicked at <path>` must
  name a reversed test file; a python innermost traceback frame must be a changed test file and an
  `AssertionError`. A production-code panic or a build failure is unrunnable, never red.
  Comments and string literals do not count as assertions; a source line with multiple possible
  assertions, a missing location or unreadable source refuses.
- **The same test must flip both ways.** `control_b.proving` is the non-empty intersection of control
  A's red refs and control B's red refs, and each proving ref's test must be defined in a reversed
  file (python by module path, cargo by `crates/<crate>/` plus module path). Coverage is by that exact
  mapping, never by a bare function name.
- **Control A always runs on current code** (`control_tree: head`): a test-only fix whose test hunks do
  not reverse onto the candidate refuses. A
  `client:<sha>` or `client-test:<sha>` fix can never be `test_only_fix`.
- **A row may narrow control A to its own file.** One commit often corrects several oracles; a row
  names them in `control_a_files` and control A reverses only those hunks, with every listed file
  required to be a test file of the fix commit and to hold a ref's test. Without the field control A
  reverses every changed test file (and every one needs a ref).
- A corrected test in a test file the fix deleted or renamed has no control A and refuses.

`repro_check` states what the old oracle asserted and the independent evidence (vanilla
data/bytecode, spec, arithmetic) that the new one is right; the review of a test-only batch lists
old versus new assertions and justifies every removed or loosened one. A row whose defect cannot be
injected stays `fixed-unpromoted(test-only: oracle unproven)` — control A alone never promotes.

### Client fixes proved by a unit-test reversal (`client-test:<sha>`)

A client-repository fix whose guard only a client unit test observes (a `#[cfg(test)]` save path, a
test-build-only guard) has no scene assertion that can flip on it: a scene run reads the client it
launched, so the same pinned client passes with the guard reverted
(`CLIENT-SETTINGS-TEST-POLLUTION`, owner decision CL-7 option (a)). Such a row records
`fix_commit = "client-test:<sha>"` and is proved by a reversal pair in the client repository. It
registers no graphical ref, so the row must carry `client_test_reason`: the exact observable no scene
can flip (or the owner decision that says so), which `regressions` enforces — the exemption is not a
blanket waiver:

- **Control A (real pre-image).** The fix commit's own non-test hunks are `git apply -R`'d in a
  disposable copy of the client checkout. The copy is the same source as the checkout (a dirty
  `src/`, `Cargo.toml`, `Cargo.lock` or `build.rs` refuses), the checkout's `HEAD` must contain the
  fix, and a hunk that no longer reverses refuses: the a/- side is the commit's pre-image, never a
  hand-written re-break and never another tree. The registered `client:` ref must go **red**, and the
  red must be an assert macro inside test code — a test file, or an inline `#[cfg(test)]` module of a
  production file, whose path the fix changed (a fixture panic, a production panic or an assert in
  another file refuses).
  The reversed copy runs in a scratch environment: `HOME`, `XDG_DATA_HOME`, `XDG_CONFIG_HOME`,
  `XDG_CACHE_HOME`, `APPDATA` and `LOCALAPPDATA` point into `.analysis/client-sandbox/<stamp>` of the
  candidate, `KRASNOKAMEN_CLIENT_SETTINGS` points at a scratch file and `KRASNOKAMEN_CLIENT_ROOT` is
  dropped. A reversed test-build guard re-enables the side effect it suppresses, so a control that ran
  in the operator's environment wrote `hotbar_2` into the owner's real
  `~/.local/share/krasnokamen-client/client-settings.json` (review B3, 2026-11-24); no control may
  touch the host.
- **Restore.** Every ref runs in the client checkout that contains the fix and must be green.

The receipt records `control = client_test_reversal`, the reversed files, the patch digest of the
reversed hunks and the client checkout head; `regressions` refuses the receipt on a row that is not
`client-test:` and refuses a row whose receipt does not carry it. `--client-receipt` and
`--client-control-receipt` are refused here (they prove a behaviour a real client observes), and
`test_only_fix` is refused as well: that flag is a core oracle plus a defect patch.
`CLIENT-SETTINGS-TEST-POLLUTION` is the first row promoted this way.

### Strict client gates (`client-gate:<id>`)

A client-repository gate is one whole-repository command — a strict lint or format check, not a
scene a pinned client could show. It registers as `client-gate:<id>`; the command is registered by id
in [`client_gates.py`](../../tools/harness/client_gates.py) (`clippy-workspace-all-targets`,
`clippy-client-all-targets`, `fmt-workspace`), never inline on the row, so the tooling refuses an id it
does not know by name. A gate ref runs in the client checkout (`KRASNOKAMEN_CLIENT_ROOT`, else the
sibling) and passes only on exit 0. Its red is the compiler's own located diagnostic (`error: <lint>`
or `warning: ...` with a `--> file:line:column` block), or rustfmt's `Diff in file:line:` with changed
lines in workspace source. A formatter syntax error is not evidence of formatting debt. A missing
checkout, an unregistered id, a dirty checkout (any modified `.rs`/`.toml`/`.lock`/`build.rs`), a checkout
with no HEAD, a command failure without its workspace diagnostic or a timeout is unrunnable, never
evidence. Gates run only in the client tier (`regressions --include-regression-client`) and in
`ledger promote`, never in the default L2.

A gate row is proved like a client unit row: `fix_commit = "client-test:<sha>"` and
`client_test_reason` (no scene can flip a repository command), and the promotion reverses that client
commit's own non-test hunks in a disposable copy of the checkout; the gate must red there with the
located diagnostic and be green on the checkout that contains the fix. `CODE-CLIENT-CLIPPY` was the
first lint row; `CODE-CLIENT-FMT` uses `cargo fmt --all -- --check`. A bulk commit whose hunks
straddle a `#[cfg(test)]` module cannot be split, so such a row names the latest lint-fix commit that
reverses cleanly as its pair and says so in `repro_check`.

### Client compile failures (`client-build:<target>:<package>:<selector>`)

For a client row whose original `source` repro is a compile failure, the
reversed build cannot produce a client that can run a graphical check. Register
one `client-build:<target>:<package>:lib` or `client-build:<target>:<package>:bin=<name>`
ref and name its compiler error and `(file:line)` in `proving_assertions`.
Keep `fix_commit = "client:<sha>"`. `ledger probe --client` and
`regressions --include-regression-client` run that Cargo check on the client
checkout; default L2 does not need the cross-target toolchain.
Pass the retained `runtime-result.yaml` with `--client-receipt` and point
`KRASNOKAMEN_CLIENT_BINARY` and `KRASNOKAMEN_SERVER_BINARY` at the clean pins
from that run. The receipt points to the reversal patch, its checkout metadata
(`wt.json`), the target-specific check log and exit, the green release build
log, and the recorded runtime gates. Supply the captured `actions.jsonl` and
the package, PNG screenshots and server logs that the receipt cites.

Promotion checks that the reversal differs only by the fix's production patch,
that the error comes from a reversed line, and that the green release pin
built the same target and package. The packaged executable must hash to the
pin. Promotion matches the recorded launch, decoded PNGs and server events
to the fixed-client run, including a Play session and clean disconnect. For this
build-only defect the server is a fixture: its pinned revision may be an
ancestor of the promoted core revision, not evidence that the new core was
tested. The check consumes the retained evidence without repeating the build
or runtime run. Ordinary client behaviour rows still need their graphical
red/green pair.

### Loader fixes (`loader:<sha>`)

The Loader (`../solaris-loader`, `KRASNOKAMEN_LOADER_ROOT`) is its own repository with its own python
tests, so a fix there has no core ref kind. Such a row records `fix_commit = "loader:<sha>"`, a
`loader:python:<dir>:<module>.<test>` or `loader:gradle:<module>:<class>` ref, and `control_files`: the non-test files of that commit whose
hunks the control reverses. One Loader commit often bundles a Gradle dependency, an agent facade or a
message-shape change another row owns; reversing the build file can stop the test run and reversing
another row's behaviour proves the wrong thing, so the row names the production files its own guard
depends on. Every listed path must be a non-test file the commit changes; a test path, a `docs/` path,
or a file the commit creates or deletes refuses.

Control: the narrowed real pre-image (those files' own hunks, `git apply -R`) is reversed in a
disposable copy of the Loader checkout — a dirty `*.py`, `*.java`, `*.kts`, `*.gradle`, `*.properties`
or `*.toml`, a checkout that does not contain the fix, or a hunk that no longer reverses refuses — and
the loader ref must go **red at an `AssertionError` inside a test file of that copy** (a production
import error or a unittest setup error is unrunnable). The restore runs every ref green in the Loader
checkout. Receipt `control = loader_reversal` with `reversed_files`, the patch digest and the Loader
head. `loader:` refs run in the client tier (`run regressions-client`), never in the ordinary L2 cargo
lane, so the Loader source stays in its own repository. A `loader:gradle:` red counts only when the
JUnit report says `AssertionError` and names the source line (a compile error, a NullPointerException
or a missing report is unrunnable), and it is recorded with the test file and line.

A client-surface row (`area = "client"`, or `repro` in `manual`/`client`) needs rule 3's graphical
proof as well as the reversal: its `harness:` ref is covered by `--client-receipt`, a passed
real-client run whose receipt records that ref's assertion as passing. Neither half substitutes for
the other — a loader fix with no receipt on such a row refuses, and a receipt on a row that is not
client-surface refuses too. Because both halves prove one fix, the receipt must also name the Loader
revision the run saw (`details.named_scenario.repo_revisions`) and that revision must be the Loader
checkout that contains the fix; a receipt from a run against another or an unnamed Loader build
refuses. The promotion records the covered refs and their passing assertion names as
`graphical_assertions` beside the `loader_reversal` control.

### Recording a graphical control later (backfill)

Backfill only missing or `unrunnable` graphical controls for one already `fixed`
client-visible row. This does not promote:

```
python3 -m tools.harness ledger graphical-control <ID> --receipt <result.json> [--dry-run]
python3 -m tools.harness ledger graphical-control <ID> --control-tree <worktree> [--dry-run]
```

- `--control-tree`: use promotion `tree_head` with the fix reversed. The patch
  must apply **forward** and the fingerprint must differ from the candidate's.
  Run only qualifying refs with their own reversed-tree `pin-release` server.
- `--receipt`: supply the failed `result.json` instead. Require a clean client
  pin and the reversed tree's registered release server (`.analysis/ledger-builds/`).
- In both cases match `tree_fingerprint` or receipt `tree.sha256` exactly to
  `control_tree_sha256` (recorded after `apply -R`, before control B resets).
  Without that field re-promote. Require red at the row's `proving_assertions`
  for scenarios or named profile verdict. Never accept green, timeout, launch
  error or unrelated failure.
- Success records red (receipt path and assertion) and appends
  `graphical_control_backfill` in `promotions/<ID>.json`. Leave row status
  and `promotion` unchanged.

### How a red is classified (control A and B, every row)

Panics are captured with their message and source line, keyed by `(crate, test)`, and sorted into
three classes before `valid_red`/`valid_b` are computed:

- **(a) `fixture-failure` — refused.** A confirmed fixture/setup panic: a registry or world-builder
  message (`registry loads`, `invalid map color registry`, `test_registry(`, `fixture_store(`) or a
  `#[track_caller]` `Option/Result::unwrap`/`expect` panic. The registered test body never ran, so the
  red says nothing about the fix.
- **(b) assertion — accepted.** The panicking source line is an `assert!`/`assert_eq!`/`assert_ne!`/
  `debug_assert!`/`panic!(`. A shared helper inside a `*_tests.rs` file counts (for example
  `core_journal_backpressure_tests.rs`), because the row's own test calls it. A line inside an inline
  `#[cfg(test)] mod` of a production file counts too (`settlements/ui_text.rs`'s `assert_ne!`); an
  assert in the production code beside it does not.
- **(c) `unproven-panic` — refused unless observed and named.** For another panic with a recorded
  `path:line`, the row may name that same location in `proving_assertions = { "<ref>" = "path:line" }`.
  A cargo failure without a recorded panic location is refused even if the row names a location:
  a test returning `Err` through `?` has not proved that the named assertion ran.

**Every ref the row claims as proof must be red on the control.** By default that is every ref in
`regression`: one red ref cannot carry a second check that stayed green, and a crashed, timed-out or
otherwise unrunnable run is never red. A row that carries a check which cannot flip (a metadata fence,
an elided client test that passes with and without the fix) names the refs that do prove it with
`proving_refs = ["<ref>", ...]`, must keep them a subset of `regression`, and says in its hunk map why
the others cannot flip (LEDGER-CONTROL-COVERS-ONE-REF).

A test-only row's control B must additionally red **inside a hunk the fix reversed**: the gate reads
the actual reversal diff and maps the observed control line to the candidate. A named
`proving_assertions` location must match that mapped line. The operator beginning on that line may
span a changed line. Both controls require one assertion on the observed source line; another
assertion on that line cannot establish which oracle failed. For Rust, the captured panic column
must also point to the start of that assertion macro, rather than to a failing argument or fixture.
The row still names `path:line`; the column comes from the actual panic output. Missing columns are
refused. A non-ASCII character before the Rust macro on the same line is also refused because its
display width is not reliably determined; put the macro on a separate ASCII-indented line.
`control_a_files` narrows what control A reverses and never what the gate checks: every non-doc path
must be a test file, and `_promotion_errors` refuses a receipt whose `reversed_files` differ from the row's
`control_a_files`.

Patch-mode rows (`fix_commit = "patch:<sha256>"`) are re-audited by reversing their committed
`docs/bugs/fix-patches/<ID>.patch` on the tree being promoted: `ledger promote` and a `--dry-run`
refuse a patch that no longer reverses. `regressions` (L2) only reports that backlog of stale
patch-mode receipts (missing committed patch, or a patch a later commit rewrote): it prints "stale
patch-mode receipts: N, M without patch" and writes the list. A committed patch whose non-test hunks
differ from the row's `fix_commit` digest is an error in both.

## Probing rows before assignment

`python3 -m tools.harness ledger probe <ID...>|--open [--client] [--out PATH]`
runs each row's registered refs (`regression`) on the current tree, once per
distinct ref, and prints one line per row:

- `green`: every ref passed;
- `red [ref: status]`: a ref failed; the row is still broken here;
- `needs-real-client [cargo ref green, ...]`: a harness ref was not run (pass
  `--client` to run it with its tree's existing release pin and drive the real client);
- `unrunnable(reason)`: no registered check, unknown or ignored test, build error,
  or a ref that cannot run.

- Cargo selects only requested packages (`-p <crate>`) and exact non-ignored
  tests. Only nextest `FAIL` is red, never `TIMEOUT`, `ABORT`, `TMPASS` or other
  non-pass statuses. Compare the actual assertion with the symptom.
- `--out` writes per-ref JSON (valid YAML), including server fingerprints
  before/after. A mismatch means `tree_stable: false`, every row `unrunnable`,
  exit 2. Keep observations but do not attribute them to one tree. Fingerprints
  exclude `docs/bugs` and ignored files and cannot rule out transient edits.
- `client:<crate>:<test>` runs in the selected checkout even without `--client`.
  Record and verify client identity separately. `client_run` records the option,
  not proof of graphical execution.
- Classification exits 0 even for red or unrunnable rows. Inspect every ref and
  required client evidence. Probe never edits the ledger or closes rows.

`--client` (and `promote` of a client row) needs the real-client environment of
[real-client gates](../development/real-client-gates.md#3-environment-block):
a pinned client/server pair of the same protocol, the data, resource and asset
roots, and a fresh `XDG_DATA_HOME` whose `krasnokamen-client/` symlinks `facts
assets data resources mojang`; run it through `scene-slot.sh` and `mem-run.sh`.
The tool consumes the tree's registered `pin-release` server, including an
explicit `KRASNOKAMEN_SERVER_BINARY` only when it matches that registration.
Control and restore trees each need their own pin; missing pins fail closed.
A stale `target/debug` client fails with `target protocol mismatch`, a missing
XDG with `missing content file`: both are reported `unrunnable`, never red.

## Block-entity packet privacy

Chunk records and block-entity update packets must expose only the relevant
vanilla update-tag fields, not saved container contents, loot seeds, commands,
bees or unrelated components. Open container menus have their own viewer-scoped
content packets. Decorated pots intentionally withhold their item and loot data
even where vanilla sends it. The `mc-world` wire privacy and registry tests and
the `mc-edge` direct-packet tests cover the fields in their fixtures; they do not
establish exhaustive coverage of every nested value or every real-client path.

## Java parrot probe

The `java-parrot-jukebox` scenario uses the vanilla Java client's local
`isPartyParrot` state to check record start, stop, and leaving the jukebox
radius. Vanilla 26.1.2 uses level events rather than a dancing metadata
accessor; the probe requires the Loader Java-agent observation of that state.
It does not cover hostile-mob sound imitation or the native client.

## Native promotion probes

The `entities` profile includes windowed native-client probes:

- `native-v2-lease-navigation`: in a private operator-built fixture, a 120-second
  native action retains its controller, a cancelled writer is replaced without
  losing the replacement's held input, and navigation starts at a supported edge
  and traverses an open door from an offset pose. Cancellation scheduling is
  nondeterministic; deterministic owner-fence ordering remains a client unit test.

- `native-v2-end-restart`: enter the End on hard difficulty, identify the live
  dragon, switch to peaceful, save and restart, then require the same player,
  End world and dragon UUID. This covers live peaceful-fight persistence, not
  the dead-dragon branch or dragon model parity.
- `native-v2-entity-gallery`: remove a projectile during a mixed live-entity
  tick, then require the other fixture UUIDs and an ordered server response.
  Its negative control must show the original body-slot compaction panic,
  not merely a disconnected client.
- `native-v2-custody-mount-export`: create imported donkey cargo using the
  shipping export/import CLI, withdraw seven diamonds, deposit five emeralds,
  export/import again and assert both mount and player custody.
- `native-v2-p2-optional-pack`: observe a Configuration pack offer, a matching
  decline and Play on one error-free connection, then require playable chat.
- `native-v2-destroyed-chest`: records visible menu closure and custody after
  chest destruction. The MCP refusal to click an already-closed menu is not
  a stale server-packet test; this probe alone cannot close HS-1.
- `native-v2-destroyed-chest-race`: the HS-1 packet race. A second headless client populates the
  Nether so commands run through the shared (multi-world) path. In six rounds per branch the
  extraction or deposit click is issued right behind the destroying command, before the client has
  seen the menu close, with the simulation frozen. Whichever the server handles first, the one
  diamond must remain exactly once (inventory or ground) and the menu must be closed; a branch
  whose click never left the client fails the run. Custody is read from the final inventory and
  ground items, not from a server reply.
- `native-v2-duplicate-login`: a second headless native client of the same offline account
  joins while the first is in Play. The second reaches Play with the same player and exactly
  one diamond, the first leaves Play, and the first client's re-login replaces the second.
- `native-v2-auth-budget`: the shipping `krasnokamen-auth` package behind the native login gate.
  `/register`, and after a reconnect `/login`, run while the server's plugin worker thread shares
  one core with seven CPU hogs (the descheduling of a loaded host), so Argon2 takes several
  times its idle wall time. The plugin's reply must arrive and ordinary chat, refused while
  locked, must then be echoed. The unfixed host retires the plugin and kicks the player.
- `native-v2-corrupt-block-entities`: a jukebox, sculk shrieker and beacon, each alone in its own
  chunk, are saved, exported to Anvil, corrupted by one field in the exported copy, imported
  again and loaded beside the rejoining player. The server must refuse exactly the two
  undecodable chunks (one error naming each record), never panic, keep ticking past the beacon's
  80-tick pass and keep the player's own chunk. The checkpoint after the refusal and the shutdown
  checkpoint must both commit (one error lists every refused chunk), and a restarted server
  refuses the same chunks again. The beacon record is decodable by construction: that fixture is
  the runtime-path control and must not be refused. Crafter, shelf, shulker box and conduit
  records are validated by the importer through their block and never reach the server that way:
  a crafter and an oak shelf, each alone in its own chunk, instead reach it as forged opaque images
  in a tick-WAL batch (`wal_forge.py`) published over a clean shutdown checkpoint, under a foreign
  record id that replay's id-based validator does not check. The next start must refuse exactly
  those two chunks (one error naming each owner), never panic and keep ticking; a hydration owner
  that panics instead kills the tick thread before the server listens, which fails
  `server_starts_over_the_forged_wal_batch`. A conduit record has no such route (replay
  validation and `conduit::validate_loaded` refuse it at start, imports validate it), so
  CONDUIT-RUNTIME-PANIC has no check in this scenario that goes red under its fix.
- `native-v2-corrupt-chunk-near-camera`: known-red repro, not a gate. The same corruption in the
  player's own chunk keeps the native client on its loading screen.
- `native-v2-cursor-close`: pick up exactly three apples, close and reopen both
  ordinary inventory and crafting table, and require an empty received cursor
  before any repair click while retaining exactly three inventory apples.
- `native-v2-banner-placement`: ordinary placement transfers the red-cross /
  blue-stripe banner layers and both patterned/plain custom names into received
  block-entity NBT; the actual patterned and plain banners are captured for review.
- `native-v2-snow-golem-shear`: ordinary shears clear the same golem's received
  pumpkin flag, reveal its face and yield one carved-pumpkin pickup.
- `native-v2-peaceful-removal`: creates a zombie and cow with natural spawning
  disabled, switches to peaceful and checks that the same zombie disappears
  while the same cow remains. A graphical receipt and negative control are
  required before this scenario can support promotion.
- `native-v2-command-score-store`: checks generic damage, main-hand totem and
  custom death protection, writable death/player/total kill counters and a swap,
  stored result/success for give, clear and failed clear, and inventory counts.
  A graphical receipt and negative control are required before promotion.
- `native-v2-happy-ghast-harness`: an ordinary survival harness debit admits the
  graphical player and three independent native peers; a fifth peer is refused.
  Received passenger packets prove distinct seats and independent dismount.
  The public NBT view hides `krasnokamen:` keys, so the refusal is fenced by the
  fourth rider's later dismount in the same ordered passenger stream: no
  passenger event before it may carry a fifth id. The focused native
  checkpoint regression separately checks harness/rider custody on disk.
- `native-v2-mob-metadata-spot`: one frog, strider, camel and sniffer stand in
  frame on a private pad, a small slime is then eaten by the frog; the client
  must stay in play and its log must carry no decode failure (sniffer state is
  accessor 18; frog tongue, strider cold and camel dash are 19).
- `native-v2-p4-identities`: seven named `/damage` identities must reach the
  actual client's damage stream with health loss, followed by a lever-provoked
  warden's sonic attack through a preplaced wall, death screen and respawn. Command cases prove identity
  admission/emission, not freeze, wall-collision or cramming mechanics.
- `native-v2-p4-death-protection`: a held stick with nonempty custom consume
  actions saves the holder at one health, consumes one item, clears a preexisting
  slowness effect and applies authored speed without ordinary totem effects. The full P4 damage
  scenario still includes this check and the separate physical-source probes.
- `native-v2-team-deaths`: two windowed native clients (victim in team `red`,
  peer in team `blue`) read the chat their own client renders for a player
  `/kill` ("was killed", generic_kill rather than out_of_world), a zombie kill
  ("was slain by Zombie", the vanilla translation component rather than plain
  English text) and one death per `deathMessageVisibility` value (`always`,
  `never`, `hideForOtherTeams`, `hideForOwnTeam`); the victim's death screen
  is asserted by class and a retained capture, its message text is not exposed
  by the client observation.
- `native-v2-automation-storage`: the sculk latch section tests ordinary and
  calibrated sensors at multiple distances, including a rejected frequency.
  Comparators face their input: east toward the sensor for frequency readout,
  south toward the cake for calibration. Downward bulbs retain each pulse;
  the perpendicular bulb is a negative geometry control. The fixture supplies
  solid support beneath every component, removes ambient mobs and disables
  natural spawning so unrelated footsteps cannot toggle the latches. First
  bulbs must be unlit before the note is powered. The latch fixture runs
  unfrozen so scheduled comparator updates keep their ordinary timing; the
  preceding sensor probe observes active, then inactive (the ten-tick
  cooldown is asserted by the Rust sculk tests, not sampled by the client).
- `native-v2-map-*`: separate frame waypoint, banner removal/locked
  toggle, inventory clone tracking, pumpkin hiding, terrain shading and Nether
  terrain repros. Read-only receipts reconstruct the graphical viewer's exact
  map packets; screenshots still require review, especially marker visibility.
- `native-v2-input-menus`: physical number/F/Q/Ctrl-Q keys and sub-tick pointer
  edges in survival and creative inventory. Server snapshots check the source,
  reopened destination and survival carried stack. Creative cursors are local:
  captures must show the held stack, then its exact count must survive placement
  and reopening.
- `native-v2-input-pick`: physical middle-click and gameplay F in both modes;
  block/entity picking must not create free items in survival.
- `native-v2-input-camera`: frozen-world teleport and F1 hide/restore, checking
  captured camera and HUD pixels while the local client loop continues.
  `admin-commands` checks frozen/stepped server game time, not a stopped client
  clock: native input and rendering must keep running while the world is frozen.
- `native-v2-input-sand`: `/setblock` airborne sand in a frozen world becomes a
  rendered entity after `/tick step`, and the server holds it between steps:
  `data get entity … Pos` read in successive server ticks must stop changing
  (a server that keeps dropping it never does). The client predicts gravity
  between received position updates, then the sand lands and clears its source.
  Vanilla resends a moved falling block every 20 server ticks even while frozen,
  so the gate runs one tick per second, starts on a received update and steps
  twice in one command: the predicted position must equal vanilla's two-tick
  fall and the drawn pose must lie on that path, below the received one.
  Received, predicted and presented positions are distinct observations; only
  the captured frame and its reviewed pixels prove drawing.
- Axolotl play-dead and potion custom-impact probes are unregistered prototypes;
  they cannot be run from the harness, and `AXOLOTL-PLAY-DEAD` and
  `POTION-CUSTOM-PAYLOAD` stay open.

`MODEL-BANNER-PLACEMENT` covers the banner symptom only. The profiled-head
fixture now exists: `native-placed-head-listed` logs the client in through a
Velocity modern-forwarding stand-in carrying a real Mojang-signed `textures`
property (`tools/harness/fixtures/velocity_*.json`) and asserts the placed head
draws that published skin; the same fixture gives `native-cape` a cape
(`MODEL-OPUS-CAPES`). Both rows' root cause was the edge dropping the admitted
login property before the roster `PlayerInfoUpdate`, fixed on `wt/CapeHead`.
Decorated-pot presentation has a separate string-versus-item-template sherd
mismatch (`MODEL-PLACED-POT-DECORATIONS`).

The shared native wire observer uses the pinned 26.3 packet IDs and vanilla
`ByteBufCodecs.BIT_SET` byte-array masks. Heightmap long arrays are a different
field. KeepAlive is not chunk data.

The operator-only `/debug menu` probe replies privately with one
`KRASNOKAMEN_MENU` JSON line containing the current container ID, carried stack,
and every menu slot. Each nonempty stack reports its item identifier, count and
complete serialized stack data under `components`; an empty stack has a null
item, zero count and null components. The image comes from server-owned menu
and backing storage, not client prediction. If the backing state cannot be
resolved, the command reports an error rather than inventing empty slots.
The craft-drag probes use ordered replies after pointer press, movement, release
and menu close; the crafting result slot is virtual and excluded from custody
totals. The paced Java and native probes also check right-button pickup and
release outside the menu. Screenshots remain necessary for visual review.

Client-tier scenarios run the native client at `KRASNOKAMEN_CLIENT_ROOT` (default:
the sibling `solaris-client` checkout).

A probe's registration or screenshot alone is not acceptance evidence; repeat
timing-variable probes at least three times before `ledger promote`.
An unchanged green pre-fix scene or a capture-only visual comparison is not a
negative control: the scenario must fail at the affected assertion. Written
visual review supplements that machine check; it does not replace it.
