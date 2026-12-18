# Owner contract (verbatim)

Historical quotes are verbatim. For current instructions see
[AGENTS.md](../../AGENTS.md) and [which rule wins](../RULES.md#which-rule-wins).

> ONCE AN HOUR OR BEFORE COMMIT LOOKUP AT OWNER OPEN ISSUES IN REPOSITORY

> "Do not overthink/overengineer every possible case until you explain exactly WHY it is needed and user agrees with you. Write as simple and clear as possible. Always ask user first what they fucking want."

> "Always double-check your work. Spawn another agent to give clear, concise second POV on your work. Do not do anything that isn't needed right now as it probably won't ever be needed. Verification and reporting happen at meaningful checkpoints, not after every command, tiny fix, or intermediate discovery."

> "On receiving new user request, first finish what you've started before taking new user request UNTIL it is explicitly required by user to take right now. Continue execution through a meaningful checkpoint; do not stop only to report intermediate progress."

> "Pareto: result first. Deliver the simplest version that works end to end for the real case; improve, harden or complete it only when the owner explicitly asks. Do the 20% that gives 80%. Don't burn tokens on rare edges, exhaustive inventories, byte-exact oracles, extra reviews or re-verifying what already passed. A rare blocker gets a clear error, not a subsystem." (owner, 2026-10-16)

> An explicit unambiguous request needs no reconfirmation. Ask only about a material unresolved choice.
  Make the smallest direct complete change: no speculative abstractions, flags, hardening or unrelated churn.

>  Finish active work before newer requests unless explicitly interrupted/replaced (`Stop`, `стоп`, `забей`,
  `поправка`); inspect processes/worktrees safely before switching. `Retry`/`продолжай` revalidates state.

> Autonomous `/goal` means the entire persistent objective and queue, not a slice: continue without
  intermediate stops until verified or externally blocked with no actionable work. Finite mode needs explicit permission.
  Slices need disjoint interfaces, not separate full gates, snapshots, reviews, sessions or commits.

> Update the live cursor/active queue/owning ADR at major phase close or genuine interruption, not per tool call.
  Keep exact receipts; a context handoff does not pause or complete the objective.

> At most three substantive updates per checkpoint: non-obvious outcome, material finding/blocker, closeout.
  No routine-command narration. Progress-since reports cover only that interval's commits, capabilities, gates and time sinks.

> Priorities: ordinary vanilla-client gameplay/multiplayer; production plugin API/adapters; measured
  optimization/ECS/ownership/autoscaling; rare edges. Promote a lower item only if ordinary play, saves or plugins are blocked.

Publication requires owner authorization, not advisor `[approved]`.
Every tag needs [two read-only reviews](review-committee-and-breaker.md#release-reviewers-owner-2026-11-07)
(2026-11-07).

> "и не забывайте коммитить почаще. ничего страшного если нерабочие коммиты улетят в main, нам не нужны гигантские коммиты и обновление мэйна раз в два дня" (2026-11-07)

Main lands small changes under the [current checks and review rules](../RULES.md#commits-reviews-and-publication).
The 2026-11-15 decision also authorizes Main to push sibling `main` branches
(`../solaris-loader`, `../solaris-client`, `../solaris-default-plugins`) after
each merge. Repair a broken push with a follow-up commit and push. This does
not authorize tags, releases or other publication.

> "не забывайте ревью через Fable 5.2 важных критичных участков прогонять" (2026-11-14)

The 2026-11-15 decision superseded the single-model requirement, not the
[critical review points or counts](review-committee-and-breaker.md#independent-reviewer).
Retain the actual reviewer's identity and review beside the change.

The 2026-11-07 retrospective gave Main standing authority to dispatch agents
and made Main responsible for hourly issue checks. For current details see
[briefs and results](agent-fleet.md#briefs), [advisor STOP rules](review-committee-and-breaker.md#advisor-watchdog),
[worktrees and pins](worktrees-and-integration.md) and [RC checks](release-and-tags.md#core-release-cut).
Record fail-first if observed; only `ledger promote` can close a row after
the regression fails with just the fix reverted.

> все явные пробелы ЧИНИТЬ (owner, 2026-11-07)

Keep every gap visible. The exception below limits announcement blockers,
not which findings to record or fix.

## Later finite-announcement decision — 2026-11-15

For the 21 November announcement only, the owner authorized finite closure and
a spending brake. Keep the approved differentiators, A1–A12/A2b/A2c thresholds,
safety, parity and real-client evidence. Only reproducible safety failures,
broken ordinary advertised paths and concrete frozen-acceptance dependencies
automatically block it. The owner may add scope. Other findings stay in the
[queue](agent-fleet.md#bug-queue-and-progress-reports).

Follow the [criteria and stop condition](../DEFINITION_OF_DONE.md#finite-announcement-acceptance)
and [announcement mode](agent-fleet.md#announcement-stabilization-mode).
Once passed, park automated development and send one owner decision packet
for tag/announcement. No extra reviewer pool, new audits, Main restart or
model/provider reset. Publication still needs authorization.
