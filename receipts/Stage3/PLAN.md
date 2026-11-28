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

Known gap: `worker-kimi2` is not visible in Main's live agent list. Neither of
the new Kimi pool definitions has been verified by a dispatch in this session.

## D161 (2026-11-29): content cleanup and performance on two Kimi slots

Owner: both fronts at once, one slice per session per slot, with the
rust-anything loop adapted to Rust→Rust moves. Per slice: record the behaviour
before touching it (test and assertion counts in a receipt), move by contract,
byte-exact scripted spans, equal test/assert counts after, bench equivalence for
a perf slice, shadow-equivalence where an old and a new path coexist, and the
gate `cargo check -p <crate> --lib`, `run fmt`, `run code-health`, crate clippy
with no new warnings, no new `unwrap`/`expect`/`panic!`, no test or expectation
edits (a cheat guard: those retract the slice).

- `worker-kimi` → content slices. First slice: **mc-blueprint**, using
  `wt/D128CutBlueprint` as the shape sample (that worktree already extracted
  `crates/mc-blueprint` with its `Cargo.toml`, `lib.rs`, `species.rs`, but is
  370 commits behind main and is a sample, not a merge candidate).
- `worker-kimi2` → performance. Profile a concrete run first (catalog load or a
  tick under bots), name the hotspot, the boundary, the correctness fence, the
  effect and the removal path, and measure before/after on one tree and one
  profile with the noise named.

Second content slice after mc-blueprint: **the villager brain/building area**
(`crates/mc-core/src/villager/`), chosen because it is the largest non-test
production area with a clear behavioural contract and no world-format
ownership. Named here per D160.

Dispatched 2026-11-29: `worker-kimi` is running `BlueprintCut` (the
mc-blueprint extraction), `worker-kimi2` is running `PerfProfile` (profile one
run, name the hotspot, then fix only if provable). Both accepted the brief, so
the pool is visible and my earlier "not visible" line was wrong.
