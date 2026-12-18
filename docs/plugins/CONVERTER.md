# Plugin converter

## Converting Bukkit and Forge input (experimental)

### Converter support at a glance

| Input | `--inspect-mod` | Conversion |
|---|---|---|
| Bukkit/Spigot plugin JAR (`plugin.yml`) | n/a | A small API slice (below): join event, break event, manifest commands. |
| Forge mod JAR (`META-INF/mods.toml`) | Metadata and bytecode inventory | One server `BlockEvent.BreakEvent` handler (`--convert-mod`). |
| NeoForge mod JAR (`META-INF/neoforge.mods.toml`) | Metadata and bytecode inventory | **Not implemented.** |
| Fabric mod JAR (`fabric.mod.json`) | Metadata (entrypoints) and bytecode inventory | **Not implemented.** |

No Mixins, access transformers or client-only conversion. Inspection never
runs mod code. Exercise each converted package; no general platform compatibility.

### How the converter works

`tools/bukkit/convert.py` reads `plugin.yml` and annotated handlers offline
without executing plugin classes. TeaVM 0.10 compiles reachable Java bytecode;
a Rust SDK adapter links it into a WIT component. [Deploy](OPERATIONS.md#operator-deployment)
only `plugin.toml` and `plugin.wasm`.

No JAR auto-loading, CraftServer/NMS, embedded JVM, Java agent or alternate
Wasmtime backend. Server build and runtime need no converter tools (Java,
Maven, TeaVM, Binaryen) or extra Cargo feature.

### Bukkit/Spigot plugin JARs

Supported surface:

- `JavaPlugin.onEnable/onDisable`, `getLogger().info`, `getServer()`,
  `Bukkit.getServer/getPluginManager`, and `PluginManager.registerEvents`.
- Manifest-declared lowercase commands, `getCommand(name).setExecutor`,
  `CommandExecutor.onCommand` (including the JavaPlugin override), command name,
  label and argument array. A false result emits the declared usage, if any.
- `PlayerJoinEvent.getPlayer`, `Player`/`CommandSender.getName`,
  `Player.getUniqueId`, and `sendMessage(String)`. Messages become ordinary
  session-addressed WIT commands; they do not write directly to a socket.
- Public instance `@EventHandler` methods for `PlayerJoinEvent` and
  `BlockBreakEvent`, ordered by `EventPriority`, with `ignoreCancelled`.
  Listener classes must be public and available in the input JAR. This is
  statically generated dispatch, not reflection-based event discovery.
- `BlockBreakEvent.getBlock/getPlayer/isCancelled/setCancelled`, immutable
  block coordinates and `getType`, and block-material enum constants generated
  from the deployment's vanilla `reports/blocks.json`.

`before-build` maps **player-authored non-air → air** cells, including non-mining
removals, not placements or non-player actions. Cancellation rejects the **whole
batch**, including paired cells. No cause, XP/drop control or world mutation.
The snapshot has UUID/session only: requesting the name throws. Logging or
messaging traps. Native admission, frozen authorization and tick checks still apply.

Use the **same** block report for conversion and deployment; reconvert on
cache changes. `conversion.json` records JAR and report SHA-256. Unknown/custom
state IDs fail, but runtime cannot authenticate the report or detect reused IDs.

Unsupported: dependencies/soft dependencies, aliases, permission metadata,
configuration/resources, scheduler/threads, networking/filesystem, reflection,
dynamic class loading, other events, arbitrary Bukkit APIs and Paper/NMS calls.
Unsupported metadata/events are rejected explicitly; unavailable reachable
methods fail Java/TeaVM compilation or component linking. A successful
conversion does not certify unexercised plugin behavior. Fatal Java exceptions,
fuel/memory limits and invalid output use the existing host failure path.
The transport caps a string at 8192 bytes and a returned batch at 256 messages;
ordinary host/native validation may impose tighter bounds.

### Inspecting Forge and Fabric input

The same converter can inspect a mod JAR before conversion:

```sh
python3 tools/bukkit/convert.py --inspect-mod \
  --java-home /path/to/jdk17 --maven /path/to/mvn \
  --jar /path/to/mod.jar --output /path/to/inspection
```

Requires Python 3.11+ and locally cached Maven/ASM dependencies; no downloads.

- `mod-inspection.json`: loader, dependencies, entrypoints, access transformers
  and Mixin declarations.
- `mod-references.tsv`: direct method/field instructions, dynamic sites and
  direct bootstrap handles, Forge/NeoForge `@Mod` entrypoints and annotated
  handlers. `call`/`field` columns: type, target owner/name/descriptor, caller
  class/method/descriptor, JVM opcode, interface-target flag (false for fields),
  per-caller count. Dynamic and handler rows name the caller.

Includes client and unreachable classes. Excludes nested dynamic constants,
reflection, dynamic loading and embedded JAR resolution. Static references
prove neither registration, execution, source compatibility nor conversion.

### Converting a Forge mod (`--convert-mod`)

Use the build inputs and blocks report below with the mod JAR and `--convert-mod`.
The same TeaVM/adapter/encoder path first inventories bytecode as in
`--inspect-mod`, bound to JAR SHA-256. No Forge runtime.

Only **one** public static `BlockEvent.BreakEvent` handler, `NORMAL`,
`receiveCanceled = false`, annotated directly on a public
`@Mod.EventBusSubscriber` for the Forge bus on `Dist.DEDICATED_SERVER` or both
distributions. It can read block coordinates, inspect/set cancellation and
use primitive/string fields and static helpers. The native player break and
whole-batch cancellation rules above apply. Output declares only `before-build`,
no events or commands. No bus-ordering or cross-version guarantee.

Conversion is refused (not partially applied) for: a JAR that is not a Forge
mod with exactly one mod identity; a mod version that is missing or an unresolved
`${...}` placeholder; access transformers, embedded JARs or a manifest
`Class-Path`; a mandatory server dependency other than `minecraft` and `forge`;
a bundled `net.minecraft`, `net.minecraftforge` or `net.neoforged` class; more
than one server handler or any other server handler or registration;
dynamic registration, reflection, dynamic invocation or class constants,
synchronized or native reachable methods, and any reachable API outside the small
shim. Fabric and NeoForge conversion are **not implemented**: a NeoForge or
Fabric JAR can only be inspected.

Explicit omissions, written to `conversion.json` (`omissions`) rather than
executed: declared **Mixins** and handlers or subscriber classes that are
**client-only**. Inspect them before deployment; a successful conversion does
not imply the mod remains useful without them.


### Offline build and receipt

Required local tools: JDK **17**, Python 3 with PyYAML, Maven 3.9, Binaryen **123**
(`wasm-opt`, `wasm-merge`), Rust with `wasm32-unknown-unknown`, and the normal
Krasnokamen dependencies. Maven resolves the pinned TeaVM dependencies in
`tools/bukkit/pom.xml`. The offline compiler toolchain is **not a sandbox**;
convert trusted input only (compiler extensions may execute build-time code).
The converter does not intentionally invoke the plugin lifecycle. Build the
adapter and existing component encoder from the **same Krasnokamen checkout**:

```sh
cargo build --manifest-path tools/bukkit/adapter/Cargo.toml --target wasm32-unknown-unknown
cargo build -p mc-plugin-host --example plugin_component
python3 tools/bukkit/convert.py \
  --java-home /path/to/jdk17 --maven /path/to/mvn \
  --binaryen-bin /path/to/binaryen-version_123/bin \
  --jar /path/to/plugin.jar --blocks-report data/vanilla/reports/blocks.json \
  --adapter tools/bukkit/adapter/target/wasm32-unknown-unknown/debug/krasnokamen_bukkit_adapter.wasm \
  --component-encoder target/debug/examples/plugin_component --output /tmp/converted-plugin
```

The converter strips debug sections from the adapter before linking; otherwise
a debug-built adapter can exceed the normal host component-size limit.
The converted manifest declares join subscriptions, command roots and the
build hook; no compiled-in plugin list is added.

`tools/bukkit/fixture` is an ordinary plugin source with logging, `/hello`, a
join greeting, and diamond-ore cancellation. `build_fixture.py --java-home ...
--spigot-api /path/to/upstream-spigot-api.jar --output /tmp/bukkit-receipt --
<converter arguments except --java-home, --jar, --output>` compiles it against
the **upstream API**, never the shim, then uses the same generic converter.
Run the opt-in in-process host test against its output:

```sh
KRASNOKAMEN_BUKKIT_PACKAGE=/tmp/bukkit-receipt/package \
KRASNOKAMEN_BUKKIT_BLOCKS="$PWD/data/vanilla/reports/blocks.json" \
  cargo test -p mc-plugin-host --test bukkit_component -- --ignored
python3 -m unittest discover -s tools/bukkit -p 'test_*.py'
```

The test exercises normal package validation, isolated configure, lifecycle,
UTF-8 join/command messages with exact session targets, native precommit
keep/cancel decisions and unknown-state retirement. It is not a real-client
or full third-party-plugin compatibility test. Upstream API JARs, Mojang
reports, generated Java/Wasm and downloaded tools remain local artifacts.
