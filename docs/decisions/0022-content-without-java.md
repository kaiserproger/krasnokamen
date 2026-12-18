# ADR 0022 - Vanilla content without Java on the user's machine

**Date:** 2026-11-07  
**Proposed.** Only the native `RegistryData` encoder exists and matches
captures. `content import` does not use it. Owner questions remain open.

See [C1/C2](../../DECISIONS.md#content-and-protocol), [adjacent caches](0015-multiversion-protocol-translation.md),
[singleplayer bundle](../development/release-and-tags.md#client-release-and-the-singleplayer-content-bundle)
and `../solaris-client` (`launcher/src/pins.rs`, `tools/publish_facts.sh`,
`tools/publish_content.sh`).

## Problem

Owner goal, 2026-11-07: running Krasnokamen (dedicated server and singleplayer)
must not need a manually obtained Minecraft jar or a locally installed JDK, and
must start and play adequately on weak hardware.

Where that stands at RC5:

- **Dedicated server.** `krasnokamen content import` downloads both server
  bundles from Mojang (size and SHA-1 checked), then needs JDK 25 for three
  steps: the bundle's datagen (`--reports`); the in-tree extractors compiled
  with `javac` against the bundle (`tools/extract-*`,
  `tools/VanillaWorldgenOracle.java`); and a temporary vanilla server whose
  Configuration handshake is recorded as the exact `RegistryData` payloads
  (`mc_vanilla::registry_capture`). Measured 2026-11-07 on the owner host
  (12 cores, load about 14, RC5 binary, `--download`): 73 s, of which 16 s
  downloads, 8 s datagen, 34 s extractors and 11 s capture; 114 s CPU; 0.6 GB
  peak RSS.
- **Singleplayer** (client `v1.0.0-rc.5`). The launcher pins two bundles on
  the Krasnokamen static server: the facts bundle `krasnokamen-facts-26.3-r2`
  (1.4 MB) and the content bundle `krasnokamen-content-26.3-r5` (2.8 MB). The
  content bundle is a complete derived cache, Mojang's data pack subset and
  language file and `registry_network_nbt` included, published by owner
  decision 2026-10-28 (`tools/publish_content.sh`). Singleplayer needs no JDK
  and no server jar, but Mojang bytes and payloads derived from them are served
  from the Krasnokamen static server, every release republishes the cache, and a
  dedicated server cannot use it.
- **Older clients.** Since then `content import` also installs the 26.1.2 and
  26.2 endpoint caches and the adjacent step snapshots ADR 0015 needs, through
  the same Java steps, and a dedicated server started without any cache runs
  that import (with downloads) before it opens a world (decision C1).

## What the cache holds

Inventory, producers and consumers: `<work>/receipts/ContentNoJava/inventory.md`.
26.3: 21.8 MiB across 9,904 files (57 MiB allocated).

| Kind | What | Size | Produced today by |
|---|---|---:|---|
| Mojang bytes | 26.1.2 data pack subset, 26.3 tags, lang, version files | 8.9 MiB | zip copy, no Java; three worldgen dirs come from the oracle but are JSON-equal to the jar (104/104) |
| Pure fact tables | `blocks.json`, `registries.json`, item components, block light, mining, explosion, map colours, `overworld_expanded.json` | 12.8 MiB raw, 246 KiB zstd -19 | datagen, extractors, oracle |
| Derived, excluded from the facts bundle | `registry_network_nbt` (432 payloads), `packets.json` | 163 KiB | capture, datagen (published today only inside the content bundle) |

The facts bundle already carries the 26.3 `blocks.json`, `registries.json`,
`block_light.json`, `block_mining.json` and item components. Not yet in it:
`block_explosion.json`, `block_map_colors.json` and `overworld_expanded.json`.
The last is not a file in any jar: the oracle runs vanilla's overworld biome
builder, and decision C2 forbids porting that code, so it can only be a fact table.
The 775 path reads only the 26.1.2 registry dirs, tags, `registry_network_nbt`,
`packets.json`, `registries.json` and `blocks.json`
(`mc-edge/src/translation/snapshots.rs`).

## Decision (proposed)

One native producer would build dedicated and singleplayer 26.3 caches and
26.1.2/26.2 endpoints. No user JDK, execution of Mojang code or republished
content bundle. Krasnokamen would host no Mojang bytes.

| Input | Proposed source |
|---|---|
| Mojang bytes | Native ZIP reads of SHA-1-pinned Mojang server bundles or launcher jars. Replace oracle `noise_settings`, `density_function` and `noise` exports with jar copies. |
| Facts | Expand `krasnokamen-facts-<version>-r<N>` via `tools/publish_facts.sh` with files in (a). Match launcher `launcher/src/pins.rs` name and SHA-256 in server release. |
| RegistryData | Encode release data pack with `mc_data::registry_network::encode_entry` (proof below). |
| Packet names by ID | Native tables for every release replace `packets.json` in `mc-edge/src/translation/adjacent/tables.rs`. |
| Maintainer checks | Java datagen, extractors and oracle build facts. At every bump and bundle rebuild run ignored encoder and packet-table tests against vanilla captures and datagen `packets.json`. |

Singleplayer can reuse 26.3 texture `client.jar`: its data pack (9,883/9,883),
`version.json` and `en_us.json` match server bytes. The 36 MiB 26.1.2
`client.jar` also matches all 8,282 data files.

## Proof: native RegistryData, byte for byte

The encoder reproduces vanilla from four protocol rules, each a table in
`crates/mc-data/src/registry_network.rs`: fields network codecs omit (variant
`spawn_conditions`, biome generation settings); environment attributes vanilla
never syncs (the 18 registered without `syncable()`, read with `javap` from both
jars); the 17 field paths whose codec is a double, long or `Vec3i` (everything
else follows the JSON: integer `Int`, fraction `Float`, boolean `Byte`); and
`CompoundTag`'s `java.util.HashMap` key order, which needs the codec field
order for the 55 key pairs that share a bucket. Floats are rounded as
`Float.parseFloat` rounds the JSON decimal.

Vanilla is not reproducible against itself: it writes synced attribute maps
from `Map.copyOf(Maps.filterKeys(...))`, whose iteration order depends on a
per-JVM salt and identity hashes. Three independent 26.3 captures (Main's cache,
`wt/release-vanilla-pre-tags263` and a fresh import on 2026-11-07) differ
pairwise byte for byte in 7 to 10 of 432 payloads, 12 distinct payloads in all,
and are equal as NBT in all 432; every difference is the order of attribute
keys that share a bucket. The maintainer check therefore accepts exactly that
permutation and nothing else: equal tag types and values, equal key sets, the
same bucket sequence, and a different order only inside a
`dimension_type`/`worldgen/biome` `attributes` or `timeline` `tracks` map.

Results on 2026-11-07 (logs `proof-*.log` beside the inventory receipt):

| Release | Capture | Registries | Payloads | Byte-identical | Vanilla's attribute-map order only | Failures |
|---|---|---:|---:|---:|---:|---:|
| 26.3 | Main's `data/vanilla` | 32 | 432 | 421 | 11 | 0 |
| 26.3 | fresh import 2026-11-07 | 32 | 432 | 424 | 8 | 0 |
| 26.3 | `wt/release-vanilla-pre-tags263` | 32 | 432 | 427 | 5 | 0 |
| 26.1.2 | legacy cache (`~/.local/share/krasnokamen/content/26.1.2`) | 28 | 382 | 378 | 4 | 0 |

Every registry matches, including the four only 26.3 synchronizes
(`block_transformer`, `decorated_pot_pattern`, `sulfur_cube_archetype`,
`worldgen/block_state_provider`); none needed an exception. The whole check,
jar read and all 432 encodings, takes 0.2 s in a debug build. The first run used
`serde_json` numbers and failed three `sulfur_cube_archetype` payloads by one
ulp (`-0.9499999992549419` read as `-0.949999999254942`): its default float
parsing is not correctly rounded, so the encoder reads number text itself.

Run it with the release's server jar (bundle or inner jar) and a capture:

```sh
KRASNOKAMEN_REGISTRY_JAR=<server.jar> KRASNOKAMEN_REGISTRY_CAPTURE=<cache root> \
  cargo nextest run -p mc-data --lib --run-ignored only --no-capture \
  native_payloads_match_the_vanilla_capture
```

The input is the SHA-1-pinned jar of the pinned release, and the encoder is a
deterministic function of it, so a user's machine produces exactly the bytes a
maintainer verified. A new release changes the tables only through this check.

## Options compared

**B: Mojang's Java runtime and the current import.** Mojang's launcher metadata
(`launchermeta.mojang.com/v1/products/java-runtime/2ec0cc96c44e5a76b9c8b7c39df7210883d12871/all.json`)
lists `java-runtime-epsilon` 25.0.1 for linux, windows-x64, mac-os and
mac-os-arm64. Each build is a jlinked JDK: its `release` file lists
`jdk.compiler` and its manifest has `bin/javac`
(`jre.bundle/Contents/Home/bin/javac` on macOS). So B needs no extractor
rewrite: download that runtime and run the import unchanged.

**C: the RC5 content bundle for dedicated servers too.** `krasnokamen` fetches
the pinned `krasnokamen-content-<version>-r<N>` on first start, as the launcher
does.

| | A: native (this ADR) | B: Mojang runtime + Java import | C: content bundle everywhere |
|---|---|---|---|
| First-start download, dedicated | 26.3 bundle 59.4 MiB + 26.1.2 bundle 57.6 MiB from Mojang; facts 1.4 MB | the same bundles + runtime 75.5–78.3 MiB LZMA (100–110 MiB unpacked, 147–411 files, per-file SHA-1) | 2.8 MB from Krasnokamen |
| First-start download, singleplayer | 26.1.2 `client.jar` 36 MiB from Mojang (26.3 data is in the client jar it has); facts as today | the same as dedicated, about 190 MiB | 2.8 MB (today) |
| First-start work | zip reads, JSON to NBT for about 800 entries, facts unpack: seconds, no JVM | 53 s of Java work and 114 s CPU on a 12-core host, more on weak CPUs; 0.6 GB RSS | unpack: seconds |
| Mojang bytes on the Krasnokamen static server | none | none | data pack subset, lang, derived payloads |
| Maintenance per release | four encoder tables and the packet tables, each checked by an ignored test against the Java oracle; facts bundle rebuilt and re-pinned in client and server | a runtime installer (manifest, LZMA, exec bits, macOS bundle layout) in launcher and server; import, capture and extractors as today | full cache republished and re-pinned in client and server; the Java import stays for the maintainer who builds it |
| Failure modes | facts bundle unreachable (one VPS, plain HTTP; the pin keeps integrity, not availability); a release needing a new table row fails the maintainer check, never a user | JVM fails to start (memory, antivirus, macOS quarantine); the temporary vanilla server binds a local port (Windows firewall prompt); 180 s readiness timeout on slow machines; datagen or bootstrap changes break the extractors | the same VPS dependency, for all content; a bundle the new server rejects breaks every fresh install (RC2) |
| Older endpoint caches | built by the same producer from each release's jar | built by today's import | needs one content bundle per endpoint |

## Consequences and migration, if accepted

On owner acceptance move the undecided proposal into active
[open transitions](../STATUS.md#open-transitions):

1. Keep the tested but unwired `mc_data::registry_network` encoder.
2. Publish expanded facts and pin the revision in launcher and server.
3. Wire native `content import` for every endpoint.
4. Move packet tables to `mc-protocol`; remove `packets.json` reads from
   `mc-edge/src/translation/{adjacent/tables.rs,snapshots.rs}`.
5. Run that import against launcher jars; delete `tools/publish_content.sh`
   and content pin. Remove Java from the user path subject to (c).

## Alternatives considered

- **Compile the fact tables into `krasnokamen`** (246 KiB zstd for 26.3,
  155 KiB for the 26.1.2 tables): no Krasnokamen-hosted runtime dependency for
  dedicated servers. Not proposed because the facts would then live in Git and
  release binaries rather than the one published bundle the client already
  shares (`crates/mc-data/data/required_blocks.json` shows the repository
  already tracks some derived tables).
- **Port the overworld biome builder** to drop `overworld_expanded.json`:
  decision C2 forbids mechanically translating Mojang implementations.

## Owner questions

Recommendations only:

- **(a) Expand allowlist? Yes.** Add 26.3 `block_explosion.json`,
  `block_map_colors.json`, `overworld_expanded.json` (derived climate under
  `facts/`) and 26.1.2 `blocks.json`, `registries.json`. Non-asset facts,
  under 0.5 MB growth.
- **(b) Automatic downloads? Yes.** Keep C1 first start without cache and
  launcher first Play automatic. Print each download and source. Retain offline
  `content import` (`--from` local jars and local facts archive).
- **(c) Keep operator Java import? No.** One native importer. Move Java only
  to `tools/publish_facts.sh` inputs and ignored tests; remove from `krasnokamen`.
- **(d) Retire RC5 content bundle (2026-10-28) on native cutover? Yes.** One
  extra 36 MiB Mojang download on first Play removes republishing, hosted
  Mojang bytes and RC2-style failures.
