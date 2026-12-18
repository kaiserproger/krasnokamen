# Adding a vanilla gameplay feature

Find the [native owner](../ARCHITECTURE.md) and [acceptance criteria](../DEFINITION_OF_DONE.md).
Use a local vanilla oracle, never memory, for behavior and packet IDs/layouts.

## Open transitions

Read [STATUS](../STATUS.md#open-transitions) first, including tools and harness.
Each transition names its replacement, evidence and deletion boundary.

- Maintain supported behavior on either side. 26.1.2 support is permanent.
- Add no features, mechanisms, callers, cases or copies to the old side.
  Finish or drop that transition, or get an owner decision, before opening another there.
- Add the STATUS row when starting. Remove old code, config, tests, docs and
  the row together when done.

### Mechanisms, not code

Unify parallel **authority/infrastructure** (pinning, launch, storage, observers,
config), not all repeated call-site code. Repetition beats a
[wrong abstraction](https://sandimetz.com/blog/2016/1/20/the-wrong-abstraction).
Shared semantic facts are legitimate parameters (`Vitals::tick(eye_in_water,
can_drown, ...)`); caller-specific flags/modes/branches are not. Inline such
shared code into callers and remove unused parts, regardless of sunk cost.
**Never duplicate gameplay authority**: split that function by behavior instead.

## New features are modules

Fixes stay with their owner. Extract existing code byte-exactly along
[ADR 0021](../decisions/0021-build-time-and-crate-split.md).
For a new feature, name these boundaries in review:

| Boundary | Requirement |
|---|---|
| Placement | Coherent module under domain host, e.g. `crates/mc-core/src/settlements/migration.rs`; directory + `mod.rs` when needed. Without core-internal dependencies, use a separate crate below core |
| Ownership | State, tick systems, sibling `*_tests.rs` and feature-row codec inside; persist via host's existing path |
| Dataflow | [EVERYTHING IS A VECTOR](../ARCHITECTURE.md#everything-is-a-vector): name bounded input columns, masks, keyed outputs, CPU/GPU compute boundary and the owner of ordered effects |
| Interface | Few named functions/small trait; may use existing `TickState`, entities, settlement records; no ad-hoc `pub(crate)` reach-ins |
| Registration | One host-owned point (module declaration plus one tick call/state field), not scattered edits in `tick.rs`/`registry.rs`. This limits conflicts; host→feature→TickState→host is still a cycle |
| Cycle ratchet | `python3 -m tools.harness run code-health` must not grow the largest strongly connected component (SCC). `crates/xtask/src/code_health/ratchet.rs` counts top-level modules, not edges or submodule cycles. Most core modules share one SCC. A node joins on paths both ways; submodule references can pull in another node. Inferred and method-resolved references escape the [check](../decisions/0021-build-time-and-crate-split.md#cycle-ratchet-implemented-2026-11-07). |

## New dependencies and components

Existing layers: Rust product; Python stdlib harness/dev tools (Bash thin
wrappers); Java only mods/oracles. An external crate, toolchain/component
(nightly, `cargo-component`), language/runtime, persistent format, daemon/service
or required executable spends one of very few [innovation tokens](https://mcfunley.com/choose-boring-technology).
Before adding one, an ADR/owning-ADR section must answer:
1. How can existing tools solve it?
2. What makes that prohibitively hard/expensive?
3. What does it replace, with what migration commitment?
   Replacements also need a [transition row](../STATUS.md#open-transitions).

## Trace the actual path

Example: client block placement. Unprefixed paths here are relative to
`crates/mc-core/src/`; paths starting `crates/` are repository-relative.

| Stage | Owner and required boundary |
|---|---|
| Wire | `crates/mc-protocol/src/packets/`; `crates/mc-edge/src/decode.rs`: `ServerboundUseItemOn` → `PlayerInput::UseItemOn`, authenticated connection association. Encoding changes cover both decoder and supported-window `crates/mc-edge/src/translation/` |
| Dispatch | `boundary.rs` inputs/results; `tick.rs` → `tick/input/interact.rs::use_item_on`. Inspect other branches of shared actions; other routes: `tick/input/{session,movement,combat,inventory,social}.rs` |
| Plan | `tick/build.rs`, `placement.rs`; `intent.rs` owns `Intent`, `IntentKind`, `Footprint`. Atomic decision includes preconditions, blocks, debits and dependent effects; validate live reach/session/custody |
| Merge | `tick/merge.rs` orders/applies against accumulated state; stale footprint cannot partially debit/apply. Preserve plugin build hooks and approval fences |
| Durability | `core/journal.rs`, `journal_touched.rs`: proper absolute post-image/tombstone and checkpoint coverage; durable changes need restart tests. [Persistence](../architecture/persistence.md) owns ACK versus fsync and checkpoint-only motion |
| Projection | `crates/mc-edge/src/plan.rs`, `crates/mc-edge/src/plan/player_changes.rs`: success **and correction**. Prediction is not authority; socket delivery is not durable commit |

This is not a universal Intent pipeline: scheduled work may have no packet,
handlers may directly mutate tick-owned state, transient state need not create
WAL images. Trace real owner/commit/recovery boundaries
([mutation routes](../architecture/mutations.md)).

## Data and commands

- `crates/mc-core/src/registry.rs` loads `CoreRegistry` from `mc-data`/imported cache.
  Inspect existing table/loader first; no Mojang content in Git. Native startup
  contributions: `crates/mc-core/src/plugin_startup.rs`, e.g.
  `crates/mc-core/src/settlements/startup.rs`.
- Trace `crates/mc-core/src/{commands,command_execution}.rs` to the focused executor;
  update `crates/mc-edge/src/command_tree.rs`, subtrees and suggestions as applicable.
  Advertised permissions and executable paths must agree. Plugin commands use
  [their admission contract](../PLUGINS.md); edge presentation never bypasses
  native validation.

## Regression and acceptance

- Drive real ticks/`PlayerInput`. Assert state and corrections, including
  rejection, staleness and custody where relevant. A fix-only reversal must
  fail on behavior, not compilation or a self-check. Record fail-first if seen.
- Register substantial tests in sibling `*_tests.rs`. Cover restart/recovery
  for durable changes and codecs/decoding for wire changes. State non-client
  scope. Follow [L0–L2](../../CONTRIBUTING.md#validation) and the [runner](heavy-commands-and-memory.md).
- Use [independent feature acceptance](../DEFINITION_OF_DONE.md#feature-acceptance).
  Player-visible work needs the [actual client](real-client-gates.md);
  failed owner cases need the same or a stricter scenario. Preparation, TCP,
  units and server observations cannot prove graphics. Break the feature to
  check new or changed gates.
- Report commands, evidence, oracle/storage/client gaps and quality:
  `draft` if uncertain, `stabilization` or `release-ready`.
