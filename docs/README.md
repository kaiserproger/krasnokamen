# Krasnokamen documentation

[Install or build](../README.md) · [Status, gaps and priorities](STATUS.md) ·
[Java 26.1.2–26.3 compatibility](OPERATING.md#client-protocol-compatibility)
(canonical 26.3). Current prerelease: **1.0.0-rc.5 "Pauline"**.

## Running and extending Krasnokamen

- [Operating guide](OPERATING.md): configuration, content, console, backups and world conversion.
- [Migration from vanilla or Paper](MIGRATION.md): configuration mapping, offline import, preservation limits, rollback.
- [Settlements](SETTLEMENTS_GUIDE.md): `/settlement guide`, jobs, membership and domain guides.
- [Server-driven dialogs](DIALOGS.md): the `show_dialog` UI API and where clicks arrive.
- [Plugins](PLUGINS.md): Wasmtime package deployment and authoring.
- [Krasnokamen Loader](KRASNOKAMEN_LOADER.md): optional client adapters and client bundles.
- [Product contract](PROJECT_SPEC.md) and [village generation](VILLAGE_GENERATION.md).
- [Release notes](releases/README.md): one page per tag, not a configuration reference.

## Architecture

- [Architecture overview](ARCHITECTURE.md), [runtime map](architecture/runtime.md),
  [state ownership](architecture/state-ownership.md), [mutation paths](architecture/mutations.md),
  [persistence](architecture/persistence.md), [residency](architecture/residency.md),
  [settlements](architecture/settlements.md), [battles](architecture/battles.md).
- [Vector execution](architecture/vector-execution.md): measuring useful work, finding the writer, code-health and SDK budgets.
- [Decisions](../DECISIONS.md): one row per choice with its reason; long records in [decisions/](decisions/README.md).
- Source-derived navigation: [crate graph](generated/crate-graph.md),
  [contract index](generated/contract-index.md), [scenario index](generated/scenario-index.md).
- [Settlements owner decisions](settlements/OWNER_DECISIONS.md): binding owner text.

## Development and validation

- [Contributing](../CONTRIBUTING.md): build, L0–L2, tests and pull requests. [Agent entry](../AGENTS.md).
- [Playbooks](development/README.md): features, protocol, runner, worktrees,
  integration, client gates, releases, test server, QA and reviews.
- [Agent tooling and harness](AGENT_TOOLING.md): profiles, evidence boundaries,
  receipts, code-health ratchets, resource bounds.
- [Owner rules](RULES.md) and [pitfalls](PITFALLS.md) (every agent reads both),
  [definition of done](DEFINITION_OF_DONE.md), [bug ledger](bugs/README.md) and
  [break-it QA protocol](QA_AGENT_PROTOCOL.md).
- [Status and client coverage](STATUS.md),
  [quirk and farm parity gate](QUIRK_PARITY.md), [physics oracles](physics-oracles.md).
- Performance: [reproducible profiles](performance/PROFILES.md),
  [benchmarks and the player-capacity ladder](performance/BENCHMARKS.md).
- Tool inputs: [playable scenarios](playable/README.md),
  [real-client regression manifests](real-client-regression/README.md),
  [worldgen evidence](evidence/worldgen-diff/README.md).

[Archive](archive/ARCHIVE.md): superseded designs; full text in Git history.
Local agent state stays in ignored `.analysis/`.
