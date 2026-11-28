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

Dispatched 2026-11-29: `worker-kimi` is running `BlueprintCut` (the
mc-blueprint extraction), `worker-kimi2` is running `PerfProfile` (profile one
run, name the hotspot, then fix only if provable). Both accepted the brief, so
the pool is visible and my earlier "not visible" line was wrong.

## D162 (2026-11-29): lanes run scoped tests only

A lane never runs a whole-crate or workspace test suite: `cargo test -p <crate>
--lib <filter>` for the touched module and its direct consumers, and
`cargo test -p <crate> --lib -- --list | sort` before/after to prove test-count
equality. The single full `run correctness` before push is Main's. Sent to
BlueprintCut (which was running all of `mc-core --lib` next to Main's L2) and
PerfFix; applies to every later slice.
