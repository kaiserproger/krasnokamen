# Pitfalls

For a repeatable mistake, update the matching rule and check in the same change.
Dates: owner time (UTC+7). See [owner rules](RULES.md).

## Controls and tests

**Prove the right outcome.**

- Before calling player-visible work fixed, see [breaker and promotion](#claims-commits-and-pipelines).
  Keep landed camel/skeleton-horse code but reopen premature closures. Exact
  red/restore and a limited player pass do not cover the attack matrix.
- Capture the **whole transition**. Dry respawn's first packet carried sprint
  flag 8, cleared ~50 ms later; MCP started at +91.8 ms. Report first post-reset
  metadata separately from the sample interval. Later snapshots cannot establish
  earlier simultaneous state. Do not carry unknown fields across resets.
- Admit fixture chunks before building. Two `Position is not loaded` replies
  left the Java eating actor falling from Y144 into water, then dead. Two apples
  are partial proof. Record both players' actual support and body clearance and
  a grounded, dry survival start. Run all four foods without sleeps, retries or healing.
- Measure native holds from the completed client tick of actual queued key-down,
  not an earlier clock read (45 became 46–47). Release at the requested delta;
  finish only after releasing every mapping. Compare press/release on both
  servers; equal client spans do not prove equal server phase.
- Test admission, not an impossible mock. A certified chest at `(6, 0, 6)` is
  outside founding radius 8 (72 > 64 squared). A mock returned it for both
  roles; an inverse failure past that bypass does not prove reachability.
- Test consumer outcomes. D52 (2026-11-19) parsed a key without applying it;
  thirteen assertions like `RELIABLE_QUEUE_BOUND == 512` proved nothing. Break
  the behavior once; delete checks that still pass with defaults.

**Check what actually ran.**

- For unrelated Java corruption on write, preserve bad output. Rebuild from
  the immutable preimage plus the intended content-addressed edit under a
  non-Java extension, rename back, compile and exercise direct callers. Retain
  untouched public-base behavior; no global editor changes or formatter retry.
- Native-health's 31 Python passes hid Rust E0063: crash tests omitted unix-only
  `TickChannels.tick_health`. Build landing-tree `cargo test -p mc-core --lib`
  before landing core changes. Inspect every initializer and `cfg`; Linux
  cannot catch Windows-only errors.
- `running 0 tests` proves nothing (2026-12-02, 2026-12-08). Read `#[path]`
  and `mod`: `construction.rs` registers `construction_carry_release_tests.rs`
  as `carry_release_tests`. List first, use nextest `--no-tests=fail`, and
  require the intended test name and positive pass count in the log.
- Count assertion starts in masked Rust, not lines. `assert!(true); assert ! [false];`
  has two. Accept spaced/commented multiline macros with `()`, `[]` or `{}`;
  reject same-line or split second assertions. Match the macro panic column,
  not indexing or unwrap inside its arguments.
- Disable external diff and textconv for fingerprints and patches. Fix prefixes
  and zero context for coordinates. Validate the entire diff; reject empty,
  unknown or missing paths and untracked control paths, never map as identity.
  A known change must remain visible with both drivers configured.
- Clear inherited `PYTHONPATH` in the unittest child. Supply real modules and
  inputs inside the candidate. An external green module must not satisfy a
  missing ref; local relative imports must give red assertion and green restore.

**Build a causal inverse.**

- D123 (2026-11-24): synthetic stubs and counters zeroed only on the old side
  were rejected. Match every removed line against `git show <fix_commit>^:<path>`;
  ensure the parent predates the fix in its ancestry, not a later optimized
  snapshot (2026-11-29). Both trees must exercise shared observations. A
  45° turn check under a 20°/tick cap and `check(..., True)` cannot fail.
  Name the observed value that changes at the row's own assertion.
- Keep APIs needed by retained tests (`Product::Charcoal`, seven-argument
  `pickup_point`, 2026-11-29). Reverse only causal hunks (`Product::TENDED`
  scheduling or F5 detached-builder carry read). Require compilation and the
  named failure. If absent, locate the cause; do not widen until red.
- Where signature and behavior must reverse together (`fall_damage`,
  2026-12-10), include original test call-site hunks in the committed patch.
  Inventory reverses the full diff; control reverses non-test hunks and runs
  unchanged proving tests. Preserve independently proved airborne rise reset.
- `panic!`/`.unwrap()` may classify as `unknown`/`fixture` (F5 85% stall and
  clock drill, 2026-11-29). Assert explicitly or map the panic under `[[bug]]`:
  `proving_assertions = { "<full ref>" = "path/to/test.rs:line" }`. A trailing
  `[bug.proving_assertions]` swallows the appended `promotion` key. Check the
  row's `status`, not only the verdict.
- Verify prerequisites before graphical input. A timeout with assertion `false`
  can remain `unrunnable` (camel, 2026-12-09). After a bounded wait assert the
  whole behavior on control and restore: remaining mounted **and** opening the
  inventory. Ejection is an outcome, not setup failure.
- Only `ObservationDeadlineExpired` means a predicate stayed false after healthy
  reads. Propagate MCP timeout and scenario budget exhaustion without assertions.
  Inject response timeout and a state event after both deadlines; neither may
  emit the named assertion.
- First birth (5 → 6, 2026-11-29) also happened before the second-birth fix.
  Record pre-fix behavior under identical conditions. Separate geometry from
  behavior: three seed-24 doorway passes did not prove same-resident sleep;
  two repeats on the same pins slept elsewhere despite an open door and clear
  headroom. Include every comparable failed leg with matching assertions and
  identities ([gate hygiene](QA_AGENT_PROTOCOL.md#gate-hygiene)).

**Match the oracle to the claim.**

- `FurnaceState::take_experience` clears `RecipesUsed` on player shift-click.
  Use a real hopper below a fresh furnace; assert empty output, ingot in hopper
  and retained recipe counter before the evidence check. Never inject the counter.
- Check geometric slack before using a frame AABB. `CLIENT-HELD-TRIDENT-ORIENTATION`
  (2026-11-28): rotated diagonal 1.979 exceeded either span (Y −4..27 = 1.9375,
  −22..8 = 1.875); slack exceeded the 0.0625 gap. Use rig coordinates.
- Use at least one real vanilla fixture per format (world or wire). Our own
  LZ4 encoder omitted vanilla's `0x0fffffff` xxHash32 mask, hiding rejection
  of every valid vanilla chunk (2026-11).
- Measure each phase with `time query gametime`. In 26.3 `tick sprint N` runs
  N+1 after a frozen tick, N otherwise. The 2026-11-27 corpus drifted by up to
  one tick per phase/trace row (TNT fuse 89 vs 90).
- One simulated tick need not mean one publication. On 2026-12-05 TNT hurt
  before portal contact advanced in frozen outer ticks on both binaries. Align
  the fuse with contact; reversing delivery policy must restore the original
  close reason, and restore must reach destination Play.
- Fence recovery source (stopped or consistent snapshot; live hot copy refused
  2026-11-07), name the root, distinguish checkpoint from WAL-only rows. Use
  `krasnokamen world probe` and `world census` stopped
  ([offline commands](development/constantinople-fixture.md#offline-subcommands)).
- A/B and negative control show effect, not mechanism (2026-11-04). Instrument
  the cause before [release claims](development/release-and-tags.md#core-release-cut).
- Count ticked and accepted, not spawned and sent. Million-entity rungs OOMed
  at 8 GiB; 16k mobs hit a 17 MB manifest mostly from scheduled fluids
  (2026-11-03). Require crash/reopen receipt per rung, reopened count and peak RSS.
- Fresh seed: start empty, read back world metadata. Persisted metadata overrode
  config on 2026-08-28.

## Claims, commits and pipelines

**Identify the tree.**

- When claiming a commit, check `git -C <worktree> log -1 --format=%H` and
  `git -C <worktree> status --short`: staged changes were reported as landed
  (2026-11-14). Quote `git show <sha>:<path>`, not dirty worktree lines
  (`git show af9094c23:crates/mc-core/src/settlements/construction.rs` still
  used `let tick = state.tick;` at 2205 on 2026-11-28).
- Match the reviewed family, amendments and exact incoming head. F1 once
  included unreviewed F3 persistence and once lacked its amendment
  (`receipts/D142/SPAIN-DISPOSITION.md`, 2026-11-28). A moving branch does
  not extend coverage: the 16:48 reflog showed `d1b0da59f`, `afaabc4b9`,
  `3d5dd3f40` after `2216e1069`, not who ran them.
- Freeze each promotion (`tools/dev/wt-new Main<Row>Promote <tree>`); only merge
  Main afterwards. A merge during three controls invalidated all three
  (2026-11-29). Match receipt `tree_head` to `git rev-parse HEAD`, working
  hash and client gate's server tree. Even committing evidence moved `ISSUE-1-09`
  from `503e95bd03e3` to `af014f2d7788` (2026-11-28).
- `ledger probe` fingerprints HEAD, uncommitted diff and untracked files
  except `docs/bugs` and `.analysis` at both ends. Write receipts after probe
  or promotion (`receipts/SpainCloseout/LEDGER.md` invalidated a run on
  2026-11-29). Require `tree_stable: true` in `probe.json`. `pin-release`
  **includes** row edits: finish all tracked changes before pinning and check
  `manifest.json` for the intended clean HEAD (doorway, 2026-12-09).

**Check ledger transitions.**

- When reopening a row from the pre-promotion baseline, remove its entry
  from `tools/harness/ledger_base_fixed.py` in the same change. Leaving
  `PANDA-BAMBOO-GATE` there stopped C3 at L2 preflight before any Rust checks.
- Reopen with bare `status = "open"`, no inline comment or live `promotion`;
  retain old JSON separately. Check before `ledger promote` (2026-12-01).
- `ledger list` is not L2 schema validation (2026-12-09). Require `regression`
  (initially `[]`) and `failing_first` = `reported` or `not recorded`. Receipts
  go in `source` or `repro_check`. For metadata-only corrections rerun
  `regressions.run` with retained `test-junit.xml` from identical Rust inputs;
  record both trees and metadata diff. Do not relabel failed L2.
- Before `ledger promote` or release readiness for player-visible work, check
  the independent breaker REPORT on that exact candidate and every claimed
  surface, including `unexercised_required` under the
  [QA contract](QA_AGENT_PROTOCOL.md#result-contract). Landing is not acceptance.
  Timeout and team-accent rows promoted during 8d7 review needed reopening
  and detached promotion keys (`f819671c09`).
- At closeout restore the [ordered queue](RULES.md#work), quote open count from
  `python3 -m tools.harness ledger list` and name next rows with owners. Never
  append to a stale cursor. A 13-hour dispatch gap left 198 open, four blockers
  (2026-11-28; cause unknown; `receipts/D147/D147-QUEUE-SINGLE-SOURCE.md`).
  Columns are id, area, status, severity: `$3 == "open" && $4 == "blocker"`;
  list matching IDs. Filtering area hid four blockers on 2026-12-02.

**Read the source of every claim.**

- Check receipts or `file:line`, not relayed counts (D60, 2026-11-19:
  misattributed "96/96 green" and 8/8). Map each release sentence to receipt
  and count in `.analysis/releases/<tag>/claims.md` before review. RC4 Windows
  had only two fresh profiles in three runs. Say "3 of 3", not "always";
  mark unrun platforms "not run" ([release text](development/release-and-tags.md#core-release-cut)).
- Use `set -o pipefail`, `${PIPESTATUS[0]}` or `result.json`. A last-command
  status hid test failure (2026-11-23); `rg -o -h` missed a crash pin citation
  (2026-11-27). Empty `grep -v` returns 1 under `set -e`. Require a known hit
  for each scan; break a build or hide a citation to prove failure detection.
- One empty `ps -p <pid> -o etime=` led to duplicate promotion during stage 8
  (2026-11-28). Before relaunch check `proc://<name>` exited/absent and no
  surviving child, or final `exit=`/`[ledger]` in the log. Confirm the incident
  before recording a diagnosis.

## The owner host

- **Wrong checkout.** Use absolute worktree paths in commands and file tools;
  `cd` does not retarget edits (2026-10-16). Check `git -C <main> status` and
  successful relative edits in the transcript ([worktrees](development/worktrees-and-integration.md#creating-a-worktree)).
  For shared root discovery use the parent of `git rev-parse --path-format=absolute --git-common-dir`
  for the core checkout, not script parents that resolve to `<runtime>/wt`.
  Exercise `tools.dev.test_wtlib` and `check_host()` from a linked tree (2026-12-02).
- **Nested admission.** Keep the real systemd user bus in `XDG_RUNTIME_DIR`;
  isolate game settings/audio in the client. Keep guardian socket paths short
  even with long `TMPDIR` (`test_long_tmpdir_does_not_prevent_guardian_start`).
- **Deletion needs proof, not age.** Losing 54 idle `targets/` directories
  destroyed fixtures and cited builds (2026-11-16). Before `rm`, record per-item
  proof: no unique Git work or active users. Check citations in **all**
  `receipts/`, tracked files and the ledger against a known hit. For a merged
  [source tree](development/worktrees-and-integration.md#creating-a-worktree),
  separate historical paths from dependencies. Keep `DISK-KEEP.txt` entries,
  failed runs, controls and referenced data. On 2026-11-27, 357 of 407 deleted clean pins had matching short hashes
  elsewhere (not necessarily pin citations); explicitly cited pins and raw WAL
  were lost too. Rebuilds do not guarantee the same bytes. Use `slot-gc` for
  caches; `tools/dev/wt-done` must refuse `.analysis` worlds, WAL, stores or
  crash copies. For a hung gate check `df -B1G --output=avail .` first: a full
  disk killed the journal and L2 hung 54 minutes (2026-10-09).
- **GC leases.** Before collection lease only exact same-tree targets, checking
  markers under both locks. Cold selection follows GC and the second exhaustion
  check. In a private pool preserve warm same-tree and running foreign targets;
  reclaim idle foreign before reuse (2026-12-05).
- **Scope ownership.** Never override `RUSTC_WRAPPER` or start cache daemons
  in runner scopes (2026-10-24). Check `systemctl --user list-units 'krasnokamen-mem-run-*'`
  for orphan scopes. Inspect `systemctl --user show solaris-heavy-watchdog -p MainPID -p ExecStart`
  and actual running source before diagnosing freezes. On 2026-12-03 the live
  watchdog lacked `6efe8db015bd` despite updated files; FIFO reconciliation
  alone did not explain it. Follow [runner safeguards](development/heavy-commands-and-memory.md#the-machine);
  check no frozen scopes, live registrations preserved and natural jobserver
  token return without resetting a live FIFO.
- **Memory.** Count agents and language servers outside the heavy slice (15 GiB
  agent and children lost 2026-10-02). Require `mem-run.sh` and check cap on
  `mem-run: scope`. Exit 143 at 300 s was systemd `oom-kill` during
  `cargo nextest list --workspace --all-targets` (12 GiB, 32 jobs, 2026-12-04);
  four jobs still OOMed in CI. Inspect scope records. For composite commits
  use true Git-preimage `patch:` with only causal row hunks, retaining all
  package targets. If workspace-wide, reduce jobs; never weaken the guard.
  Require both profiles within the same memory scope.
- **Deadlines.** Budget outer time from a full run including cold build and
  ledger. 1,200 s after 1,245 s interrupted two world-conversion tests on
  2026-12-10. Distinguish cancellation from earlier failed assertions. Isolated
  passes cannot replace integrated `result.json` before landing.
- **Lock order.** `scene-slot.sh mem-run.sh -x COMMAND`, never exclusive first
  (50-minute deadlock, 2026-11-14). In `KRASNOKAMEN_EXCLUSIVE_WINDOW` reuse
  the ancestor slot or refuse 75 ([locks](development/heavy-commands-and-memory.md#how-toolsdevmem-runsh-works-current-since-2026-10-28)).
  Private lock directories do not clear inherited scene/window markers; clear
  them in fixtures and exercise refusal and reuse under a private outer slot
  (2026-12-04).
- **Performance.** Concurrent Cargo caused `stale-revision` during graphical
  gates (2026-10-07); 23 threads under six cores suffered CFS throttling
  (2026-10-10). Two 12-writer fsync arms both failed concurrently and passed
  sequentially (2026-12-04). Use quiet `-x`, non-incremental pin and sequential
  AB/BA. Report hardware, core count, `uptime`, manifest and slow cases; above
  load ~4 count only same-session ratios ([windows](development/performance-windows-and-profiling.md)).

## Live gates and plugins

Classify failures from [receipts](AGENT_TOOLING.md#receipts-and-failure-diagnosis)
before product edits: fixture, environment, stale binary or product.

- **Crack overlays:** separate in-range server clear on abort (inverse must
  fail missing progress) from out-of-range observer expiry. Show prior progress,
  then disappearance without a clear; stock can miss the packet out of range.
- **Residency:** instrument map insert/remove including cache hits. Same-world
  teleport can readmit during destination snapshot refresh outside dimension
  tick. Track the exact chunk before departure, away and on return. Client
  packets alone cannot establish eviction.
- **Xwayland (2026-12-15):** rejecting the display number after startup is
  too late. A private network namespace with shared `/tmp` allowed selection
  of `:0` and the host pathname disappeared before client launch. Require
  [pre-bound Xwayland and private tmpfs](development/real-client-gates.md#isolation-owner-rules-2026-10-2324).
  Check refusal on exhaustion and that foreign locks and sockets are intact.
- **MCP:** inspect actual launch, not provisional Gradle commands. Direct Java
  used an old agent expecting `SOLARIS_CLIENT_MCP_*`, ignoring `KRASNOKAMEN_CLIENT_MCP_*`
  (2026-11-29). Pin `KRASNOKAMEN_JAVA_AGENT_JAR`; require owned `MCP listening`
  in `client.log`, not resource/X11 messages ([finding](../receipts/JavaAgentLaunch/FINDING.md)).
- **Snapshots:** set both `KRASNOKAMEN_SNAPSHOT_BINARY` and `KRASNOKAMEN_BOTS_BINARY`
  to pinned `player-scale-bots`, not the server. Hash alone missed this
  (`unexpected argument '--addr'`, `receipts/GateProgram/CIV2-ENV-ERROR.md`,
  2026-11-28). Check `player-scale-bots --help | grep -- --native-snapshot` and
  `success True` offline on a retained stopped world with the run's own
  `birth-snapshot-spec.json` (`native_seed` 24, not 100).
- **Binary identity:** `cargo test` does not rebuild the server. Never force
  freshness with `touch crates/*/src/main.rs` (empty targets, E0601). Record
  server path/SHA-256, package and content. Link and hash retained diagnostics
  outside the pool before another admission can rotate it (2026-12-04).
  Compare all arms by retained digest. Identical binaries can come from different
  harness trees; verify manifest HEAD and `diff_sha256` separately from ledger
  fingerprint (different untracked hashing). Loader restore once cited the
  sorted-first inverse manifest.
- **Shared candidate:** finish every promotion before committing (even docs
  moved NativeLease on 2026-12-03). If one already committed, preserve it and
  branch from recorded HEAD. If other probes run, use a separate checkout at
  that HEAD. Register the existing pin without rebuild:
  `KRASNOKAMEN_LEDGER_ROOT=<promotion-root> tools/dev/pin-release <frozen-build-tree>`.
  Setting only on `promote` does not redirect client receipt lookup. Match
  registration SHA-256, HEAD and tree fingerprint to each `result.json`.
- **Graphical controls:** `_release_server` never builds missing pins. Copy
  exact candidate registration (`.analysis/ledger-builds`); in a separate
  checkout of the same HEAD reverse only `non_test_patch` and run
  `KRASNOKAMEN_LEDGER_ROOT=<promotion-root> tools/dev/pin-release <reversed-tree>`.
  Promote with the same `KRASNOKAMEN_LEDGER_ROOT=<promotion-root>` and no
  explicit green `KRASNOKAMEN_SERVER_BINARY`. Match both manifests; require
  named assertion red, not `unrunnable`.
- **Read-only means no mutation:** constrain reconciliation to action, intent,
  state and epoch. A generic status condition applied pending starts. Revert
  that condition and observe the test fail.
- **Silent guests:** `grep 'plugin instance retired' server.log`. Invalid
  replies retire the instance. Limit operation IDs to `[a-z0-9_-]` and
  `MAX_SCRIPT_ID_BYTES` (64); bound or digest storage lists within
  `MAX_PLUGIN_STORAGE_VALUE_BYTES` (4096). Test worst case.
- **WIT:** old `plugin.wasm` can fail with `failed to convert function to given type`.
  Match `COMPONENT_PLUGIN_API_VERSION`; bump API only for a surviving consumer.
  Update every first-party `plugin.toml`, rebuild all packages together and
  load the standard pack. Unknown manifest capability names are a core bug.
- **Pack identity:** use `../solaris-default-plugins/tools/build_standard_pack.py`
  in a fresh directory per core state. Transfer write ownership explicitly.
  Check `content-receipt.json` input hashes; mixed passes are provisional.
- **Completion:** `Applied` proves move admission (slot/route), not arrival.
  Query native state for arrival/cancellation. Require before/after blocks and
  transfers, not replies, refusal or HP loss ([receipts](plugins/OPERATIONS.md#native-server)).
- **WAL observation:** fold compact `EntityState` postimages as well as full
  `Entity` records. Require saddle and rider changes without a new full image;
  otherwise the observer can retain a dead rider and empty saddle.

## Code

- **WAL:** derive egg, age, cooldown, work and sleep clocks from `(value, base_tick)`;
  full per-tick images cost ~30 MB/tick and 15 GiB RSS (2026-10-16). Idle mobs
  should write no images across N ticks and replay identically. Mark **every**
  persisted entity or stack-count mutation (`appearance_changed`), or payment
  and reward replay can lose or duplicate items (2026-10-13). Test checkpoint,
  action and restart with replay.
- **Equipment:** send `SetEquipment` only to trackers. Self updates overwrote
  selected slots (2026-10-14); assert the actor receives none for itself.
- **API:** require a reader in the same change. Speculative WIT fields forced
  a four-repository revert including seven manifests (2026-10-05).
- **Release:** before tagging, cover every advertised client/loader in the
  [breaker receipt](QA_AGENT_PROTOCOL.md). Narrow RC2 checks missed language
  data, stale mixins and missing NeoForge channel (2026-10-31).
- **Connection:** send idle players `SetTime` every 20 ticks; observe past
  keepalive. For same-world respawn send GameEvent 13, forget and resend view;
  require real Play with rendered chunks. Undo viewer-cache marks on packet
  drops and assert resend. Stream chunks on the pump, not the connection task
  (whole-view encoding took ~11 s debug); bound debug join-to-Play time.
- **Dimensions:** `dimensions_tick::run_tick` removes `other_dimensions` before
  local planning. Count once into `Globals::household_composition` first. Test
  `crate::tick::run_tick` with a member elsewhere, not a direct planner call
  (SpainInteg family 2, 2026-11-28).
- **Detached builder:** `villager/brain.rs` takes the row before `building::work`;
  `inventory::load(VillagerCarry)` then gives `NotFound`. Pass `VillagerState::carry_slots`
  to routing; reload canonical state only in the transaction. F5 stalled
  `spanish_blueprints_finish_through_paid_resident_construction` at 85%
  (2026-11-28). `builder_walks_to_solid_storage_then_selects_exact_site_target`
  must still choose storage with the row detached.
- **Species:** inspect concrete overrides before sharing rules. Stock 26.3
  `Camel.openCustomInventoryScreen` skips `AbstractHorse`'s passenger check;
  cover that exception to the zombie-horse fix.

## Model changes and evidence

- A model switch pauses the goal, not the jobs. Distinguish waiting from paused;
  use `/goal` → Resume in the same session, never restart to resume.
- To attribute a review or promotion, cite the parent's session `.jsonl` and
  `message.provider`/`message.model`, not the bill.
- Kimi Code needs separate device login per host. Never copy OAuth refresh
  families. Without its own login a host has no access (D156, 2026-11-28).
