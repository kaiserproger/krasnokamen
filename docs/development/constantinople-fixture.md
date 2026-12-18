# Constantinople fixture

Test population, street walking and native save/reopen in a deterministic
imported city, **not performance**. Supply the third-party map locally. Keep
archives, worlds, census/plan data and receipts in ignored `.analysis/`; never
commit map or Mojang bytes. Large scans and import require Main's GO. Wrap
heavy work in `tools/dev/mem-run.sh -m 6G` ([rules](heavy-commands-and-memory.md)).

```sh
python3 -m tools.coreperf.constantinople census --world CANONICAL_ANVIL_EXPORT \
  --output .analysis/maps/constantinople/census.json
python3 -m tools.harness run constantinople -- --plan DIR --world NATIVE_WORLD \
  --server-bin ABS_BIN --bots-bin ABS_BOTS --vanilla-data-dir ABS_DATA --seed SEED
```

`python3 -m tools.coreperf.constantinople --help` lists the subcommands
(`census`, `preservation`, `plan`, `smoke`, `native-smoke`).

## Offline subcommands

- `census` scans a stopped native world's `krasnokamen world export-anvil` output
  (`--counts-only` skips per-cell `terrain.json` for large comparison worlds).
- `krasnokamen --config FILE world census --source STOPPED_NATIVE --receipt OUT.json`
  counts native entity roots/passengers, villagers, stored chunks, settlements
  and persisted memberships/households. For both native commands, match the
  seed/generation identity, keep receipts outside the stopped world and allow
  no journal tail newer than the checkpoint.
- `krasnokamen --config FILE world probe --source STOPPED_NATIVE --receipt OUT.json
  --block X,Y,Z` reads saved custody without mutation: state and typed slots per
  requested block (repeat `--block`), all player inventories and item entities.
  Add `--entity UUID` for dimension, position, life state and villager age if applicable.
- `preservation --source STOPPED_IMPORT_INPUT --world CANONICAL_ANVIL_EXPORT
  --output .../preservation.json` compares import input with the stopped native
  export across every dimension (entity/passenger and block-entity counts, stored
  container and equipment totals including nested containers, each player's
  inventory, ender chest and equipment). A mismatch writes a FAIL receipt and
  exits nonzero. It proves physical-item count preservation, not byte-exact or
  cosmetic/RNG parity.
- `plan --terrain PATH --output DIR --villagers N --animals 64 --bots K --seed 1453`
  treats N as the target total (tops up existing villagers) and emits seeded
  exclusive home/job pairs, planting commands, green-area placements, a cardinal
  street graph and closed bot routes.

## `run constantinople`

The profile reuses the catalog-load process ownership ([catalog load](catalog-load.md))
with an empty plugins directory and native console commands:

1. Move spawn to each receipted quarter-grid centre, `settlement create`, and
   explicitly `settlement bind` each cohort UUID. Neither settlement creation nor
   membership is automatic, and bind alone forms no household.
2. Restore the fixture spawn and wait 2400 actual game ticks on the dashboard's
   event-driven clock endpoint.
3. Stop cleanly, run the native census, reopen and re-check.

`player-scale-bots` reads native snapshots without connecting a player. Both
stopped phases verify every authored villager UUID and assignment; the censuses
must match. `--reopen-only` skips create/bind. Rebuild the probe after native
global encoding changes: `command_storage` is a named NBT compound, not JSON.
