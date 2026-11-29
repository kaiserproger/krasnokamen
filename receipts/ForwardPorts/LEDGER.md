# ForwardPorts: patch controls on `4ae0096ce02d`

Candidate: `4ae0096ce02db05ee9c65f865873525aa06d229b`, the `main` commit
used to create `wt/ForwardPorts`. All four original fixes and their parents
are ancestors of this candidate. Test sources were left unchanged. One row
has a promotable control; the other three keep their original `fix_commit`.
All four rows remain open. No promotion was run against the real ledger.

## LEDGER-PROMOTE-STAMPS-A-ROW-WHILE-MAIN-MOVES

[`0c13b59991` hunk provenance](../../docs/bugs/fix-patches/LEDGER-PROMOTE-STAMPS-A-ROW-WHILE-MAIN-MOVES.hunks.md).
The fix is in `tools/harness/ledger.py`, not `crates/`. Only the ordinary
core promotion path's final guard call is reversed. The helper and the
other promotion paths are unchanged. `git apply -R --check --whitespace=nowarn`
accepted the saved patch on the candidate. The reversed `ledger.py` blob was
`4bbcc988330675a6ac78b684e5170cf6cb99d2f5`; forward apply restored HEAD's
`6f4bed4f586ede6dc92d6286cb42fc159e4a92b1` byte-for-byte.

Both runs used this exact selector from the worktree, with
`PYTHONDONTWRITEBYTECODE=1` and Main's `tools/dev/mem-run.sh -m 12G`:

```sh
python3 -m unittest -v tools.harness.test_regressions.LedgerToolTests.test_a_tree_that_moves_during_the_promotion_is_refused
```

| Tree | Exit | Evidence |
|---|---:|---|
| Candidate with saved patch reversed | 1 | Imported and ran one test. `FAIL` at `tools/harness/test_regressions.py:2181`: `AssertionError: a promotion must not stamp a row for a tree that moved under it`. Not a compile/import error. |
| Candidate restored | 0 | Same test, `Ran 1 test`, `OK`. |

Raw command logs: `ledger-drift-red.log` and `ledger-drift-green.log` in the
owner-host `solaris-work/receipts/ForwardPorts/` directory created by `wt-new`.
The test uses a disposable Git fixture; it did not stamp any real row.

## ENTITY-READ-ROW-248-BYTES-COPIED-PER-ENTITY-TICK — blocked

`c393b9240^:crates/mc-core/src/tick/entity_phase/step.rs:47` took `row: ReadRow`
by value. HEAD's `cargo:mc-core:tick::system_graph::tests::step_entity_borrows_its_row`
assigns `step_entity` to a function pointer taking `&ReadRow`, so restoring the
by-value signature cannot compile with that test kept. Keeping the signature
leaves the selector unable to detect an extra copy. The other registered ref,
`cargo:mc-core:tick::entity_phase::entity_phase_tests::worker_snapshot_keeps_rare_state_in_entity_store`,
checks the current 224-byte type size, not per-step copies; reverting the
separate rare-field optimization would test another row. No assertion-based
control is possible with these unchanged refs. No patch or run was attempted.

## HARNESS-VOICE-RECONNECT-CAPABILITY-REGISTRATION — blocked

The real pre-fix predicate at `0857a48c5^:tools/harness/backends/screens_voice_qa.py:799–801`
is an inline assignment in `voice_leg`. The fix creates `voice_reconnect`,
which the unchanged registered ref calls directly:
`python:tools.harness.test_screens_voice_qa:ScreensVoiceHelperTests.test_voice_reset_allows_fresh_capability_registration_only_after_reconnect`.
A faithful reversal of that extraction removes the tested function; the row's
`repro_check` records the resulting `AttributeError`, not assertion red.
Returning the old predicate from the new helper would require a `return` line
that never existed in the parent (the previously withdrawn control). Reversing
only a disconnect check would not recreate the reported false negative on fresh
registration after reconnect. A proving ref that drives `voice_leg` through
its old and new verdict path is needed. No patch or new run was attempted.

## PERF-RECEIPT-HAS-NO-CLIENT-OBSERVED-TICK-ARRIVAL — blocked

`2941bc91f` introduces `client_tick_arrival` from scratch; the parent
`0e996223513899e943f0d3f13ede8054fddce691` has no such symbol in `tools/coreperf/profiles.py`.
`python:tools.coreperf.test_profiles:WindowReceiptFieldsTests.test_client_tick_arrival_reports_each_window_distribution`
calls that helper on a fixture that already contains the bot histograms. The
actual pre-image removes the helper and prevents the test from reaching an
assertion. Keeping it and reverting the receipt-writer call or bot sampling
cannot affect this ref; it does not exercise either. The edge dashboard and
socket-close hunks concern other receipt rows and cannot supply this pre-image.
A proving ref through the pre-existing receipt writer is needed. No patch or
run was attempted.
