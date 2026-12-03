# HARNESS-MEM-RUN-TERM-DIRECT-CHILD-ONLY — patch mode, several commits

`fix_commit = patch:3098a6cf21fc128cf132364631909f8095952096db1a36916d0550dc06530ec7` (`docs/bugs/fix-patches/HARNESS-MEM-RUN-TERM-DIRECT-CHILD-ONLY.patch`, sha256 `3098a6cf21fc128cf132364631909f8095952096db1a36916d0550dc06530ec7`).

The path: the wrapper cancels a scope by TERMing the direct child first, forwarding TERM to the other scope members, and asking the guardian to escalate; the child status a fast trap could reap past is recovered; the cancel grace is validated at argument parsing. Commits: `5675e500ff` (the first TERM pass, the guardian escalation / the owner-line
protocol), `480d512731` (the sweep skips the already-signalled child, the grace validation / the stale-owner
verdict and the shared lock), `7d8f2a36d5` (the saved-status recovery, the fail-closed reservation / the
alias removal and install-order text).

## Omitted: the reservation block and `reserved_cpus.py`/`reserve-cpus` hunks of the same commits — reason (a), they are HARNESS-RESERVE-CPUS-STALE-RESERVATION's path (its own patch now carries them).

Nothing else is omitted: every other non-test hunk of those commits is in this patch.

## Current-tree forward port (2026-12-03)

Heavy-slot admission changed only the surrounding context. The `_grace`
declaration, `grace=$_grace`, guardian argv and independent lock-fd closures
stay on both sides. The patch reverses only N12's early validation and G5's
direct-child trap/status behavior; CPU-reservation/G4 hunks are absent. The
removed validation and trap lines come from the real fix preimages (`ae133df08^`
and `5675e500ff^` respectively). Earlier a905/5166 attempts touched unrelated
hunks and are not proof; their receipts are retained outside the candidate.

## Proving refs and lines (from `docs/bugs/promotions/HARNESS-MEM-RUN-TERM-DIRECT-CHILD-ONLY.json`)

- `python:tools.dev.test_mem_run_term:CancelledScopeTests.test_a_cancelled_cargo_scope_releases_its_admission_slot` — red at `wt/ledger-control-p1-candidate/tools/dev/test_mem_run_term.py:220`
- `python:tools.dev.test_mem_run_term:CancelledScopeTests.test_a_cancelled_child_receives_exactly_one_term` — red at `wt/ledger-control-p1-candidate/tools/dev/test_mem_run_term.py:202`
- `python:tools.dev.test_mem_run_term:CancelledScopeTests.test_a_term_ignoring_descendant_does_not_hold_the_scope` — red at `wt/ledger-control-p1-candidate/tools/dev/test_mem_run_term.py:162`
- `python:tools.dev.test_reserve_cpus:MemRunReservationTests.test_a_non_numeric_cancel_grace_is_named_before_the_scope_starts` — red at `wt/ledger-control-p1-candidate/tools/dev/test_reserve_cpus.py:251`
- `python:tools.dev.test_mem_run_term:CancelledScopeTests.test_a_term_honouring_child_ends_the_scope_before_the_escalation` — green guard on both trees, therefore retained in `regression` but excluded from `proving_refs`.

All five restored refs were green on the candidate.
