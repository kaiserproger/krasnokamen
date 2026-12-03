# Local development tools

These Linux host tools are intended for coordinated Krasnokamen development, not production deployment.

- `mem-run.sh` runs commands in a memory-capped systemd user scope, shares Cargo target directories and a jobserver, and starts the watchdog. `-p` serializes the performance lane; `-x` requests a quiet measurement window, which opens only inside a scheduled window (`measurement-windows`; outside one the runner refuses and names the next, Main only: `KRASNOKAMEN_WINDOW_OVERRIDE=1`). Both lanes serialize themselves; no Main GO is needed. On the shared host every checkout, worktree and sibling repo calls Main's copy by absolute path (`<work>/solaris/tools/dev/mem-run.sh`), never its own: mixed runner versions would share one lock/registration directory.
  A release build is refused unless it comes from `pin-release`, the harness/ledger tooling or Main's `KRASNOKAMEN_RELEASE_BUILD_ALLOW=1` (`release-build-policy.sh`; tests in `test_mem_run_release_policy.py`).
  Compile commands (cargo except `fmt`/`fetch`/`tree`/`metadata`/`clean`/`update` and similar, gradle, pin-release, harness `run build|clippy|code-health|correctness|test|regressions|regressions-client|java|standard-pack` and `ledger probe|promote`) each hold one of the host-wide build tokens (`build_tokens` in the runner: three; a four-token trial ended on 2026-11-18 at a 15-minute load above 20; `<lock dir>/tokens/token-{1,2,3}.lock`, taken through `slot-lock.py`) until their scope is empty; one more waits without CPU, a compile nested under a token holder (`KRASNOKAMEN_BUILD_TOKEN_PID` is its ancestor) reuses the holder's token, and every other command starts at once. Details: [build tokens](../../docs/development/heavy-commands-and-memory.md#how-toolsdevmem-runsh-works-current-since-2026-10-28).
  It exports `RUSTC_WRAPPER=<tools/dev>/sccache.sh` and `SCCACHE_CLIENT_SIDE=1` while the user unit `solaris-sccache.service` is active and `~/.cargo/bin/sccache` is executable (else `RUSTC_WRAPPER=` empty). `sccache.sh` (the stem must stay `sccache`: cc-rs then uses it for C/C++ too) runs sccache without `CARGO_TARGET_DIR` and `CARGO_INCREMENTAL` in its environment, which sccache would hash into its keys or refuse. A command's own `env RUSTC_WRAPPER=` still overrides (uncached). Basis and rules: [heavy commands](../../docs/development/heavy-commands-and-memory.md#oom-and-killed-commands).
  `CARGO_INCREMENTAL` is 1 for debug/test and normal-lane `--release` builds, 0 in `-p`/`-x` lanes and for `--profile` builds.
  Its guardian holds the slot locks until the command's scope is empty, killing
  any remaining scope descendants after the command exits or is killed; unrelated
  scopes are left alone.
  Below `KRASNOKAMEN_SLOT_MIN_FREE_GB` (default 250, owner 2026-11-13) + 10 GiB free on the targets disk, a non-`-x`/`-p` command first runs `slot-gc --delete` on idle slots (bounded by `KRASNOKAMEN_SLOT_GC_TIMEOUT`, default 120 s) and prints what it freed; a GC error is printed and the command starts anyway.
  Its target dir comes from `slot-select.sh` (sourced): a pooled slot is owned by one tree at a time. A picked slot, or an explicit `CARGO_TARGET_DIR` on a free pooled slot, takes its pool lock; a held slot is shared only by a command of the same tree (pin-release's inner build), and another tree is refused with exit 75, because two trees in one slot let cargo reuse the other tree's binaries. Every command on a slot holds its use lock (`<l>.use`) shared, which slot-gc and a taking-over tree wait for.
- `heavy-watchdog.py` monitors slice memory pressure and freezes eligible builds, then thaws them. The runner launches it as `solaris-heavy-watchdog.service`.
- `slot-lock.py` is the one host slot mechanism: it runs a command holding one of N flock slots, blocking on all of them at once and taking whichever frees first (no polling), records the holder in the lock file and waiters in a wait dir, and leaves the lock with the command. `scene-slot.sh` limits graphical scene runs to two slots through it; `mem-run.sh` takes its build tokens through it.
- `reserve-cpus <cpu-list> -- <command>` (owner 2026-11-16, Spain trials) holds `<cpu-list>` (taskset syntax; CPU n and n+8 are one physical core here) while `<command>` runs: every new `mem-run.sh` scope is pinned to the other CPUs (the perf lane to its own CPUs minus the reserved ones) unless it runs with `KRASNOKAMEN_RESERVED_CPUS=use`; running scopes keep their placement and `-x` windows are not restricted. The reservation file `/tmp/solaris-mem-slots/reserved-cpus` is removed when the command ends; a second reservation is refused.
- `task-claim`, `task-release` and `fleet-status` own the [lease and check-in workflow](../../docs/development/agent-fleet.md#claims-and-fleet-status) on the owner host.
- `instrumentation-guard.py -- COMMAND ...` runs trusted instrumentation under the runner and Linux Landlock, allowing writes only in a private `/dev/shm` directory. Preserve that directory while inspecting outputs.
- `test-server/` contains the local metrics collector and remote fresh-world deployment, service, and soak tools; see `test-server/README.md` before use.
- `winqa/` contains a noVNC driver; run `npm install --prefix tools/dev/winqa` once, then `node tools/dev/winqa/cs-daemon.js`, and follow `winqa/RECIPE.md`.
- `wt-new`, `wt-done`, `wt-gc`, `pin-release` (with the shared `wtlib.py`) create, archive and audit agent worktrees and pin release binaries; `in-use` marks paths other agents rely on, `slot-gc` clears dead artifacts from idle target slots, `main-guard` reports unexpected changes in Main's source dirs; see [Worktree and release-pin tools](#worktree-and-release-pin-tools-owner-host).
- `bytecheck*` pins deterministic and real-image persistence comparisons; see the [CoreUnload byte oracle](../../docs/architecture/persistence.md#coreunload-byte-oracle).

## Fleet timing storage

`task-claim <task-id> --agent <name> --timebox <min>` and `task-release <task-id>`
still own the lease JSON in `<work>/fleet/claims/`. A claim or takeover has a
fresh generation even when the agent name is reused; renewal of an expired
lease also starts a new generation. A legacy live claim can opt in with the
identity printed by `fleet-status --task`, without rewriting its old record.
Existing wall times stay readable; on the same boot new or renewed leases use
Linux `CLOCK_BOOTTIME` for expiry, with wall expiry as a legacy/after-reboot
ownership fallback.

`task-claim ... --check-in <event> --lease <id> --session <id> --seq <n>`
writes only to the existing `<work>/fleet/claims.log` under `claims/.lock`,
with the owner, generation, sequence and clock checked inside that lock.
An exact retry or byte-for-byte replay of the last accepted edge is a no-op;
conflicting replay leaves attribution incomplete. Stale generations,
out-of-order sequences and terminal edges without a start are refused. A
torn row is preserved but never interpreted as a terminal event. Queries use
same-boot monotonic edges and account for gaps separately. A session restart
cannot extend an observation cutoff within the same boot and renewal epoch,
including when a wall deadline bootstrapped that cutoff. A real lease renewal
can permit a new observation; it never extends an already-started one.
`fleet-status --task <task-id>`
returns one current-generation JSON report, including released claims.
Previous generations remain in the log, not the task totals. Normal
`fleet-status` still shows unreleased leases, build tokens, scene slots and host
load, with a short phase/age column. Test: `python3 tools/dev/test_task_claim.py`.

## Fresh machine setup

1. Clone the repository and use `tools/dev/` directly; preserve executable permissions. Install Bash, Python 3, Git, rsync, util-linux (`flock`, `taskset`, `lscpu`), systemd user services, and the development toolchain. Landlock ABI 3 or later is needed for the instrumentation guard.
2. Use cgroup v2 with a working delegated systemd user manager. The runner derives slice limits from host memory and the effective parent budget; inspect its scope receipt and cgroups. The owning [resource and lane contract](../../docs/development/heavy-commands-and-memory.md#how-toolsdevmem-runsh-works-current-since-2026-10-28) defines caps, build tokens, CPU placement and admission. Do not copy a previous host's fixed parent limits into fresh-machine setup.
3. Ensure `/tmp/solaris-mem-slots` is writable and shared by cooperating runs; it contains locks (the build tokens under `tokens/`), FIFOs, registrations and peak history. Set `KRASNOKAMEN_SLOT_TARGETS` to a writable shared target pool on a suitable disk. The default is the original host's target path. Explicit `CARGO_TARGET_DIR` bypasses slot selection.
4. The first runner invocation starts the transient `solaris-heavy-watchdog.service` from the adjacent Python file; no separately installed unit is required. Verify the user manager can start it and access the slice's cgroup files. Ordinary runs warn if it cannot start; `-x` refuses to run without it.

The original ignored `bin/` contained a host-specific `cargo-component` 0.21.1 executable, not project source. Install that version separately when needed (`cargo install cargo-component --version 0.21.1 --locked`); it is not vendored here.

## Worktree and release-pin tools (owner host)

Four Python scripts (stdlib only) replace hand-rolled worktree setup and ad-hoc release binaries. They only work on the owner host: every path is anchored at `<work>` = `/run/media/kaiserroman/games/solaris-work`. Call Main's copy by absolute path (`<work>/solaris/tools/dev/wt-new` and so on). None of them ever modifies or removes the main checkouts `<work>/solaris`, `<work>/solaris-client`, `<work>/solaris-loader` and `<work>/solaris-default-plugins`; none creates a commit, a tar archive or a symlink.

Layout: worktree `<work>/wt/<Name>` on branch `wt/<Name>`, build output `<work>/targets/<Name>`, tool state (Gradle home, XDG dirs) `<work>/wt-home/<Name>`, receipts `<work>/receipts/<Name>/`, pins `<work>/pins/<id>/`.

### `wt-new <Name> [base] [--repo core|client|loader|plugins]`

Creates the worktree `<work>/wt/<Name>` on a new branch `wt/<Name>` from `base` (any revision of that repo; default the main checkout's HEAD; default repo `core`).

- Writes `<work>/receipts/<Name>/wt.json` (repo, branch, base sha) and `<worktree>/.wt-env`: `GRADLE_USER_HOME`, `XDG_CONFIG_HOME`, `XDG_CACHE_HOME`, `XDG_DATA_HOME`, `XDG_STATE_HOME` (all under `<work>/wt-home/<Name>`, empty at the start: a first Gradle run downloads its distribution and dependencies, and the client finds no `krasnokamen-client` data folder until a gate or you populate one), and `WT_NAME`, `WT_REPO`, `WT_BASE`, `WT_RECEIPTS`. Load it with `. <worktree>/.wt-env`. `.wt-env` is listed in the repository's shared `.git/info/exclude`, so it never shows in `git status`.
- For `core` it provisions every `data/vanilla*` cache of the main checkout (`data/vanilla`, older-release caches such as `data/vanilla-26.1.2`, and the protocol steps `data/vanilla-steps`, which a Java 26.1.2 client needs to join) as a **hard-link copy** (`cp -al`). It is never a symlink: the harness rejects sidecar symlinks, and a stale cache once broke about 3000 tests. Hard links share bytes with the main checkout: replace a file, never edit it in place.
- Prints the absolute paths and the exact command prefix for heavy work: `<work>/solaris/tools/dev/mem-run.sh -m 6G <command>`. It sets no `CARGO_TARGET_DIR`: the runner gives the worktree a pooled target dir (shared dependency builds, per-tree marker, disk floor); twelve separate target dirs filled the disk on 2026-11-07. It also prints the `task-claim <Name> --agent <Name> --timebox <minutes>` and `task-release <Name>` commands Main runs for the agent.
- Refuses (nothing is created) when the name is invalid, `<work>/wt/<Name>`, `<work>/targets/<Name>` or `<work>/wt-home/<Name>` exists, branch `wt/<Name>` exists in any repo, `receipts/<Name>/final.patch` exists (a finished worktree used the name), the base is not a commit, or the main `data/vanilla` is missing or a symlink. A failure after the worktree was added removes what was created.

### `wt-done <Name> [--drop-untracked] [--drop-ignored] [--force "<reason>"]`

Archives and removes the worktree. Run it from outside the worktree.

- Writes `<work>/receipts/<Name>/final.patch` and `final.patch.sha256`: one binary-safe diff (`git diff --binary --full-index`, no renames, `a/ b/` prefixes) from the base to the worktree's content, so it holds the committed changes, staged and unstaged edits, and untracked files that are not ignored. The base is the one `wt-new` recorded, otherwise the merge-base with `main` (printed). The worktree's own index is not touched. Also written: `final.json` (base, head, tree, hashes, counts) and `final.commits.txt` (`git log base..HEAD`, so commit messages survive).
- Verifies before removing anything: a temporary worktree is checked out at the base, the patch is applied with `git apply --binary`, and the resulting tree must equal the worktree's tree. The temporary worktree is removed afterwards.
- Only then removes the worktree (`git worktree remove --force`), `<work>/targets/<Name>` and `<work>/wt-home/<Name>`.
- Commits that no other ref holds are kept: the branch stays (`wt/<Name>` or the branch the worktree was on), and a detached HEAD with such commits is pinned as `refs/archive/wt/<Name>`. A `wt/<Name>` branch without unique commits is deleted.
- Ignored files: evidence in any `.analysis/` dir is copied to `receipts/<Name>/analysis/<path>` before removal: reports, logs and receipts (`.json`, `.jsonl`, `.log`, `.md`, `.txt`, `.yaml`, `.toml`, `.patch`, `.diff`, `.tsv`, `.csv`, `.sha256`, `.html`, so `result.json` survives), screenshots (`.png`, `.jpg`, `.webp`, `.svg`) and repro drivers (`.py`, `.sh`, `.rs`, `.js`, `.java`, `.kt`, `.mcfunction`); worlds, caches and binaries there are dropped (the disk rule). Reproducible content (`target/`, `build/`, `.gradle/`, `__pycache__/`, `data/vanilla`, `data/vanilla-*`, `.wt-env`) is deleted silently. Any other ignored file makes `wt-done` refuse before writing anything, listing the files; copy what is needed out, or pass `--drop-ignored`, which records their names in `final.dropped-ignored.txt`.
- `--drop-untracked` leaves untracked non-ignored files out of the patch and discards them with the worktree; their names are saved in `final.dropped-untracked.txt`. Without it they are archived.
- Refuses, removing nothing, when: the name is not a registered linked worktree under `<work>/wt/` (the main checkouts are refused), the worktree is locked, another owner marked the worktree or a path inside it in the [in-use registry](#in-use-registry-in-use-addremovelist) (the owners are printed; `--force "<reason>"` overrides and logs the reason), no base can be found, a file cannot be read or indexed, untracked files exceed 100 MiB, the patch does not apply to the base, or the rebuilt tree differs (for example a nested git repository inside the worktree). A failed verification leaves no `final.patch`.

### `wt-gc [--days 7]`

Read-only report; it never deletes and never rewrites an index. Covers every registered worktree under `<work>/wt/` of the four repos (the main checkouts are ignored): age of the last change (newest of the dirty files' mtimes, the last commit not in `main`, and the worktree's HEAD reflog), dirty file count, commits not in `main`, size of its target dir and tool home. Entries unchanged for `--days` days are marked `STALE` and listed with the `wt-done` command to run (dirty files and unmerged commits are noted next to it). Pins in `<work>/pins/` are listed with age and size; older ones are marked `STALE` (delete a pin by hand, deliberately).

### `pin-release <worktree|repo-root> [--client|--bots|--core-tests] [--target <Rust-triple>] [--no-incremental]`

Builds or reuses one immutable release binary. The default is the core server (`krasnokamen`); `--client` selects the native client and `--bots` selects `player-scale-bots` from the core tree. `--target` selects an explicit Rust target, for example `x86_64-pc-windows-gnu`; otherwise the selected toolchain's host triple is used. Windows pins retain the `.exe` suffix. By default the release build is incremental (a re-pin after a small change should cost less CPU; one uncontrolled measurement, size unproven); `--no-incremental` makes the full build that performance windows need: `tools.bench`, `tools.coreperf` (profiles, compare, capacity ladder) and the catalog-load and Spain harness profiles refuse a pin whose manifest says `incremental: true` (the ladder and the profiles also require the pin manifest). Functional gates, including the native-scale canary, accept either. The battle runner `tools/battle/run-battle.py` is not in this tree — it exists only on the pre-rename battle line (e.g. commit `43f27464`, battle worktree branches), and refuses incremental pins there.

- Provenance: HEAD plus the SHA-256 of the working-tree diff, including untracked non-ignored files. The source id is `<sha12>` or `<sha12>-<diff8>`; the pin directory is `<source-id>-<kind>-<target>` (`-incr` appended for an incremental pin, so an incremental and a full pin of one tree never alias), so a client, server, bot and cross-target binary cannot alias one another.
- An existing manifest is reused only after checking repository, kind, target, incremental flag (a manifest without the field is a full build) and binary SHA-256. A mismatch or damaged pin is an error, not a rebuild.
- Builds use Main's `mem-run.sh -m 6G env CARGO_INCREMENTAL=<1|0> cargo build --release --locked` with the selected package and binary. Native pins reuse the normal `release/` layout instead of forcing a second host-triple build; an explicit `--target` keeps Cargo's target-triple layout. Inherited `CARGO_TARGET_DIR` and `CARGO_BUILD_TARGET` are removed. A configured foreign artifact cannot be labeled as a native pin. Required cross compilers and Rust targets must already be installed.
- The artifact comes from Cargo's JSON output. Both host and cross-target paths resolve to the owning pool slot; the original pool/use locks are held continuously through one Cargo build, artifact capture, SHA-256 verification and the final source fingerprint check. Atomic read-only publication is unchanged. The manifest records source provenance, repository, kind, target, `incremental`, binary SHA-256, build command and time; the in-use registry marks the caller's pin.
- `--core-tests` pins the release `mc-core` lib test executable (`cargo test --release --locked --no-run -p mc-core --lib`), taken from cargo's JSON report because cargo names it `mc_core-<hash>`, and hard-links it into the pin: a frozen workload such as `core::checkpoint_cost_bench::checkpoint_cost_ladder` runs that pin under `mem-run -x` instead of compiling. That build runs under `mem-run -m 12G` (the other kinds keep 6G): the mc-core lib test build was OOM-killed (exit 143) at 6G (owner 2026-11-16). Owner 2026-11-15.
- stdout is exactly one `KRASNOKAMEN_SERVER_BINARY=<path>`, `KRASNOKAMEN_CLIENT_BINARY=<path>`, `KRASNOKAMEN_BOTS_BINARY=<path>` or `KRASNOKAMEN_CORE_TESTS_BINARY=<path>` line. Everything else goes to stderr, so `export "$(pin-release <tree> --bots)"` works. Pass `$KRASNOKAMEN_BOTS_BINARY` to the bench's `--bots-bin`.
- Build-input reuse (all kinds; each kind has its own input list — the client's is `src/`, `launcher/`, `paths/`, `vendor/`, `build.rs`, `Cargo.toml`, `Cargo.lock`, `.cargo/`, `rust-toolchain.toml`): a pin is reused only for the same
  tree — the same HEAD **and** the same uncommitted-state hash — and the same build parameters. Every kind records
  `inputs_sha256` and `env_deps` (the codegen environment and the build-script variables cargo tracks): a pin missing
  either, or with another value, is refused by name and never used or registered, so an old pin can never answer for
  two different `RUSTFLAGS`; another tree's binary is never relabelled as this tree's (owner 2026-11-15/16); bots and core-tests pins are reused only by the tree that built
  them, because their binaries bake that tree's paths. The manifest records `inputs_sha256` and `build_tree`. The digest covers the git tree ids of `crates/`, `sdk/`, `Cargo.toml`, `Cargo.lock`, `.cargo/`, `rust-toolchain.toml`, `tools/extract-block-{map-colors,light,mining,explosion}` and `tools/VanillaWorldgenOracle.java` taken from the working-state tree (HEAD plus dirty and untracked non-ignored files; ignored files are not part of it), `rustc -vV` of the selected toolchain, the target triple, the kind, the incremental flag and the build-affecting environment (`RUSTFLAGS`, `CARGO_PROFILE_*`, `CARGO_BUILD_*` except jobs/target, `CARGO_TARGET_<triple>_*`, `RUSTC*`, `CC`/`CXX`/`CFLAGS`/`LDFLAGS`). The path list comes from an audit of every `build.rs`, `include_str!`/`include_bytes!`/`include!` and `env!(\"CARGO_MANIFEST_DIR\")` in `crates/` and `sdk/` (2026-11-11): the only include outside those trees is `crates/mc-edge/src/content_import.rs` embedding the `tools/` Java sources; every other `CARGO_MANIFEST_DIR` path is test code, except `player-scale-bots`'s `<build tree>/data/vanilla/reports` run-time read (see the bots rule below). When a valid pin (repository, kind, target and incremental flag equal, binary present with its recorded SHA-256; a damaged one is skipped) has the same `inputs_sha256`, no build runs: the requested pin directory is created with a hard link of that binary (a copy if linking fails) and a manifest with this tree's head, diff and source, the shared `inputs_sha256` and `build_tree`, and `reused_from: <pin dir>`. A bots pin is reused only by the tree that built it (`build_tree` equals the asking tree): `player-scale-bots` bakes `<build tree>/data/vanilla/reports` in and reads it at every run, so another tree's copy would break when that tree is removed. (An existing bots pin already has that dependency on its own build tree.) Pins written before this field existed have no `inputs_sha256` and are never reused. A pin that already exists under the requested name is checked against the current key too: a changed toolchain or build environment at the same head and diff is an error (the owner removes the pin deliberately), never a silent return of the old binary; legacy pins without the key stay accepted. A commit that touches nothing in the list (docs, `tools/dev`, harness) therefore re-pins in seconds; any change in `crates/` or the other listed paths builds as before. If a new build input appears (a new `include_str!` of a path outside the list), add it to `INPUT_PATHS` in `pin-release` or reuse will hand out a stale binary.
- The reuse key also hashes the path and contents of every existing Cargo config file outside the tree that Cargo merges into the build (`.cargo/config.toml` or `.cargo/config` in each parent directory, nearest first, then `CARGO_HOME`), so a profile or flag set there (for example `[profile.release] opt-level`, or a `relative = true` value resolved from the config's directory) is part of the key. Absent files are not, so identical trees at different depths (`krasnokamen/` and `wt/<name>/`) still share a key.
- A **server** pin (and only a server pin: `ledger-builds` is the server binary registry) is also registered where the bug ledger looks for it
  (`<candidate>/.analysis/ledger-builds/<binary sha256>-<head>-<ledger diff sha256>.json`, `{"sha256", "tree": {"head", "sha256"}}`) using
  `tools/harness/ledger.py`'s own `tree_fingerprint()` of the pinned tree, so `ledger promote` can accept the binary
  for that candidate and refuses it for another; `KRASNOKAMEN_LEDGER_ROOT` names the candidate when the pin is built in
  a control tree (owner 2026-11-15).
- Reuse also requires the same build-script environment. After a server or bots build `pin-release` collects the variable names cargo itself tracks for it, every `cargo:rerun-if-env-changed=VAR` (or `cargo::`) in `<target>/release/build/*/output` and every `# env-dep:VAR` line in the dep-info (`deps/*.d` and the binary's `.d`), and records a sorted `env_deps` map NAME -> value (null when unset) taken from the build's environment (this process's, minus `CARGO_TARGET_DIR`/`CARGO_BUILD_TARGET`, with the explicit `CARGO_INCREMENTAL`); a pooled slot's stale outputs only add names, which only reduces reuse. A candidate is reused only if the current environment has the same value or absence for every recorded name, so e.g. `ZSTD_SYS_USE_PKG_CONFIG`, `PKG_CONFIG_*` or `OPENSSL_*` set in one call and not in the other no longer share a binary; a manifest without the map is never reused. A same-named pin whose recorded map differs is refused like other changed inputs; one from before the map existed stays accepted under its own name.
- Pins are immutable: an existing pin is never overwritten or rebuilt, the new pin directory is renamed into place atomically, and files are read-only. It refuses a tree that is not the right repository, a build that fails or reports no executable, and a tree that changed during the build (nothing is pinned).

### In-use registry: `in-use add|remove|list`

`<work>/receipts/.in-use.jsonl` is an append-only JSONL: one line per `add`, `remove` or audit event, never rewritten; readers fold it per (path, owner) (`wtlib.in_use_fold`). It lives in `receipts/` because that is already the durable evidence store and a worktree name cannot start with a dot. A mark is `{path, owner, kind, since}`; kinds are `worktree`, `pin`, `client_root`, `loader_root`, `receipt_binary`.

- Writers: `wt-new` marks its worktree (owner = the worktree name), `pin-release` marks the pin it printed (owner = the tree that asked), and agents or harness runs call `in-use add <path> --owner <name> --kind client_root|loader_root|receipt_binary` for a client or loader checkout and for a receipt binary a gate executes, and `in-use remove <path> --owner <name>` when done. `in-use list [--json]` prints the folded marks.
- Readers: `wt-done` refuses to remove a worktree (or one holding a marked path) that another owner marked, printing the owners; `--force "<reason>"` overrides and logs a `force` line with the reason. After a removal it drops every mark on the worktree. `wt-gc` shows the marks in an `IN-USE` column and notes them next to a stale worktree.
- `slot-gc` ignores the registry: slots are caches.

### `slot-gc [--delete] [-v] [slot...]`

Dry run by default. In pooled slots `<work>/targets/slot-<l>` (or the slots named), safe cleanup runs first; capacity rotation can additionally evict idle caches when disk space is low.

- **Build units**: `deps/<stem>.d` and its matching output files are candidates only when at least one absolute source is in a removed `<work>/wt/<name>` or `/tmp/<x>` and all other absolute sources are in removed trees or the target pool. Registry, toolchain and live-tree sources prevent deletion. Profile-level binaries are not touched by this class.
- **Incremental crate dirs**: attribution requires a matching full dep-info stem, a removed-tree root source mentioned in the cache, and no detected existing-tree mention. Unattributed dirs are kept by this class.
- **Superseded sessions**: in each incremental crate dir, remove finalized sessions older than the newest (rustc's order: the base-36 timestamp in the name) and their locks; never remove `-working` sessions or a session whose `.lock` rustc holds (it takes an exclusive flock first, as rustc's own session GC does).
- **Capacity rotation**: if free space remains below `KRASNOKAMEN_SLOT_MIN_FREE_GB` (default 250) + 10 GiB, visit idle slots in least-recently-used order (newest fingerprint or pool-lock mtime). Evict each slot's incremental dirs first, then its remaining contents except `tmp/` if space is still short. A slot with a held pool lock or a process using it as `CARGO_TARGET_DIR` is skipped. `--no-rotate` disables this class. Unlike safe cleanup, rotation can discard live-tree caches and profile-level binaries.
- **`--incremental-only`**: rotation evicts only incremental dirs and moves on to the next idle slot instead of emptying a slot. With a raised `--min-free-gb <target>` it frees idle slots' incremental caches on demand, before the floor; this is the first step of the [disk order](../../docs/development/heavy-commands-and-memory.md#disk). Above floor + 10 GiB a plain pass runs only the safe classes and usually reports 0 GiB, because live trees' caches are never attributable as dead.
- **Locking**: with `--delete` each slot is processed under two exclusive locks: its pool lock (`/tmp/solaris-mem-slots/<l>`, taken by `mem-run.sh` for a slot it selects and by `pin-release` around its build) and its use lock (`<l>.use`, held shared by every `mem-run.sh` command whose target is that slot, including an explicit `CARGO_TARGET_DIR` and pin-release's inner build). A slot with either held is skipped and reported; a runner command that starts during a pass on its slot waits for it. The `CARGO_TARGET_DIR` process scan, repeated once the locks are held, covers cargo run outside the runner, except one that starts after that scan. A dry run only probes the locks, so it does not keep a slot from the runner while it scans.
- `-v` lists every unit and incremental dir it would remove or keep as unattributed. Check the `removed tree` lines against `git worktree list` of the four repos before the first `--delete`.

### `main-guard [--baseline]`

For Main at checkpoints; no daemon. `main-guard --baseline` writes `<work>/receipts/.main-guard-baseline.json`: every modified or untracked non-ignored file under `crates/`, `sdk/` and `tools/harness/backends/` of `<work>/solaris` with a content hash. A plain `main-guard` compares against it and prints `NEW <path>` (dirty now, not in the baseline), `CHANGED <path>` (content differs from the baseline) and `GONE <path>` (dirty then, clean now: committed or reverted); exit status 1 when anything is NEW or CHANGED. Read-only: git runs with optional locks off.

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

The script is deleted once the video branches are merged after 2026-11-14.
<!-- rebrand:keep-end -->
