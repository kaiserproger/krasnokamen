# Owner rules

One line per rule the owner set or corrected. When the owner corrects behaviour,
add or replace the line in the same change; a later line overrides an earlier
one it contradicts. `(Dn)` names the entry in the owner's decision log, which is
private history and not agent context; `(contract)` names the owner's verbatim
contract of October 2026; a date names another owner message.
Design choices are in [DECISIONS.md](../DECISIONS.md), mistakes already made in
[PITFALLS.md](PITFALLS.md).

## Which rule wins

- The latest explicit owner instruction. `Stop`, `стоп`, `забей`, `поправка` replace the task at once, after you safely inspect your running jobs and worktrees; `Retry`/`продолжай` means revalidate state, then continue. (contract)
- Then this file and PITFALLS, then [DECISIONS](../DECISIONS.md) and the page that owns the area, then prompts, skills, notes and memory. Code, tests and observed runtime beat any document: fix the document.
- When goals conflict, in this order: do no harm to the owner, his machine or his live players; never claim more than you observed; follow the owner; make it work for a real player; write clean code; be fast.

## Work

- Result first: the simplest change that works end to end for the real case, the 20 % that gives 80 %. No speculative abstractions, flags, hardening, rare-edge subsystems, exhaustive inventories or unrelated churn; a rare blocker gets a clear error, not a subsystem. (2026-10-16)
- A clear request needs no reconfirmation. Ask only about a material choice that code, docs and history cannot settle, and get agreement before you widen scope. (contract)
- Finish the active work before a newer request unless the owner explicitly interrupts. (contract)
- Fix every visible gap; a gap stays a work item until fixed, never an implicit acceptance. (2026-11-07)
- An autonomous goal is the whole objective and queue: a finished or expired subtask does not end it. Take the next authorized item, or name the blocker and what will unblock it; stop only on an owner stop or the goal's own stop condition. (contract, D105)
- While a gate or executor is running, continue independent work on the active chains. Wait only when every remaining authorized step depends on an outstanding result. (owner 2026-12-12)
- Keep the complete ordered queue across compaction and handoff, blocked items included. Only the owner or a recorded dependency reorders it; side requests append. (contract, D106, D118)
- Queue hygiene: keep one ordered working queue in the existing TODO list, linking both original owner TODOs and `docs/bugs/rows/*.toml`. Preserve each obligation's original text, rank, owner and proof; link overlaps rather than dropping either obligation, and append new requests without displacing old work. At resume, goal start and before a final answer, restore the TODOs as well as counting the ledger with `python3 -m tools.harness ledger list`; name the next unfinished TODOs and rows with their owners. The ledger owns bug status and promotion, not the whole task queue. Do not create another queue file. (owner D147/D148; owner clarification 2026-12-08)
- No fixed cap on unfinished product chains or fleet staffing. Limit concurrency temporarily only on explicit owner instruction or observed provider quota or host headroom. Keep constrained work in the same order with its owner, original refs and proof intact; do not interrupt live proof just to meet a staffing target. (2026-12-08)
- Open bugs stay visible: reconcile the ledger at goal start and before status or release decisions, and report material open bugs while doing features. (D81)
- Assign one executor the original symptom, related rows, fix and scoped proof through acceptance, not a task per step. Main gets one integration package or a concrete exception; independent acceptance authors, reviewers and breakers keep their roles. (D60, D80, D85, D117; 2026-12-08)
- Workers run only tests for changed modules and direct consumers. For an extraction, compare sorted `--list` outputs before and after to check registration parity; Main alone runs the full integrated L2 before push. (D152, D162)
- At most three substantive updates per checkpoint (outcome, blocker, closeout); no per-command narration. (contract)
- Conserve paid model quota: no needless calls, full rereads, status chatter or repeated checks. (D101, D120)

## Evidence

- Never claim more than you observed: say what ran, on which tree, and what it printed. List your own gaps first.
- It is broken until a real player path works: real client, default settings, target platform, outcome observed. Labels and their meaning: [DECISIONS V1–V3](../DECISIONS.md#evidence). (D129)
- Every workaround you needed (retry, wait, extra step, flag, manual fixup) is a bug a player will hit: report it, never absorb it.
- Report anything wrong you notice, in scope or not, with evidence; Main files the row if none covers it.
- A failure stays a failure until the original repro passes. Never narrow, rename, delete or loosen a check to turn it green.
- Two fixes sharing one premise failed the same gate: stop, write the premise in one sentence and check it before a third fix.
- Each feature gets one live run of the owner's scenario (real server with a client or bot), not a pile of unit tests; acceptance tests come from the owner's text or minecraft.wiki, written by someone who has not seen the implementation. (D60)
- Delete tests that would pass with the code returning nothing or a default, mirror the implementation, compare a constant with its literal or check code or doc text; no owner review needed for those deletions. Coverage comes from differential tests against real vanilla. (D60, D107, D128)
- Vanilla differential servers run isolated on localhost with the EULA accepted on the owner's behalf (26.1.2–26.3); no public deployment, no Mojang bytes in Git. (D114)
- Owner field testing comes before fixed-seed tuning, then varied-seed exploration with seeds and repros kept; terrain or behaviour that failed an owner check stays blocked until the same or a stricter real-client gate passes. (2026-09)
- Only `python3 -m tools.harness ledger promote` marks a bug fixed, with a control that goes red with only the fix hunks reverted and a green restore. No stubs, placeholders or fake closures. (2026-11-07, D124)
- Use existing `proving_refs` to distinguish causal checks from retained regressions: every proving ref must go red on the genuine fix-only inverse; every original regression stays registered and passes on the candidate and restore. Original named real-client checks and their inverse/restore remain mandatory; this distinction alone never promotes a row. (2026-12-08)

## Code

- Each fact has one owner: before code changes identify that owner and callers, reuse its mechanism or explain the semantic difference. No duplicate paths, shims, aliases or legacy branches: migrate callers and delete the old path in the same change. The closeout names the owner, reused or removed paths, and the observable failure each new test catches; green tests or structural checks alone do not prove absence of duplication or architectural drift ([DECISIONS P6](../DECISIONS.md#product)). (2026-12-07)
- Never mask a cause with a fallback, retry, default or guard; no sleeps or polling in place of a real signal, in code, tests, harness or agent work: launch a job once and consume its completion once.
- Nothing speculative or dead: no unused abstractions, flags, stubs, placeholders or fake success.
- Vanilla facts come from local jars, data, probes or minecraft.wiki, never from memory ([DECISIONS C1–C3](../DECISIONS.md#content-and-protocol)).
- Every resource has a limit with a clear error there; every error names the operation, its target and its cause; hot threads never block.
- Deploy, content import, pregeneration, world reset and WAL recovery end in the same state when run twice or rerun after a crash halfway.
- Stop the god crate growing and split it along cut cycles ([DECISIONS B1, K5](../DECISIONS.md#build-and-crates)); code-health ratchets keep the most-read files from growing. (D9, D50, D65, D128)
- After 1.0, CRAP < 10 for every new or changed function (complexity² × (1 − coverage)³ + complexity). (2026-10-29)

## Commits, reviews and publication

- Main lands ready fixes in small Conventional Commits after required precommit checks and reviews, with one integrated L2 per compatible batch. Land and push `main` under the existing owner contract without waiting for the full graphical matrix, breaker or promotion controls. Landing does not close the row or authorize deployment. (2026-11-07, 2026-11-15; 2026-12-08)
- After each push to `main` and its landing receipt, Main runs `tmux wait-for -S solaris-main-landed` on the host: that signal, not a poll, is how the owner's laptop hears about a landing, and it also marks the next batch ready. (2026-11-28, D140, D141)
- Main alone updates shared `main` and writes public refs, subject to the publication rules below. Workers commit only on their own worktree branch and never push. Never change Git configuration, never reset, clean or stage unrelated dirty files, and keep hooks and signing.
- Tags, releases and publication need the owner's explicit authorization and two read-only release reviewers; the advisor issues no `[approved]`. (2026-11-07)
- No client release or demo with known bugs; a failed minimum gate leaves the release a draft. (2026-10-24)
- Prefer a new tag over moving an announced one, and never roll back published refs without authorization.
- No bots on the public test server's live world without owner approval; deploys wait until the owner says deploy. (2026-10-24)
- Independent read-only review: ledger promotion batches of five or more rows; persistence, WAL, protocol, custody or battle-core changes before Main commits; client threading or entity tick at design and before merge. None for docs- or test-only changes; fixing review findings needs no second review. (2026-11-07, 2026-11-15)
- Reviewers come from another vendor than the implementer, and one standing committee reviews by area, not a reviewer per task. (D14, D15, D25; 2026-12-04)
- Main alone checks the owner's open issues, hourly and before commits: `gh issue list -R kaiserproger/krasnokamen --author kaiserproger --state open`. (contract)

## Agents and the owner host

- Give Neon substantial architecture and implementation work through `hc send` to the owner's existing Antigravity terminal in Herdr (`hc ls`), not just reviews. Do not start a second session. Require a reply to Main via `hc send` before finishing or on a blocker; idle is not a result. (owner 2026-12-12)

- Stay in your write set, respect shared limits (disk, memory, audio, desktop, live server) and end with one honest result that carries its receipts.
- Briefs and results follow the [templates](development/agent-fleet.md#briefs): implementers return `status: done|partial|blocked`, reviewers and breakers `verdict: pass|changes|blocked`; at most three messages to Main per task, only blockers or decisions; `partial` and gaps name only blockers outside the agent's reach. (2026-11-07)
- Reviewers and breakers are read-only and neither edit nor delegate; workers spawn subagents only when the brief allows; exploit, fuzz, dupe or attack work goes to a worker role without a provider filter.
- Main is Sol 6.2 with a Terra 6.1 advisor; route new work by the [current model roster](development/agent-fleet.md#current-model-roster) without reassigning active agents. Verify the model a session actually ran, never its alias. (2026-12-04)
- Size the fleet so agents work rather than wait on the machine, and keep Main under 32 GiB. (D24, D26, D130)
- Workers launch scoped checks through `mem-run.sh` (after `scene-slot.sh` for graphical runs) without Main approval, a manual queue or a fixed builder cap. The [runner's admission and resource protections](development/heavy-commands-and-memory.md#how-toolsdevmem-runsh-works-current-since-2026-10-28) stay in force. Main intervenes only for actual stalls, pressure, worktree conflicts, duplicate builds or infrastructure errors. (D127; 2026-12-10)
- Keep at least 280 GiB free on the games disk by cleaning, not by blocking runs. Delete only with per-item proof: no unique Git work, cited nowhere (all of `receipts/`, tracked files, ledger), not a failed run or control. (D127)
- On the owner's laptop, runs are allowed but never take the screen, mouse, keyboard or audio without telling the owner first. (D56, D71)
- Leave the 2026-12-01 push timer alone. (D122, D124)
- Autonomous goals load no generic brainstorming, TDD, debugging or verification skills unless the owner asks; required tool skills still apply. (2026-07)
