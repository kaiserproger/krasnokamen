# DiagFlake: `planner_and_courtship_records_reach_the_phase_log` fails beside its module

Base `5eb82fe82c4921f1b480c6c4bc0e2231f2811791`, worktree `wt/DiagFlake`.

## Observed failure (before the fix)

```
/run/media/kaiserroman/games/solaris-work/solaris/tools/dev/mem-run.sh -m 12G \
  cargo test -p mc-core --lib settlements::construction
```

```
failures:

---- settlements::construction::diagnostics_tests::planner_and_courtship_records_reach_the_phase_log stdout ----

thread '...' panicked at crates/mc-core/src/settlements/construction_diagnostics_tests.rs:55:5:
assertion `left == right` failed:  INFO mc_core::settlements::decision_log: settlement_courtship_summary settlement=1 from_tick=43 tick=1243 game_time=621 ...
  left: 0
 right: 1

test result: FAILED. 472 passed; 1 failed; 1 ignored; ... finished in 232.76s
```

The count assertion is `assert_eq!(planner.len(), 1, "{text}")`
(`crates/mc-core/src/settlements/construction_diagnostics_tests.rs:55`): **zero**
`settlement_planner_verdict` lines were captured. The printed buffer held only the
courtship line, so the subscriber, its writer and level filtering were fine — the
*planner* event alone was dropped. A second full-module run reproduced it
(472/1, 213.88s).

The test alone passes in ~2s.

## Shared state (the cause)

`crates/mc-core/src/settlements/decision_log.rs`:

- `:10` `enabled()` — `#[cfg(test)]` returns true while the test override is set.
- `:24` `static FORCED: AtomicBool` — **process-global** test toggle.
- `:34` `ForcedEnabled::take()` stores `true`; `:42` its `Drop` stores `false`.

The override leaks to every other test in the same `mc-core` lib-test process:
while the diagnostics test holds the guard, other tests' planner passes and
courtship loops read `enabled() == true` and execute the log callsites on their
own threads, which have no subscriber:

- `crates/mc-core/src/settlements/construction.rs:1635` gate, `:1646`
  `diagnostic.emit(...)` → `tracing::info!` at `decision_log.rs:91`.
- `crates/mc-core/src/villager/brain/social.rs:672` gate → `Courtship::observe`
  → `tracing::info!` at `decision_log.rs:184`.

`tracing` then caches **one interest per callsite for the whole process**:

- `tracing-core 0.1.36 src/callsite.rs:490` `rebuild_callsite_interest` ANDs the
  registered dispatchers' interest; with none registered, `:505`
  `unwrap_or_else(Interest::never)`.
- `tracing-core 0.1.36 src/subscriber.rs:676` `NoSubscriber::register_callsite`
  → `Interest::never()`.
- `tracing-0.1.44 src/macros.rs:628` the event macro's gate
  `interest = __CALLSITE.interest(); !interest.is_never() && ...` — a `never`
  callsite is skipped before the thread-local dispatch is ever asked.
- `tracing-0.1.44 src/subscriber.rs:20` `with_default` builds a `Dispatch`,
  and `Dispatch::new` (`tracing-core src/dispatcher.rs:472` →
  `callsite::register_dispatch`, `src/callsite.rs:484`) rebuilds interest only
  for the callsites registered **at that moment**; `Interest::and`
  (`src/subscriber.rs:658`) can only downgrade a later rebuild to `sometimes`,
  never resurrect a callsite that is already `never` and never re-registered.

So the first registration of `settlement_planner_verdict` /
`settlement_courtship_summary` wins for the whole run, and a registration made
on a bare thread while the guard is held poisons the capturing test.

## Evidence the event was emitted and the gate was not ours

A temporary probe inside the test (reverted) printed, in the failing module run:

```
DIAG enabled=true tick=0 claimed=true
```

and the captured buffer held only the probe line
(`INFO mc_core::settlements::construction::diagnostics_tests: DIAG_PROBE`) —
the probe's callsite was registered inside `with_default` and survived, the two
`decision_log` callsites did not. `enabled()`, the settlement lookup and the
`plan_log` claim all took the diagnostic branch, so `Plan::emit` was called and
its event was dropped by the cached `never` interest.

## Fix

Make the test override **thread-local** (`decision_log.rs:33-58`):

```rust
thread_local! {
    static FORCED: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}
```

`take()`/`Drop` set that thread's cell. Other tests no longer see phase logging
enabled, so they never execute the log callsites on bare threads; each callsite
is first reached on the capturing test's thread inside its `with_default`, where
its interest is computed against that subscriber. Production code is unchanged;
only the test-only toggle moved from process scope to thread scope, which is
also what the toggle claims to be. The long comment on the static records the
tracing pitfall so it is not reverted to a global.

## Proof on the fixed tree

Two consecutive full-module runs, same command as the repro:

```
test settlements::construction::diagnostics_tests::planner_and_courtship_records_reach_the_phase_log ... ok
test result: ok. 473 passed; 0 failed; 1 ignored; 0 measured; 5056 filtered out; finished in 368.71s

test settlements::construction::diagnostics_tests::planner_and_courtship_records_reach_the_phase_log ... ok
test result: ok. 473 passed; 0 failed; 1 ignored; 0 measured; 5056 filtered out; finished in 396.63s
```

(pre-fix: 472 passed, 1 failed, twice.)

Negative control — `diagnostic.emit(...)` removed from `plan_pass`
(`construction.rs:1646-1651`), then
`cargo test -p mc-core --lib settlements::construction::diagnostics_tests`:

```
running 1 test
thread 'settlements::construction::diagnostics_tests::planner_and_courtship_records_reach_the_phase_log' (951170) panicked at
crates/mc-core/src/settlements/construction_diagnostics_tests.rs:55:5:
  left: 0
 right: 1
test result: FAILED. 0 passed; 1 failed; 0 ignored; 0 measured; 5529 filtered out; finished in 2.19s
```

The emit call was restored afterwards and the same single-test run passes.

## Related latent fragility (not changed here)

`decision_log`'s own `courtship_summary_emits_once_per_eligible_window_per_town`
and `crates/mc-core/src/settlements/construction_site_refusal_tests.rs:102`
use the same `with_default` + capture pattern. They are safe today because their
callsites are reachable only through `enabled()`-gated production code, which a
thread-local override now keeps to the owning test.
