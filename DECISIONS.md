# Decisions

Update the row with the behavior and mention it in the commit. [Long records](docs/decisions/)
expand complex choices. Proposed or unimplemented directions are not runtime
claims; see [STATUS](docs/STATUS.md). Rows checked 2026-11-27 (`973e6e60e`).
D numbers cite the private owner log.

## Product

| # | Decision | Reason |
| --- | --- | --- |
| P1 | Original Rust Minecraft Java server. Canonical 26.3; support every release from 26.1.2 through 26.3. Bumps add translation steps, never drop releases. | Players keep their clients (owner 2026-11-07; [ADR 0015](docs/decisions/0015-multiversion-protocol-translation.md)). |
| P2 | Aim for minecraft.wiki gameplay and worldgen similarity, not bit-exact RNG, AI cadence, `Mth` or terrain. | Parallel ticks need not reproduce sequential internals. Preserve visible mechanics and rates. |
| P3 | Performance, crash prevention, item and save integrity before AI parity. | Losing items or worlds makes the server unusable. |
| P4 | Vanilla multiplayer/gameplay → production plugin API → measured optimization, ownership and autoscaling → rare edges. Advance lower work only to unblock play, saves or plugins. | Owner priority. |
| P5 | Single-machine targets: ~1,000 players, hundreds of thousands of mobs, crowded or spread, ~1M hot objects. Select by measured or declared access, including plugins, not vanilla types. | D32 addendum 2026-11-18; not demonstrated capacity. |
| P6 | Support vanilla protocol and Anvil, not old internal saves. Migrate callers and delete replaced APIs, schemas, authorities, flags and fallbacks. | No released internal contract; avoid competing authorities. |
| P7 | Name and justify every intended divergence. Its differential must fail when it stops differing (`known_divergence`, `tools/harness/quirk_parity`). | Unnamed differences are bugs (D129). |
| P8 | Only server and harness target: `mc-edge`'s `krasnokamen` over `mc-core`. Removed `mc-server`, `mc-net`, `mc-simulation`, `mc-entity` on 2026-10-15; shared parts moved to `mc-loader` and `mc-vanilla`. No shims or old binary comparator (owner 2026-10-16). | v1 duplicated plugin, Loader, harness and merge work. `git show 973e6e60e:docs/decisions/0014-v1-core-retirement.md`. |

## Content and protocol

**C1 cache lifecycle.** `content import` stages and validates operator-supplied
server jars or downloads pinned by Mojang size and SHA-1. Failure preserves
the old cache. With no cache, first start imports before opening worlds or
listeners. Otherwise startup only discovers and validates; invalid configured
overrides are fatal. Load once into `CoreRegistry`, never global, compiled-in
or rediscovered. `crates/mc-data/data` is test-only. See [search order](docs/OPERATING.md#vanilla-content-cache)
and `crates/mc-edge/src/content_cache.rs` (`prepare_startup`).

| # | Decision | Reason |
| --- | --- | --- |
| C1 | Derive registries, tags, recipes, loot, components, block properties, protocol and world format locally from Mojang distributions, not memory or Git. No Mojang bytes in Git, crates or bundles; ignore `data/vanilla*` and `.analysis/`. | Licensing and correctness. |
| C2 | Observable behavior: extraction, probes, side-by-side runs, decompiled inspection and unobfuscated 26.1+ metadata (class/field names and types, record order, enums, constants, packet tables). Never translate source or copy algorithms; use original Rust names. No decompiled sources for client rendering (owner 2026-11-04). | Rare packets escape short captures. [Protocol boundary](docs/development/protocol-changes.md#reference-boundary), [render rules](docs/development/real-client-gates.md#vanilla-render-oracle-native-visual-parity). |
| C3 | Require local wire-probe or `javap` evidence for protocol and Anvil layouts. | One wrong packet ID disconnects clients. |
| C4 | Per-session adjacent edge steps (777 → 776 → 775), paired by name, refuse unmappable data. | ViaVersion approach; no protocol branches in core. [ADR 0015](docs/decisions/0015-multiversion-protocol-translation.md). |
| C5 | One untrusted content-addressed bundle for Fabric, NeoForge and Forge (Loader wire 3, index schema 2). No client guest code; no mod needed without client content. Staged. | Prevent schema drift and distrust server bytes. [ADR 0010](docs/decisions/0010-krasnokamen-loader-contract.md). |
| C6 | *Proposed:* no local jar/JDK. Native `RegistryData` encoder has test callers only; owner questions open. | Weak machines, no manual jar (2026-11-07). [ADR 0022](docs/decisions/0022-content-without-java.md). |

## Core model

[ADR 0013](docs/decisions/0013-core-model-v2.md) is the governing record; the
architecture pages carry it out.

| # | Decision | Reason |
| --- | --- | --- |
| K1 | One authoritative native tick and recovery boundary. Data-parallel entity work; deterministic serial merge rejects stale or conflicting work whole. | Avoid crowd bottlenecks and cross-region custody. |
| K2 | Edge owns connections and presentation, not gameplay. Immutable snapshots never lock the tick. | Slow readers cannot block the writer. |
| K3 | Bound cross-thread queues by bytes/items or document exceptions with counters. Reliable results stay ordered and bounded; disconnect on exhaustion. Only visuals may drop. | Silent loss looks like broken gameplay. |
| K4 | Plugins run outside tick, one callback at a time, owned values and opaque handles. Native apply rechecks identity, revision, custody and capability. | Observations cannot commit or stall gameplay. |
| K5 | Each feature owns state, systems, tests, narrow interface and one host registration in a module or core-independent crate. Roots orchestrate only. Never grow the largest top-level core cycle. | Keep core splittable (B1, 2026-11-16). |
| K6 | Derive capacity once; autoscale bounded budgets by measurement. No operator thread percentages. | Host-specific tuning goes stale. |
| K7 | Document each narrow optimization's bottleneck, boundary, correctness fence, measured effect and removal path. | Reassess whether it pays. |
| K8 | *Proposed:* declared systems over native columns. Only `EntityStep` prototype; further steps require owner approval and measured benefit. | [ADR 0017](docs/decisions/0017-tick-system-graph.md). |
| K9 | **EVERYTHING IS A VECTOR** (owner, 2026-12-15). [Vector-first dataflow](docs/ARCHITECTURE.md#everything-is-a-vector) for every domain: bounded input columns and masks, compute kernels, keyed results and ordered application by the existing owner. | Avoid repeated work and allow future CPU/GPU placement without changing observable behavior. This does not adopt the K8 scheduler, switch on GPU execution or convert saved worlds. |

## Persistence

How it works: [persistence](docs/architecture/persistence.md).

| # | Decision | Reason |
| --- | --- | --- |
| W1 | The native redb store plus the tick WAL are the only serving authority. Anvil is explicit stopped-world import/export; no dual write, no fallback. | One recovery boundary; competing authorities break custody. |
| W2 | An append acknowledgement is not an fsync: a crash may roll back an unflushed tail, consistently across domains. No per-tick fsync and no DB write on the tick. | Per-decision fsync before a reply blocks the tick. |
| W3 | Corrupt, incomplete, inconsistent or unsupported required state refuses startup. The one exception is a quarantined chunk, whose bytes stay untouched. | Refusing to start is recoverable; silently lost custody is not. |
| W4 | Our formats have no compatibility read path and no downgrade path. The only conversions are named stopped-world commands (`world upgrade-worldgen`, `world upgrade-game-clock`); otherwise restore a matching backup. | Follows P6. |
| W5 | Live entity checkpoints write only rows that may differ from the store, with explicit tombstones. Accepted with its strict latency criterion unmet. | Full captures cost O(population) per checkpoint. [ADR 0020](docs/decisions/0020-entity-checkpoints-at-one-million.md). |
| W6 | *Not implemented (owner D45):* the journal redesign may reset worlds without conversion; plugins may declare state durable only at checkpoints; a warm standby's lag is accepted per durability class. | Owner answers 2026-11-19, design input for the committee. |

## Residency and simulation

| # | Decision | Reason |
| --- | --- | --- |
| R1 | Residency (stored and legible) differs from activation. Player view, simulation demand, tickets and dirty checkpoint pins decide residency; durable tickets survive a restart, pearl tickets do not; nothing catches up for downtime. | [Residency](docs/architecture/residency.md); ADR 0013. |
| R2 | *Not implemented (owner D45):* every creature far from players is simulated, wild mobs included, with births and deaths. | Owner prefers a living world over vanilla's "what you left is what you find". |
| R3 | Settlements advance off-screen on game time with one native owner per accrual; nothing accrues during downtime or `/tick freeze`. Transit, migration flows, game-time clocks and deferred production are implemented; construction labour and births are not. | [ADR 0023](docs/decisions/0023-offscreen-settlement-simulation.md). |
| R4 | **Local candidate for fresh worlds.** A bucket transfers 1,000 L, not a renewable source; cooling one full block of lava spends 250 L of water (at most four blocks per 1,000 L bucket). Rain of varying intensity draws from a closed atmospheric reserve; evaporation replenishes it. Outside simulation, retain only paid precipitation and apply it once on return; pause flow, evaporation and irrigation. | Owner 2026-12-14. The candidate rain and farm rates are provisional. The initial balance of old worlds is undecided. A separate conversion plan and proof on a copy are required; no authorization to alter an existing world. |

## World generation

| # | Decision | Reason |
| --- | --- | --- |
| G1 | Generation is deterministic and independent of chunk order. Landforms, caves and biome routing are separate stages; structures precede vegetation; tree support uses the planned surface; spawn is chosen from generated terrain. | Same world from any generation order; an analogue of vanilla's pipeline, not a copy. |
| G2 | World identity fences generator revision (`WORLDGEN_REVISION` in `crates/mc-worldgen/src/lib.rs`), seed, mode, dimension geometry and effective worldgen inputs; a mismatch refuses to open. An older revision upgrades only through stopped-world `world upgrade-worldgen`, which keeps existing chunks and accepts a seam. | Silently mixed terrain cannot be undone. |
| G3 | Datapack worldgen changes apply at restart and never hot-swap; worldgen the generators cannot apply refuses the whole pack. | Generators compile immutable inputs; a half-applied pack is worse than none. |
| G4 | *Proposed, not wired:* an Earth-like immutable base with native overlays. The v1 prototype library sits unused in `crates/mc-worldgen/src/earth/` (used only by `worldgen_mosaic`); adopt or delete is the owner's call. | Full proposal: `git show 973e6e60e:docs/decisions/0012-earth-worldplan-and-native-overlay.md`. |
| G5 | Far terrain for Horizon clients (`horizon:lod`) is served by our server, off by default (`[horizon_lod] enabled`), because far tiles help recover the seed. | Owner D64. |

## Mobs

| # | Decision | Reason |
| --- | --- | --- |
| M1 | A mob type is data: movement class, goals, sensors, capabilities and parameters. Plugins register blueprints; there is no per-type path a plugin type cannot use. Layers 1–2 and batched sensors step 1 are implemented; an operator data directory, Wasm capabilities and persistent sensor subscriptions are not. | [ADR 0016](docs/decisions/0016-mob-capabilities.md). |
| M2 | Data-defined mobs never spawn naturally, and each defining plugin namespace may keep at most 1,024 live custom mobs (revisable after measurement, owner D45). | Native capabilities run on the shared tick and guest fuel does not meter them. |

## Plugins and the engine

| # | Decision | Reason |
| --- | --- | --- |
| X1 | Plugins are independently deployed Wasmtime components (`krasnokamen:plugin@0.9.0`) loaded from `[plugins].directory`; there is no compiled-in plugin list. Production core builds need no sibling repository. | Isolation and independent release; [plugins](docs/PLUGINS.md). |
| X2 | *Accepted, not implemented (owner D66):* the core becomes an engine and our own gameplay (settlements, battles, realms, economy, computer) moves into versioned packages behind named engine services. | [ADR 0024](docs/decisions/0024-engine-and-gameplay-packages.md). |
| X3 | Realms, vassals, tribute and treaties are a plugin over native settlements, towns and economy (owner D62). | Owner D62; not scheduled. |

## Edge services

| # | Decision | Reason |
| --- | --- | --- |
| E1 | The in-game computer and screen sharing are an opt-in edge service, off by default and operator-only; world authority stays in the core. Draft implementation; screen sharing passed its real-client gate (2026-11-26), the terminal has none. | [ADR 0018](docs/decisions/0018-in-game-computer.md). |
| E2 | Proximity voice is relayed by the edge on a Play channel without decoding audio; the Simple Voice Chat bridge is opt-in. Draft implementation; passed its real-client gate with Fabric SVC and native clients (2026-11-26). | [ADR 0019](docs/decisions/0019-voice-chat.md). |
| E3 | Edge limits an operator needs to tune are configuration, not constants: per-address pre-play connections and the per-player chunk send rate. Memory and protocol guards and vanilla timeouts stay in code. | Owner D52, D53. |
| E4 | Play keepalive follows vanilla: one outstanding challenge, a strict 30 s echo deadline, keepalive written before other frames. | [Runtime](docs/architecture/runtime.md#connection-liveness). |

## Build and crates

| # | Decision | Reason |
| --- | --- | --- |
| B1 | Split `mc-core` into real crates along cut dependency cycles, leaves first, callers and tests moved with the code, no facade crates; measure the incremental rebuild before and after. | Owner D124, D128: one 566k-line crate dominates compile time. [ADR 0021](docs/decisions/0021-build-time-and-crate-split.md). |
| B2 | `workspace-features` unifies third-party features for the server build and core tests only, owns no runtime state and depends on no Krasnokamen crate. | Avoids rebuilding dependencies per feature set (ADR 0021 step 1). |
| B3 | Debug builds by default; release builds only for performance, release and real-client gates. | Faster edit loop; a debug server can fall to about 10 TPS while generating chunks, so client gates use a pinned release server. |

## Evidence

| # | Decision | Reason |
| --- | --- | --- |
| V1 | STATUS: **Verified** = real vanilla client gate or differential against real vanilla; **Tested** = unit/fixture only; **Not run**. Native-only end-to-end counts as Tested pending owner decision on **Native-gated**. | D129: our client and fixtures cannot prove vanilla compatibility. |
| V2 | For server gameplay, the implementer runs a [focused game test](docs/DEFINITION_OF_DONE.md#feature-acceptance). Use a real local vanilla differential to claim parity. | Prove the consumer outcome without a live run for every fix (D60, D107, D128; owner 2026-12-14). |
| V3 | Client surfaces and known client failures require real-client gates. | Green units can coexist with broken clients. |

## Settlements

Binding owner text: [settlement owner decisions](docs/settlements/OWNER_DECISIONS.md).
Architecture: [settlements](docs/architecture/settlements.md); off-screen
progress: R3.

## Rejected

| # | Alternative | Reason |
| --- | --- | --- |
| N1 | Mutable spatial regions as the unit of parallel ownership (v1). | A crowd collapses onto one owner; cross-region custody complicates correctness. |
| N2 | Sequential vanilla entity execution as the only model. | Not enough parallelism. |
| N3 | Separate domain journals, or fsync per decision before replying (v1). | Inconsistent or blocking recovery. |
| N4 | Guest AI on every entity tick, or synchronous in-tick plugin calls. | A guest stalls gameplay and cost scales with population. |
| N5 | Long-lived v1/v2 dual serving and runtime Anvil fallback. | Competing authorities undermine recovery. |
| N6 | One crate per domain without an enforceable boundary (v1 topology). | Crates that still form one cycle buy nothing; B1 cuts the cycle first. |
