# Plugin operations

## Operator deployment

The configured plugin root contains one directory per package:

```text
plugins/
`-- my-plugin/
    |-- plugin.toml
    |-- plugin.wasm
    `-- config.toml       # optional
```

- `plugin.toml`: [identity, API, subscriptions, commands, capabilities and
  optional declarations](CONTRACT.md#package-manifest).
- `plugin.wasm`: encoded `krasnokamen:plugin@0.9.0` **component**, not a core module.
- `config.toml`: guest-validated text relative to the package. Only absence
  means empty. Symlinks, non-regular files (including FIFOs), unreadable,
  oversized or non-UTF-8 input refuse loading. `PluginLimits::text_bytes`
  bounds actual reads (default 8192).

A missing configured directory is created empty and logged. The server then
runs without plugins.

### Native server

`krasnokamen` uses the production component host with a directory-only deployment:

```toml
[plugins]
directory = "plugins"
```

```sh
krasnokamen --config server.toml
```

**Selecting a directory authorizes its packages' ordinary capabilities.**
Every entry must be a valid package. Invalid manifests/components, duplicate
IDs/roots, failed startup or unsupported declarations stop the server. Old
strict/expected/grants/reload and hook-roster keys only warn and are ignored.

Manifest `before-build` hooks register automatically in package-ID order
(`deny` on failure). Unsupported hooks such as `before-damage` fail before
compilation or world admission. Without hooks, edits take the direct native path.

- One **100 ms** deadline covers queueing and the whole chain outside the tick.
  Denial, timeout, unavailable/retired handler or stale native/plugin-KV guard
  repairs client block and inventory prediction without editing the world or
  writing block WAL. The [tick never waits](../architecture/mutations.md#component-operations-and-build-hooks).
- Covered: player breaks and placements (including paired/construction cells),
  bone meal, successful composter fills, clicked/raycast buckets, `SetWorldBlock`,
  plugin/NPC physical structures and NPC harvest, tree cutting, mining and replanting.
- Excluded: ordinary interactions, hoes, ignition, environmental simulation
  and damage. See native zone protections below.

**Authentication.** Deploying any `auth` package enables the native login lock.
`[auth].require_plugin_login = true` also refuses startup without one. Locked
sessions can only `/register`, `/login` and `/changepassword`; other commands
and chat get a Russian/English hint and no broadcast. `UnlockSession` requires
`auth`, not just observing `player.joined`. Only optional `krasnokamen-auth`
(outside the standard pack) declares it among first-party packages. No login
`before-build` hook: the native lock is the only enforcement path.

**Player commands.** Manifest roots override native roots in dispatch, the
client Commands tree, help and completions, including permissions. Reservations
survive retirement: unavailable commands error, never fall back. Unclaimed
aliases and console commands stay native (including console `msg` with Essentials).

**Durability.** Plugin KV and effects share the native checkpoint and tick WAL,
not separate files. The journal worker owns committed plugin state and serializes
checkpoints off-tick. Callbacks and command replies follow **append, not fsync**;
a crash may roll back an acknowledged unflushed tail.

- Operation receipts persist for the world's lifetime, including recovery.
  Identical retries return the original outcome; conflicting reuse fails.
  No age or count eviction: memory and checkpoints can grow without bound.
- Inventory reservations allow 4096 active or structure-bound references plus
  the latest 256 unbound terminal references. Pin committed references while
  structures need them. Exhaustion returns `Busy`; evicted FIFO entries no
  longer resolve. Native indexes check custody; journal individual changes.


## Protected zones

`upsert-protected-zone` (`zones`) atomically replaces a plugin-owned box
in checkpoint/WAL. `upsert-zone` is event-only. Native checks need no guest
or deadline. Operators and up to 32 listed UUIDs have access.

- Restrict breaks, placement, buckets, bone meal, all block use (including
  containers and ignition), entity interactions and player melee/sweep/mace/
  projectile damage except against hostile mobs. PvP is covered. Refusals
  repair prediction without edits.
- `public-use` opens only doors, trapdoors, fence gates, buttons and levers.
- Blasts spare protected blocks; fire and lava cannot spread fire into them,
  regardless of source. **Hoppers and pistons can still cross boundaries.**

## Death graves

Deploying `death_graves` changes death handling for **all players**; a second
provider fails startup. `keepInventory` bypasses graves. Otherwise vanishing
stacks disappear first; XP stays with the player (no death orbs).

1. Try the death cell, one above, then rings of radius 1–2 at death height,
   one above and one below. Skip other packages' protected zones. Require
   full-block collision support, never a hopper: slabs and rails leave room
   for a hopper minecart. Full support lets the zone prevent later extraction.
2. In the same journaled tick, put the exact drops into a `minecraft:barrel`
   (27 slots). Spill excess beside it. Without a free grounded cell, drop
   ordinary items.
3. Target `player.grave_created` only to the declaring package with owner,
   dimension, cell and stored/spilled stack counts. The package owns protection,
   announcements and public-access timing.

The first-party `graves` package protects the grave for its owner through the
zone owner above and removes that protection after `public_after_seconds`
(default 300, range 1..=604800). Custody is verifiable on a saved world without
starting the server: stop it normally, then run
[`world probe`](../OPERATING.md#probing-a-stopped-world). The harness profile
`graves` runs the whole scenario (real protocol death, clean stop, probe,
fail-closed assertions that the `grave-<x>-<y>-<z>` barrel holds exactly the
given stacks, that the stored player inventory keeps no copy and that no item
entity remains): `python3 -m tools.harness run graves -- --plugins-dir DEPLOYED_PACK`.

## Callback limits and backlog

- **Ordinary callback:** 50,000,000 guest fuel units plus a 1,200-epoch hang
  guard (~30 s at 25 ms). Fuel counts guest instructions, not scheduling or
  native Argon2id (19 MiB, two passes, one lane). The guard includes imports
  and descheduling but interrupts only at the next Wasm check. Precommit uses
  its own shorter chain deadline.
- **Durable backlog:** one host thread dispatches callbacks serially. Core holds
  at most 1024 pending entries (events, player changes and execution traces).
  At 256, new plugin commands report backlog and menu clicks redraw. Neither
  reaches the plugin; retry after catch-up. Non-refusable events such as graves
  or results exceeding capacity halt the world and log counts by kind under
  `plugin.backlog`.
- **Observations:** joins, chat, blocks and kills use separate per-plugin queues
  of 256, dispatched round-robin. Overflow drops newest and increments
  `ScriptBoundary::observation_events_dropped(plugin_id)`. Timers advance only
  on acknowledged native ticks.

## Diagnosing a deployment

Run `krasnokamen --config server.toml plugin check` from the server's working
directory. The configured `[plugins].directory` must already exist. The check
uses native directory discovery, hook and owner rules, validates components
and **executes guest `configure` and `init`** in disposable stores. It creates
no directories, opens no world or listener and applies no commands.

Stdout is one JSON report. Exit 0 reports the checked packages and admitted
init commands; on refusal inspect `phase` and `error` (nonzero exit).
`unverifiable_player_commands` means the opening batch needed a live session.
Success does not test event callbacks, world compatibility or delivery: start
the deployment separately and exercise the actual command. `content verify`
checks only the vanilla cache.

At runtime, act on traps, budget failures and admission refusals. A failed
component is not a successful degraded deployment: owned command roots remain
reserved and unavailable, never native-command fallbacks. Repair or explicitly
remove the package and restart with a valid deployment.

With required plugin login, the configured deployment must contain an
`auth`-capable package. Every such provider is required: retirement logs the
package identity, failure and `restart required` at ERROR once. Pending and new
unauthenticated sessions are disconnected with an authentication-unavailable
reason; already authenticated players keep playing and native ticks continue.
The login fence stays enabled and a trapped Store is never retried. Inspect
the preceding callback error to distinguish fuel exhaustion from the wall-clock
hang guard, repair the package or host capacity, then restart the server with
the same world and account data. Do not disable required login as a recovery
shortcut. Other retired components retain the isolated command-unavailable
behavior above.

