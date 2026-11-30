# BATTLE-HORSE-SADDLE-INTERACTION-LOST — hunk map

- Original commit: d87bbc6a13a08176e106b191a77bb3233c580a54 (observer fix, merged 05a36e504).
- HEAD equivalent: `tools/harness/backends/battle_fixture.py` compact-EntityState folding hunk (pre-filter + fold with stale-tick guard), forward-ported by 3-way revert at 05a36e504 after the cavalry_tests.rs overlap with 1916514ab made commit-based reversal impossible.
- Left out: `crates/mc-core/src/battle/cavalry_tests.rs` (kept regression test) and `tools/harness/test_battle_fixture.py` — reason (b), `PublishedBattleTests.test_saddle_and_remount_follow_compact_postimages` and the mounted suites run in both trees. docs/PITFALLS.md, docs/STATUS.md — documentation, not behavior.
