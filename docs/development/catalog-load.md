# Catalog load (`catalog-load`)

`player-scale-bots` drives open-loop public-protocol load against a separate
**v2 release server**. This is neither a kernel benchmark nor a rendered client.
`entity-scale` and `living-world-scale` are historical. Debug results cannot
support optimized performance claims.

See `python3 -m tools.harness list` (profiles), `python3 -m tools.harness explain`
(scenarios), [admission](heavy-commands-and-memory.md) and
[measurement windows](performance-windows-and-profiling.md).

## Where the scenarios are defined

- `tools/harness/catalog_load_scenarios.json` maps each stable scenario `id` to
  its fixture and behaviours, wall-time windows, required work,
  oracle/invariants, capability blockers and threshold provenance.
- `tools/harness/catalog_controls.py` holds the control recipes;
  `tools/harness/catalog_mixes.py` the MIX recipes and validators.
- "Runnable" means implemented, not an executed PASS.

## Run one scenario

```sh
python3 -m tools.harness run catalog-load -- \
  --scenario JOIN-01 \
  --server-bin /absolute/prebuilt/krasnokamen \
  --bots-bin /absolute/prebuilt/player-scale-bots \
  --clients 10 --smoke --out /absolute/new/catalog-load-smoke
```

Supply prebuilt binaries and a new output directory. Repeat `--scenario` to select several.

Defaults: 10 clients, seed 42, view distance 4, readiness deadline 30 s and
**20/10/20 wall seconds** for steady/burst/recovery (`--steady-seconds`,
`--burst-seconds`, `--recovery-seconds`, `--readiness-seconds`,
`--view-distance`; `--ramp-clients 1 10 25 50` selects strictly increasing
client rungs). `--worldgen-gpu` sets the server's `[server].worldgen_gpu`; the
receipt records it.

## What a run measures

- After the ready barrier, all bots use one monotonic schedule. Each phase
  counts ticks starting in `[start, end)`. Recovery keeps readers connected
  with mandatory liveness only: no gameplay or repairs.
- Demand never waits for replies. Menu/button bursts use fixed leads and
  spacing. Missing authoritative pose or reach rejects an offer; no retry,
  refill, extra time or credit after the schedule. Preserve interrupted-rung
  failure classifications.
- Report offered, transport-admitted, skipped/dropped, server-observed
  admission/completion and client-observed work separately. Sending is not completion.
- Outcomes: `UNSUPPORTED_MECHANIC`, `INFRA_BLOCKED`, `SETUP_FAILED`,
  `CORRECTNESS_FAIL`, `PERF_FAIL`, `PASS`. Absent required oracle or telemetry
  cannot pass.
- Explicit operator defaults (not catalog SLOs): sustained TPS >= 19.5, tick
  p99 <= 50 ms, maximum tick <= 250 ms, RSS <= 3072 MiB, no correctness
  failures. Overrides: `--min-tps`, `--sustained-seconds`, `--max-tick-p99-ms`,
  `--max-tick-max-ms`, `--max-rss-mb`; effective values are receipted.
- Smoke windows total at most 120 seconds and are non-performance evidence:
  even `PASS` with `smoke_only: true` is not a capacity or tail-latency result.

## JOIN-01 and `join-ready-assisted`

In `JOIN-01` one declared setup operator uses public commands to build a 65×65
platform, verify grass in five columns at feet y=64 (section palettes, not
heightmaps), set spawn and gamerules, then `save-all flush`. Wait for `Saved
the game`, stop cleanly, hash and restart the same isolated world. Measured
clients get no operator, creative or item grants. `join-ready-assisted` uses
bounded preparation, creative landing and dirt grants; it cannot close `JOIN-01`.

## Control and compound scopes

| ID | Scope |
|---|---|
| `dense-hostile` | 1024 authored hostile UUIDs, real survival/damage/respawn, native-owner proof |
| `spread-passive` | Four 15-by-15-chunk arenas, 256 passives each, wandering plus 1024-UUID native ownership |
| `explore` | Assisted walking, decoded chunks, server snapshot-derived `SetCenterChunk` transitions (diagnostic; not exact CHUNK-01 closure) |
| `built-base` | 64 furnaces, 128 hoppers, 64 loose stacks, 512 physical buttons; real transforms, atomic native stock |
| `fluids` | 128 naturally clocked capped sources; finite plug releases, fresh topology/level cells |
| `village` | 64 actual farmers, legal native Brain, unique declared bed/job claims (not a day-cycle oracle) |
| `combat` | 128 hostiles, 96 finite primed TNT plus 96 chain targets; real blasts, health, removal |
| `projectiles` | 128 skeletons plus 128 finite initial arrows; continued UUID/shooter/victim/damage/removal proof |
| `farms` | All 11440 natural crops and substrates; legal fresh ages, positive measured growth |
| `plugin-heavy` | Current-WIT towns + economy `--plugins-dir`, at least two bots; concurrent town/claim and exact balance queries, idempotent payment, ordinary chest custody, per-package journal commits |
| `checkpoint-restart` | Full mixed base/128 passives/64 villagers/11440 crops, actual save ACK, same-world native restart |
| `long-session` | Finite full base/256 passives, minimum 600 s non-smoke windows, independent resource/queue/work/native-stock proof |
| `MIX-01` … `MIX-21`, `mixed-survival-long` | Separate MIX recipes/validators (tiny for `--smoke`, catalog scale otherwise); a control never silently replaces a compound crisis |

`plugin-heavy` requires `--plugins-dir /absolute/current-WIT/deployment` with
real `krasnokamen-towns` and `krasnokamen-economy` packages; only those packages are
copied intact into the isolated preparation directory. Keep `RUST_LOG=info` (or
at least `plugin.runtime_ready=info,plugin.command_result=info`): missing state
readback, host evidence or ordinary tick/resource telemetry fails closed.

## `spain-industrial`: assisted chain diagnostic

`--scenario spain-industrial --spain-fixture /absolute/fixture.json` admits
2, 2, then 4 bots in one live world. The last cohort runs two concurrent chains
with distinct pursuit targets and independently attributed collectors.

- The fixture identifies the staged world, unverified waypoint inputs,
  source/destination containers and two observed villagers, a certified
  building, a workstation and the matching embedded item registry. Provisioned
  stock and workstation are not earned extraction.
- Prove arrival from received state, chest/player conservation, matching pickup
  and native carry and production separately. Record visible villagers' carry
  before the drop. The actual collector needs that baseline, the exact increase
  and the production job. A pursuit target's last pose is not fresh authority.
- Completed custody and subsequent job/carry stage evidence is retained in
  `bread-<stage>-<actor>-evidence.json` even when production validation fails.
- After all four chains complete, the diagnostic records each collector's native
  carry, cleanly restarts the same world, then requires identical completed-job
  identities/receipts and collector carry slots/revision/hash across the restart.
- `ASSISTED_CHAIN_ONLY` is deliberately not a Spain-industrial or capacity
  PASS; runs emit no performance claim. The private-world inotify guard aborts
  below 60 GiB on observed world writes; unrelated writers can consume disk
  between those events.

## Related tools

- `python3 -m tools.coreperf.capacity_ladder`: the fresh-world player-capacity
  ladder, see [BENCHMARKS](../performance/BENCHMARKS.md#player-capacity-ladder).
- `python3 -m tools.coreperf.compare` (`--mobs`, `--mode abab|v2-only`) is a
  separate fixture comparison, not catalog closure evidence.
- The Constantinople city fixture is [its own page](constantinople-fixture.md).
