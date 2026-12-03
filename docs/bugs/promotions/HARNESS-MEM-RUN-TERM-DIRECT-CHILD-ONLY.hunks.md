# HARNESS-MEM-RUN-TERM-DIRECT-CHILD-ONLY — patch mode, several commits

`fix_commit = patch:a905c7fa8af01bb29a914deb9daa373693ab44a4ebfd23f7bbaad6e5743297bf` (`docs/bugs/fix-patches/HARNESS-MEM-RUN-TERM-DIRECT-CHILD-ONLY.patch`, sha256 `a905c7fa8af01bb29a914deb9daa373693ab44a4ebfd23f7bbaad6e5743297bf`).

The path: the wrapper cancels a scope by TERMing the direct child first, forwarding TERM to the other scope members, and asking the guardian to escalate; the child status a fast trap could reap past is recovered; the cancel grace is validated at argument parsing. Commits: `5675e500ff` (the first TERM pass, the guardian escalation / the owner-line
protocol), `480d512731` (the sweep skips the already-signalled child, the grace validation / the stale-owner
verdict and the shared lock), `7d8f2a36d5` (the saved-status recovery, the fail-closed reservation / the
alias removal and install-order text).

## Omitted: the reservation block and `reserved_cpus.py`/`reserve-cpus` hunks of the same commits — reason (a), they are HARNESS-RESERVE-CPUS-STALE-RESERVATION's path (its own patch now carries them).

Nothing else is omitted: every other non-test hunk of those commits is in this patch.

## Current-tree forward port (2026-12-03)

Heavy-slot admission and lock-fd forwarding changed the surrounding comments,
admission block and guardian readiness argv. The patch updates only those
context/current-side lines to their exact HEAD equivalents; the direct-child
`trap` on the a/-side and every behavioral guard line are unchanged. The cargo
regression now names `test_a_cancelled_cargo_scope_releases_its_admission_slot`,
the current admission-slot equivalent of the removed token-era test name. The
historical promotion JSON is retained outside the candidate before canonical
re-promotion.

## Proving refs and lines (from `docs/bugs/promotions/HARNESS-MEM-RUN-TERM-DIRECT-CHILD-ONLY.json`)

- `python:tools.dev.test_mem_run_term:CancelledScopeTests.test_a_cancelled_cargo_scope_releases_its_admission_slot` — red at `wt/ledger-control-p1-candidate/tools/dev/test_mem_run_term.py:220`
- `python:tools.dev.test_mem_run_term:CancelledScopeTests.test_a_cancelled_child_receives_exactly_one_term` — red at `wt/ledger-control-p1-candidate/tools/dev/test_mem_run_term.py:202`
- `python:tools.dev.test_mem_run_term:CancelledScopeTests.test_a_term_ignoring_descendant_does_not_hold_the_scope` — red at `wt/ledger-control-p1-candidate/tools/dev/test_mem_run_term.py:162`
- `python:tools.dev.test_reserve_cpus:MemRunReservationTests.test_a_non_numeric_cancel_grace_is_named_before_the_scope_starts` — red at `wt/ledger-control-p1-candidate/tools/dev/test_reserve_cpus.py:251`
- `python:tools.dev.test_mem_run_term:CancelledScopeTests.test_a_term_honouring_child_ends_the_scope_before_the_escalation` — green guard on both trees, therefore retained in `regression` but excluded from `proving_refs`.

All five restored refs were green on the candidate.
