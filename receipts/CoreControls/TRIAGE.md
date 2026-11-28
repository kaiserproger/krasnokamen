# CoreControls — bare-`fix_commit` promotion triage (2026-11-28)

Lane: `CoreControls`, worktree `/run/media/kaiserroman/games/solaris-work/wt/CoreControls`,
base/HEAD `8d91454e704e6e859c26b9048fa5dc9ac01e5fec`, tree clean (no tracked or untracked changes
inside the tree while the runs were made; the run logs live outside the tree and are copied under
`receipts/CoreControls/raw/` only after the last run).

Scope: every `status = "open"` row whose `fix_commit` is a bare core commit sha (no
`patch:`/`client:`/`client-test:`/`loader:` prefix). Found **19**, not 18 — the same 19 that
`receipts/D155/OPEN-QUEUE.md` lists under "Core fix reference recorded — 19"; the row set is
`python3 -m tools.harness ledger list` filtered by `status=open` and a prefix-free `fix_commit`.

Command form for every row (no live promotion was run; `--dry-run` writes nothing):

```
cd /run/media/kaiserroman/games/solaris-work/wt/CoreControls
/run/media/kaiserroman/games/solaris-work/solaris/tools/dev/mem-run.sh -m 12G \
  python3 -m tools.harness ledger promote <ID> --dry-run
```

## Verdicts — one line per row

| row | area | repro | fix_commit | verdict | detail |
|---|---|---|---|---|---|
| `HARNESS-ENTITY-RELATIVE-CHECK-PASSES-UNDECLARED-ARG` | harness | source | `0418474f2288ad2b2b44edda60d8886329622a58` | **PROMOTABLE** | `[ledger] dry-run ok (nothing written)`; control red at `tools/harness/test_scene_shot.py:1595` `AssertionError` with `scene_shot_checks.py` reversed, restore green, test guard 19618/19618 |
| `ENTITY-READ-ROW-248-BYTES-COPIED-PER-ENTITY-TICK` | gameplay | source | `c393b924068f4211e75f8198a295b5d1058c47d3` | refuses: fix no longer reverses | `fix no longer reverses on the candidate; use patch: mode`; first failures `crates/mc-physics/src/lib.rs:1805`, `crates/mc-core/src/world.rs:164`, `crates/mc-core/src/tick/entity_phase/prepare.rs:54` |
| `PERF-RECEIPT-HAS-NO-CLIENT-OBSERVED-TICK-ARRIVAL` | harness | source | `2941bc91f` | refuses: fix no longer reverses | `…use patch: mode`; first failures `tools/coreperf/profiles.py:1344`, `crates/mc-test-harness/src/bin/player_scale_bots.rs:2021`, `crates/mc-edge/src/server/registry.rs:10`, `pump.rs:284` |
| `HARNESS-REGRESSIONS-CLIENT-REBUILDS` | harness | source | `a39164dc9` | refuses: fix no longer reverses | `…use patch: mode`; first failures `tools/harness/runtime.py:909`, `regressions.py:8`, `profiles.py:1291`, `loader.py:90`, `__main__.py:532` |
| `TEST-NATIVE-HEALTH` | harness | cargo | `ef67d139e` | refuses: fix no longer reverses | `…use patch: mode`; first failures `tools/harness/wire.py:565`, `regressions.py:69`, `java_matrix_client.py:81`, `backends/protocol_matrix.py:20` |
| `SETTLEMENT-UNBOUND-PROJECT-BLOCKS-PLANNER` | gameplay | cargo | `3d1242d2989f6b5e36831dac1babfa077f0c15bc` | refuses: fix no longer reverses | `…use patch: mode`; first failure `crates/mc-core/src/settlements/construction.rs:2092` (that file was rebased through the D145 merge `5d9bc8811`; the fix body is present in HEAD at `construction.rs:2171/2365/2376`) |
| `TIME-LEGACY-FROZEN-CLOCK-CONVERSION` | gameplay | command | `251276077` | refuses: fix no longer reverses | `…use patch: mode`; first failures `crates/mc-world-tools/src/game_clock_upgrade.rs:1`, `crates/mc-edge/src/operator_cli.rs:360`, `crates/mc-core/src/weather.rs:37`, `native_checkpoint/game_clock_upgrade.rs:1` |
| `APPEND-HALT-TEST-ORDERS-WITH-SLEEP` | harness | cargo | `de1a323b435c304dc84450fc2f48b8133bb8f9cf` | refuses: no non-test hunks | `fix commit de1a323b435c… has no non-test hunks to reverse`; the commit changes only `crates/mc-core/src/native_checkpoint_crash_tests.rs` |
| `HARNESS-ADMIN-TEST-TEMP-DIR-LEAK` | harness | cargo | `abc5fd559` | refuses: no non-test hunks | `fix commit abc5fd559 has no non-test hunks to reverse`; the commit changes only `crates/mc-edge/src/admin_tests.rs` |
| `HARNESS-CIV-GATE-OBSERVER-WAIT-HANGS` | harness | client | `0236b9e2e0af68c8b2996832e0f879c2b6c9fcf7` | refuses: real-client receipt needed | `client-surface row needs a passed real-client receipt (--client-receipt <result.json>)` (has `harness:civilization-seed-qa:all`) |
| `PLACE-001` | gameplay | manual | `35308579c9` | refuses: real-client receipt needed | same refusal (has `harness:entities:native-v2-ledger-spawn-protection`) |
| `SVC-BRIDGE` | gameplay | manual | `20bfb62a` | refuses: real-client receipt needed | same refusal (has three `harness:screens-voice-qa:*` refs) |
| `HARNESS-CIV-GATE-HOUSE-DOOR-UNLOADED` | harness | client | `aa2afc8142c2064c4261f2621ada4c628f38f2a4` | refuses: real-client receipt needed | same refusal (has `harness:civilization-seed-qa:new_house`) |
| `CIV-IRON-CAPTURE-OUTPUT-COLLECTED` | harness | client | `d7f98cd4` | refuses: real-client receipt needed | same refusal (has `harness:civilization-seed-qa:iron_smelted`) |
| `HARNESS-DAMAGE-GATE-FIXTURE-SELF-KILL` | harness | client | `b6e946c1` | refuses: real-client receipt needed | same refusal (has `harness:entities:native-v2-p4-damage`) |
| `HARNESS-CIV-GATE-BIRTH-CAPTURE-HITS-THE-WALL` | harness | client | `2c222924e8d542b02e5ec3f2242dc03b9757c312` | refuses: real-client receipt needed | same refusal (has `harness:civilization-seed-qa:births`) |
| `HARNESS-JAVA-MATRIX-FOREIGN-PORT-AUTH-ACK` | harness | client | `ef508fc78` | refuses: client-surface row shape | `client-surface row has no real-client harness ref`: `repro = "client"` forces a real-client surface, but all three refs are `python:` |
| `HARNESS-VOICE-RECONNECT-CAPABILITY-REGISTRATION` | harness | client | `0857a48c5` | refuses: client-surface row shape | same refusal (single `python:` ref) |
| `HARNESS-JAVA-MATRIX-26-1-2-EVENTS-NONE-ADAPTER-TYPEERROR` | harness | client | `e99902e71` | refuses: client-surface row shape | same refusal (three `python:` refs) |

Counts: **1 promotable**, **6 fix no longer reverses**, **2 no non-test hunks**, **7 real-client
receipt needed**, **3 client-surface row shape**, 0 named-ref-missing, 0 other = 19.

No row was refused because "a named ref no longer exists": every `regression` ref parses and every
`fix_commit` resolves to a commit that is an ancestor of HEAD
(`git rev-parse --verify <sha>^{commit}`, `git merge-base --is-ancestor <sha> HEAD` → 0 for all 19).

## Promotable row: exact command Main should run

No `--fix-patch` is needed (bare commit mode; the commit's non-test hunks reverse cleanly on
`8d91454e7`).

```
cd /run/media/kaiserroman/games/solaris-work/solaris
/run/media/kaiserroman/games/solaris-work/solaris/tools/dev/mem-run.sh -m 12G \
  python3 -m tools.harness ledger promote HARNESS-ENTITY-RELATIVE-CHECK-PASSES-UNDECLARED-ARG
```

Dry-run receipt: `.analysis/validation/20261128T164428-ledger-promote-ew7mcbym/promote.json`
(`verdict: "promoted"`, `control_tree: "head"`, `reversed_files:
["tools/harness/backends/scene_shot_checks.py"]`, `kept_test_files: ["tools/harness/test_scene_shot.py"]`,
`test_guard.verdict: "pass"`). Negative control:
`python:tools.harness.test_scene_shot:EntityRelativeTrajectoryTests.test_trajectory_filters_the_reply_without_passing_entity_type`
= `red`, `AssertionError` at `test_scene_shot.py:1595`
(`'entity_type' unexpectedly found in {'radius': 16, 'entity_type': 'minecraft:armor_stand', 'limit': 16}`);
restore = `green`. Promote it before other commits touch `scene_shot_checks.py`, or regenerate its
control in `patch:` mode if the 1.2 KB hunk context drifts first.

## Class notes (what each refusal means, and who owns the next step)

- **fix no longer reverses (6).** The recorded sha's non-test hunks no longer apply to HEAD because
  the files moved on after the fix landed — several were rebased through D145 merges, and the fix
  content is still present in HEAD (`&ReadRow` at `tick/entity_phase/step.rs:50`;
  `client_tick_arrival` at `tools/coreperf/profiles.py:1646`; `HealthInterval` at
  `tools/harness/backends/native_matrix.py:212`; `_release_server` at `tools/harness/regressions.py:510`;
  `UNBOUND_PROJECT_TICKS`/`settlement_unbound_project_withdrawn` at
  `settlements/construction.rs:2171/2365/2376`; the TIME-LEGACY modules
  `native_checkpoint/game_clock_upgrade.rs` and `mc-world-tools/src/game_clock_upgrade.rs` with
  `convert_images`/`normalize_villager`). They can only be promoted in `patch:` mode with a
  regenerated patch of the exact candidate — the PatchRefresh lane's job, and D154 records that
  `PERF-RECEIPT-HAS-NO-CLIENT-OBSERVED-TICK-ARRIVAL`, `HARNESS-REGRESSIONS-CLIENT-REBUILDS` and
  `TEST-NATIVE-HEALTH` additionally had their earlier patches withdrawn as not-a-control. Reversing
  the whole commit is not a runnable control for `TIME-LEGACY-FROZEN-CLOCK-CONVERSION` (the module
  has no pre-image; see the row's own `repro_check`) and `ENTITY-READ-ROW-248-…` (the only
  discriminating ref is a `fn(&ReadRow, …)` type assertion, so the reversal fails to compile instead
  of going red).
- **no non-test hunks (2).** `APPEND-HALT-TEST-ORDERS-WITH-SLEEP` and
  `HARNESS-ADMIN-TEST-TEMP-DIR-LEAK` are test-only fixes with no production hunk, so bare-commit
  reversal has nothing to reverse. They need the `test_only_fix` row shape (committed defect patch +
  `control_b_sha256` + `control_a_files`), exactly like `TEST-BASELINE-RANDOM-SAMPLER` etc.; that is
  a row edit and was out of this lane.
- **real-client receipt needed (7).** Valid client-surface rows (`repro` manual/client, graphical
  `harness:*` ref present): the promotion needs a passed `result.json` of the pre-fix client
  (`--client-receipt`), which needs a client pin and a real-client run — not this lane.
- **client-surface row shape (3).** `HARNESS-JAVA-MATRIX-FOREIGN-PORT-AUTH-ACK`,
  `HARNESS-VOICE-RECONNECT-CAPABILITY-REGISTRATION`, `HARNESS-JAVA-MATRIX-26-1-2-EVENTS-NONE-ADAPTER-TYPEERROR`
  are harness/python-unit fixes marked `repro = "client"`, so `needs_real_client` demands a graphical
  ref they do not have; the promotion refuses before touching any worktree. Main's decision: either
  their repro is really `source` (then they promote as normal bare-commit rows) or they need a
  graphical ref plus receipt.

## Evidence

Raw `ledger promote --dry-run` output: `receipts/CoreControls/raw/<ID>.log` (19 logs; each ends with
`EXIT=<n>`). Every `[ledger] refused:` line above is copied verbatim from its log; every
`[ledger] artifact=` line in the logs names the run directory under this worktree's
`.analysis/validation/`.

Two rows (`SETTLEMENT-UNBOUND-PROJECT-BLOCKS-PLANNER`, `HARNESS-ENTITY-RELATIVE-CHECK-PASSES-UNDECLARED-ARG`)
were first run with the log file open inside the worktree, which correctly tripped
`the candidate worktree does not reproduce the tree being promoted` because the log grew between the
fingerprint and the materialization; both were rerun with the log outside the tree and the logs above
are those reruns.
