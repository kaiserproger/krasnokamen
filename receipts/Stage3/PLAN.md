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
1. Nextest exited 100: the `natural_spawn` audit_s12 chunk-set mismatch already occurred
   on `bbfbc15840a`, before the slices; its cause is unknown. See [verdict](../L2/20261129-batch-verdict.md).
   `SPAWN-AUDIT-S12-CHUNK-SET-FLAKE-UNDER-LOAD` stays open.
2. Separately, the ledger schema rejected `HARNESS-JAVA-MATRIX-26-1-2-BOOT-JAR-ABSENT`
   because `regression` was missing. Adding `regression = []` keeps the client row open and
   unproven. The actual `regressions.run` schema pass over 769 rows rejected the published
   `410eea8f7` version of this row and accepted the corrected version; execution was stopped
   after schema validation, before starting tests. The F3 patch digest was separately
   re-recorded as `patch:ddd809ea…`; this does not prove its client scenario.

## Provider state 2026-11-29 ~19:55 UTC

DeepSeek hit the opencode-go weekly limit (429, reset in about a day) and both Kimi slots then hit
their 5-hour quota. Six lanes died: LedgerTooling, SceneFixes, StyledNames, RotationBatch,
CivReceipts, CivBirths. Restarts are on OpenAI workers (`worker-sol`, `worker-terra`) and the two
Kimi slots are paused until their window resets. No Anthropic, no Mistral. Handoffs were taken from
each dead lane's worktree; RotationBatch's cavalry candidate was rejected on evidence (uncalibrated
replay, 300850/935386 mismatched ticks, plus an edited existing assertion) and is not integrated.

## Styled names: integration held for a different-vendor review

The styled CustomName work is complete on branch `styled-names-pending` (`ee88bbdc2`, lane head
`370c2f4bd`): two read-only reviews confirmed the wire proof against live vanilla 26.3 packets, the
three isolated red/green controls and the restored plain restart coverage; the malformed-score case
was fixed, and the atlas-object case was shown pre-existing and filed separately as
`CUSTOM-NAME-ATLAS-SPRITE-COMPONENT-REFUSED`.

It is **not merged or promoted**: the implementer and both reviewers are OpenAI, so
`docs/RULES.md:68-69`'s different-vendor requirement is unmet while DeepSeek and Kimi are exhausted.
The merge stays local and unpublished until a reviewer from another vendor can read it. Main
deliberately stopped the three `ledger promote` runs for the same reason — the rows stay open.
