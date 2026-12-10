# Pitfalls

Mistakes already made in this repository, each with the rule that prevents it
and the check that catches it. Add one in the same change whenever a mistake is
worth not repeating; fold a new case into an existing entry when the rule is
the same. Dates are the owner's time zone (UTC+7). The rules the owner set are
in [RULES.md](RULES.md).

## Controls and tests

**A canonical red/green pair and a scoped player pass were taken for breaker acceptance.**
Camel and skeleton-horse ledger rows were closed before an independent breaker
adjudicated the applicable attack matrix. Exact red/restore and limited client
evidence stay valid; neither substitutes for the verdict. Keep landed code and
reopen the rows until the required scope is exercised. Check: before publishing
`fixed`, read the breaker's verdict and `unexercised_required` list under
[the QA contract](QA_AGENT_PROTOCOL.md#result-contract).

**A later snapshot hid the wrong first respawn packet.** A dry-respawn report
initially called the mismatch unreproduced because its first living MCP sample
started 91.8 ms after reset. The retained wire sent sprint flag 8 immediately
after respawn and cleared it about 50 ms later. Inspect the complete transition
epoch, including the first packet, before describing its outcome. A later local
snapshot cannot establish or refute simultaneous state in an earlier wire
window. Check: name the first post-reset metadata and the sampling interval
separately; preserve unknown fields instead of carrying pre-reset state forward.

**An eating fixture filled an unloaded arena and continued without a floor.**
The Java held-food gate received two `Position is not loaded` replies, then its
actor fell from Y144 into water and died before all food cases ran. Two apples
consumed there were only partial evidence. Admit the fixture chunk before
building, read back both players' support and body clearance, and observe the
actor grounded and dry in survival before exercising food input. Check: the
receipt records the actual block states and starting player state; all four
food cases still run, with no sleep, retry or healing.

**A key-duration wait counted ticks before the key was pressed.** Reading the
client clock outside the queued native press made a requested 45-tick hold last
46 or 47 completed local ticks. Count from the completed tick where the key
actually goes down, release at the requested completed-tick delta, and complete
the action only after releasing every mapping. Check both press and release
against the client's own tick counter on our server and stock. Equal local
spans do not establish equal server-tick phase.

**On-write formatting corrupted unrelated Java during a scoped edit.** Preserve
the bad output and recover from the immutable preimage plus the intended edit,
not another formatter pass. Apply content-addressed edits while the file has a
temporary non-Java extension, then rename it back; do not change global editor
settings. Check: compile the restored source and run its direct callers, with
the untouched public-base behavior retained.

**A lane's "N tests passed" did not include the Rust lib tests, and the squash-land broke the build.**
The native-health lane reported "31 unit tests passed" and asked Main to squash-land its tree; those were the Python harness tests, while the Rust lib tests did not compile — a new `tick_health` field on `TickChannels` was never added to the crash-test initializer (E0063), and it is `#[cfg(unix)]`-only so the bare initializer would also break Windows. Main's `cargo test -p mc-core --lib` caught it after the squash. A reported test count is not a compile proof for the whole tree: before landing a core change, build the Rust lib tests on the landing tree, and when a struct gains a field check every initializer plus its `cfg` gates (a Linux build cannot catch a Windows-only break).

A wrong module-path filter produced two `running 0 tests` passes during the 2026-12-02 test-only integrations; compilation succeeded, but neither named test ran. Treat a zero-test filtered run as no test evidence: list the matching tests, use the actual module path, and require a positive executed-test count. Check: the log names the intended test and reports at least one passed, not merely exit status 0.
The 2026-12-08 Spain integration repeated this mistake: the file is
`construction_carry_release_tests.rs`, but `construction.rs` registers it as
`carry_release_tests`. Nextest's `--no-tests=fail` correctly refused the
filename-derived filter after compilation. Read the `#[path]` and `mod` pair,
then list and run that registered module; a filename is not a test filter.

**One physical line was mistaken for one assertion.** A pre-landing control-A matcher accepted
`assert!(true); assert ! [false];` as one assertion: Rust permits spaces, comments and newlines
between macro tokens, and parentheses, brackets or braces as delimiters. Count assertion starts
in masked source rather than punctuation-adjacent names. Check: spaced single-macro positives
for all three delimiters, and refusals for a same-line or newline-spanning second assertion. A
single macro can also panic while evaluating an argument: its actual panic column must match
the macro call, not an indexing or unwrap operand inside it.

**A configured Git diff hid changed source.** External diff and textconv drivers returned empty
machine-read output for a changed file. Disable both for fingerprints and patch producers;
coordinate readers also fix prefixes and zero context, validate the whole diff, and refuse empty
output or omitted touched paths. Check: a known changed file stays visible with both drivers
configured, while unknown output and untracked control paths refuse rather than map as identity.

**A Python proof imported another checkout.** An inherited `PYTHONPATH` made a missing-candidate
test green by importing the invoking checkout. Clear it in the unittest child; put a check's real
module and runtime inputs inside its candidate instead of restoring the foreign import in a fixture.
Check: an external passing module cannot satisfy a missing candidate ref, while candidate-local
relative imports still produce an observed red assertion and a green restore.



**A fix patch's "before" side was invented, so its control proved nothing.**
In the D123 promotions (2026-11-24) several stored patches carried a synthetic
a/-side: a stub written for the control instead of the real pre-fix code, and
one went red only at a counter the stub zeroed itself. Reviews rejected them;
each was rebuilt from the real pre-image and observed red at the row's own
assertion. The a/-side of a fix patch is the code before the fix, taken from
Git, never code written for the control. Check: every `-` line of the patch
matches `git show <fix_commit>^:<path>`.
A related shape failed on 2026-11-29: the "real old parent" was a commit created *after* the
optimized tree existed, so the control compared two states of the same optimized code rather than
the pre-fix state. Check ancestry, not just the diff: the control's parent must be an ancestor of
the tree that already contains the fix.

**A promotion ran on a moving tree and was refused after its whole build.**
Three promotes on 2026-11-29 captured Main's head, then Main merged another
lane while their control compiled, and `ledger promote` refused with "the tree
being promoted changed while its control ran". Each retry cost a full build.
Run every promote in its own frozen worktree (`tools/dev/wt-new Main<Row>Promote
<tree>`) and merge Main only after it returns; for a client-surface row the
green receipt's tree *and* its server binary's tree must both equal that frozen
head, so pin the server after the last row-docs commit, not before. Check: the
receipt's `tree_head` equals `git rev-parse HEAD` of the promote worktree.

**A full production reversal could not compile, so the control never ran.**
On 2026-11-29 the charcoal and F5 reversals removed types or signatures that
HEAD's retained tests still use (`Product::Charcoal`, the seven-argument
`pickup_point`). A fix-only control keeps the new API and reverses only the
hunks that carry the observed behaviour (charcoal: the `Product::TENDED`
scheduling list; F5: the detached-builder carry read), with every a/-side line
still taken from the real preimage. If the narrow reversal does not flip the
assertion, name the hunk that carries the behaviour instead of widening the
patch until it flips. Check: the reversed tree compiles *and* the row's ref
fails at its own assertion.

The fractional-fall reversal (2026-12-10) also restored `fall_damage`'s old
signature. Its non-test-only patch failed during the test inventory check,
before the proving refs ran. When the signature and behaviour must reverse
together, keep the original test call-site hunks in the committed patch too.
The inventory guard reverses the full diff; the actual control reverses only
the non-test hunks and runs the unchanged proving tests. Keep separately
proved behaviour, such as the airborne rise reset, on both sides.

**A red test was not counted because of how it failed.** A custom `panic!` or
an `.unwrap()` inside a test is classified `unknown`/`fixture`, not an
assertion, so the promote refused even though the log showed the original
symptom (2026-11-29, F5's 85 % stall and the clock drill's unwrap). Either
assert explicitly instead of unwrapping, or map the ref to its panic location
in the row — and write that map as an **inline** table
(`proving_assertions = { "<full ref>" = "path/to/test.rs:line" }`) under
`[[bug]]`: a trailing `[bug.proving_assertions]` subtable swallows the
`promotion` key the stamper appends, so the row silently stayed open after a
"promoted" verdict. Check after every promote: `status` in the row file, not
the verdict line alone.

On a graphical control, a timed-out wait can write an assertion `false` yet
remain `unrunnable` (2026-12-09, mounted camel inventory). Verify the
prerequisites before the player input. After a bounded wait, observe and
assert the whole outcome: the old inventory-key path ejected the already
verified rider and opened nothing, so staying mounted belongs to the outcome,
not setup. Check: the control fails at the named behavior, not a timeout or
launch error; the restored run satisfies every part of that behavior.

Only `ObservationDeadlineExpired` means the probe's own predicate stayed
false after healthy reads. An MCP request timeout or exhausted scenario
budget must propagate without an assertion; otherwise an infrastructure
failure can be mistaken for a product regression. Check that an injected
MCP response timeout and a late state event after both deadlines leave the
named assertion absent.

**A first birth was cited as proof of a second-birth fix.** The 2026-11-29
civilization run's 5 → 6 residents was the same first birth the pre-fix tree
produced, so it exercised nothing the courtship fix changed. An observation
only counts for a fix if the pre-fix tree could not produce it. Check: the
receipt names what the pre-fix tree did in the same situation.

**One resident-route pass was treated as acceptance.** The seed-24
doorway had three geometry passes, but the official same-resident sleep gate
had only one comparable pass when it was promoted. Two repeats on the same
pins opened the door and found clear headroom, yet the fixture resident slept
in another house. Keep geometry and behavior verdicts separate. Check each
variance leg against the same proving assertion and artifact identities before
promotion; include every comparable failed leg, per
[QA gate hygiene](QA_AGENT_PROTOCOL.md#gate-hygiene).

**Controls that could not fail were counted as negative controls.** Three
battle promotions (2026-11-24) were rejected because their counters incremented
only on the reverted side or their assertions were constant on every tree; a
cavalry gate asserted "no 45-degree turns" under a 20°/tick cap that made such
turns impossible; two harness checks were `check(..., True)`. A control goes
red at the row's own symptom on the reverted tree and green on the candidate,
through code both trees share. Check: name the observed value that differs
between the two runs; if the assertion's inputs cannot differ, it is no control.

**Player furnace extraction erased the evidence window being reproduced.** A focused iron-smelting fixture produced a real ingot but found `RecipesUsed: {}` after the player shift-clicked the output: `FurnaceState::take_experience` clears the counter. The reported window is output collected without that player-experience path. A real hopper beneath a newly placed furnace retains the recipe counter while holding the collected ingot; assert furnace output empty, hopper custody and the counter before testing the evidence rule. Never write `RecipesUsed` with a fixture command.

**A frame-level AABB could not separate two authored rigs.** While measuring
`CLIENT-HELD-TRIDENT-ORIENTATION` (2026-11-28) the held trident's drawn item
layer was read from a real-client frame and its world AABB diagonal was going to
be the proof: the createLayer rig spans Y -4..27 (31/16 = 1.9375) and the
pre-image -22..8 (30/16 = 1.875). The measured diagonal was 1.979 — above its own
diameter by the box's rotation slack, which is wider than the 0.0625-block
difference between the two rigs. The diagonal is only a lower bound on the
diameter, so the number cannot separate the two. Check: before asserting a frame
measurement, state the geometric quantity it bounds and compare the slack with
the difference the fix creates; if the slack is larger, the proof belongs in the
rig's own coordinates.

**Synthetic fixtures agreed with our encoder and missed the real format.** The
LZ4 region tests (2026-11) wrote checksums with our own unmasked encoder, while
vanilla masks xxHash32 with `0x0fffffff`, so every valid vanilla LZ4 chunk was
refused and the tests passed. Format and protocol tests read bytes vanilla
produced (a generated world, a wire probe), not bytes we wrote. Check: each
format has at least one fixture from a real vanilla run.

**The vanilla oracle ran one tick more than the scenario said.** `tick sprint N`
runs N + 1 ticks when the tick before it was frozen (26.3 `ServerTickRateManager`
reads the previous tick's state) and N when it ran, so the first 26.3 quirk corpus
(2026-11-27) was recorded up to a tick late per phase and per traced row, and
Krasnokamen looked a tick slow (TNT fuse 89 against 90). An oracle's step count is
measured, not assumed. Check: the vanilla driver compares `time query gametime`
before and after every phase.

**One simulated tick did not put two events in one publication.**
The Nether-return scene (2026-12-05) reported a one-tick game-time advance
and passed on both server binaries: TNT hurt the traveler first, then portal
contact kept advancing during the frozen outer ticks. Align the fuse with the
portal contact window rather than assuming the step count fences both systems.
Check: reversing the delivery-policy hunk must produce the original close
reason, and the restored client must reach Play in the destination.

**The tests were green and the feature was broken.** The tests of a new config
key (D52, 2026-11-19) only parsed the key and never saw the value reach the
server; thirteen tests asserted a constant against its own literal
(`RELIABLE_QUEUE_BOUND == 512`). A test drives the path a player or operator
uses and observes the outcome; delete one that passes with the code returning a
default. Check: break the code under test once and watch the test fail.

**A mock admitted an impossible fixture state.** An autocraft storage test
passed a certified chest at offset `(6, 0, 6)` through a founding-chest lookup
whose radius is 8. Its mocked lookup returned the same chest for both roles,
but real admission excludes it: squared distance 72 is greater than 64. The
control only proved behavior after bypassing admission. Check: drive or verify
the real input boundary before treating an inverse failure as a reachable bug.

**A matching recovered row was taken as proof that the WAL recovered it.** A
live-writer hot copy was refused (2026-11-07), and rows that matched did not
show whether the checkpoint, the selected root or the replay produced them. A
recovery claim fences its source (stopped, or a consistent snapshot), shows
what the last checkpoint held and what only the WAL held, and names the root it
opened. Check: `krasnokamen world probe` and `world census` on the stopped world
([offline subcommands](development/constantinople-fixture.md#offline-subcommands)).

**An A/B pass with a negative control was taken to prove the mechanism.**
(2026-11-04) Both show that a change matters, not why. Instrument the cause
before naming it in release text ([release evidence](development/release-and-tags.md#core-release-cut)).

**Spawned was reported as active and sent as accepted.** The one-million-entity
rungs (2026-11-03) died in an 8 GiB cgroup OOM, and a 16k-mob fixture refused a
17 MB checkpoint manifest made mostly of scheduled fluid ticks. A scale claim
needs that rung's crash-and-reopen receipt and counts what the server ticked
and accepted. Check: the receipt names the rung, its entity count after reopen
and its peak RSS.

**A "fresh seed" run reused a run directory.** Persisted world metadata
overrode the configured seed (2026-08-28). A fresh-seed claim starts from an
empty run directory. Check: read the seed back from the world's metadata.

## Claims, commits and pipelines

**Results named a head that held nothing.** Workers reported done with receipts
while their head was still the base and the change sat staged, uncommitted
(2026-11-14). A result names a commit that exists on your branch and contains
the change, and its receipts come from that tree; a gate receipt binds HEAD plus
the uncommitted state, so commit anything unrelated only after the promote.
Check: `git -C <worktree> log -1 --format=%H` is the head you report and
`git -C <worktree> status --short` lists none of your files.

**A lane committed after its gate, so the receipt stopped matching the tree.**
(2026-11-28) The gameplay lane gated `ISSUE-1-09` at `503e95bd03e3` and then
committed the evidence in `af014f2d7788`. `ledger promote` refused the receipt
on the new HEAD. Keep the candidate frozen until promotion and continue other
work in a separate tree. Check that the receipt's HEAD and working-state hash
match the tree being promoted.

**A receipt written during a probe invalidates the probe.** (2026-11-29)
`ledger probe` fingerprints the candidate (HEAD plus uncommitted diff and untracked
files, `docs/bugs` and `.analysis` aside) at start and end and marks every row
`unrunnable(tree changed during probe)` when they differ. Writing
`receipts/SpainCloseout/LEDGER.md` while the run was in flight cost a five-minute
rerun for results the code had already produced. Write receipts only after the
probe or promote returns; `docs/bugs/` edits are safe because they are excluded.
Check: `tree_stable: true` in the probe's `probe.json` before quoting its rows.
That exclusion does not apply to `pin-release`: a row-only edit during the
doorway build (2026-12-09) changed the pin's working-state hash and the tool
discarded the compiled artifact. Finish tracked edits, including `docs/bugs/`,
before pinning. Check: the pin's `manifest.json` names the intended clean HEAD.

**A reopened row carried metadata the promoter could not update.** The storage
closeout (2026-12-01) completed every red/green check, then refused to flip
`status = "open" # ...` because the explanation was inline; its stale
`promotion =` key would also have conflicted with the newly appended key. A
reopened row needs a bare `status = "open"` and no live `promotion` key; retain
the old JSON separately as historical evidence. Check both before `ledger
promote`, not after a full control run.

**Ledger listing accepted a row that failed the L2 schema gate.** Two
2026-12-09 additions passed `ledger list` but failed `regressions.run` after
the Rust stages: the saddle row put a receipt path in `failing_first`, and
the native horse title row omitted `regression`. Every row has a regression
list (`regression = []` before a check is registered); `failing_first` is
`reported` or `not recorded`. Put receipt paths in `source` or `repro_check`.
Check new row fields before L2. For a metadata-only correction, rerun the
regression stage with the retained `test-junit.xml` from identical Rust inputs.
Record both tree identities and the metadata diff; do not relabel the failed L2.

**A "already on main" claim was read from a dirty worktree.** (2026-11-28)
A stopped lane reported that F4's builder-shun hunks already sat on `af9094c23`,
citing line numbers; it had read the owner lane's worktree with uncommitted
edits, and Main passed the claim on as an instruction to port tests only.
`git show af9094c23:crates/mc-core/src/settlements/construction.rs` still had
`let tick = state.tick;` at 2205 and `construction_builders.rs` still built
`Vec<(u32, EntitySlot)>` candidates at 257. A claim about a tree quotes
`git show <sha>:<path>`; a worktree file with uncommitted edits describes a
candidate, not the head. Check: the cited line under `git show` matches the
claim.

**The shared checkout advanced after its candidate was frozen.**
(2026-11-28 16:48) The `main` reflog records three client-test cherry-picks
(`d1b0da59f`, `afaabc4b9`, `3d5dd3f40`) after `2216e1069`. It does not identify
who ran them. Receipts for `2216e1069` still apply to that frozen worktree,
not to the new `main`. Check the receipt's tree, not the name of the branch.

**A pipeline hid the failure it should have reported.** A piped test run was
read as green from the last command's status (2026-11-23), and a pin-citation
scan with `rg -o -h` printed nothing, so a cited crash pin was classified
uncited and planned for deletion (2026-11-27). The opposite also bit deploy
scripts: under `set -e` a `| grep -v` filter with empty output exits 1 and stops
the script. Use `set -o pipefail`, read the command's own exit
(`${PIPESTATUS[0]}` or the harness `result.json`), and give every scan a positive
control that must be found. Check: break it once (make the build fail, hide a
known citation) and see the check fail.

**A relayed number was wrong.** An owner decision (D60, 2026-11-19) quoted
"96/96 green" for a driver that number never described and an 8/8 helper count
for the failed script, both passed along from other agents' reports. Never
forward an agent's or advisor's claim as fact: read the receipt or the
`file:line` yourself. A 2026-12-02 queue report also counted blockers on
`ledger list`'s area column and announced zero despite four open blockers; its
columns are id, area, status, severity, so an open-blocker count filters `$3 ==
"open" && $4 == "blocker"` and lists the matching ids. Check: every number in
a report names the receipt it came from.

**Player-visible rows were promoted before the required breaker reported.**
Timeout and team-accent `ledger promote` runs marked the rows fixed while the
independent 8d7 breaker was still running; integration had to reopen both and
detach their live promotion keys (`f819671c09`). Red/green promotion evidence
does not replace the breaker contract. For player-visible work, the breaker
report on the exact candidate and claims precedes `ledger promote` and any
release-ready claim; pushing unaccepted code is allowed, accepting it is not.
Check: the retained breaker REPORT names that candidate and every claimed
surface before the row reads `status = "fixed"`.

**Release notes claimed more than the receipts showed.** RC4's Windows note
rested on three runs of which only two used fresh profiles, and three of the four
RC5 review rejections were claim errors, not code. Every note claim names its
receipt and run count, read from the receipt itself; say "3 of 3", not "always",
and "not run" for an unrun platform. Check: `.analysis/releases/<tag>/claims.md`
maps each sentence to a receipt before review
([release text](development/release-and-tags.md#core-release-cut)).

**A live long run was declared dead from one empty `ps`.** A `ledger promote`
(2026-11-28) was still running — `proc://` showed it up, its cargo child was alive
on stage 8 — when one `ps -p <pid> -o etime=` printed nothing and a duplicate
promote was launched, then a pitfall entry was written claiming the first run died
silently. A run's liveness is the runner's own registration (`proc://<name>`) and
its child processes, never a single `ps` line; before relaunching, check both, and
before writing an incident entry, check that the claimed failure reproduces.
Check: `proc://<name>` says exited/absent and no child of it is alive, or the log
carries its final `exit=`/`[ledger]` line.

**Open rows sat 13 hours without executors.** On 2026-11-28 the turn ended after
the SUMMON promotion and the next worker (BEDPatch) was not started until 15:08,
while `docs/bugs/rows` held 198 open rows (4 blockers) and nothing else was
dispatched on them. The cause of that dispatch gap is not established; open
hypotheses are (a) no turn-boundary check that counts open ledger rows,
(b) dependence on a single worker whose handoff ends the turn, (c) lanes closed
without replacements being started. The queue is `docs/bugs/rows`, counted by
`python3 -m tools.harness ledger list`; a stale cursor is deleted, not appended
(D147 as amended by D148, incident receipt receipts/D147/D147-QUEUE-SINGLE-SOURCE.md,
ledger rows). Check: a closing report quotes `ledger list`'s open count and the
next rows with owners.

**An old or combined lane tip was mistaken for the reviewed fix.** On
2026-11-28 Main aborted two F1 merge attempts: the first also included unreviewed
F3 persistence changes, and the second targeted the commit marked `changes`
while the F1 amendment was still uncommitted. Check: before merging, compare the
incoming commits with the intended family and match the exact head to the review
and amendment in `receipts/D142/SPAIN-DISPOSITION.md`.

## The owner host

**A relative path edited Main instead of the worktree.** File tools resolve a
relative path against Main's checkout whatever the shell's `cd` says; a
worker's relative `crates/...` edits landed in Main (2026-10-16). Use absolute
worktree paths in every command and file tool. Check: `git -C <main> status`
shows none of your files; to investigate, look for successful relative edits in
the agent transcript ([creating a worktree](development/worktrees-and-integration.md#creating-a-worktree)).

**A path-derived work root broke linked worktrees.** Replacing the hardcoded owner-host root with `Path(__file__).resolve().parents[3]` worked from Main but resolved a linked checkout to `<runtime>/wt`, so `check_host()` looked for `<runtime>/wt/solaris` and a promotion had to be cancelled (2026-12-02). Derive the shared root from `git rev-parse --path-format=absolute --git-common-dir`: its parent is the core checkout for both Main and linked worktrees. Check: `tools.dev.test_wtlib` creates a real temporary Git worktree, imports the helper from both checkouts and calls `check_host()`; also run the check in the actual linked promotion worktree.

**A nested promotion failed before its tests because its scratch paths were too long.**
The child `mem-run` needs the real systemd user bus: isolate game settings and audio in the client, not the invoking scope's `XDG_RUNTIME_DIR`. Separately, the guardian's Unix socket needs a short path even when the running command uses a long `TMPDIR`. Check: `test_long_tmpdir_does_not_prevent_guardian_start` runs a real scope and writes into the supplied scratch directory.

**Directories were deleted by age, and some were not caches.** A cleanup
(2026-11-16) removed 54 directories under `targets/` because they were idle for
two hours and not on the keep list; they included fixture inputs that are now
lost, a pinned Horizon build, Loader Gradle outputs and perf fixture caches that
reports cited. Delete only with per-item proof: no Git work, cited nowhere, not
on `DISK-KEEP.txt`; build caches go through `slot-gc`. Check: the proof list is
written before the first `rm`, and `tools/dev/wt-done` refuses a tree whose
`.analysis` holds worlds, WAL, stores or crash copies.

**Cited pins and raw WAL were deleted after a scan that did not look
everywhere.** A pin classifier (2026-11-27) searched two receipt lanes. Of the
407 deleted clean pins, 357 had matching short hashes elsewhere under `receipts/`;
that includes bare commit mentions, not just pin citations. Some receipts named
deleted pins explicitly. A raw-data list also removed WAL batches cited by a
battle handoff as evidence for two blockers. A rebuilt pin is not guaranteed to
match the old binary hash. A deletion scan covers all of `receipts/`, tracked
files and the ledger; failed runs, controls and cited data are never deleted.
Check: the scan finds a known citation before anything is unlinked.

**A full disk looked like a hang.** The journal died, no subscriber saw its
channel close, and an L2 run hung for 54 minutes (2026-10-09). When a gate
hangs, check free disk first. Check: `df -B1G --output=avail /run/media/kaiserroman/games`.

**A nested cache lease hid the only reclaimable slot.** Taking the normal
target-selection path before GC protected warm rebuilds but also claimed and
re-marked an idle foreign cache on a cold launch (2026-12-05). Before GC,
lease only an exact same-tree target and check its marker under both locks.
A cold launch selects after collection and the second exhaustion check.
Check: in a private pool an idle warm target survives, while an idle foreign
target is reclaimed before reuse; a separate running owner's slot survives both.

**A daemon started inside a runner scope kept the scope alive.** An sccache
server started inside a slice kept its scope populated, and orphaned scopes
made admission refuse work on an idle machine (2026-10-24). Never set or
override `RUSTC_WRAPPER`: the runner starts the cache wrapper itself. Check:
`systemctl --user list-units 'krasnokamen-mem-run-*'` shows no scope of yours
after the command ends.

**The running watchdog predated the source fix being diagnosed.** Freeze logs
(2026-12-03) named memory pressure with 32 GiB available, and the runtime file
already had the headroom guard from `6efe8db015bd`; the live unit was still the
2026-12-01 process executing the outer checkout's older script without that
guard. A FIFO reconcile thawed the scopes but did not identify the cause. Read
`systemctl --user show solaris-heavy-watchdog -p MainPID -p ExecStart` and the
running source before patching a daemon. Restart it stop → thaw every scope →
start from runtime; verify zero frozen scopes, every registered command still
alive, and the existing jobserver FIFO taking the no-reset branch with live
commands. Check: the unit's ExecStart names the runtime script and the next
natural command completion returns its jobserver tokens without a FIFO reset.

**An OOM killed the agent with every child.** On 2026-10-02 the laptop ran out
of memory and the kernel killed the 15 GiB agent process and all its children
(the worktrees survived). Agent hosts and language servers live outside the
heavy slice, so their memory has to be counted beside it; heavy commands run
only through `mem-run.sh`, whose per-scope `MemoryMax` and watchdog keep them
inside the slice. Check: the `mem-run: scope` line shows the command's cap
([heavy commands](development/heavy-commands-and-memory.md#the-machine)).

**A cold all-targets promotion guard OOM looked like a five-minute timeout.**
On 2026-12-04 `cargo nextest list --workspace --all-targets` under the 12 GiB
promotion scope inherited `CARGO_BUILD_JOBS=32`; systemd recorded `oom-kill`
and the harness reported exit 143 at about 300 seconds. Four jobs let the
default profile finish but the CI profile still OOMed. Do not classify exit 143
as a deadline or weaken the guard: inspect the scope's OOM record, and for a
composite commit use a real Git-preimage `patch:` containing only the row's
behavior hunks so the guard keeps every target of the owning package rather
than rebuilding the workspace. If a workspace-wide guard is unavoidable,
bound Cargo jobs further instead of repeatedly cold-restarting it. Check:
both profiles list the intended tests within the same memory scope without
an OOM kill.

**A full correctness run had less time than the previous green.**
The 2026-12-10 harness batch was given 1,200 seconds after the previous
complete L2 took 1,245. The outer deadline interrupted two world-conversion
tests that had passed in just over 300 seconds on the previous run. Set the
outer deadline from the previous complete run, including cold compilation
and ledger checks. In an interrupted run, distinguish killed tests from
assertions that failed before cancellation; an isolated pass does not make
the integrated run green. Check the terminal `result.json` before landing.

**Taking the exclusive lock before the scene slot deadlocked the host.** Gates
hold a scene slot while they wait for the `-x` lock (shared), so a `-x` window
that then waits for a scene slot blocks every build and gate; on 2026-11-14 one
did so for about 50 minutes. Take the scene slot first: `scene-slot.sh mem-run.sh -x COMMAND`.
Check: inside `KRASNOKAMEN_EXCLUSIVE_WINDOW`, `scene-slot.sh` reuses the
ancestor's slot or refuses with exit 75
([locks and lanes](development/heavy-commands-and-memory.md#how-toolsdevmem-runsh-works-current-since-2026-10-28)).
A private test lock directory does not override a real ancestor slot. The
2026-12-04 integrated correctness run inherited the caller's slot, so the
private probes saw success instead of exit 75 and held no private lock. Clear
the inherited scene and window markers in the fixture. Check: run the same
refusal and reuse assertions under an outer slot backed by a private directory.

**Numbers taken on a loaded host were wrong.** Graphical gates failed with
`stale-revision` while a Cargo matrix ran (2026-10-07), and an unpinned server
was CFS-throttled at 23 threads under a 6-core quota while its tick tails were
read (2026-10-10). On 2026-12-04 two shutdown A/B arms each generated 12 fsync
writers on the same disk; both went red, while the same pair run sequentially
both went green, so neither concurrent result measured the code difference.
Measure in a quiet `-x` window from a non-incremental pin, run load-generating
A/B arms sequentially as AB/BA rather than concurrently on one device, name the
hardware and core count, and publish the slow cases too; above a load of about
4 only ratios within one session count. Check:
record `uptime` and the pin manifest beside every number
([performance windows](development/performance-windows-and-profiling.md)).

## Live gates and plugins

Start a failing gate from its receipt
([receipts and failure diagnosis](AGENT_TOOLING.md#receipts-and-failure-diagnosis)),
and classify it (fixture, environment, stale binary, product) before you change
product code.

**A missed crack clear tested two defects at once.** The in-range abort path
checks that the server sends an explicit clear; the out-of-range path checks
that the observer expires an overlay when it receives no clear. An observer
outside delivery range can also miss the packet on stock. Keep the two controls
separate: the server reversal must fail for missing progress with the observer
in range; the expiry check must first show progress and then show that no clear
arrived before the stale overlay disappeared.

**A tick-phase trace missed a real chunk re-admission.** Same-dimension teleport
can admit terrain while refreshing the destination snapshot, outside the usual
dimension tick. A residency witness belongs at the resident map insert/remove
boundaries and must include cache hits. Check: match the exact chunk's events
before departure, while away, and after return; client chunk packets alone
do not prove that the server ever evicted it.

**A stale `-javaagent` can silently disable MCP.** The plain-Java chat scene
(2026-11-29) used the harness's direct Mojang launch, despite a provisional
Gradle command in the failed receipt. Its default agent jar read obsolete
`SOLARIS_CLIENT_MCP_*` variables and silently ignored `KRASNOKAMEN_CLIENT_MCP_*`.
Pin a compatible built jar with `KRASNOKAMEN_JAVA_AGENT_JAR`; check
`client.log` for the owned `MCP listening` line, not `ResourceManager: vanilla`
or the X11 cursor warning. [Launch finding](../receipts/JavaAgentLaunch/FINDING.md).

**The snapshot variable pointed at the server binary.** A civilization gate
(2026-11-28, `receipts/GateProgram/CIV2-ENV-ERROR.md`) ran 55 live minutes and then
died at the birth snapshot with `unexpected argument '--addr'`: the launch set
`KRASNOKAMEN_SNAPSHOT_BINARY` to the pinned `krasnokamen` **server**, while
`village_autonomy_qa.py:705-733` runs that step through `player-scale-bots`, whose hash
check only compares whatever path it is given. Probe the binary's own `--help` for
`--native-snapshot` at launch, and give the bots pin to `KRASNOKAMEN_SNAPSHOT_BINARY`
and `KRASNOKAMEN_BOTS_BINARY`. The reader's spec must be the run's own
`birth-snapshot-spec.json` (`native_seed` 24 here, not an invented 100, which fails as
`invalid native record: identity mismatch`); test it against a retained stopped world
before booking another slot. Check: `player-scale-bots --help | grep -- --native-snapshot`
and one offline snapshot that prints `success True`.

**A gate ran a stale or foreign binary.** `cargo test` does not rebuild the
`krasnokamen` binary; pooled target directories once served another tree's
artifacts (an `unresolved import` of a known symbol, new tests silently
absent); `touch crates/*/src/main.rs` to force a rebuild created empty bin
targets (E0601) and an empty `crates/xtask/src/lib.rs`. A gate counts only for
the binary, plugin package and content it ran. Check: the receipt names the
server binary's path and SHA-256, and it matches the pin you meant.
On 2026-12-04, the next command's `mem-run` rotated an idle slot between
compiling a diagnostic test and running it. For a retained diagnostic, link
and hash the binary outside the pool before the next admission. Check: the
same retained digest is used for all comparison arms, not a path under `targets/`.
Byte-identical server pins can describe different harness trees: the Loader
promotion's reversed Python and clean restore shared the executable digest and
build-input hash. The restore ran in the clean tree but cited the sorted-first
control manifest. Check the manifest's HEAD and `diff_sha256` separately from
the ledger fingerprint; the two hashes represent untracked files differently.
For promotions sharing a frozen candidate, finish all promotions before making
a commit in that worktree: even a docs-only commit changes HEAD. On 2026-12-03
the NativeLease writer receipt commit moved its shared core while the input
scene was queued; the branch retained the commit and the checkout was detached
back to the candidate before admission. If one
promotion has already been committed, use a new branch at the recorded
candidate HEAD for the next one; keep the first commit intact. If another lane
is still running probes, promote from a separate checkout at the same candidate
HEAD. Register the existing pin there with
`KRASNOKAMEN_LEDGER_ROOT=<promotion-root> tools/dev/pin-release <frozen-build-tree>`:
it reuses the pin without building. Setting that variable only on `promote`
does not change where it looks up client receipts. Check: the registration in
the promotion worktree names the server SHA-256 and the same HEAD and tree
fingerprint as each `result.json`.

**A graphical promotion reached its control without a reversed server pin.**
`_release_server` never builds a missing control binary: a green candidate pin
and its `.analysis/ledger-builds` entry prove only the restore; without a
reversed pin the control cannot execute. Before promoting, reverse exactly the row's
`non_test_patch` in a separate checkout at the candidate HEAD and run
`KRASNOKAMEN_LEDGER_ROOT=<promotion-root> tools/dev/pin-release <reversed-tree>`;
copy the candidate's exact registration too. Run `promote` with no explicit
green `KRASNOKAMEN_SERVER_BINARY` and with
`KRASNOKAMEN_LEDGER_ROOT=<promotion-root>` so the temporary control checkout
uses that registry. Check: the promotion's graphical ref is red at its named
assertion, not `unrunnable`, and both manifest fingerprints match their trees.

**A broad fix let read-only actions mutate.** A "status poll completes pending
work" reconciliation let a pending start intent leak into a mutation path. A
reconciliation fix names the exact case it handles (action, intent, state,
epoch), and read-only actions never mutate on a generic condition. Check:
restore the broad condition once and watch the fix's test fail.

**Every plugin command went silent after one step.** The host retires an
instance after an invalid guest answer; causes seen were an operation id outside
`[a-z0-9_-]` or over `MAX_SCRIPT_ID_BYTES` (64), and a storage value over
`MAX_PLUGIN_STORAGE_VALUE_BYTES` (4096) built from an unbounded list. Bound the
value in the plugin (or store a digest) and unit-test the worst case. Check:
`grep 'plugin instance retired' server.log`.

**A WIT change broke every prebuilt plugin.** After a WIT change each old
`plugin.wasm` failed at load (`failed to convert function to given type`); a
guest's API version must equal `COMPONENT_PLUGIN_API_VERSION`. Rebuild every
first-party package and bump each `plugin.toml` in the same change, and bump the
API version only when a surviving consumer needs it; a capability name core's
manifest parser does not know is a core bug. Check: the standard pack loads on
the changed core.

**A shared plugin candidate gave passes that proved nothing.** Gates that ran on
a candidate other agents wrote into, or rebuilt in place, could not be tied to
one core state, and the pack fingerprint fails when inputs change mid-build.
Build each candidate into a new directory with
`../solaris-default-plugins/tools/build_standard_pack.py`, one per core state,
and hand over write ownership explicitly; passes on mixed candidates are
provisional. Check: the candidate's `content-receipt.json` input hashes match
the sources you changed.

**Admission was reported as completion.** An `Applied` move receipt proves the
slot and route check only; the body could still never arrive, and refusal-only
receipts said nothing about the feature working. Arrival or cancellation comes
from a later query of native state; acceptance needs world evidence (block
states before and after, item transfers), not reply strings or HP loss. Check:
the gate asserts the world change ([durable operation receipts](plugins/OPERATIONS.md#native-server)).

**An old full entity image made a successful saddle look lost.** The battle
observer ignored compact `EntityState` postimages, so it kept the dead rider
and empty saddle from before the action. When a gate reads a WAL field, fold
the compact records that own it as well as the full image. Check: the
observer sees saddle and rider changes on the same entity without a new
`Entity` record.

## Code

**Per-tick fields journaled as full images flooded the WAL.** Writing an entity
image whenever a per-tick clock changed (egg timers, ages, cooldowns, work and
sleep clocks) produced about 30 MB of WAL per tick and 15 GiB RSS (2026-10-16).
Store `(value, base_tick)` and derive the current value. Check: idle mobs write
zero images over N ticks, and live state equals replayed state.

**Entity changes that skipped the journal lost or duplicated items.** Changing
persisted fields of an existing entity, or an item stack count, without marking
it changed (`appearance_changed`) kept it out of the WAL: after checkpoint and
replay a payment was journaled but the entity state was not, or a reward
replayed twice (2026-10-13). Every mutation of persisted entity state marks it
changed. Check: the regression runs checkpoint, action and restart with replay,
not only in-memory ticks.

**A player was sent their own equipment update.** The client wrote the
main-hand item into its selected slot (2026-10-14). Equipment updates go to
trackers only. Check: a test that the acting player receives no
`SetEquipment` for itself.

**Speculative API fields cost a four-repository revert.** WIT and API fields
added for a path that was later abandoned had to come out of core, SDK, tools
and seven manifests (2026-10-05). Add a field when a caller needs it. Check:
every new field has a reader in the same change.

**Release content gaps passed narrow checks.** RC2's content bundle lacked the
language file, Loader mixins were stale and NeoForge declared no channel;
only broader player-path checks found them (2026-10-31). A release candidate
passes the player path on every advertised client and loader before the tag.
Check: the [break-it protocol](QA_AGENT_PROTOCOL.md) receipt covers each
advertised client.

**An idle player's client stalled.** The server sent nothing to an idle player,
and the vanilla client stopped. Send `SetTime` periodically, as vanilla does
every 20 ticks. Check: an idle client stays connected past the keepalive window.

**A same-dimension respawn left the client on the loading screen.** The respawn
burst lacked GameEvent 13 (start waiting for chunks), and the server did not
forget and resend the view. Send both. Check: a real-client respawn reaches
Play with chunks rendered.

**A dropped best-effort packet left a mob invisible forever.** The server had
optimistically marked the viewer's cache before the packet was dropped. A drop
undoes the mark. Check: a test that drops the packet and sees it sent again.

**Encoding the whole join view on the connection task starved the client.** It
took about 11 s in a debug build. Chunk streaming belongs to the pump, not the
connection task. Check: join-to-Play time on a debug server stays bounded.

**Planning cannot see the sibling dimensions.** `dimensions_tick::run_tick`
takes `other_dimensions` out before any local tick, so a planner that scans
`state.other_dimensions` sees nothing during production and only tests that
call it directly see the other worlds (founding household admission, SpainInteg
family 2, 2026-11-28). Count cross-dimension facts once into a global authority
(`Globals::household_composition`) before the worlds are taken. Check: a test
through `crate::tick::run_tick` with a member in another world, not a direct
call.
**A route hook that reloads the canonical carry stalls every builder.** The
brain detaches the villager from its entity row (`villager/brain.rs`) before
`building::work`, so `inventory::load(VillagerCarry)` answers `NotFound` there;
F5's bank admissibility probe ran that load from the route hook and every
builder lost its storage target once it stood away from the chest
(2026-11-28, `spanish_blueprints_finish_through_paid_resident_construction`
stalled at 85%). Pass the load the caller holds (`VillagerState::carry_slots`)
into route planning and load the canonical image only where the transaction
runs. Check: `builder_walks_to_solid_storage_then_selects_exact_site_target`
takes the villager out of the row, calls `work`, and still expects the storage
cell.

**A superclass check was assumed to hold for every subclass.** The zombie
horse inventory fix first applied the occupied-mount check to all mounts.
Stock 26.3 `Camel.openCustomInventoryScreen` overrides `AbstractHorse` and does
not check passengers. Check the concrete method and cover the stock exception
before moving a species-specific rule into a shared path.

## Model changes and evidence

**`⏸ Goal` and "Waiting for N background jobs" are not the same state.** A
model change pauses the goal: it does not resume by itself, and the session
must not be restarted to get it back. Resume it with `/goal` → Resume in the
same session. Check: after a model change the goal reads paused until resumed,
and the jobs keep their own state either way.

**Which model did the work is read from the transcript, not from the bill.** A
cost counter says what was charged, not what answered. The parent's `.jsonl`
carries `message.provider` and `message.model` per message, and that is the
only evidence of the model behind a result. Check: name the session file and
the field that shows the model, not a dollar figure, whenever a review or a
promotion depends on who produced the work.

**Kimi OAuth families never move between machines.** The Kimi Code login is a
device login per host: copying the refresh-token family from one machine to
another is forbidden. Every host logs in on its own. Check: a host that has not
done its own device login has no Kimi access, regardless of what another host
holds (owner D156, 2026-11-28).
