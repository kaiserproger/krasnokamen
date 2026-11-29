# Test-only control audit

Base `ba7e82e635b918835869243672f41f37ada507c1` (`wt/TestOnlyControls`). All three rows remain open. No `test_only_fix` or control-B metadata was added: none meets the two-arm rule.

## APPEND-HALT-TEST-ORDERS-WITH-SLEEP — partial

`de1a323b435c304dc84450fc2f48b8133bb8f9cf` changes only `native_checkpoint_crash_tests.rs`. It joins the journal after the checkpoint ACK; it does not change the assertion that a failed append must wake the tick sender while the native checkpoint is still held. Control B uses the production mutation recorded in that commit's message: `return` → `continue` in the `writer.append` error branch (`crates/mc-core/src/core/journal.rs:843–845`). That keeps the receiver alive after the append error instead of failing closed. It does not remove `let work_rx = work_rx;` or simulate a teardown race.

All three runs used Main's absolute `tools/dev/mem-run.sh -m 12G` and the same exact selector:

```sh
python3 -m tools.harness run test -p mc-core --lib core::native_checkpoint_crash_tests::append_failure_halts_tick_without_waiting_for_native_commit -- --exact
```

| Tree | Observation | Harness receipt directory under the worktree's `.analysis/validation/` |
| --- | --- | --- |
| A: exact reverse of `de1a323b4` test hunks; production unchanged | **Green**, harness/nextest 0/0, 1 passed; no assertion failure | `20261129T111518-test-mgk2fvr1` |
| B: current test, journal append-error branch changed only | **Red**, harness/nextest 1/100, 1 failed; `crates/mc-core/src/native_checkpoint_crash_tests.rs:802:5`: `the tick's send kept blocking while the native commit was held` | `20261129T111815-test-zzueeacr` |
| Clean: both files restored to base | **Green**, harness/nextest 0/0, 1 passed | `20261129T111933-test-y2licpw3` |

Every run selected one test. Exact reverse preflight: `git show --format= --no-renames de1a323b435c304dc84450fc2f48b8133bb8f9cf | git apply --reverse --check --whitespace=nowarn` exited 0; the A tree's diff SHA-256 was `12849347c803557f136b8e1438e25600f46459d8e907758527c305466532b782`. The B diff was generated against `HEAD`; `_check_defect_patch` accepted its sole production file. The owner-host receipts directory beside the worktree (`/run/media/kaiserroman/games/solaris-work/receipts/TestOnlyControls/`) retains `APPEND-{A,B,clean}.log` and the exact `APPEND-B.nonpromotable.patch`, SHA-256 `0c6ab8e190cbf6cb407adbc06b94b8df08fdb25f375f65a5f6e8332fa8667f36`.

**Blocker:** A is green. B also fails at the pre-existing halt assertion, not at the added join or a row-named assertion. This proves fail-closed behavior is guarded, not that reversing the join exposes the fixture bug. Do not register the mutation as a promotion patch for this row.

## HARNESS-ADMIN-TEST-TEMP-DIR-LEAK — partial

`abc5fd55941be9ba2a97a1cfdf5df511af2b8a44` changes only `crates/mc-edge/src/admin_tests.rs`. Its old fixture allocated the directory manually and removed it only at the tail of a successful test. The registered refs check that fixture's directory and a sentinel, not production admin behavior:

- `cargo:mc-edge:server::admin_tests::a_failing_admin_test_leaves_no_temp_dir_and_removes_no_other`
- `cargo:mc-edge:server::admin_tests::a_passing_admin_test_leaves_no_temp_dir`

On base, `AdminWorld` shuts down the core and owns the `TempDir` in that same test file. There is no production leak to restore; injecting the fixture leak in the test file violates `_check_defect_patch`. Separately, `git show --format= --no-renames abc5fd559 | git apply --reverse --check --whitespace=nowarn` exited 1 (`admin_tests.rs:1`, patch does not apply). Stopped before test runs or patch creation as required for a fixture-only defect.

## TEST-NATIVE-HEALTH — partial

`ef67d139ea3a34344ef7496933457cfccb854d20` is **not test-only**: `ledger.non_test_patch` returned nonempty production hunks across ten files. In particular, `tools/harness/backends/native_matrix.py` adds `HealthInterval`, wires the health oracle into native wave execution, and records/checks restart boundaries. This changes executable harness behavior, not just assertions. Stopped before test runs or patch creation as required for a mixed fix.

The row separately requires a complete native wave across restarts. On base, `tools/harness/backends/native_matrix.py:414` still records an unobserved shutdown gap and `crates/mc-edge/src/server.rs:1820,1958` aborts load metrics on both shutdown paths. A mixed-fix control alone would not satisfy that acceptance.
