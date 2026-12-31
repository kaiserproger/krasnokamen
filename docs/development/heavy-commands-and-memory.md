# Heavy commands, memory and disk on the shared machine

See [validation](../../CONTRIBUTING.md#validation), [agent rules](../RULES.md#agents-and-the-owner-host),
[harness bounds](../AGENT_TOOLING.md#resource-bounds) and [tool setup](../../tools/dev/README.md).
Related: [real clients](real-client-gates.md#3-environment-block),
[test server](test-server-ops.md), [Windows QA](windows-and-macos-client-qa.md).

## The machine

Read actual CPU topology, RAM and effective parent/slice limits. Count agents
and language servers outside the slice too ([pitfalls](../PITFALLS.md#the-owner-host)).

## How `tools/dev/mem-run.sh` works (current, since 2026-10-28)

Use Main's absolute `<work>/solaris/tools/dev/mem-run.sh` for heavy Cargo,
harness and Gradle commands across all checkouts. One source tree per call.
Pass real command arguments, not a build hidden in `sh -c` or `bash -c`.

```text
mem-run.sh [-x] [-p] [-m SIZE] COMMAND ...
scene-slot.sh mem-run.sh -x COMMAND ...   # graphical quiet measurement
```

**Admission order:** graphical scene (one of two) → heavy (one of four)
→ window lock → perf lock. Reversing the order can deadlock. Each independent
run waits for the first free heavy slot in any mode. Slots do not reserve
memory. Registered descendants reuse admission; nested `-x` is refused.
In `KRASNOKAMEN_EXCLUSIVE_WINDOW`, `scene-slot.sh` reuses an ancestor's
`KRASNOKAMEN_SCENE_SLOT_PID` or exits 75. Never take scene locks directly.

| Mode | Use |
|---|---|
| Ordinary | Builds, tests, servers. Nice 19, CPU quota physical cores × 100%, weight 50 (preemptible builds 10, graphical scenes 500). `KRASNOKAMEN_HARNESS_CPU_SCOPE=1` keeps harness children in scope. |
| `-p` | Serialized profiling on the last four CPUs, weight 10000, nice 0, never frozen. No builds. Compare only like `-p` runs. |
| `-x` | Quiet measurement, not extra memory. Holds new work, freezes eligible builds and waits for running tests/servers; their ordinary children can finish. Nice 0. |

`tools/dev/measurement-windows` accepts daily intervals and dated one-offs
(local time; may cross midnight). Expired grants do not recur. The daily
baseline was removed on 2026-11-16 ("do the tasks, measure everything later").
Without a current grant, `-x` refuses **before locks** and reports the next
start. Only Main with explicit authorization may set `KRASNOKAMEN_WINDOW_OVERRIDE=1`.

**Resources**

- Use `-m 6G` normally, `12G` for full tests or correctness, `16G` only
  after demonstrated OOM at 12G. Default 8G; requests above 16G are lowered
  and reported in every mode. Scope swap cap: 1G.
- `solaris-heavy.slice`: at most 30 GiB and 2G swap. Start with RAM minus
  13 GiB (16 GiB on ≥64 GiB machines), floored at half RAM before the ceiling.
  Parent `MemoryHigh` minus 8 GiB may lower this further. Effective ancestor
  limits still apply. Never set slice `MemoryHigh`: reclaim pressure risks
  systemd-oomd killing the agent host.
- Retain `mem-run: scope` (properties, lane, CPUs, target, estimate, heavy
  slot and signature). Exit 75 means a named refusal, not a gate result.
  A queue is not a failure. Wait for completion, never poll or bypass admission.

**Watchdog and cancellation**

- `solaris-heavy-watchdog.service` supplies `/tmp/solaris-mem-slots/jobserver`
  through `CARGO_MAKEFLAGS`: one token per logical CPU shared across builds,
  not admission. Preserve this FIFO on restart. Only successful scopes feed
  `peaks`: argv without paths/leading env, 1.25× largest `memory.peak` of
  the last five, unknown 4 GiB, bounded by the request.
- On PSI or MemoryMax pressure the watchdog freezes the youngest eligible
  build only with negative room, never the oldest running command. Eligible:
  plain Cargo build/check/clippy/doc/fetch or test/bench `--no-run`, including
  leading env. Not nested work, shared active targets, tests, harness runs,
  servers or clients. Thaw oldest first when expected growth fits.
- Room = min(`MemAvailable`, slice cap − unreclaimable memory) − 4 GiB.
  Count tmpfs, dirty and writeback pages, not clean reclaimable cache.
- Cancel the **owned parent job**, not just its children. The guardian keeps
  locks until the scope empties. On cancellation the wrapper sends TERM
  to its child and remaining scope processes. After
  `KRASNOKAMEN_MEMRUN_CANCEL_GRACE` (default 15 seconds), `cgroup.kill`
  can interrupt even a `result.json` write. A guardian FIFO error is reported;
  TERM still applies but escalation may not.

**Build identity**

- `cargo build|test|run --release` and `--profile release*` are refused before
  admission except via [pin-release](../../tools/dev/README.md#worktree-and-release-pin-tools-owner-host),
  harness/ledger tooling or Main's explicit `KRASNOKAMEN_RELEASE_BUILD_ALLOW=1`.
  Use the printed binary for the exact tree and inputs. Each inverse needs
  its own pin. Keep one Cargo environment per tree; `CARGO_PROFILE_*` changes
  artifacts. Dev/test already have line tables. See [cache settings](#oom-and-killed-commands).
- `slot-select.sh` uses `<work>/targets/slot-<a..zz>` (pool override:
  `KRASNOKAMEN_SLOT_TARGETS`). Prefer a free same-tree slot, then another
  existing free slot, then a new one. No space is reserved. Parallel commands
  in one tree can each consume another 15–40 GB.
- `.krasnokamen-tree` records the starting Git root. Switching trees touches
  tracked files to avoid false Cargo freshness. Never change worktrees inside
  a command. Explicit `CARGO_TARGET_DIR` keeps its path, but pooled slots may
  be shared only by that tree and subdirectories are refused.

## Diagnosing "are they stuck?"

One bounded `/proc`/cgroup observation, never a polling loop:

| State | Evidence |
|---|---|
| Before start | Runner stderr names heavy, `exclusive.lock` or `perf` waits. `fleet-status` shows scenes and scopes. |
| Frozen | `systemctl --user show solaris-heavy.slice -p ControlGroup --value`; scope `cgroup.freeze` requests freeze, `cgroup.events` `frozen 1` confirms. Read `memory.current`, `cgroup.procs`; reasons: `journalctl --user -u solaris-heavy-watchdog -o cat -n 20`. |
| CPU throttled | Check `cpu.max`, `cpu.stat` (`nr_throttled/nr_periods`) and `/run/user/<uid>/systemd/user.control/solaris-heavy.slice.d/`. High pressure with >40% idle suggests quota or pinning. Never remove an owner cap without authorization. |
| Pinned | Cargo/rustc `Cpus_allowed_list`; authorized live widening must cover every `/proc/<pid>/task/*` via `os.sched_setaffinity`. |
| Memory | Host `MemAvailable`, slice `memory.current/events`, swap and parent limits. |
| Cargo lock | `wchan=locks_lock_inode_wait`, fd for `<target>/.cargo-build-lock`, matching inode in `/proc/locks` (`->` waiter). Shared target contention, not runner admission; resolves when holder exits. |
| Agent | A long wait is not death; [fleet liveness/recovery](agent-fleet.md#liveness-and-recovery). |

Report commands that exited before their scope line for rerun. Cancel only
owned jobs, never by broad process name. For a verified wrong freeze, stop
the watchdog, thaw scopes (`cgroup.freeze=0`), replace fixed code atomically
and restart. Other runner calls can restart it during repair.

## OOM and killed commands

1. Exit 143/137 proves neither OOM nor owner cancellation. Match the child and
   scope to `memory.events`, `memory.peak`, user journal and
   `journalctl -k --since -3h | grep -E 'Killed process|oom-kill:'`.
   Retain failed receipts; leave unknown causes unknown. To prove placement,
   an authorized diagnostic wrapper records the compiler's `/proc/self/cgroup`.
2. Reduce compile concurrency before raising a proven-insufficient cap. Rerun
   only the affected gate. Never blanket-kill LSP, Gradle, clients or agents.
   Give long async jobs explicit outer deadlines (`timeout: 0`/`3600`), not
   wider harness timeouts to evade a tool's 300 s default.
3. Leave `RUSTC_WRAPPER` to the runner. When `solaris-sccache.service` and
   the executables are available, `tools/dev/sccache.sh` uses
   `SCCACHE_CLIENT_SIDE=1` so compiling stays in scope. Otherwise uncached.
   Never restart, reconfigure or launch the cache daemon in a job; compare
   stats without resetting them. The `sccache` stem enables cc-rs caching.
   The wrapper strips `CARGO_TARGET_DIR` and `CARGO_INCREMENTAL` from the
   cache environment, not rustc arguments, avoiding slot misses and refusal.
4. `CARGO_INCREMENTAL=1` for debug/test and ordinary release; `0` for `-p`,
   `-x` and `--profile`. Incremental adds ~2.4 GB/slot and may slow execution.
   Use `pin-release --no-incremental` for performance; check the manifest.

## Changing the runner or watchdog

Replace scripts atomically (write copy, `bash -n`, rename); a running shell
can read spliced text. When guardian arguments change, install in order:
`mem-run-guard.py` (positional protocol), `reserved_cpus.py`, `mem-run.sh`,
then `reserve-cpus`. Roll back the wrapper first. A mismatched guardian can
refuse every launch. If the CPU helper fails, the runner reports stderr and
honors a valid first-line CPU list; an invalid list refuses with 75.

Test ordering, exclusivity and killed waiters on private copies and locks
with FIFO signals and inode-specific `/proc/locks`: red before, green after.
A disappearing scope can fail reads; only `cgroup.events` `populated 0`
proves empty (`cgroup.procs` omits child groups). See `tools/dev/` tests:
`test_build_tokens.py` (heavy slots), `test_disk_guard.py`, `test_scene_slot.py`,
`test_mem_run_release_policy.py`, `test_measurement_window.py`, `test_heavy_watchdog.py`.

## When the owner says the machine is choking

Reduce load: nice 19 for rustc/cargo/java/qemu, lower
`KRASNOKAMEN_MEM_RUN_CPU_QUOTA` (e.g. `400`), `-m 6G`,
`nice -n 19 cargo ... -j 2`, `--test-threads 2`, focused crates.
Trace out-of-slice compilers to owners. The runner reapplies the owner's
`/tmp/solaris-mem-slots/cpu-quota` (atomic file, e.g. `600%`) and clears
other slice quotas.

## Disk

Keep worktrees in `<work>/wt/` and targets in `<work>/targets/`. Check the
pool filesystem; `/dev/shm` quotas can be below `df` free.

- Below `KRASNOKAMEN_DISK_GC_BELOW_GB` (default **300 GiB**) ordinary runs
  request [slot-gc](../../tools/dev/README.md#slot-gc---delete--v-slot)
  `--delete`, report errors and recheck free space. Timeout:
  `KRASNOKAMEN_SLOT_GC_TIMEOUT` (120 s). No automatic GC in `-p`/`-x`.
- Only exhaustion below `KRASNOKAMEN_DISK_REFUSE_BELOW_GB` (default **20 GiB**)
  blocks for space (exit 75), protecting world/WAL writes. A GC error alone
  does not block a run.

### Clean up your own runs

1. Use a private directory per run under your worktree's `.analysis/` or
   `<work>/receipts/<Name>/`. Keep sources and reusable inputs separate.
   Check free space on the output filesystem before large runs. Process and
   discard each finished arm before creating another copy when possible.
2. After the last reader finishes, keep a short text record: revision or
   patch, build identity, seed/config, command, result, failure or limitation.
   Keep unique code, repro inputs and any required compact receipts. If a
   replay, review or investigation still needs raw data, name the consumer
   and the exact path. The producer cleans up on release or explicitly hands
   that responsibility to the next owner.
3. Check the exact path belongs to this run, is not a link or mount, has no
   active claim on its output, open files, working directories or dependent
   jobs. Delete **only your disposable output**: test worlds and their WAL,
   scratch copies, unpinned binaries, large logs, traces and captures. This
   includes failures, controls and interrupted runs. No 72-hour wait or
   operator approval. Do not move the data to another disk.
4. Compare `df -B1` on the same filesystem before and after cleanup. Report
   freed space or the specific hold with your result. File sizes alone do
   not show freed space: hard links and open descriptors can retain blocks.

Never remove live worlds, owner data, backups, pins, shared fixtures, another
worker's files or anything uncertain. Do not sweep a parent directory or use
age alone. Escalate ambiguous ownership, abandoned runs and shared pressure
to operations. Only the operator retires [source trees](worktrees-and-integration.md#creating-a-worktree)
after integration and release. Use `in-use add/remove` for dependencies.
Pooled targets go through `slot-gc` with its locks, never manual deletion
or `cargo clean`. Keep automatic GC, disk refusal and quiet windows intact.
