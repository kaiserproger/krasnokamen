# Running agents

The [owner rules](../RULES.md#work) set queue order and when temporary
concurrency limits apply. This page describes assignment, integration and timing.

## Size and roles
### Bug queue and progress reports

At resume, goal start and before an owner progress report or release decision,
Main restores the existing ordered TODO list and the direct owner requirements,
then reconciles them with `docs/bugs/rows` and `python3 -m tools.harness ledger list`.
Both the original TODOs and the ledger repairs are mandatory; neither replaces
the other. Keep original wording, rank, owner, results and remaining proof.
Link matching ledger IDs and evidence in the existing TODO/row records without
merging away separate obligations or creating another queue file.

Name material open bugs and, for the next eligible TODO and ledger repair, its
owner and concrete result or blocker. If no repair is active and an unblocked
priority item exists, schedule it within the owner's current limits or report
the explicit higher-priority owner decision or frozen-client constraint that
prevents it. New requests append unless the owner explicitly reorders work.
This is not a full ledger audit on every turn, nor does every open bug
automatically block release. Only the ledger promotion path marks a bug fixed.

For the existing progress report, give the interval and trees, IDs closed by
canonical promotion, new IDs and reopened IDs separately. From existing
receipts and session timing, give Main's response count and model seconds,
handoffs per completed chain, and elapsed time from assignment to integration
and from integration to acceptance. A landed fix is not a closure; an
unfinished interval is not zero. Compare like intervals: 108 minutes and 45
responses are diagnostic reference points, not a deadline, quota or gate.


### Announcement stabilization mode

The November announcement's [acceptance criteria](../DEFINITION_OF_DONE.md#finite-announcement-acceptance)
apply to that announcement. Its former staffing and build-token limits are not
current fleet policy: use the [owner-host limits](../RULES.md#agents-and-the-owner-host).
Keep the standing committee and required independent verdicts, including two
for persistence and D7 changes. A sealed review input is immutable: correct it
in an addendum naming both identities; never rewrite its evidence or treat a
hash as recovery of missing bytes.

The laptop is the owner's working machine (owner D56, 2026-11-19: «а с чего
ради вы решили сегодня вечером записывать без предварительного уведомления
меня? … я ща работаю например»; addendum: «гнать прогоны - разрешаю.
перехватывать экраны мышь клаву - не разрешаю»). Runs on the laptop are
allowed (headless, in their CPU box, CPUs 4–11, under the ordinary GO flow).
Taking over its screens, mouse or keyboard is not: no game windows, virtual
monitors, window moves, screen recording or input on the owner's desktop
without his explicit permission for that run.

No new paid top-ups, saved resets, accounts or provider/credential changes
without explicit owner authorization. Main's process/session/model stay
as-is: this spending brake is not a restart or a claimed dollar-budget cap.

- **Assign by symptom.** Check ownership and existing proof before dispatch;
  `ledger probe` is useful when evidence is missing. Give related rows to the
  executor already working on that product path. Reserve the required review
  and breaker capacity; do not start another investigation of the same failure.
- **Nested delegation.** A worker definition names the worker types it may
  spawn (`spawns:`), but a worker spawns only when its brief allows it. The
  spawner gives disjoint write sets and reviews every returned diff itself (see
  [review committee and breaker](review-committee-and-breaker.md)).
- **Models** are chosen by Main per lane, by task and budget
  ([generalist roster](#generalist-roster)). Briefs link the standing reviewer
  requirements in AGENTS.md rather than restating them; a specifically named
  reviewer cannot be replaced or an older review relabelled without owner
  authorization and actual source coverage. Reserved provider limits remain binding.
- Deploys to the test server are batched until the owner says deploy.
- **New process rules replace or become checks.** A rule written after an
  incident must replace an existing rule or become a tool check (main-guard,
  in-use registry, preflight), not add prose: post-incident remedies mostly
  add coupling and complexity, and every rule is one more thing a worker must
  hold ([Cook](https://how.complexsystems.fail/), point 15). Delete the rule it
  replaces in the same change. A check fails only on what it names: one that
  fails ordinary correct changes is fixed or deleted, never routinely raised
  or skipped, because a check everyone learns to override defends nothing.

### D83 operating structure (2026-12-08)

The owner authorized eight implementers: six in Core gameplay (including the
already-running settlement streets lane) and two in Native client and harness
proof. Two Sol 6.2 area leads assemble and check isolated candidates, one per
area. This is the staffing for this work, not a standing cap. Do not assign
Anthropic or Mistral to this wave; the standing independent reviewer and auditor
remain separate from implementation.

Implementers coordinate shared paths, exact proof inputs and blockers directly
with the affected owner and their lead. Leads coordinate cross-area dependencies
with each other and send Main one immutable integration package or the concrete
blocker. This adds no approval step: Main maintains the one order, runs the
combined L2 and is the only writer of shared `main` and public refs
([publication rules](../RULES.md#commits-reviews-and-publication)).

### Generalist roster

One executor owns each chain, including its repro, fix, regression and scoped
checks. While a check runs, do other work on that chain; consume its completion
once. A build wait is not a reason to take another row or hand the job to Main.
Send one package when Main can land the fix: row and original repro refs,
commit or patch, scoped receipts and the exact outstanding acceptance run and
its owner, if any. Keep responsibility for that run after landing. Main
integrates or resolves a named dependency rather than routing intermediate
results or asking for status.

- **Reviewers and breakers are not generalists.** They are separate, read-only,
  and from a different vendor than the author where possible.
- **Acceptance-test authors are not implementers (owner D60, 2026-11-19).**
  For a feature Main briefs a separate agent with the owner decision text or
  the minecraft.wiki page and the feature's interface, never the implementation.
  It writes the acceptance test and the live-run scenario and never edits the
  implementation ([feature acceptance](../DEFINITION_OF_DONE.md#feature-acceptance)).
- **Model by task and budget.** Main assigns models using the
  [current model roster](#current-model-roster) and any owner restrictions for
  the active wave. The November choices and edit-failure measurements are
  historical (`receipts/Stage3/PLAN.md`, owner D46 and D47), not routing rules.
- On actual context loss, use the [existing handoff](#handoff-across-context-loss-or-to-another-person);
  a completed step needs neither a fresh context nor a handoff file.

### Model routing while Claude is out (owner D69)

Owner D69, 2026-11-20, reported the Claude weekly limit at 98%. Owner D83,
2026-11-22, reported Claude unavailable until Monday 23 November 11:00 and
Mistral until 1 December (no reset time specified). Decisions:
`receipts/Stage3/OWNER-DECISIONS-20261117-1000.md` D69, D83 and D84.

This section records historical routing. See the [current model roster](#current-model-roster)
for new assignments.

- **Main** was routed to Opus with Sol 6.2 as fallback
  (`anthropic/claude-opus-5-5` → `openai-codex/gpt-6.2-sol:xhigh`).
- **Critical jobs** went to Sol 6.2 (`worker-sol`) with independent reviews.
  Owner D84 replaced the unavailable Mistral seat with actual Sol 6.2
  (`openai-codex/gpt-6.2-sol`) for that period.
  Keep two separately conducted independent verdicts where required;
  an author cannot review its own change. Sol 6.1 and Sol 6.2 can be distinct
  reviewers when independent of the author, but both are OpenAI, not
  vendor-diverse. If an independent second reviewer cannot be arranged for an
  author, keep the review blocked. D83's already-completed Astra review of
  CORE-DROP remains valid for its exact scope; do not rerun it to change models.
  Critical means the classes D47 sent to Opus (persistence, protocol, item
  custody) plus release-tag reviews (laptop reading, open to the owner's
  correction). Original tests, negative controls, L2 and release gates remain.
- **Main-load routing** used DeepSeek (`worker-deepseek`) with independent Sol
  review. Anthropic dispatch was suspended: fallback to Sol or Terra could make
  a nominal Anthropic review fail the vendor-diversity requirement. GLM 5.3
  review was discussed but not authorized by that decision.

### Current model roster

Keep active agents and the current goal running; do not restart or reassign
them to change models. For new, independent, bounded fixes, prefer a fast
available executor that has served an actual tool turn, including
`opencode-go/muse-ember-1.1-free:high`. Reserve Sol and other slower seats for
complex work, integration and required independent review. Route free seats
to fixes they can finish and verify, not to keep seats occupied. Do not route
around a provider safety refusal or change accounts or quotas to dispatch
work. (Owner decisions, 2026-12-04 and 2026-12-09.)

Give Ember a new task ID and fresh session for a different checkout or write
set. Revive it only for the same assignment and checkout when the session is
usable. After a confirmed output loop, keep the worktree but start a fresh
session with the next step, completed checks and receipt paths, not the loop
transcript. Name absolute edit roots and shell cwd in the brief and check
diff ownership at intake; session isolation is not a file permission boundary.

- **Main** (`modelRoles.default`): `openai-codex/gpt-6.2-sol:xhigh`.
- **Advisor** (`modelRoles.advisor`): `openai-codex/gpt-6.1-terra:xhigh`.
- **Kimi** executes architecture work, including persistence, protocol and item
  custody design and [module extraction](refactoring-and-audits.md). The
  `worker-kimi` and `worker-kimi2` seats use plain `kimi-code/k3.1-pro:high`,
  not the double-quota highspeed variant. Kimi Code uses a separate device login
  per host; never copy its OAuth refresh family between machines.
- **Mistral** can execute and review where the owner has not excluded it for
  the active work. Required reviews remain read-only, independent and from a
  different vendor than the implementer.
- **DeepSeek** can execute where `opencode-go/deepseek-v4.1-flash` is available.
  Generalist executor seats also include `worker-sol62` (Sol 6.2),
  `worker-sol` (Sol 6.1) and `worker-terra` (Terra 6.1).
- **Gemini Neon** in the owner's existing Antigravity terminal can own a large
  task from design through implementation and scoped proof, not just review.
  Send the outcome, private worktree, write scope and return address via
  [`hc send`](../RULES.md#agents-and-the-owner-host). Include this instruction:
  “Before ending your turn or as soon as blocked, run `hc send <return-address>
  'task ID | done, partial or blocked | result | checks and receipt path or blocker'`
  and check the exit status.” Substitute Main's actual address in the brief.
  A local reply, `idle`, or delivery acknowledgement is not a result. After
  cancellation, resume from the last completed action and report that state
  first. Neon cannot independently review its own changes.
  For that terminal, record the conversation ID, final `PLANNER_RESPONSE`
  step and its `model` from the Antigravity transcript, not the model picker.
- Selectors are read from `omp models` on the host. Roles are written by the
  `/model` picker or `config.yml`; `omp config set modelRoles.*` fails with
  unknown setting.
- For a handoff or review receipt, record the serving `message.provider` and
  `message.model` from the session transcript. A seat name or configured
  selector is not evidence; report any fallback under its actual identity.

### Fleet speed rules

Owner, 2026-11-17, from the transcript audit `receipts/FleetSpeedAudit/REPORT.md`
(about 60% of active agent time was spent waiting on the agent's own gates,
tests and builds; 55 h on Main, IRC or peers; 14% of edits failed).

- **Short work root.** `/var/tmp/w` is a symlink to `<work>`; briefs and
  commands may use it (`/var/tmp/w/solaris/tools/dev/mem-run.sh` is Main's
  runner). If it is missing, recreate it with
  `ln -sfn /run/media/kaiserroman/games/solaris-work /var/tmp/w`.
- **Gates.** Freeze one integrated candidate for compatible checks. Share its
  pin and receipts only for the exact identity (tree, binary and inputs),
  environment and scope. Required repeats, independent checks and each row's
  fix-reverted negative control are distinct evidence. A client row stays open
  until its original refs and original or stricter real-client scenario pass,
  the required controls and breaker pass, and `ledger promote` records it.
- **Hand-in.** A finished branch merges cleanly into current `main`: merge
  `main` into it in the worktree, resolve conflicts there and rerun the
  affected L0 before sending the result. Independent parallel branches cannot
  both fast-forward `main` after the first lands, so Main applies a batch in order on a
  separate integration branch, rechecking each before applying it, runs the
  merged-tree checks there and then moves `main` with one `--ff-only`.
- **Do not block on Main.** Escalate only the decision or prerequisite the
  executor cannot resolve. Continue any unaffected work on the chain.
- **Ledger reads.** One row is one file: read
  `docs/bugs/rows/<ROW>.toml` (or `python3 -m tools.harness ledger show <ROW>`);
  `ledger list --status open` names rows without opening them. Never assemble
  the whole ledger to find a row.
- **Ledger edits.** `python3 -m tools.harness ledger edit <ROW> --set 'key = value'`
  or edit that one file; `status`/`promotion` only through `ledger promote`.
- **Edits.** Re-read the exact range right before editing it.

## Briefs

A brief carries only what is specific to the task. Everything standing lives
in the owning docs, which every agent reaches through AGENTS.md: link them,
never restate them. Restated rules go stale (14 managed skills still described
memory slots and a GO after the runner dropped both; deleted 2026-11-07).

```text
# Target     rows or paths (ids only; attach `ledger probe` output for rows)
# Base       <sha>; worktree name
# Claim      task id and timebox; Main runs `task-claim` before launch (below)
# Check-in   task id, logical agent and exact lease id from `fleet-status --task`;
#            record actual phase edges, no heartbeat (see claims and fleet status)
# Write set  owned files and dirs; everything else read-only
# Module     a new feature only: its module or crate path, host module, the one
#            registration point, exported interface; largest-cycle module count
#            from code-health not higher ([new features are
#            modules](adding-a-feature.md#new-features-are-modules))
# Evidence   per row: cargo:<crate>:<test> | harness:<profile> (real client) |
#            review-only
# Commits    none (leave the diff and its SHA-256) | local commits on the branch
# Limits     only constraints specific to this chain (e.g. authorized
#            subagents); shared resource limits come from the owner rules
# Waiting    never end your turn while a background job you started is still
#            running: a subagent that ends its turn is disposed and the job dies
#            with it (owner, 2026-11-18: Perf1M's pin build, CutTick's L0 and
#            CutEdgePlan's re-check died this way). With nothing else to do,
#            call `wait` on that job. Never poll; never run sleep loops in eval
#            or bash.
# Turns      batch independent relevant reads into one turn when there are
#            several; a dependent read may follow (owner, 2026-11-15: LLM time
#            was 22% of 90 agents' day)
# Deliver    the result template below
```

Standing rules a brief links and never repeats:

- Precedence and conduct: the [Agent Constitution](../AGENT_CONSTITUTION.md)
  now points to the [owner rules](../RULES.md#which-rule-wins) and pitfalls.
- Heavy commands, runner caps, the `-p`/`-x` lanes (no GO), disk floor:
  AGENTS.md "Build and validation",
  [heavy commands](heavy-commands-and-memory.md#disk).
- Worktrees (`wt-new`, `wt-done`), absolute paths, release binaries
  (`pin-release`, never a per-agent release build), commit policy, owner
  checkouts untouchable: AGENTS.md "Git, local state and sibling
  repositories", [worktrees](worktrees-and-integration.md).
- Evidence, negative control, real-client gates, quality labels: AGENTS.md
  "Build and validation", [real-client gates](real-client-gates.md),
  [definition of done](../DEFINITION_OF_DONE.md); breakers also the
  [QA protocol](../QA_AGENT_PROTOCOL.md).
- Blockers, messages and delegation: [agent rules](../RULES.md#agents-and-the-owner-host)
  and the result template below.
- Hygiene (owned here): no `git checkout/restore/stash/reset` or whole-file
  copies over shared sources; delete only your own artifacts by exact path;
  kill only your own PIDs; keep your files compiling.

Result template (the LAST message; acks go through messages):

```yaml
status: done|partial|blocked        # implementers
verdict: pass|changes|blocked       # reviewers and breakers instead of status
base: <sha>
head: <commit>        # or patch: {path, sha256}
changed_files: []     # [] for reviewers and breakers
rows:                 # ledger work only
  - {id, state: fixed-unproven|already-fixed-at-base|not-reproduced|open, check, negative_control: <receipt>|none}
validation: [{cmd, tree, result, receipt}]
plan: <receipt of `python3 -m tools.harness plan`; every gate it lists is in validation or gaps>
gaps: []              # only items outside the agent's reach, each with its blocker
asks: []
noticed: []           # wrong things seen outside the brief, each with evidence
```

Reviewers add `findings`, `validation_gaps` and `confidence`
([reviewer](review-committee-and-breaker.md#independent-reviewer)); breakers
add the [QA protocol](../QA_AGENT_PROTOCOL.md#result-contract) fields and its
final `QA_RESULT` line.

- No conversation history forks.
- **Verify every diagnosis in source before relaying it.** An advisor once
  escalated a worker's "unresolved symbol" report into "the committed
  baseline is broken"; `git grep` at the pinned commit showed the functions
  existed and were public (2026-10-24). Briefs cite `file:line` you read.

## Claims and fleet status

Every task an agent works on is claimed, so no two agents take the same task
and an overrun is visible without reading transcripts (owner, 2026-11-11).

- **Claim at launch.** Main runs
  `<work>/solaris/tools/dev/task-claim <task-id> --agent <name> --timebox <min>`
  for every agent it launches (`wt-new` prints the command; the task id is
  usually the worktree name) and `task-release <task-id>` when the agent's
  final result arrives. The claim is the file
  `<work>/fleet/claims/<task-id>.json` (agent, start, timebox, lease end).
- **A claim is a lease, not a PID.** Main's subagents run inside Main's own
  process, so several logical agents share one PID. A lease is live until it
  is released or until start + timebox + grace (default 15 minutes);
  `task-claim --renew <task-id> --agent <name> [--timebox <min>]` starts a new
  lease from now and works only for the holder. A claim of a live lease is
  refused with the holder's name (exit 1); a released or expired lease is
  taken over, and the takeover is logged with the previous holder in
  `<work>/fleet/claims.log` (append-only JSONL of every claim, refusal,
  renewal, release and takeover).
- **`tools/dev/fleet-status`** prints one screen: unreleased claims with
  agent, start, timebox left or `OVERRUN`, and lease end (`EXPIRED ..., can be
  taken over`), scene-slot holders and waiters, and host load, memory and running
  runner commands. Its legacy `BUILD TOKENS` section does not report current
  heavy-slot admission; use the [runner's wait and scope lines](heavy-commands-and-memory.md#how-toolsdevmem-runsh-works-current-since-2026-10-28)
  for that. Main and the owner read it instead of
  reconstructing state from transcripts. Tests:
  `python3 tools/dev/test_task_claim.py`.

### Task timing (D92)

Main includes the task, logical agent and exact lease identity from
`fleet-status --task <task-id>` in the brief. The worker chooses a fresh
opaque session ID (e.g. `python3 -c 'import uuid; print(uuid.uuid4().hex)'`).
Using Main's absolute `tools/dev/` commands, it records a real boundary:

```sh
<work>/solaris/tools/dev/fleet-status --task <task-id>
<work>/solaris/tools/dev/task-claim <task-id> --agent <name> --lease <lease-id> \
  --session <session-id> --seq 0 --check-in start
<work>/solaris/tools/dev/task-claim <task-id> --agent <name> --lease <lease-id> \
  --session <session-id> --seq 1 --check-in build-wait
```

`start` begins `active`; add one to `--seq` for each change to `active`,
`build-wait`, `build-run`, `peer-wait`, `review-wait`, `owner-wait` or `unknown`.
Use `blocked` or `done` at the working session's actual terminal checkpoint.
Main still releases the lease independently. Do not heartbeat, backdate or
run a check-in as a condition for starting work; a refusal is an evidence
gap, not a reason to cancel a running job. No free text, credentials,
commands or transcript content belong in these IDs or the timing log.

Keep the phase `active` when doing work while a background build runs.
`build-wait` means the task is actually blocked on **observed runner
admission**; elapsed time from submission to scope start alone does not prove
admission wait. `build-run` is waiting on admitted build/test work to finish,
not CPU utilization. If the distinction was not observed, use `unknown`;
do not reconstruct a past boundary from a PID or lease. Use the runner's wait
and scope-admission lines and the harness terminal `result.json`
(and its separately captured `[harness] stage=… exit=… in …s` output) for
job timing. `fleet-status --task <task-id> --harness-receipt <result.json>`
shows only receipt status and duration fields separately; it does not
join that job to the task or count it as extra time. A missing terminal
receipt is unavailable, not passing.

Check on phase changes and at handoff, not on a timer. `closed_seconds`
contains only intervals closed by a later accepted edge. The current age is
provisional; it cannot distinguish silent ongoing work from a crashed worker.
`closed_seconds.unknown` is bounded elapsed time with no phase attribution;
`unmeasured_gap` marks intervals without comparable observations. Lease
expiry/release without a terminal edge is not completion. Reports belong
to one lease generation; overlaps across tasks and background jobs must
not be added as independent wall times. These are elapsed agent-reported
phases, not measurements of agent CPU, model processing or productivity.

For a resumed logical session or an incomplete/expired observation on a
still-live lease, explicitly `--check-in start --seq 0` with a fresh
`--session` and `--replace-session <last session>` if one was recorded.
The gap since the previous edge is unknown; a cross-boot gap is unmeasured.
Use the new lease identity after takeover or after renewing an expired lease.

### Handoff at timebox

A timebox expiry is not a deliverable. Keep the same owner while the chain
can advance; renew the claim if needed. On loss of the executor, transfer the
original refs, immutable work, live proof and next action. Do not duplicate
its jobs or writers. Release the claim at completion or explicit transfer,
not at each phase.

## Messaging

- Message active owners by exact id. **Never broadcast to `agent://all`**:
  it wakes completed and idle agents into acknowledgement loops that burn
  budget, and it revives cancelled ones. The one exception is a fleet-wide
  pause (below).
- Measurement lanes need no announcement: `mem-run.sh -x` serializes windows
  itself (see [performance windows](performance-windows-and-profiling.md)).

## Main's integration checklist

Before accepting a returned slice (procedure:
[worktrees and integration](worktrees-and-integration.md)):

1. The diff stays inside the brief's write set, and `changed_files` matches
   `git diff --stat` of that tree. Name the concrete failure or change cost
   and why this is the smallest sufficient correction; a pattern name or
   "legacy" alone is not a reason to change code.
2. Identify the owner of the rule and the invariant that must survive the
   operation, including dependent debits, credits and rejection. Similar
   statements need not express the same rule; shared authority must not be
   duplicated. Module boundaries follow responsibility and independent reasons
   to change, not file count. See [mechanisms](adding-a-feature.md#mechanisms-not-code)
   and [state ownership](../architecture/state-ownership.md).
3. `validation` names the tree and observes the promised result at its consumer:
   dispatch, chat echo or a mock interaction is not proof that world geometry,
   inventory or pixels changed. Reuse green checks only for an identical
   relevant tree, environment and scope.
   An optimisation claim also needs a comparable full workload, the relevant
   latency/memory budget and preserved behaviour under the
   [profiling rules](performance-windows-and-profiling.md), not just a
   microbenchmark or average TPS.
4. **Second way.** Does this change add a second mechanism for something that
   already exists (pinning, server launch, observers, ledger/proof paths,
   config, test helpers)? If so, either migrate the old one in the same change
   or reject it. A mechanism is parallel infrastructure or authority for one
   responsibility; duplicated code at call sites is not one
   ([rule](adding-a-feature.md#mechanisms-not-code)). Example, 2026-11-07: the
   ledger's `.analysis/ledger-builds` registry and its private release build
   were added next to `tools/dev/pin-release`, which left three pinning
   mechanisms for one idea ([open transitions](../STATUS.md#open-transitions)).
5. The touched area's open-transition row: the change moved it forward or left
   it alone; a transition opened or finished updates STATUS in the same change
   ([rule](adding-a-feature.md#open-transitions)).
6. At slice close, update the existing page that owns each changed behaviour or
   material verified lesson; do this before context loss if the lesson is critical,
   not after every command. Keep one owner per fact: a short rule/invariant,
   source or reproducible check, and its limits; link existing coverage instead
   of another summary layer. Distinguish current runtime, design/hypothesis and
   branch-only work. Replace stale normative text and repair incoming links;
   preserve valid historical evidence and verbatim owner decisions as history.
   Every `gaps` entry stays queued with its blocker. Temporary pins/jobs/queue
   state belongs in the ignored handoff cursor, not reusable public instructions;
   never commit secrets, account identities or raw diagnostic/transcript archives.

## Doc coherence check

For a change to agent or acceptance rules, read the touched owning pages as
a new worker would. Replace conflicting instructions at their source, then
run `python3 tools/doclinks.py`; docs alone do not require a reviewer.

## Liveness and recovery

- Check `proc://` once when an agent looks stuck, never on a timer (AGENTS.md
  forbids polling), and the mtime of its session `.jsonl` (find it with
  a glob over the sessions directory; the newest top-level session may belong to
  another project). An agent whose last call is a long wait is idle on a build,
  not dead.
- Some workers stop mid-task ("standing by", "awaiting call") or hit the
  runtime's soft request budget and report "wrap-up"; that is the runtime, not
  the owner. Revive them with `write agent://<id>` and a concrete finish
  condition, or spawn a successor with the handoff file.
- After cancelling agents, list `proc://` once more: same-name orphan instances
  survived a kill and ran for 10-17 hours (2026-10-24).
- Compact transcripts are `<session dir>/<Name>.md` (children:
  `<Name>/<Name>.<Child>.md`). The `.jsonl` files are 5-25 MB: read only a
  bounded tail, never the whole file.

### After an OOM killed the agent host

1. `journalctl -k --since -3h | grep -E 'Killed process|oom-kill:'`: was the
   victim the agent host or a build scope?
2. `free -g`; list surviving cargo/rustc/java/Xvfb/server processes.
3. Per worktree: `git -C <wt> diff --shortstat HEAD` and the newest edited
   files. Worktrees survive; agent state does not.
4. Relaunch one replacement per track in a single batch, with new names. Each
   brief: worktree, predecessor transcript path, decisions already made ("do
   not reopen"), ordered next steps, memory rules, and the first step
   "compile-check through the runner and finish half-applied edits; revert
   nothing".

## Handoff across context loss or to another person

After a real handoff or context loss, resume from the existing queue and the
receipts for its active rows. A cursor may point to the running job, patch or
next action; it does not set priorities or replace the ledger. Check existing
ownership and in-flight proof before dispatching anything.

A handoff before context loss, transfer or reboot (not at each phase) goes into
`.analysis/MEMORY.md` on the owner host and into the result to the owner
elsewhere. It lists for each slice in flight: worktree path, base commit and
branch tip, state (committed, complete but unverified, or partial), receipt
paths, and one next action; a slice building a new feature also names its
module path, host registration point and interface, since new features are
[modules](adding-a-feature.md#new-features-are-modules) and that survives the
handoff. Without commit permission add the tree, the diff
SHA-256 and the changed files. Durable lessons follow the
[slice-close owning-doc rule](#mains-integration-checklist), not a second
tracked knowledge dump.
Older night runs wrote a tracked `docs/NIGHT_RUN_<date>.md`; that is
superseded.

Only an explicit owner instruction or a concrete recorded dependency may
change order. Record the affected ID, old/new position and causal authority;
preserve every other item's relative order. A blocker pauses the owned item
with its rank, partial proof and receipts intact; it does not silently delete
or demote it. Executing an eligible item while another is blocked does not
rewrite their ranks.

Side requests append to the existing queue. Cross-reference overlap rather
than dropping either promise. Deferred work retains its owner-set order and
activation conditions.


## Moving repositories while agents run

Used once (2026-10) to move the repos from the root disk to `<work>`:

1. Find the real mount (`lsblk`, `findmnt`); automounts live under
   `/run/media/$USER/<label>`. Never create a missing mountpoint on the system
   disk.
2. Clean first (inactive worktrees, stale large artifacts, orphan processes).
3. Bulk-copy live, excluding build dirs (`--exclude=/target/
   --exclude=/target-*/ --exclude=/build/`); rebuilding is faster than copying
   millions of small files.
4. The one legitimate broadcast: PAUSE (cancel commands, stop own servers and
   clients, no writes, reply `paused <name>`). Collect acks; kill leftovers whose
   cwd is inside the repos.
5. Final rsync pass, then `mv <old> <old>.old-move && ln -s <new> <old>`; check
   `git status` and `git worktree list` through the symlink.
6. RESUME (shells must `cd` again; first build is a full rebuild). Verify
   `git diff HEAD --stat` matches, then delete the `.old-move` copies. Ask the
   owner to add the disk to `/etc/fstab` with `nofail`.
