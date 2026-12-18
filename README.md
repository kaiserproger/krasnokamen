<p align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="docs/brand/krasnokamen-logo-on-dark.svg">
    <img src="docs/brand/krasnokamen-logo-on-light.svg" alt="Krasnokamen" width="420">
  </picture>
</p>

<p align="center">
  <b>An engine for large Minecraft-compatible simulations.</b><br>
  A Minecraft: Java Edition server rebuilt from scratch in Rust.<br>
  Parallel ticks · deterministic outcomes · WAL-backed saves · sandboxed Wasm plugins
</p>

<p align="center">
  <sub><b>Krasnokamen 1.0.0-rc.5 «Pauline»</b> · formerly Solaris (<a href="docs/brand/README.md#formerly-solaris">why the name changed</a>)</sub>
</p>

<p align="center">
  <a href="https://github.com/kaiserproger/krasnokamen/releases"><img alt="Latest release" src="https://img.shields.io/github/v/release/kaiserproger/krasnokamen?include_prereleases&display_name=tag&sort=semver&style=for-the-badge&color=D51B13"></a>
  <a href="https://github.com/kaiserproger/krasnokamen/actions/workflows/ci.yml"><img alt="CI" src="https://img.shields.io/github/actions/workflow/status/kaiserproger/krasnokamen/ci.yml?branch=main&label=CI&style=for-the-badge"></a>
  <img alt="Minecraft Java 26.3" src="https://img.shields.io/badge/Minecraft_Java-26.3-62B47A?style=for-the-badge">
  <img alt="Built with Rust" src="https://img.shields.io/badge/Built_with-Rust-CE422B?style=for-the-badge&logo=rust&logoColor=white">
  <a href="#license"><img alt="MIT OR Apache-2.0" src="https://img.shields.io/badge/License-MIT_or_Apache--2.0-6A8DFF?style=for-the-badge"></a>
</p>

<p align="center">
  <a href="https://github.com/kaiserproger/krasnokamen/releases"><b>Download</b></a> ·
  <a href="#quick-start"><b>Quick start</b></a> ·
  <a href="#how-it-works"><b>How it works</b></a> ·
  <a href="#the-krasnokamen-ecosystem"><b>Ecosystem</b></a> ·
  <a href="docs/README.md"><b>Docs</b></a> ·
  <a href="CONTRIBUTING.md"><b>Contribute</b></a>
</p>

> [!IMPORTANT]
> **1.0 "Pauline" RC5 is a prerelease.** Back up your worlds. See
> [status](docs/STATUS.md) for evidence and gaps, and each release's notes
> for what was checked on its published build.

## What is Krasnokamen?

An independent Rust server, not a framework. It implements the game from world
generation to mobs, redstone, combat and inventories. A **stock Java client**
can join a server without required client bundles. Current source supports
**26.1.2–26.3** (775–777, canonical 26.3). `content import` or first start
without a cache installs the whole [protocol window](docs/OPERATING.md#client-protocol-compatibility).
New versions add a translation step, not a replacement for earlier clients.

- **Parallel simulation:** workers share a snapshot; identical inputs give the same outcome.
- **Recovery:** the native store and tick log cover world, inventory, containers
  and plugin data. Unflushed work can roll back; RC5 has recovery gaps.
- **Plugins:** Wasmtime isolates WebAssembly components. They declare capabilities,
  run outside the tick without file access and commit data with the world.
- **Settlements:** villagers build, work, trade and recruit using real materials.
  Manage them in a vanilla client.

## How it works

```mermaid
flowchart LR
    C[Minecraft clients] <--> E[Edge: network + per-player views]
    E -- player input --> T
    subgraph T[One world tick]
        S[Immutable snapshot] --> P[Parallel workers<br/>read only, produce intents]
        P --> M[Deterministic serial merge]
    end
    M --> W[Write-ahead log + native storage]
    M -- results --> E
```

Workers propose moves, attacks and other changes. A single merge applies them
in fixed order. Frequently accessed entity fields occupy dense columns; rare
fields live separately. Networking and per-player views run on separate
threads so the tick never waits on the network.

The native database and tick log are the only live save format. Offline
[Anvil conversion](docs/MIGRATION.md) retains unknown fields as opaque records
where possible and reports losses.

Deep dive: [architecture overview](docs/ARCHITECTURE.md) ·
[persistence](docs/architecture/persistence.md) ·
[operating guide](docs/OPERATING.md).

## What works today

[Status](docs/STATUS.md#feature-areas) separates vanilla and differential
evidence from native-client and test coverage.

| Area | What you get |
| :-- | :-- |
| **Survival** | Mining, crafting, smelting, farming, breeding, enchanting, anvils, brewing, trading, beds, death and respawn, statistics, advancements |
| **World** | Vanilla-style terrain, biomes, caves, villages and structures; the Nether and the End with portals and the ender dragon fight |
| **Mobs** | Passive, neutral and hostile mobs, mounts and vehicles, raids, piglin bartering, iron and snow golems, the warden and sculk |
| **Redstone** | Pistons, hoppers, comparators, observers and the crafter |
| **Newer content** | Trial chambers, vaults, mace, wind charges, copper golems, bees, allays, elytra and beacons |
| **Multiplayer** | Many players in one world, chat, teams and scoreboards |
| **Operators** | Console, bans and whitelist, live backups, block and container history (`/co`), RCON, Query, Velocity forwarding, anti-xray, Distant Horizons support and an optional local dashboard with opt-in [profiling](docs/OPERATING.md#operator-profiler) |

Gameplay is vanilla-like, not identical. Tests compare player-relevant quirks
(TNT duplication, quasi-connectivity) with vanilla; exact AI timing and bug
parity are not promised. [Map-making limits](docs/OPERATING.md#datapacks-and-command-blocks)
cover directory and ZIP datapacks, functions, command blocks, `/clone`, `/data`
and `/execute`. Only experimental jigsaw inputs can override worldgen.

### Settlements

Claim a village through server dialogs. A planner lays out houses, workshops,
stores, mines and camps. Builders, miners and lumberjacks keep jobs overnight.
See the [player guide](docs/SETTLEMENTS_GUIDE.md) or `/settlement guide`.

## The Krasnokamen ecosystem

| Project | What it is |
| :-- | :-- |
| **[Krasnokamen](https://github.com/kaiserproger/krasnokamen)** | This repository: the server core, deterministic simulation, storage, protocol and validation tooling |
| **[Krasnokamen Client](https://github.com/kaiserproger/krasnokamen-client)** | Optional native Rust client (wgpu: Vulkan, Metal, DX12) with its own launcher and singleplayer: Low/Medium/High presets (HDR, bloom, shadows, god rays, reflections), GPU-generated far terrain, proximity voice chat and screen sharing to in-world monitors |
| **[Default Plugins](https://github.com/kaiserproger/krasnokamen-default-plugins)** | Ready-made Wasm packages: permissions, essentials, economy, towns with natively enforced chunk claims, audit, offline-mode authentication, graves and more |
| **[Krasnokamen Loader](https://github.com/kaiserproger/krasnokamen-loader)** | Optional client mod (Fabric, NeoForge, Forge) for plugins that add client-side content |

Server-only plugins need no client mod.

> [!NOTE]
> **No JVM:** Forge, Fabric, NeoForge and Bukkit/Paper plugins cannot run here.
> In All the Mods 11, 215 of 289 mods ship server Java and 152 rewrite Minecraft
> internals with Mixins. Write [Wasm plugins](docs/PLUGINS.md) with the
> [Rust SDK](sdk/rust/) or any language targeting WebAssembly components.
> See the [plugin quickstart](docs/plugins/QUICKSTART.md).

## Performance

Each release profile has a reproducible command and receipt, not a performance
guarantee. Results below: tree `74aed9fc`, 2026-11-13, exclusive measurement window,
120 s measured after 30 s warmup; setup and smoke runs are never published as
performance numbers.

| Profile | Players / bots and entity load | Server RSS peak / steady | MSPT p50 / p95 / p99 / max | TPS |
|---|---|---|---|---|
| Idle world | 0 clients, generated Overworld | 271 / 265 MiB | 0.22 / 0.33 / 0.43 / 3.6 ms | 20.00 |
| Exploration | 20 protocol bots exploring fresh terrain | 679 / 673 MiB | 8.6 / 27.7 / 33.0 / 50.3 ms | 20.00 |
| Native-100 | 100 protocol bots + 100,000 mixed mobs | 1,676 / 1,612 MiB | 63.5 / 79.2 / 88.6 / 210.7 ms | 15.17 |
| Villager-heavy | 100 protocol bots + 100,000 mixed mobs + 20,000 villagers | 2,113 / 2,108 MiB | 140.1 / 157.0 / 169.5 / 187.2 ms | 7.12 |

Reference host: Ryzen 5 7535HS (6 cores / 12 threads), 32 GB RAM, NVMe SSD,
Ubuntu 26.04.1. Already measured: the single-threaded in-process terrain
generator takes **13.8–17.3 ms per chunk** across three seeds (lighting, storage
and networking excluded; this is not server chunk throughput). Conditions, metric
definitions and one-command reproduction: [profiles](docs/performance/PROFILES.md)
and [benchmarks](docs/performance/BENCHMARKS.md).

## Built to be trusted

- **Vanilla comparisons:** the [quirk gate](docs/QUIRK_PARITY.md) runs the same
  redstone and farm commands on both servers and compares the worlds.
- **Client gates:** Java, Loader and native clients under Weston exercise inventory,
  chat, datapacks, settlements, battles and voice against release builds
  ([last runs](docs/STATUS.md#feature-areas)).
- **Crash tests:** kill the server mid-checkpoint and check recovery.
- **A public bug ledger:** 746 bugs tracked with their original repro, 548 fixed
  and 198 open on 2026-11-27. A row becomes fixed only when reverting the fix
  turns its regression check red. See [the ledger](docs/bugs/README.md).

Since the first commit on 2026-05-12: more than 6,200 commits and about one
million lines of Rust in this repository alone.

<details>
<summary><b>Milestones</b></summary>

| Date | Milestone |
| :-- | :-- |
| 2026-05-12 | Project bootstrap; protocol, world generation and other systems followed |
| 2026-08-28 | `v0.0.2-alpha.1` |
| 2026-09-09 | Loader and default plugins become their own repositories |
| 2026-09-19 | `v0.0.7`: Wasm plugins, settlements |
| 2026-10-18 | `v0.0.8`: **Core v2** (one logical tick, parallel snapshot reads, deterministic merge, native storage and tick WAL) |
| 2026-10-19 | Native Rust client and launcher |
| 2026-10-29 | `v1.0.0-rc.1` "Pauline": Minecraft Java 26.3 |
| 2026-11-07 | `v1.0.0-rc.5` |
| 2026-11-12 | Renamed from Solaris to Krasnokamen ([why](docs/brand/README.md#formerly-solaris)) |

</details>

## Quick start

For [Linux x86-64 and AArch64 releases](https://github.com/kaiserproger/krasnokamen/releases),
install `curl`, `tar`, a SHA-256 utility and **JDK 25** for data extraction.
RC5 predates the rename: `solaris-<target>.tar.gz`, `solaris` and `SOLARIS_*`.
Current source uses `krasnokamen`.

```sh
curl -fsSL https://raw.githubusercontent.com/kaiserproger/krasnokamen/v1.0.0-rc.5/install.sh \
  | SOLARIS_VERSION=v1.0.0-rc.5 bash
curl -fsSLo example.toml \
  https://raw.githubusercontent.com/kaiserproger/krasnokamen/v1.0.0-rc.5/example.toml
```

Extract game data from the official download; no Mojang files ship here:

```sh
solaris content import --version 26.3 --download
```

> [!CAUTION]
> The example config listens on all interfaces with **offline authentication**.
> For local testing, set `[network].bind_address = "127.0.0.1"` in `example.toml`
> before the first start. For anything beyond local testing, also set
> `[auth].online_mode = true` and review your firewall.

```sh
solaris --config example.toml
```

Then connect a Minecraft Java 26.3 client to `127.0.0.1:25565`.

First start creates `plugins/` beside the config. **Stop the server** before
installing RC5's optional default plugins. Use the release notes' commit
(there is no plugin tag):

```sh
git clone https://github.com/kaiserproger/krasnokamen-default-plugins.git
git -C krasnokamen-default-plugins switch --detach d2f3022f03ebdb20228797bd22e9b17affb6338c
bash krasnokamen-default-plugins/install.sh --directory plugins
```

Restart the server to deploy them. Deploying that release's
`solaris-auth` locks every new session until the player runs `/register` or `/login`.

To bring an existing vanilla world, stop the server and convert it once:

```sh
solaris --config example.toml world import-anvil \
  --source /worlds/my-vanilla-world --destination /worlds/native --receipt import.json
```

`world export-anvil` converts back. Configuration, backups and the console are
covered in the [operating guide](docs/OPERATING.md).

## Build from source

Install the Rust toolchain pinned in [`rust-toolchain.toml`](rust-toolchain.toml)
and JDK 25. Linux x86-64 builds use Clang and mold, as configured in
[`.cargo/config.toml`](.cargo/config.toml).

```sh
cargo build -p mc-edge --bin krasnokamen
cargo run -p mc-edge --bin krasnokamen -- content import --version 26.3 --download
cargo run -p mc-edge --bin krasnokamen -- --config example.toml
```

To use server jars you already have, replace `--download` with
`--from /path/to/26.3/server.jar --gameplay-from /path/to/26.1.2/server.jar`
(see [the content cache](docs/OPERATING.md#vanilla-content-cache)).

For source builds, follow the [default-plugins deployment workflow](https://github.com/kaiserproger/krasnokamen-default-plugins#deployment-workflow).
Match the server's SDK/WIT; the RC5 pin is for RC5 only.

## FAQ

**Special client?** Only for required client bundles; the native client is optional.

**Can I run my Paper plugins or Fabric mods?** No; see the note under
[the ecosystem](#the-krasnokamen-ecosystem). Write a Wasm plugin instead, or use a
[default plugin](https://github.com/kaiserproger/krasnokamen-default-plugins).

**Production-ready?** No. Check the release notes for tested scope and gaps.

**Mojang code or assets included?** No. Data extraction runs locally.

## Contributing

Bug reports with a reproduction, focused fixes and documentation improvements are
welcome. Read [CONTRIBUTING.md](CONTRIBUTING.md) first. Coding agents working from a fork
should also read [the outside-agent guide](docs/development/outside-agents.md). One command runs the full
check (format, lint, architecture rules, regressions and the whole test suite):

```sh
python3 -m tools.harness run correctness
```

More: the [documentation index](docs/README.md), the
[architecture overview](docs/ARCHITECTURE.md) and the
[RC5 release notes](docs/releases/v1.0.0-rc.5.md) (upgrading from v0.0.8 is
covered in the [RC1 notes](docs/releases/v1.0.0-rc.1.md)).

## License

Dual-licensed under [Apache-2.0](LICENSE-APACHE) or [MIT](LICENSE-MIT), at your
option.

<sub>Krasnokamen is unofficial and independent. It is not approved by or affiliated
with Mojang Studios or Microsoft. Minecraft is a trademark of Mojang AB.</sub>
