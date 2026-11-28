# Stage3 plan notes

## D159 (2026-11-29): Opus-class work goes to the Kimi pool

Owner: two Kimi agents (`worker-kimi`, `worker-kimi2`) replace `worker-opus` for
D47's classes (persistence, protocol, item custody), for text the OpenAI filter
cuts, and for step-by-step module walkthroughs. The agents' own files carry the
rule that they follow `docs/development/refactoring-and-audits.md` (one coherent
slice per session, scripted spans, `foo.rs` + `foo/`, `pub(super)` only where
needed, test count unchanged, no whole-file rewrites).

Assignment reason: D159 replaces the Opus **executor** seat. CapeHead is
already implementing D47-class protocol work: preserving player-profile
properties and their connection lifecycle in `mc-edge` (`4639520e3`). Keep
that worktree with its current executor until handoff; record any reassignment
in the ranked Stage3 queue. SpainInteg F3 needs an independent read-only
persistence/custody review under the existing reviewer-vendor rule, not a
worker assignment.

Both slots were dispatched under D161 below.

## D161 and D161b (2026-11-29): content cleanup and performance on two Kimi slots

Owner: both fronts at once, one slice per session per slot. For a Rust→Rust
move, record behaviour before any edits (test and assertion counts in a
receipt), move one contract-bound unit by byte-exact scripted spans, and
keep test and assertion counts equal. Do not weaken tests, change expected
values or tune a benchmark to make it pass. This is an order of work within
`docs/RULES.md`, not a second rules file or a shadow-execution gate.
Use `cargo check -p <crate> --lib`, `run fmt`, `run code-health` and crate clippy
with no new warnings or new `unwrap`/`expect`/`panic!` in the moved code.

- `worker-kimi` → content slices. First slice: **mc-blueprint**, using
  `wt/D128CutBlueprint` as the shape sample (that worktree already extracted
  `crates/mc-blueprint` with its `Cargo.toml`, `lib.rs`, `species.rs`, but is
  370 commits behind main and is a sample, not a merge candidate).
- `worker-kimi2` → performance. Profile a concrete run first (catalog load or a
  tick under bots), name the hotspot, the boundary, the correctness fence, the
  effect and the removal path. Measure frozen base and candidate on the same
  profile and workload in A/B/A/B order, with both sides' numbers and the
  observed noise in the receipt.

Second content slice after mc-blueprint: **the villager brain/building area**
(`crates/mc-core/src/villager/`), chosen because it is the largest non-test
production area with a clear behavioural contract and no world-format
ownership. Named here per D160.

Both D161 slices landed (code below; receipts in `61519953e`).

| Slice / crates | Slot | Workload / measurement | Proof |
|---|---|---|---|
| `7857a53197`: extract `mc-blueprint`, migrate `mc-core` and `mc-edge` | `worker-kimi` | `native-v2-ledger-mob-attack` before/after, 7/7 each | 5,566 identical registered `mc-core` lib tests before/after; scoped blueprint/species checks pass. [Receipt](../BlueprintCut/RECEIPT.md) |
| `e56ea5bf0e`: reuse the block report in `mc-data` block-light loading | `worker-kimi2` | Release `content verify`, diagnostic `-p`, A/B/A/B, 16 per binary; median CPU 367.633 → 316.255 ms (−13.98%), SD 14.179 / 7.087 ms | Parse count 2 → 1; parsed report unchanged; focused light/startup checks pass. This is not a live startup benchmark. [Receipt](../PerfProfile/FINDING-2.md) |

## D162 (2026-11-29): lanes run scoped tests only

A lane never runs a whole-crate or workspace test suite: `cargo test -p <crate>
--lib <filter>` for the touched module and its direct consumers, and
`cargo test -p <crate> --lib -- --list | sort` before/after to prove test-count
equality. The single full `run correctness` before push is Main's. Sent to
BlueprintCut (which was running all of `mc-core --lib` next to Main's L2) and
PerfFix; applies to every later slice.

## D164 (2026-11-29): the two L2 failures are separate

`20261128T175544-correctness-c5wj_mii` failed for two independent reasons, tracked separately:
1. the `natural_spawn` audit_s12 chunk-set mismatch — the pre-existing parallel-load flake, evidence
   in `receipts/L2/20261129-batch-verdict.md`, open as `SPAWN-AUDIT-S12-CHUNK-SET-FLAKE-UNDER-LOAD`;
2. a **record defect**: `HARNESS-JAVA-MATRIX-26-1-2-BOOT-JAR-ABSENT` had no `regression` field.
   Fixed by adding `regression = []` — an honest "no control yet", not "no control needed"; the row
   stays open and unproven. The full ledger validator (769 rows, `regressions._promotion_errors`)
   now reports zero errors; it also caught a stale F3 patch digest after the merges, re-recorded as
   `patch:ddd809ea…` with the reversal verified against main.
