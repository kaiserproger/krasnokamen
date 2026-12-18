# Krasnokamen product contract

These are requirements, not results. See [STATUS](STATUS.md) for evidence and
[architecture](ARCHITECTURE.md) / [ADR 0013](decisions/0013-core-model-v2.md)
for the runtime.

## Product

Authoritative Rust server for Minecraft Java 26.1.2–26.3. Ordinary play needs
only a vanilla client. Negotiate custom content, input and presentation through
the shared Loader; report unsupported features explicitly. Use sandboxed addons,
not special Rust entry points, for colonies, economies, machines, recruits and
bosses. Settlements and battles are still native; packaging is a
[decision, not a shipped feature](../DECISIONS.md#plugins-and-the-engine).
Keep useful domain code and behavior; remove duplicate mechanisms and authority.

Priorities:

1. Ordinary vanilla-client gameplay, multiplayer and normal save integrity.
2. Production addon API, gameplay adapters and Loader-backed client functions.
3. Measured performance, data-parallel simulation, ECS and bounded admission.
4. Uncommon parity edges and rare error interleavings.

## Compatibility and invariants

- Use the exact vanilla release for layouts and comparison. Even patch upgrades
  change compatibility. Within capacity, follow vanilla; document and prove
  deliberate fixes or divergences. A demo proves neither global parity nor
  bit-identical terrain/RNG.
- Validate movement, custody, lifecycle order, permissions and commits. Reject
  without mutation. Under overload refuse admission or delay expensive work
  locally to protect healthy players and the kernel. Never lose items, partially
  commit or drop accepted changes or effects.
- Preserve Anvil interchange and documented recovery guarantees. Unit tests
  cannot strengthen durability claims. No internal compatibility promise:
  migrate all callers and remove replaced authorities, APIs and schemas.

## Extension contract

Use one package identity, rights model, schema and SDK across server and client.
[Server plugins](PLUGINS.md) use versioned Wasmtime/WIT components, not Luau.
[Loader support](KRASNOKAMEN_LOADER.md) uses thin platform adapters, not
downloaded Java/native code. Distinguish connection-time activation from
registration before registry freeze; state restart requirements.

Expose owned values, opaque handles, immutable observations, bounded requests
and explicit results. Hide threads, locks, region ownership and migration.
Bound induced scans, edits, batches and rendered scenes as well as script cost.
Client input and presentation never confer authority.

## Content acceptance workloads

Use the original modpack to test extensibility, not Java binary compatibility:

- Decoration: at least 50 blocks across furniture/building families, sitting,
  correct collision and crafting.
- Farming/cooking: at least eight tools/stations, 30 foods and four crops;
  growth, food properties, cooking UI/recipes and multi-output processing.
- Recruits/workers: hiring, follow/combat behavior, equipment, salary/feeding
  and at least lumberjack, miner and farmer professions.
- Equipment: at least four armor sets and eight weapons, custom models,
  shields, two-handed behavior and crafting.
- Siege: at least three engines, multiblock construction, riding/input,
  aiming, reloading and projectiles with block damage.
- Firearms: at least three weapons, reload timing, ballistics, muzzle effects,
  bayonets and ammunition consumption.

No promise of copied assets, identical balance, compatibility patches or a finished pack.

## Platforms and scope

Server: Linux x86_64 primary, Windows x86_64 best-effort. Client: legitimate
Minecraft installation and supported Loader adapters. No Bedrock, server-side
Forge/Fabric/NeoForge binaries or required custom launcher. Cargo/toolchain
and Gradle files own versions and dependencies. Keep Mojang inputs local:
[C1 licensing](../DECISIONS.md#content-and-protocol), [C2 protocol evidence](../DECISIONS.md#content-and-protocol).

## Acceptance evidence

- Use playable/real-client harness profiles for graphical survival, multiplayer
  publication and save/restart. Raw TCP is insufficient.
- Compare identical populations, ticks, assertions and measurement scope.
  Report hardware, affinity, build and failures. One host is not a fleet.
- Target, not proof: 20 concurrent players, view distance 8, **above 18 TPS**
  on a 4-vCPU/8-GiB VPS. Do not weaken stricter workloads.
- Public release also requires crash recovery, usable addons, Loader distribution,
  player/operator setup and API docs. Apply the [exact readiness matrix](DEFINITION_OF_DONE.md),
  not historical milestones or code size.

Setup: [README](../README.md), [operations](OPERATING.md).
