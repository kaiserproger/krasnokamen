# Worktrees, patches and integration

[Git authorization](../RULES.md#commits-reviews-and-publication): Main alone
updates shared `main` and public refs. Workers may commit only when authorized,
on their own branch. Preserve unrelated edits. [Work root](README.md#conventions-on-these-pages).

## Creating a worktree

```sh
<work>/solaris/tools/dev/wt-new <Name> <base-commit> [--repo core|client|loader|plugins]
<work>/solaris/tools/dev/wt-done <Name>   # only when authorized; run outside it
```

Keep source trees directly under `<work>/wt/` on the shared work disk,
including baselines and controls. Put run outputs under `<work>/receipts/<Name>/`
or the assigned tree's `.analysis/`. Never nest checkouts in run output.

Each executor [removes its own finished runs](heavy-commands-and-memory.md#disk)
as consumers finish, before handing back the tree. This includes failed and
control worlds. Return the source, compact results and any exact path still
needed, with its consumer. Do not archive a whole validation directory.

After integration and release by all users, the operator retires the tree
with `wt-done` from outside it. Preserve unique changes and the base needed
to apply them. If a consumer remains or proof is incomplete, retain the
tree. A historical path alone is not an active dependency. Never bypass
the removal tool's safeguards.

Use absolute worktree paths in every command and file tool. Shell `cd` does
not retarget file tools. Put this in every brief, including child briefs.
Check successful relative edits in transcripts for suspected [clobbers](../PITFALLS.md#the-owner-host).

- Load `. <work>/wt/<Name>/.wt-env` for private Gradle/XDG state and receipt
  paths. Use a real `data/vanilla` with `data/minecraft/advancement/`
  (`tools/extract-vanilla-data.sh`). Hard links share bytes: replace files,
  never edit in place. Gates use immutable pins, not pooled build outputs.
- Harness sibling discovery (`tools/harness/runtime.py::sibling_root`,
  `regression.sh`, `prepare-real-client-scenario.sh`) uses the common Git
  directory, not the worktree parent. Override only for another checkout:
  `KRASNOKAMEN_LOADER_ROOT`, `KRASNOKAMEN_CLIENT_ROOT` or
  `KRASNOKAMEN_DEFAULT_PLUGINS_ROOT`.
- Before authorized removal inventory and prove restoration of retained
  untracked bytes, modes and symlink targets. `git apply --check` proves only
  applicability. Keep ignored and Mojang payloads outside Git objects, even
  temporary ones. No `git add -A` shortcut. See [archive and refusal rules](../../tools/dev/README.md#worktree-and-release-pin-tools-owner-host);
  `wt-gc` is read-only, not deletion authority.

## When nothing may be committed

| Situation | Procedure |
|---|---|
| Seed from dirty Main | `wt-new`, then copy only audited source allowlist **and deletions**; record dirty baseline/diff. If staging a baseline, stage explicit source paths only. Never include archives, ignored content, tool state, alternate targets or `.analysis` (including nested SDK copies); `wt-new` handles vanilla separately |
| Deliver | Generate with `git diff`, never concatenate (missing trailing newline can glue the next `diff --git`). Confirm header count equals claimed files, `git apply --check`, preserve patch in receipts, apply, then `cargo fmt --all`; detect stray `diff --git a/` text afterwards |
| Layered patches | Strict chain: N applies to Main + 1..N−1. Never hand-drop “duplicates”: this previously removed earlier hunks |
| Main moved | Three-way per file: `git merge-file -L main -L base -L <slice> <main-file> <base-file> <wt-file>` (base from `git -C <wt> show :<path>` when that index still holds the seeded baseline). Field lists/appended tests may be additive; exhaustive matches, destructures and tuples need semantic merging. `git apply` fails on an untracked Main file: “does not exist in index” |
| Long-lived slice | Rebase into a freshly seeded worktree before final merge; run `cargo fmt --all` in the old tree first, not during another worker's edits |
| Shared contract | Main migrates new call sites at integration; never push a slice's contract onto sibling workers |

## Keeping the shared tree compilable

- Isolate unfinished work. Deliver a compiling frozen checkpoint or label
  the patch unverified. No placeholders. Build/check proves its own tree;
  `KRASNOKAMEN_SERVER_BINARY=<frozen>` and matching client environment prove
  [only the declared pin](../AGENT_TOOLING.md#harness-entrypoint).
- Attribute errors by file, mtimes and transcripts. Back up affected files.
  Restore clobbered dirty data only from a pre-incident checksum match in at
  least two untouched worktrees, never HEAD or offender scratch.
  Dry-run with `patch --dry-run -p1 -F0`.

## Integrating a branch into `main`

1. Recheck affected callers when integration changes their inputs. Reuse
   matching focused results for independent changes. For a failure, list merges
   with `git log --oneline --first-parent <base>..<tip>`. Bisect in scratch
   (`git checkout --detach <merge>`, later compile fixes via `cherry-pick -n`).
   Compare the same failing subset on Main; distinguish baseline failures,
   proven stale fixtures and regressions. Fix tests or code accordingly.
   Use harness failure lists; include Clippy expectations, code-health anchors
   and owner-guarded inline tests.
2. Before Main's critical commit, require independent review of the exact
   base, candidate and diff **including integration changes**. Missing coverage
   blocks approval, not reachable checks or labeled uncommitted pins.
3. Freeze compatible changes. Main runs **one integrated L2** (`correctness`)
   via the runner. Keep each row's focused checks, original repro, fix-only
   inverse and required client/review evidence. Reuse only matching tree,
   inputs, environment and scope.
4. Inspect commands, exits, counts and logs in [result.json](../AGENT_TOOLING.md#evidence-boundaries).
   Preserve inner status (`...; rc=$?; ...; exit $rc`). After a relevant fix
   rerun failed scope then the required combined gate, not unchanged greens.
5. Back up diff and untracked bytes in `<work>/backups/`. Set aside only
   overlapping files, `git merge --ff-only <branch>`, restore and inspect for
   conflict markers. Tags/releases still require explicit owner authorization.

## Freezing one acceptance identity

1. Announce freeze for release/perf/QA; no new patches. Unproven work goes to
   next round, pending edits to each owner's `pending.patch`. Siblings freeze
   only if explicitly included.
2. Call Main's `tools/dev/pin-release <tree>` (`--client` for native;
   `--no-incremental` for performance). Keep sources fixed through capture.
   Follow the [pin contract](../../tools/dev/README.md#worktree-and-release-pin-tools-owner-host).
   WIT changes also require `../solaris-default-plugins/tools/build_standard_pack.py`.
3. Announce path, SHA and manifest for all gates. Never relabel preflight
   as final. The server is `mc-edge`'s `krasnokamen` ([P8](../../DECISIONS.md#product)).
   Follow the [release procedure](release-and-tags.md).

## Background jobs

Cancel looping jobs through the parent (`proc://<job>/kill`), not child runners.
Use named services/async jobs with explicit deadlines; consume completion once,
never poll. [Resource policy](heavy-commands-and-memory.md) owns admission.
