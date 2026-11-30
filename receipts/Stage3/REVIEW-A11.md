# REVIEW-A11 — BATTLE-RESTART-FIRST-TICK-TARGET-LOSS fix 245cc68548c5

Verified writer: **opencode-go/kimi-k3**, fallback=false throughout
(A11ReviewKimi.jsonl: model 07:16:45.762Z; VOTE 245cc68548c5 at
07:19:56.190Z, provider opencode-go, model kimi-k3). Cross-vendor hold
satisfied: implementer OpenAI, reviewer Moonshot Kimi. Prior Sol-fallback review
invalidated in receipts/Stage3/A11-REVIEW-INVALID.md and not reused.

Verdict: **pass** (committee-kimi, 3m10s).

Findings (file:line at the reviewed commit):
- Targets persist via existing WAL columns — `battle/persistence.rs:106-113`,
  restore via `Columns::restore` (`persistence.rs:373-390`,
  `battle/columns.rs:51-59`). No parallel persistence mechanism.
- Cold actor keeps its target but does not seek a new one:
  `battle/targeting.rs:340-377` (`!active` goes through `retained`, skipping
  acquisition and the retarget slice); look projection only for active rows
  (`battle/columns.rs:296-307`).
- Retained target revalidated every tick: entity slot + execution columns +
  targetable + enemy faction + reach (`targeting.rs:317-335`) — removed, dead,
  re-factioned or out-of-range targets are cleared, not retained.
- Normal acquisition/loss unchanged: former `eligible` decomposes to
  `active && can_target` (`targeting.rs:290-377`).
- Staged archer reach restored to the same 220.0 used at staging
  (`battle/weapons.rs:35-56`, `battle/staging.rs:599-603`, called from
  `persistence.rs:552-579`).
- Tests discriminate: cold-recovery test (`battle/tests.rs:273-343`),
  off-slice archer beyond native sensor range
  (`battle/persistence_tests.rs:315-357`); negative control red on the five
  reversed production hunks at `persistence_tests.rs:348` and `tests.rs:329`,
  green restored; WAL/Horizon scenario red→green on
  `first_tick_target_retention` (`tools/harness/backends/battle_recovery.py:1807-1834,1837-1890`).

Remaining requirement before promotion: ≥3 SIGKILL continuations on the
integrated release pin (separate lane).
