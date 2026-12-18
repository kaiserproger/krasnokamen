# Plugin authoring contract

## Package manifest

A minimal server-only component package can declare no subscriptions,
capabilities, or player commands:

```toml
id = "hello"
name = "Hello"
version = "0.1.0"
api = "0.9.0"
```

`entry` is package-local (default `plugin.wasm`). The host validates `events`,
`capabilities`, `required_features`, `player_commands`, `command_permissions`,
`permission_provider`, `hooks`, `[client]` and `[worldgen]` before compiling the
guest. Unknown fields, invalid values or duplicates reject the package.

Selecting a directory authorizes declared ordinary capabilities.
`required_features` identifies data to load, not access grants. List feature
capabilities there too.

- No bundles: `server_only`, vanilla clients welcome.
- Any bundle: `server_and_client`. Validate paths, hashes, sizes, kinds,
  loaders and permissions before serving. One `[[client.bundles]]` with
  `required = true` (default) requires every client to negotiate
  [Loader](../KRASNOKAMEN_LOADER.md) and approve permissions; no substitution.
- All `required = false`: Configuration sends empty `krasnokamen:loader/probe`
  before known packs. Loader replies with empty `krasnokamen:loader/hello`
  before its known-pack response, then negotiates manifest, artifacts and ACK.
  Silent clients (vanilla or pre-probe Loader) join without Loader content.
  Their stacks omit non-`minecraft:` `item_model` components so they display
  the carrier with its custom name, not a missing-model cube.

## Build, encode, and deploy a Rust guest

Keep source, `plugin.toml`, optional `config.toml` and artifact in the plugin
repository, not core or the SDK. Build the module, then encode it:

```sh
rustup target add wasm32-unknown-unknown
cargo build --manifest-path path/to/plugin/Cargo.toml \
  --target wasm32-unknown-unknown --release
cargo run --manifest-path crates/mc-plugin-host/Cargo.toml \
  --example plugin_component -- \
  path/to/plugin.wasm plugins/my-plugin/plugin.wasm
```

The encoder rejects missing component types. Implement `krasnokamen_plugin_sdk::Plugin`
or equivalent WIT bindings; use SDK/WIT definitions, not host internals.
Manifest `api` selects `krasnokamen:plugin@0.9.0`. A record layout change
requires a version bump, regenerated host and guest bindings and re-encoding
every rebuilt guest, including `krasnokamen-default-plugins`. No older-layout shim.

## Lifecycle and configuration

Before opening a world or listener, the host checks discovery, manifests,
startup contributions, worldgen, client surfaces and command ownership.
Conflicts fail startup.

1. `configure`: short-lived store, package config, no runtime capability.
   May return a normalized startup contribution.
2. `init`: fresh runtime store, same config plus initialization context.
   Recreate local state here; nothing survives `configure`. May return an
   opening command batch.

`shutdown` is best effort: traps can skip it. The host reclaims resources
regardless. Never depend on cleanup for durability. Storage is keyed by plugin
identity in the native tick WAL/checkpoint. Restarts need the same startup/world
identity but create fresh instances. No SIGHUP reload.

## Startup contributions

An explicit contribution must contain at least one category. Each is immutable,
bounded and fingerprinted into world identity: identical config must give
identical output. Record limits: `crates/mc-script/wit/lifecycle.wit`.

| Category | What it declares |
|---|---|
| `placement` | village and terrain placement: land candidate spacing, water placement attempts and depth |
| `trees` | per-biome tree candidate divisor and density threshold |
| `clay` | clay disk rarity, radius and water depth |
| `spawning` | per-biome replacement of natural spawn groups (`creature`, `monster`, `water_ambient`, `water_creature`) |
| `items`, `crafting-recipes`, `block-tools` | plugin-owned items and their use (below) |
| `work-recipes` | native `WorkRecipe` JSON used by settlement and NPC crafting work: at most 256 definitions and 1 MiB; ids belong to the provider and every referenced item must be registered |
| `mob-blueprints` | data-defined native mobs (below) |

The manifest's `[worldgen]` table is separate from the contribution:
`ore_profile = "realistic_deposits"`, the only profile, selects the ore
distribution and is part of the world contract too.

## Custom items, crafting recipes and block tools

Declare up to 16 `items` with vanilla `carrier`, stack size and optional
durability. Custom models/textures need Loader `register_items`.

The registered model and its declared carrier together identify a custom
item. The carrier is not a second ingredient ID. A custom item cannot pay
a vanilla trade, fuel a furnace or supply a brewing stand just because it
looks like the required vanilla item. Apply the same rule to previews,
manual transfers, hoppers and consumption. Explicit plugin recipes may
name the custom ID. A name, decoration or unregistered model does not
change vanilla identity; a registered model on the wrong carrier is invalid.

Unused extensions do not enter the world contract:

- `crafting-recipes` (at most 32 strings, 64 KiB): vanilla-format
  `minecraft:crafting_shaped` / `crafting_shapeless` recipe JSON. The recipe id is
  `result.id`, which must be one of the plugin's declared items; every ingredient
  must be a registered item, an owned item or a known item tag.
- `block-tools` (at most 1024 strings, 1 MiB): rules for what a held plugin-owned
  item does to the block it is used on. A rule is strict JSON
  `{"item","block","when"?,"face","result","set"?,"wear"?,"give"?}`: the held
  `item` used on `block` (whose properties include `when`) at a clicked `face`
  (`up`, `down`, `side` = any horizontal face, or `any`) replaces it with
  `result`, whose default state takes the `set` properties. A `set` value is a
  literal, `"$face"` (the clicked face name) or `"@name"` (the source block's
  property `name`). `wear` (default 1) is durability charged and `give` one
  vanilla item granted to the player (dropped at their feet when the inventory is
  full). Creative players pay no wear and receive no grant; main hand only. The
  first rule of the item and block matching the face, `when` and a changing result
  wins. Startup resolves every rule against the block registry for every face it
  covers and refuses the deployment when a block, property or value does not
  exist.

`use_item_on` plans one `IntentKind::BlockTool` beside hoe tilling. Replacement,
wear and grant commit together against the planned world and inventory, or
none do. Placement reach and zone checks apply; as for hoes, `before-build`
does not. Example: `krasnokamen-default-plugins`'s `chisel`.

## Custom native mobs

The `mob-blueprints` contribution is a list of strict `MobBlueprintDef` JSON
objects (see
[ADR 0016](../decisions/0016-mob-capabilities.md)); a package may contribute up to
64 strings, each at most 16 KiB, and the complete registry allows 64 custom
types. Each id must use its defining plugin's namespace. Definitions are sorted
by id before registration and pinned into the world contract. Changing or
removing them refuses an existing world rather than reinterpreting stored mobs.

`sdk/rust/examples/sky-creeper` is a complete Rust guest: it contributes
`sky-creeper:sky_creeper`, presented as a vanilla creeper, with flying movement,
a 20-tick non-griefing explosion and water/rain damage. Its `/sky-creeper`
command spawns one near the calling player through the normal native owner:

```toml
player_commands = ["sky-creeper"]
spawn_entity_types = ["sky-creeper:sky_creeper"]
```

The guest `spawn-entity` command carries a request id, live player session,
namespaced entity type and position in that player's dimension. The manifest
allow-list authorizes type names, not bypasses of session or capacity checks.
`entity-spawn-answered` reports success (`failure = none`) or a typed refusal.
Each defining plugin has a 1024-live-custom-mob limit across dimensions; splitters
reserve descendant capacity as described in ADR 0016. Custom types have no natural
spawn weight. Native checkpoints retain their custom identity; Anvil export uses
the vanilla presentation id and a `krasnokamen:MobBlueprint` marker, not custom
gameplay on a vanilla server.

## Events, commands, and capability boundaries

Subscribe only to needed events and claim only owned command roots. Callbacks
receive ordered, immutable, bounded records. Validate the entire bounded
command batch before scheduling: traps, budget overruns, invalid, oversized,
unauthorized or rejected callbacks expose no partial batch.

Capabilities cover storage, player queries, teleportation, zones, inventory
and world changes, not client permissions. Native owners recheck session,
ownership, revision, bounds, capacity and domain rules before committing.

`command-invoked` captures authoritative position and dimension at admission.
`teleport-player` must name the player's current dimension **at application**,
even after asynchronous storage callbacks. Otherwise `dimension-mismatch`
leaves the player in place. No cross-dimension teleport.

### Command permission nodes

A manifest may require one node per command root it already declares:

```toml
player_commands = ["home", "sethome"]
command_permissions = { home = "krasnokamen.essentials.use", sethome = "krasnokamen.essentials.use" }
```

Nodes become enforced when the deployment installs one permission provider
package:

```toml
permission_provider = true
```

Only the provider imports `publish-command-permissions`. It rebuilds the entire
table from its own durable state; the host does not persist it.

- Rows: `"<identity> <node>"`. Identity is a dashed or compact lowercase UUID,
  or `*` for players without explicit rows. Node `*` grants all.
- Atomic publication: ≤8192 entries, ≤192 bytes each, nodes ≤128 bytes.
  No imports during precommit. A second provider or undeclared command root
  rejects deployment.
- The tick checks operator level 2 first where required, then grants before
  dispatch. Denial sends `You do not have permission to use this plugin command.`
  without calling the guest.
- Nodes are inert until first managed. Retirement clears grants but keeps
  gated roots denied until an accepted provider republishes. Traps never
  restore unmanaged access.
- The component-reload API stages candidate grants separately, rejects
  manifest-only contract changes before guest execution and publishes only
  on acceptance. Failed init and old-generation shutdown cannot publish live.

`client-presentation.view-marker.position` is optional, display-only geometry:
a resource-identifier dimension plus finite coordinates within the native
`types.position` bounds. The host validates those bounds and counts dimension
text against the same command staging budget as other model strings. Geometry
does not query world state, replace selection fields or their context token,
grant an action, or authorize a physical route or world mutation.

Use stable IDs as required by WIT; reuse a durable operation ID only for the
same intent and payload. Submission proves neither rendering nor commit.
Read the native service's typed completion or refusal event where provided.

Precommit hooks are a separate bounded decision path. Directory-only deployment
automatically registers manifest `before-build` declarations and rejects
unsupported kinds, including `before-damage`. Hooks receive immutable contexts
and answer decisions, not command batches. They cannot perform I/O, submit
asynchronous work or mutate the world. Missing, expired or retired handlers
follow the [fail-closed policy](OPERATIONS.md#native-server).

