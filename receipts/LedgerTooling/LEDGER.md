# Ledger tooling proof shapes

Base `0c13b59991c1c6a25407df7e3c43bd8caf72c006`, branch `wt/LedgerTooling`.
All three target rows remain open; no promotion was run.

## Inherited work

Kept the candidate fingerprint recheck and the production-only patch rule from
`0c13b5999`, and the earlier Loader graphical-receipt path from `2632eca76`.
Discarded the `0c13b5999` blanket exemption for manual/client harness rows
whose refs and fix paths are under `tools/`: scripts may drive actual clients
and game operations, so that exemption would remove an existing graphical
requirement. Instead, the ledger README documents the already supported
`source` classification for a genuinely harness-internal symptom, with the
original observation and row-specific reasoning recorded. This does not change
how existing `manual`, `client`, or `command` rows are validated.

## Rows

- `LEDGER-NO-PROOF-KIND-FOR-SCRIPT-TOOLING`: a source-classified internal
  tooling symptom can already use a Python ref, reverse production hunks, and
  restore green. `ToolingReversalTests.test_a_tools_only_python_row_promotes_on_its_reversal`
  exercises that route with a synthetic runner;
  `test_a_manual_tools_row_still_needs_a_real_client_check` refuses the same
  row with manual repro. These are not a real adoption witness or a red/green
  negative control of the classification documentation. No honest fix commit
  exists for a behavior already supported at base, so this row has no
  `fix_commit` or registered regression. The exclusive-window row retains its
  manual classification; its recorded host-wide deadlock is not established
  here as a source-only finding, and its existing receipt also describes a
  separate non-reversing/compilation obstacle. The Java/client boot symptom is
  not proven by adapter Python tests.
- `LEDGER-PROMOTE-STAMPS-A-ROW-WHILE-MAIN-MOVES`: the captured HEAD and dirty
  fingerprint are re-read just before the promotion receipt; a change observed
  there refuses rather than stamping stale proof. The unchanged-tree test
  accepts, and `LedgerToolTests.test_a_tree_that_moves_during_the_promotion_is_refused`
  commits a change during the control and requires refusal. This adds a guard,
  not a replacement for controls. It is a final check, not a lock preventing a
  further change between the check and writing the row. No reverted-fix
  negative-control run was performed in this session.
- `LEDGER-REFUSES-LOADER-FIX-ON-CLIENT-ROW`: `loader:<sha>` still requires a
  production-hunk reversal red at a Loader test assertion and a green restore;
  a client-surface row additionally needs a passed graphical assertion bound to
  the candidate core fingerprint and fixed Loader revision. The inherited
  `LoaderFixTests` exercise acceptance and refusal for absent/unrelated or
  unbound receipts and a control that stays green. This opens a previously
  refused combination without relaxing the proof ingredients. Tests use fixture
  repositories and injected runners, not a real Loader or graphical run. No
  reverted-fix negative-control run was performed in this session.
- `SPAININTEG-F5-BREAKS-PAID-RESIDENT-CONSTRUCTION`: no test-side reversal
  exception was added. Keeping assertion text unchanged does not pin its
  fixtures, arguments, setup, or execution path; changing these can make the
  retained assertion red for a test-side reason. The prior
  `receipts/CorePromote4/LEDGER.md` records the E0061 control failure and failed
  alternative pre-image route. A control with unchanged test behavior through
  a common buildable production entrypoint, plus its required graphical proof,
  is still needed; no new F5 control was run here.

## Validation

- Initial `mem-run.sh -m 12G python3 -m unittest tools.harness.test_ledger tools.harness.test_regressions`:
  exit 1, 339 tests, one error: `LedgerRefContractTests.test_every_ledger_ref_parses`
  raised `KeyError: regression` for `HARNESS-JAVA-MATRIX-26-1-2-BOOT-JAR-ABSENT`.
  Added the missing empty `regression` field without changing its open status.
- After changes, the same scoped command: exit 0, 338 tests, OK. The synthetic
  test runners intentionally execute failing child commands in some refusal
  cases; their logged child exit 1 is not the suite result.
- `python3 tools/doclinks.py`: exit 0, 0 broken links; also reported 394
  unreachable files. The receipt was written after this run.
