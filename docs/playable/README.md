# Playable manifests and profiles

Use [harness profiles](../AGENT_TOOLING.md#harness-entrypoint) via
`python3 -m tools.harness`. Only a real Java connection counts: vanilla 26.3,
Loader Fabric agent, Gradle `:fabric-agent:runClientAgent` from `../solaris-loader`.
Retain `manifest.json`, `client.log`, `server.log`, `observations.json`, required
screenshots and run metadata. Wire probes and prepared inputs are not passes.

## Current inputs

- [`playable.toml`](../../playable.toml): copy per run for [manual play](../development/real-client-gates.md#manual-local-playable-launch-owner-visible-play-not-a-gate),
  not gate evidence.
- [`real-client-playable-loop.json`](real-client-playable-loop.json): natural progression
  below plus smelting, food, storage, sleep, combat and two-client visibility.
  Each scenario stays `manual-pending` until passing real-client observations.
- [`real-client-v2-java-qa.json`](real-client-v2-java-qa.json): bounded v2 Java
  smoke. Select manifest and scenario via tooling environment overrides, no server variant.
- [`worldgen-seed-712816-preflight.json`](worldgen-seed-712816-preflight.json):
  graphical worldgen preflight.

Do not treat these packs as shorthand for readiness. Keep run evidence in ignored
`.analysis/real-client-runs/<run_id>/` directories, not in tracked docs.

## Target loop

20 minutes of vanilla survival: quick join; walk, jump and collide normally;
break/place without ghosts or desync; use drops, pickup, inventory, hotbar,
crafting table and recipes from wood to tools. Save/restart/rejoin must preserve
player, inventory and edits. No crash, disconnect or catastrophic tick stall.

## Furnace startup contract

The v2 core's full-content-cache startup must attach vanilla furnace fuel
values to the resolved tags using the same item registry as the inventory
rules. Loading wire tags alone leaves the burn-time table empty: even an item
in `#minecraft:planks` is then rejected by the fuel slot and cannot burn.
The embedded-data test fixture initializes the same table; it is not an
operator-selectable content-cache fallback.

`inventory::furnace_tests::full_data_furnace_accepts_acacia_planks_and_cooks_charcoal`
covers full-data startup, hotbar-to-furnace pickup clicks, acacia planks' 300-tick
burn duration, and charcoal output after 200 cooking ticks.
