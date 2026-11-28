# Stage3 plan notes

## D159 (2026-11-29): Opus-class work goes to the Kimi pool

Owner: two Kimi agents (`worker-kimi`, `worker-kimi2`) replace `worker-opus` for
D47's classes (persistence, protocol, item custody), for text the OpenAI filter
cuts, and for step-by-step module walkthroughs. The agents' own files carry the
rule that they follow `docs/development/refactoring-and-audits.md` (one coherent
slice per session, scripted spans, `foo.rs` + `foo/`, `pub(super)` only where
needed, test count unchanged, no whole-file rewrites).

Assignment reason: the owner replaced the Opus seat, not because any Opus result
was wrong. The choice is recorded here per D46. Current D47-class work in the
queue is the SpainInteg F3 construction_crafting + persistence/custody review;
nothing else tonight is persistence/protocol/custody. That review goes to
`worker-kimi` when the pool is visible in this session's agent list.

Known gap: `worker-kimi2` is not visible in the live session's agent list (the
list is cached per session), so only one of the two slots can be addressed here.
