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

D160/D161 continuation: `9362ec84c` (`VillagerCut`, `worker-kimi`) extracts villager value types and
trade-offer rules into `mc-villager`; runtime `VillagerState`, brain, and building stay in core.
Merged as `5b2854223`, pushed in `39fe0345f`. The lane recorded 5,580 identical `mc-core` test registrations,
427 villager tests passing before and after (9 ignored), and passing merchant and conversion
filters. The fmt pass preceded restoration of an unrelated already-unformatted edge test; see
[the scoped receipt](../VillagerCut/RECEIPT.md).

`PerfTickProfile` (`worker-kimi2`): `0a1d2f5b7` removes the redundant 4,096-cell section rescan;
merged as `7621f7903`. Frozen diagnostic `explore-20`, 60 s × A/B/A/B, common `edge-fanout` CPU
4.7194 → 4.0766 ms/tick (−13.62%); A/A spread 6.39%, B/B 7.70%. No wall-time or TPS gain is claimed.
Scoped section, codec and anti-Xray filters passed 18/9/11. [Receipt](../PerfTickProfile/FINDING.md).

`NextCrateCut` (`worker-kimi`): `423e1a2ceb` moves scheduled-block-tick image values into
`mc-block-ticks`; queue ownership and execution stay in core. Pushed in `bd28fe089`.
5,580 core registrations still match; 18 scoped scheduler and 1 conversion test passed.
The moved serialized types retain their fields and order. [Receipt](../NextCrateCut/RECEIPT.md).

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

## Provider state (2026-11-29 owner update)

OpenCode Go is exhausted across all three accounts. Do not buy extra usage. Before the owner's
update, two Kimi tasks hit usage limits; the owner then confirmed Kimi Code answered a live request.
Treat the older errors as historical, not a current Kimi-wide pause. OpenAI workers resumed selected
lanes. No Anthropic or Mistral. Handoffs were taken from the affected worktrees; RotationBatch's
cavalry candidate was rejected (uncalibrated replay: 300850/935386 mismatched ticks, plus an edited
existing assertion) and is not integrated.

## Styled names: integration held for a different-vendor review

The styled CustomName work is complete on branch `styled-names-pending` (`ee88bbdc2`, lane head
`370c2f4bd`): two read-only reviews confirmed the wire proof against live vanilla 26.3 packets, the
three isolated red/green controls and the restored plain restart coverage; the malformed-score case
was fixed, and the atlas-object case was shown pre-existing and filed separately as
`CUSTOM-NAME-ATLAS-SPRITE-COMPONENT-REFUSED`.

It is **not merged or promoted**: the implementer and both reviewers are OpenAI, so
`docs/RULES.md:68-69`'s different-vendor requirement has not been met. The merge stays local and
unpublished until an eligible reviewer from another vendor returns a verdict. Main stopped the
three `ledger promote` runs for the same reason; the rows stay open.

## Held for a different-vendor review (2026-11-29)

The two changes below are held because their preliminary reviewers and implementers were all OpenAI;
`docs/RULES.md:68–69` requires a reviewer from another vendor for protocol/persistence work:
- `styled-names-pending` (core `ee88bbdc2`): styled CustomName across mc-data/mc-core/mc-protocol/mc-edge.
- `PackReloadFix` (client `31af4a946`): removes the premature `configure_interaction_tags` call in
  `install_reloaded`. The preliminary review verified the unchanged live before/after scene. The fix
  stays on its branch; the unrelated local `docs/AGENT_TESTING.md` edits are in the main checkout.

All four rows (`ENTITY-STYLED-CUSTOM-NAME-REFUSED`, `ENTITY-NAME-TAG-STYLED-COMPONENT-LOSES-STYLE`,
`ANVIL-IMPORT-STYLED-CUSTOM-NAME-SILENTLY-DROPPED`, `CLIENT-SERVER-RESOURCE-PACK-PUSH-DECLINED`)
stay open. Unblocking requires an eligible different-vendor reviewer or an explicit owner exception.
D159 assigns Kimi the executor seat; successful Kimi Code refactoring and performance runs do not
change reviewer eligibility.

## Also held: the cavalry yaw candidate

`cavalry-pending` (`cd524ca56`, lane commit `a26ea5a2bd`) reduced sway windows from 29 on 24 horses
to 6 on 4 in the field take. The direct trace recorded 259 → 0 consecutive near-90° windows, but
304 → 5 for the wider ≥45° criterion. The fix is **not on main**: `cavalry.rs` adds a persisted
`Charge.run_out` and changes battle-core, so `docs/RULES.md:68–69` requires a different-vendor
review. `BATTLE-CAVALRY-HORSE-YAW-SWAY` stays open; its ≥45° symptom remained in the candidate.
Receipt: `receipts/CavalryYawFix/LEDGER.md` on `cavalry-pending`.

## BENCH-REDDIT-20261129: binding in the current queue

[Reconciled status, receipts and measurement plan](BENCH-REDDIT-20261129.md). The historical
`QUEUE-PRESERVED.md` and `ANNOUNCE-PLAN.md` are workspace receipts, not files in this checkout.
The work remains behind the active ledger queue, with the original benchmark items in order:

1. **A2** — controlled local Krasnokamen / Horizon (`parallel_tick` off and on) / vanilla matrix
   and independent repeats. *Pending: authorized measurement window and valid comparable pins.*
2. **A2b** — physical-core scaling curves and repeats. *Pending: scaling window and candidate pins.*
3. **A2c** — separately labelled laptop WAN matrix. *Pending: laptop owner, quiet host window and
   resolution of Horizon's source-address limit. W2 HEADROOM-GO was historical, not a new allocation.*
4. **A3** — 100 players and 100,000 freely roaming mobs at 20 TPS. *Pending: existing PerfRoam
   dependency and authorized measurement window. Preparations and smaller smokes are not the result.*

The owner-requested **Pumpkin, Folia, Paper, Fabric+Lithium/FerriteCore and optional Moonrise**
comparisons are pending extensions, not part of historical A2. The retained driver already has
Pumpkin, Paper and Fabric+Lithium setup; verify and reuse it where applicable. No comparable
Krasnokamen result for these extensions has been established. Keep the same pinned workloads and
honest validity checks; no obsolete cells will be rerun merely to fill tables.

## Plugin receipt cap held for a design decision

`plugin-cap-pending` (`57bc3fbff`) is **reverted out of main** (`936db2485`): after 65,536 operation
ids it permanently refused every new plugin operation, and a restart did not free the limit, while
`docs/plugins/OPERATIONS.md:95-100` promises a different policy. A bound that bricks a long-lived
plugin is a design change, not a perf fix, so it waits for an explicit owner decision and an
independent review rather than a promote. The other perf work in the same batch is unaffected:
`ENTITY-BODY-72-BYTE-STRIDE-STRADDLES-CACHE-LINES` is being promoted separately, and the three
measured refusals (wire Arc clones, observation-walk B-tree descent, huge pages) stay as measured
evidence in their open rows.
