# Local development tools

Linux development tools, not production deployment. Use Main's absolute
`<work>/solaris/tools/dev/` paths in every checkout. [Work root](../../docs/development/README.md#conventions-on-these-pages).

| Tool | Use |
|---|---|
| `mem-run.sh` | Heavy Cargo, harness and Gradle work. Read [admission, modes and cancellation](../../docs/development/heavy-commands-and-memory.md#how-toolsdevmem-runsh-works-current-since-2026-10-28) and [compiler cache rules](../../docs/development/heavy-commands-and-memory.md#oom-and-killed-commands). `-p` serializes profiling; `-x` needs a scheduled window. No separate GO. |
| `scene-slot.sh` | Run **before** `mem-run.sh` for graphics. Both use `slot-lock.py` to wait on all eligible locks at once and take the first free. Holders and waiters are recorded. |
| `heavy-watchdog.py` | Shared Cargo jobserver and memory-pressure freeze/thaw; started by the runner. `mem-run-guard.py` keeps locks until the command's scope is empty and cleans remaining descendants. |
| `reserve-cpus <cpu-list> -- <command>` | One reservation in `/tmp/solaris-mem-slots/reserved-cpus` for the command's lifetime (`taskset` syntax). New scopes exclude these CPUs from their pool except `-x` or `KRASNOKAMEN_RESERVED_CPUS=use`. Existing scopes keep placement. If the reservation covers the entire pool the runner reports it and keeps the pool. |
| `task-claim`, `task-release`, `fleet-status` | [Leases and check-ins](../../docs/development/agent-fleet.md#claims-and-fleet-status) |
| `instrumentation-guard.py -- COMMAND ...` | Trusted instrumentation under the runner and Landlock. Writes confined to a private `/dev/shm` directory; retain it for inspection. |
| `wt-new`, `wt-done`, `wt-gc`, `pin-release`, `in-use`, `slot-gc`, `main-guard` | [Worktrees, pins and safe cleanup](#worktree-and-release-pin-tools-owner-host) |
| `bytecheck*` | Deterministic and real-image comparisons ([CoreUnload byte oracle](../../docs/architecture/persistence.md#coreunload-byte-oracle)) |
| `test-server/`, `winqa/` | [Public test server tools](test-server/README.md) · [Windows noVNC driver](winqa/RECIPE.md) |

## Fleet timing storage

Claims live in `<work>/fleet/claims/`. Claim, takeover and expired renewal
start a fresh generation even for the same agent. `fleet-status --task <task-id>`
shows only that generation (including released claims) and gives legacy live
claims an identity without rewriting them. Older generations remain in
`<work>/fleet/claims.log`. Expiry uses same-boot Linux `CLOCK_BOOTTIME`, wall
time for legacy or post-reboot ownership.

`task-claim ... --check-in <event> --lease <id> --session <id> --seq <n>`
validates owner, generation, sequence and clock under `claims/.lock`, then
appends to that log. Replaying the last identical edge does nothing; conflicting
replay leaves attribution incomplete. Stale, out-of-order or startless terminal
events are refused. Torn rows survive but cannot close an interval.

Reports use same-boot monotonic edges and separate gaps. A restart within the
same boot and renewal epoch cannot extend the observation cutoff, even if
originally wall-based. Renewal may allow a new observation, never extend one.
Test: `python3 tools/dev/test_task_claim.py`.

## Fresh machine setup

- Keep executable modes. Install the [toolchain](../../CONTRIBUTING.md#prerequisites),
  Bash, Python 3, Git, rsync and util-linux (`flock`, `taskset`, `lscpu`).
  Instrumentation needs Landlock ABI ≥3. For components use
  `cargo install cargo-component --version 0.21.1 --locked`.
- Use delegated cgroup v2 and systemd user services. Share writable
  `/tmp/solaris-mem-slots` for locks, FIFOs, registrations and peak history.
  The target pool defaults to `<work>/targets/` (`KRASNOKAMEN_SLOT_TARGETS`
  overrides). Explicit `CARGO_TARGET_DIR` still obeys pool locks.
- The first invocation starts transient `solaris-heavy-watchdog.service`.
  Check cgroup access and the scope receipt. If the watchdog cannot start,
  ordinary runs warn; `-x` refuses.

## Worktree and release-pin tools (owner host)

`wtlib.py` anchors tools at `<work>` using the core Git common directory.
Main checkouts are not disposable worktrees. Follow [worktree and patch rules](../../docs/development/worktrees-and-integration.md).

### `wt-new <Name> [base] [--repo core|client|loader|plugins]`

Creates `<work>/wt/<Name>` on `wt/<Name>` from `base` (default: selected
repo's HEAD; default repo: `core`).
Records repo, branch and base in `<work>/receipts/<Name>/wt.json`. Refuses
invalid names, missing repo/commit, an existing name under `wt/`, `targets/`
or `wt-home/`, that branch in any repo, or an existing `final.patch`.
Setup failure cleans up the new worktree.

- Load `. <worktree>/.wt-env` (excluded in shared `.git/info/exclude`).
  It sets `WT_NAME`, `WT_REPO`, `WT_BASE`, `WT_RECEIPTS`, `GRADLE_USER_HOME`
  and `XDG_{CONFIG,CACHE,DATA,STATE}_HOME` under `<work>/wt-home/<Name>`.
  Gradle and client data start empty. The runner chooses `CARGO_TARGET_DIR`.
- Core requires a real `data/vanilla` directory. `cp -al` shares bytes for
  `data/vanilla*` caches, including older releases and protocol steps.
  **Replace files, never edit in place.** Top-level links are reproduced;
  the harness rejects sidecar symlinks. Check any warnings.
- Output includes absolute paths, the `mem-run.sh -m 6G <command>` prefix
  and Main's claim and release commands.

### `wt-done <Name> [--drop-untracked] [--drop-ignored] [--force "<reason>"]`

**Destructive.** Run from outside an authorized, registered, unlocked linked
worktree under `<work>/wt/`. First verify restoration of retained files,
modes, symlinks and untracked bytes, including data outside the archive.
See [retention rules](../../docs/development/heavy-commands-and-memory.md#disk).

1. The base is `wt.json`'s commit, else the reported merge-base with `main`.
   A separate index captures committed, staged, unstaged and non-ignored
   untracked work. Missing base, unreadable/unindexable files or more than
   100 MiB of included untracked files block removal.
2. `final.patch` is a binary-safe full-index diff without renames (`a/`, `b/`).
   The tool applies it with `git apply --binary` to a temporary checkout of
   the base and requires tree equality. Failure leaves no verified patch.
   `<work>/receipts/<Name>/` retains it, `final.patch.sha256`, `final.json`
   (base/head/tree/hashes/counts) and `final.commits.txt` (commit messages).
3. Ignored `.analysis/` run data (worlds, WAL, stores, crash copies) blocks
   removal even with `--drop-ignored`. Preserve it elsewhere first. Regular
   files in `wt-done`'s `EVIDENCE_EXT` (reports, logs, patches, screenshots,
   repro drivers) go to `analysis/<path>` in receipts. Other `.analysis/`
   files and links are not archived. Reproducible targets, builds, Gradle,
   Python caches, vanilla data and `.wt-env` are discarded.
4. Unknown ignored files block removal unless `--drop-ignored` discards them.
   `--drop-untracked` omits and discards non-ignored untracked files.
   `final.dropped-ignored.txt` and `final.dropped-untracked.txt` record names,
   **not bytes**. Another owner's [mark](#in-use-registry-in-use-addremovelist)
   blocks removal unless `--force "<reason>"` logs the override.
5. After verification, unique commits stay on their branch or detached
   `refs/archive/wt/<Name>`. The tool removes the worktree, named target and
   home, clears marks and deletes `wt/<Name>` only without unique commits.

### `wt-gc [--days 7]`

Read-only across the four repos. Reports linked worktree age (latest dirty
mtime, unmerged commit or HEAD reflog), dirt, commits outside `main`, target
and home sizes, plus pin age and size. `STALE` and a suggested `wt-done`
command are not deletion permission.

### `pin-release <worktree|repo-root> [--client|--bots|--core-tests] [--target <Rust-triple>] [--no-incremental]`

Build or reuse one frozen executable. Stdout is exactly one `NAME=<path>`
line; diagnostics go to stderr. Check success before exporting the result.

| Option | Executable | Name |
|---|---|---|
| Default | `mc-edge`'s `krasnokamen` | `KRASNOKAMEN_SERVER_BINARY` |
| `--client` | `krasnokamen-client` | `KRASNOKAMEN_CLIENT_BINARY` |
| `--bots` | `player-scale-bots` (bench `--bots-bin`) | `KRASNOKAMEN_BOTS_BINARY` |
| `--core-tests` | release `mc-core` lib test binary | `KRASNOKAMEN_CORE_TESTS_BINARY` |

- Default target: `rustc -vV` host. Install cross compilers and targets first
  (`--target x86_64-pc-windows-gnu` keeps `.exe`). Native and explicit target
  layouts differ. The tool clears inherited `CARGO_TARGET_DIR` and
  `CARGO_BUILD_TARGET` and refuses foreign artifacts as native.
- Default incremental is on. Performance requires `--no-incremental`:
  `tools.bench`, `tools.coreperf` (profiles, compare, capacity ladder),
  catalog-load and Spain reject incremental pins. Preserve the manifest;
  ladder and harness profiles require it. Functional gates including the
  native-scale canary accept either.
- Main's runner uses `-m 6G env CARGO_INCREMENTAL=<1|0> cargo build --release --locked`
  for the selected package and binary. Core tests use `-m 12G` and
  `cargo test --release --locked --no-run -p mc-core --lib`. Run frozen
  workloads such as `core::checkpoint_cost_bench::checkpoint_cost_ladder`
  from that pin in an authorized `-x` window, not by recompiling.
- A per-pin lock serializes requests. Pool and use locks cover one build,
  Cargo JSON artifact capture, SHA-256 and final source check. Wrong repo,
  failed build, missing or out-of-slot artifact or changing source refuses
  publication. New directories are renamed atomically; pins never overwrite
  existing files. Core test executables may be hard-linked.

**Identity and reuse**

- `<work>/pins/<sha12>[-<diff8>]-<kind>-<target>[-incr]/manifest.json`
  records repo, source, HEAD, `diff_sha256` (includes untracked non-ignored
  files), dirty state, untracked count, kind, target, incremental flag,
  binary path and SHA-256, build command/time, `build_tree`, `inputs_sha256`
  and `env_deps`. Absent incremental flag means full build.
- Match the **whole working state**, not just build inputs. A changed HEAD,
  diff, repo, kind, target, incremental mode, compiler, config, environment
  or binary digest cannot be relabeled. Missing provenance, input digest
  or environment map, a damaged existing pin or unverifiable `reused_from`
  is an error, never an automatic rebuild. Keep the source manifest for
  any reused binary (hard link or copy). Bots and core tests embed paths:
  retain the original `build_tree`, including `data/vanilla/reports` for bots.
- The digest includes `rustc -vV`, target, kind, incremental mode, codegen
  variables (`BUILD_ENV` minus `BUILD_ENV_IGNORED`) and existing external
  `.cargo/config.toml` or `.cargo/config` paths and bytes in ancestors and
  `CARGO_HOME`. `env_deps` matches Cargo's `rerun-if-env-changed` and
  dep-info `env-dep` values including unset (`null`). Stale slot names
  can reduce reuse, never authorize different values.
- Update `INPUT_PATHS` or `CLIENT_INPUT_PATHS` with new embedded inputs.
  Both include Cargo manifests, lock, `.cargo/` and `rust-toolchain.toml`.
  Core also covers `crates/`, `sdk/`, `tools/extract-block-{map-colors,light,mining,explosion}`
  and `tools/VanillaWorldgenOracle.java`; client covers `src/`, `launcher/`,
  `paths/`, `vendor/`, `build.rs` and `assets/`. Ignored files are not inputs.
- Only server pins register in
  `<candidate>/.analysis/ledger-builds/<binary sha256>-<head>-<ledger diff sha256>.json`
  with `sha256`, `tree.head` and `tree.sha256`. This uses the built tree's
  `tools/harness/ledger.py` `tree_fingerprint()`, **not** the pin diff.
  When pinning a control, set `KRASNOKAMEN_LEDGER_ROOT` to the promotion
  candidate. The caller's pin is marked in use.

### In-use registry: `in-use add|remove|list`

`<work>/receipts/.in-use.jsonl` is append-only. Fold by path and owner;
marks have `{path, owner, kind, since}`. `wt-new` marks its `worktree`;
`pin-release` marks the `pin` for the requesting tree.

- `in-use add <path> --owner <name> --kind client_root|loader_root|receipt_binary`
  protects a dependency. Release with `in-use remove <path> --owner <name>`.
  Inspect with `in-use list [--json]`.
- `wt-gc` shows `IN-USE`. `wt-done` checks other owners' marks on the
  worktree and paths inside it. `slot-gc` ignores marks: slots are caches.

### `slot-gc [--delete] [-v] [slot...]`

Dry run by default. Use `-v` and compare `removed tree` lines with
`git worktree list` in all four repos before the first `--delete`.
See [disk order and runner thresholds](../../docs/development/heavy-commands-and-memory.md#disk).

- **Dead units:** remove `deps/<stem>.d` and matching outputs only if at
  least one absolute input is in a removed worktree or `/tmp` tree and the
  rest are in removed trees or the pool. Keep unknown, registry, toolchain
  and live inputs. No profile-level binaries here.
- **Incremental:** require a full matching dep-info stem, a removed root
  source in the cache and no live tree mention. Also remove superseded
  finalized sessions and locks, keeping the newest base-36 timestamp,
  `-working` and rustc-locked sessions.
- **Rotation:** below `--min-free-gb` + 10 GiB (default 290 + 10), take
  idle slots least recently used first by fingerprint or lock mtime.
  Evict incremental directories, then remaining contents except `tmp/`
  if needed, including live-tree caches and profile binaries. `--no-rotate`
  disables this. `--incremental-only` moves to the next slot after incremental
  eviction. Raise `--min-free-gb <target>` for on-demand reclamation.
- **Locks:** deletion needs exclusive `/tmp/solaris-mem-slots/<l>` and
  `<l>.use` locks. Busy slots are reported and skipped. Each pooled runner
  command holds shared use, including explicit targets and inner pin builds.
  GC rechecks `CARGO_TARGET_DIR` users under lock. Bare Cargo starting after
  that scan is unprotected. Dry runs probe locks only.

### `main-guard [--baseline]`

Main runs `main-guard --baseline` at a checkpoint to hash modified and
untracked non-ignored files in `crates/`, `sdk/`, `tools/harness/backends/`
under `<work>/solaris`. Baseline: `<work>/receipts/.main-guard-baseline.json`.
Plain `main-guard` reads without optional Git locks. It prints `NEW` (newly
dirty), `CHANGED` (different bytes) or `GONE` (clean now), with paths;
exit 1 for `NEW` or `CHANGED`.

Tests: `python3 tools/dev/test_slot_gc.py`, `python3 tools/dev/test_slot_select.py`, `python3 tools/dev/test_registry.py`, `python3 tools/dev/test_scene_slot.py`, `python3 tools/dev/test_build_tokens.py` and `python3 tools/dev/test_task_claim.py`.

## Rebrand codemod (temporary)

<!-- rebrand:keep-begin -->
`rebrand.py <repo-root> [--check]` applies the Solaris -> Krasnokamen name contract (owner decision
2026-11-12) to the tracked text files of one repository and renames the files and directories whose
names contain the old name. It is deterministic and idempotent, reads only `git ls-files` and its own
rules, and does not commit or run rustfmt.

- Contract: `Solaris`/`SOLARIS`/`solaris` become `Krasnokamen`/`KRASNOKAMEN`/`krasnokamen` in every
  identifier, namespace, channel, env var and path segment; the binary `solaris-v2` becomes
  `krasnokamen`; the WIT package `solaris:plugin@0.8.0` becomes `krasnokamen:plugin@0.9.0`; the
  fixed offline usernames `Solaris{Primary,Secondary,Client,Mcp,Loader}` become `Krasno...` (the
  16-character limit).
- Kept as they are (`PROTECTED` in the script): the work root `solaris-work` and the checkout
  directories used as host paths, `/tmp` and `/var/tmp` names, systemd unit and slice names, the test
  VPS paths and users, brand assets. History is not rewritten: past release notes, `docs/evidence/`,
  `docs/archive/`, promoted ledger rows, ledger `title`/`source` lines, ADR `**Status:**` lines and
  `rebrand:keep-begin/keep-end` blocks. The root README and brand assets belong to the brand slice.
- `--check` lists every remaining occurrence by class (host path or protected literal, history,
  brand slice, binary file). Any `UNEXPECTED` line is a miss; the exit code is 1 then.
- After a run, format Rust (`cargo fmt --all`; `cargo fmt --all` in `sdk/rust` too): longer names
  move rustfmt line breaks. Not covered by the script and fixed by hand in separate commits: Cargo
  package names and lock files, the plugin API version constant, binary fixtures (client bundle zips
  embed the artifact index name), regenerated docs.

Branch migration (a pre-rename branch onto the renamed main): merge the last pre-rename `main` into
the branch, run `tools/dev/rebrand.py <worktree>` there, fix Rust formatting, commit the result as
one commit, then merge the renamed `main`. Conflicts left by the merge are about renamed lines only:
take the branch side and run the script again.

Removal was planned once the video branches merged after 2026-11-14.
<!-- rebrand:keep-end -->
