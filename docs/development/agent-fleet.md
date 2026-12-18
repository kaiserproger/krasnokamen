# Running agents

[AGENTS.md](../../AGENTS.md) and [owner rules](../RULES.md#work) govern
staffing and queue order. [Runner slots](heavy-commands-and-memory.md#how-toolsdevmem-runsh-works-current-since-2026-10-28)
limit commands, not people.

## Size and roles
### Bug queue and progress reports

On resume, at goal start and before reporting or deciding on release:

1. Restore the existing ordered TODOs and owner requirements. Reconcile with
   `docs/bugs/rows/` via `python3 -m tools.harness ledger list`. Keep both
   obligations, their wording, rank, owners, results and missing proof. Link
   overlaps; never create a second queue.
2. Name material open bugs and the next eligible TODO and repair, with owner
   and result or blocker. If no repair is underway, schedule the unblocked
   priority item or name the owner decision or frozen-client constraint.
   No full audit per turn; not every bug blocks release.
3. For progress reports give interval, trees, promoted IDs, new IDs and
   reopenings separately. Use receipts and session timings for Main response
   count and model seconds, handoffs per completed chain, assignment-to-landing
   and landing-to-acceptance times. Landing is not closure. Unfinished is not
   zero. Compare like intervals; 108 minutes and 45 responses are reference
   points, not gates.

### Announcement stabilization mode

The [finite criteria](../DEFINITION_OF_DONE.md#finite-announcement-acceptance)
apply only to that announcement. Keep the standing committee and independent
verdicts, including **two for persistence and D7 changes**. Never rewrite
sealed evidence: correct by addendum naming both inputs. A hash cannot recover
missing bytes.

The laptop is the owner's working machine (owner D56, 2026-11-19: «а с чего
ради вы решили сегодня вечером записывать без предварительного уведомления
меня? … я ща работаю например»; addendum: «гнать прогоны - разрешаю.
перехватывать экраны мышь клаву - не разрешаю»). Use approved headless laptop
runs within their CPU allocation. No windows, virtual monitors, desktop
recording, window moves or input without explicit permission for that run.

No new paid top-ups, saved resets, accounts or provider/credential changes
without explicit owner authorization. Main's process/session/model stay
as-is: this spending brake is not a restart or a claimed dollar-budget cap.

### Generalist roster

- **One executor per symptom through acceptance.** Check ownership and proof
  (`ledger probe` if needed). Group related rows. The executor owns repro,
  fix, regression and scoped checks; while waiting, advance that chain, not
  a duplicate investigation. Keep outstanding acceptance after landing.
- **Independent roles.** Reserve review and breaker capacity. Both are
  read-only; follow [review and independence requirements](review-committee-and-breaker.md#independent-reviewer).
  A separate [acceptance author](../DEFINITION_OF_DONE.md#feature-acceptance)
  gets the owner text or minecraft.wiki and interface, not the implementation.
  They write the test and live scenario, never product code.
- **Delegation.** Both the brief and `spawns:` must allow it. Assign disjoint
  paths and review every child diff. Coordinate shared paths, inputs and
  blockers directly with affected owners and area leads. Leads resolve
  cross-area dependencies together; this adds no approval step.
- **Return once:** row and original repro refs, immutable commit or patch,
  and the implementer's own [game test or other scoped proof](../DEFINITION_OF_DONE.md#feature-acceptance).
  Include command, tree, named result, observed outcome and receipt. A patch,
  a suggested command or zero matching tests is not `done`. If a required
  input is inaccessible, state the blocker and who can supply it. Main handles
  integration and one combined L2, not first execution of each fix. Main alone
  writes shared `main` and public refs. Deploy only on owner request.
- **Incident rules** replace the old rule or become a precise tool check
  (e.g. preflight, `main-guard`, in-use registry). Fix or delete a check
  that rejects ordinary correct changes; never routinely raise or skip it
  ([Cook, point 15](https://how.complexsystems.fail/)).

### Current model roster

Owner assignment (2026-12-16): **route by complexity, not model quotas**.
Keep the [70/20/10 work split](../RULES.md#work) independent of model choice.
Do not interrupt live proofs or create assignments to fill a percentage.
The leads own performance and complex work directly. Use available Ember
1.1 and DeepSeek workers at maximum effort for routine tasks and simple
bug fixes. Do not substitute another model silently.

- **All design:** Astra 6.3 only, including visual design. Do not give design
  to Sol. If Astra is unavailable, keep the design task queued.
- **Astra 6.3:** architecture, complex optimization, SIMD, invariant and
  determinism failures, and independent review of critical changes. Keep
  reviewers separate from authors. For an Astra author, add a cross-vendor
  reviewer; an Astra opinion does not replace that check.
- **OpenCode Go Muse Ember 1.1** (`worker-ember11`, maximum effort, exact
  `opencode-go/muse-ember-1.1`, not the retired `-free` model): mechanical
  tasks, evidence collection and classification, and straightforward local
  fixes with a known rule and prescribed checks. First verify a bounded tool task on the exact ID
  without fallback. No design, complex or critical work, critical review, or
  substitution in the DeepSeek–Sol comparison.
- **OpenCode Go DeepSeek at maximum effort:** local fixes, regressions,
  mechanical refactoring and implementation of code-health rules. The owner
  identifies `opencode-go/deepseek-v4.1-flash` as checkpoint 1214. Verify tool calls
  and replies in the transcript; the alias alone does not prove a revision.
- Compare DeepSeek and Sol 6.2 on the same 20–30 ledger tasks. Compare time
  and total cost per accepted fix, including failed attempts, rework and
  regressions. A comparable result still needs an owner decision before
  adopting an 80/20 split.

Use executors proven by a real tool turn for bounded fixes. Do not restart
the goal or reassign active work to switch models. Respect reserved quotas
and provider refusals. Named reviewers require owner authorization to replace;
an existing review covers only the source actually read.

- Record `message.provider` and `message.model` from the serving transcript
  for handoff and review, including any fallback. Selectors (`omp models`),
  role names and billing are not proof. Configure roles via `/model` or
  `config.yml`, not `omp config set modelRoles.*`.
- Give Ember a fresh ID and session for a new checkout or write set; revive
  only for the same usable assignment. After a confirmed output loop, keep
  the worktree and start fresh with next action, completed checks and receipts,
  not the loop transcript. Session isolation does not protect files.
- Kimi Code requires separate device login per machine. Never copy a refresh
  family between machines.

### Fleet speed rules

- Share a frozen candidate only for identical tree, binary, inputs,
  environment and scope. Keep required repeats, independent checks and each
  fix-only inverse distinct. A client row needs its original refs, original
  or stricter client scenario, controls and breaker before `ledger promote`.
- Merge current `main` into the authorized worker branch, resolve there and
  rerun affected L0. Main applies compatible branches in order, rechecking
  each on a separate integration branch before one combined L2 and `--ff-only`
  ([integration](worktrees-and-integration.md#integrating-a-branch-into-main)).
- Read `docs/bugs/rows/<ROW>.toml` or `python3 -m tools.harness ledger show <ROW>`.
  Use `ledger list --status open` to find rows. Edit that file or run
  `python3 -m tools.harness ledger edit <ROW> --set 'key = value'`.
  Only `ledger promote` sets fixed status and promotion.
- Read the exact range before editing. Batch independent reads. Escalate
  only external decisions or prerequisites; keep doing unaffected work.

## Briefs

Give task specifics and link standing rules. No conversation-history forks.
Verify diagnoses in the pinned source before relaying; cite `file:line` you read.

```text
# Target     rows or paths (ids only; attach `ledger probe` output for rows)
# Base       <sha>; worktree name, absolute edit root and shell cwd
# Claim      task id and timebox; Main runs `task-claim` before launch (below)
# Check-in   task id, logical agent and exact lease id from `fleet-status --task`;
#            record actual phase edges, no heartbeat (see claims and fleet status)
# Write set  owned files and dirs; everything else read-only
# Module     new features: module/crate, host, one registration point, exported
#            interface; no increase in largest-cycle module count
# Dataflow   EVERYTHING IS A VECTOR: columns, masks, keys, batch bound,
#            CPU/GPU kernel inputs/outputs and ordered effect owner
# Evidence   name the outcome and the smallest check the executor must run:
#            cargo:<crate>:<game-test> | harness:<profile>; review-only for reviews
# Commits    none (leave diff and SHA-256) | local commits on the branch
# Limits     task-specific constraints, including authorized subagents
# Waiting    finish owned background jobs before ending; use wait, never poll
# Turns      batch independent reads; follow with dependent reads as needed
# Deliver    the result template below
```

Link the [constitution](../AGENT_CONSTITUTION.md), [agent rules](../RULES.md#agents-and-the-owner-host),
[runner](heavy-commands-and-memory.md), [absolute worktree paths and pins](worktrees-and-integration.md),
[feature boundaries](adding-a-feature.md#new-features-are-modules),
[vector-first dataflow](../ARCHITECTURE.md#everything-is-a-vector),
[real-client gates](real-client-gates.md), [done criteria](../DEFINITION_OF_DONE.md)
and [QA protocol](../QA_AGENT_PROTOCOL.md) as applicable.

Keep files compiling. No `git checkout/restore/stash/reset` or whole-file
copies over shared sources. Remove only your own artifacts by exact path;
stop only your own PIDs. Ending a turn can kill its jobs: consume completion
once, without polling or sleep loops.

Final message (use the applicable fields; acknowledgements are messages):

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


## Claims and fleet status

Main claims every task at launch:
`<work>/solaris/tools/dev/task-claim <task-id> --agent <name> --timebox <min>`
and runs `task-release <task-id>` on the final result or explicit transfer.

- A lease identifies an agent, not its shared PID. It ends at release or
  start + timebox + grace (default 15 minutes). Live conflicts name the
  holder and exit 1. Only the holder can run
  `task-claim --renew <task-id> --agent <name> [--timebox <min>]` from now.
  Released/expired claims permit logged takeover. See [storage](../../tools/dev/README.md#fleet-timing-storage).
- `tools/dev/fleet-status` shows unreleased claims, owners, start, time left,
  `OVERRUN`, `EXPIRED`, phase, scene holders/waiters, load, memory and scopes.
  For heavy admission use the runner's wait and scope lines, not `BUILD TOKENS`.
  Test: `python3 tools/dev/test_task_claim.py`.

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

`start` opens `active`. Increment `--seq` on real transitions only. End the
working session with `blocked` or `done`; Main releases separately. No
heartbeats, backdating, transcript text, commands or credentials in IDs/logs.
A refused check-in is missing evidence, never a reason to stop work.

| Phase | Meaning |
|---|---|
| `active` | Working, even while a background build runs |
| `build-wait` | Actually blocked on observed runner admission, not inferred from elapsed time |
| `build-run` | Waiting on an admitted build/test, not measured CPU |
| `peer-wait`, `review-wait`, `owner-wait` | Waiting on that party |
| `unknown` | Cannot attribute the interval; never reconstruct from a PID or lease |

Use runner wait/scope lines, terminal `result.json` and separate
`[harness] stage=… exit=… in …s` output. `fleet-status --task <task-id> --harness-receipt <result.json>`
reports job status and duration separately, not extra task time or identity.
Missing terminal evidence is not a pass.

Inspect at phase changes and handoff. `closed_seconds` counts intervals
bounded by accepted edges; `.unknown` lacks attribution, `unmeasured_gap`
lacks comparable observations. Current age, expiry and release prove neither
liveness nor completion. Do not sum overlapping tasks/jobs or equate elapsed
phases with CPU, model time or productivity.

On resume or incomplete/expired observation with a live lease, use
`--check-in start --seq 0` with fresh `--session` and, if recorded,
`--replace-session <last session>`. The gap is unknown (unmeasured across
boots). Use the new lease ID after takeover or expired-lease renewal.

### Handoff at timebox

A timebox expiry is not a deliverable. Keep the same owner while the chain
can advance; renew the claim if needed. On loss of the executor, transfer the
original refs, immutable work, live proof and next action. Do not duplicate
its jobs or writers. Release the claim at completion or explicit transfer,
not at each phase.

## Messaging

Message active owners by exact ID, never `agent://all` except a fleet-wide
pause. Broadcasts wake idle and cancelled agents. At most three messages to
Main per task, only blockers or decisions. No announcements for serialized
[measurement windows](performance-windows-and-profiling.md).

## Main's integration checklist

Before [integration](worktrees-and-integration.md):

1. Match `changed_files` to the tree's `git diff --stat` and authorized paths.
   Name the actual failure or cost and why this is the smallest correction.
2. Identify the [owner](../architecture/state-ownership.md) and invariant,
   including rejection, debits and credits. Split by responsibility, not size.
   Check the batch boundary and ordered application, including partial
   batches, conflict handling, real work completed and action latency.
   Reject a second [mechanism](adding-a-feature.md#mechanisms-not-code)
   for pins, launch, observers, proof, ledger, config or test helpers unless
   the change migrates and removes the old one. Similar calls alone are fine.
3. Require validation on the named tree at the consumer. Dispatch, chat echo
   or mock calls do not prove geometry, inventory or pixels. Performance
   claims need a comparable full workload, latency/memory budget and unchanged
   behavior, not mean TPS or a microbenchmark ([profiling](performance-windows-and-profiling.md)).
4. Advance or leave alone the area's [open transition](adding-a-feature.md#open-transitions);
   update STATUS when opening or finishing it. Queue every gap with its blocker.
5. At close (before context loss if critical), update the existing owning
   page for changed behavior or a verified lesson: rule, source or reproducible
   check, limits. Distinguish runtime, hypotheses and branch-only work. Replace
   stale instructions, fix links and keep historical evidence and verbatim
   decisions intact. Jobs, pins and queue state belong in the ignored cursor.
   Never commit secrets, account details or raw diagnostics/transcripts.

## Doc coherence check

For a change to agent or acceptance rules, read the touched owning pages as
a new worker would. Replace conflicting instructions at their source, then
run `python3 tools/doclinks.py`; docs alone do not require a reviewer.

## Liveness and recovery

- On suspected stalls, check `proc://`, child processes and session `.jsonl`
  mtime once, not on a timer. Locate the right project; read a bounded tail
  or `<session dir>/<Name>.md` (children: `<Name>/<Name>.<Child>.md`).
  A long wait is not death.
- A runtime wrap-up or worker standing by is not an owner stop. Send
  `write agent://<id>` a concrete finish condition or brief a successor from
  the handoff. After cancellation inspect `proc://` once for orphans.

### After an OOM killed the agent host

1. `journalctl -k --since -3h | grep -E 'Killed process|oom-kill:'`: was the
   victim the agent host or a build scope?
2. `free -g`; list surviving cargo/rustc/java/Weston/server processes.
3. Per worktree: `git -C <wt> diff --shortstat HEAD` and the newest edited
   files. Worktrees survive; agent state does not.
4. Relaunch one replacement per track in a single batch, with new names. Each
   brief: worktree, predecessor transcript path, decisions already made ("do
   not reopen"), ordered next steps, memory rules, and the first step
   "compile-check through the runner and finish half-applied edits; revert
   nothing".

## Handoff across context loss or to another person

Before context loss, transfer or reboot (not every phase), use ignored
`.analysis/MEMORY.md` on the shared checkout or the owner result elsewhere.
For each active slice give worktree, base, tip, state (committed, complete
but unverified, partial), receipts and next action. Without commit permission
include tree, diff SHA-256 and changed files. For [features](adding-a-feature.md#new-features-are-modules)
include module, host registration point and interface. Put durable lessons
in the [owning page](#mains-integration-checklist).

Resume from the ordered queue and receipts. Check ownership and live jobs
before dispatch. The cursor points to work, never sets priority. Append side
requests, linking overlaps without dropping promises. Retain blocked/deferred
items' rank, owner, conditions and proof. Working an eligible item does not
reorder others. Only owner instruction or a recorded dependency changes rank:
record ID, old/new positions and cause, preserving all other relative order.
