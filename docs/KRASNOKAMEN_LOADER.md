# Install Krasnokamen Loader on a client

This **client mod** loads verified plugin screens, HUDs, assets, sounds, items,
blocks and interactions. `server_only` plugins need no Loader.

## Current target

| | |
|---|---|
| Loader version | `0.1.0` (jars are named `loader-<platform>-0.1.0.jar`) |
| Minecraft | Java Edition **26.1.2**, exactly; Java **25** |
| Loader wire protocol | **3**, with client artifact index **schema 2** |
| Server plugin API | WASM component API `krasnokamen:plugin@0.9.0` only |

These pins come from `krasnokamen-loader` (`gradle.properties` and README), not
a server tag. Its releases are independent. API, wire and schema versions are
separate; alpha contracts may change. Wire 1/2, schema 1 and removed
UI/interaction kinds are rejected.

**Install these jars only on 26.1.2.** The [server window](OPERATING.md#client-protocol-compatibility)
also includes 26.2 and canonical 26.3. Import installs endpoint caches and
translation steps; a missing endpoint disables only that release.

## Compatibility matrix

Field-tested versions:

| Client platform | Baseline for 26.1.2 | Krasnokamen jar |
| --- | --- | --- |
| Fabric | Fabric Loader `0.19.3`, Fabric API `0.155.2+26.1.2` | `loader-fabric-0.1.0.jar` |
| NeoForge | NeoForge `26.1.2.76` | `loader-neoforge-0.1.0.jar` |
| Forge | Forge `26.1.2-64.1.0` | `loader-forge-0.1.0.jar` |

Metadata requires 26.1.2 and either Fabric API with Loader ≥0.19.3,
NeoForge ≥26.1.2.76 within 26.1.2, or Forge loader major 64 within 26.1.
Other builds are not a release claim.

## Download or build the client jars

Download the matching platform JAR and `SHA256SUMS` from
[Krasnokamen Loader releases](https://github.com/kaiserproger/krasnokamen-loader/releases)
(not GitHub's source ZIP) and verify the JAR's SHA-256 before installing. The
server's curl installer does not install client mods. To build instead, from a
`krasnokamen-loader` checkout:

```sh
./gradlew --no-configuration-cache :loader-fabric:jar :loader-neoforge:jar :loader-forge:jar
```

and use only the jar for the chosen platform
(`loader-<platform>/build/libs/loader-<platform>-0.1.0.jar`). These are client
mods, not server plugins: never put them in the server's `[plugins].directory`.

## Install

1. Close Minecraft. Select one 26.1.2 platform on Java 25. Add Fabric API for Fabric.
2. Put exactly one matching, unopened JAR in **that instance's** `mods/`
   (create it if needed). Remove older Loader JARs. Never mix platforms:
   even NeoForge and Forge use different networking adapters.
3. Launch that instance, connect and review permissions.

| Launcher | Where to place the JAR |
| --- | --- |
| PrismLauncher | Edit the instance, then Mods (or the instance's `minecraft/mods/` folder); choose the mod loader under Version. |
| MultiMC | Edit the instance, then Loader mods; use only a loader/version the launcher offers. |
| Official Minecraft Launcher | Install the chosen platform's client profile with its installer, then use that installation's configured Game Directory and `mods/`. |
| Modrinth App | The matching instance's folder, `mods/`. |
| CurseForge App | The matching custom profile's folder, `mods/`; do not replace a managed pack's loader. |
| Other launchers | The launched profile's game directory, not the launcher's application directory or a global `.minecraft`. |

Manual instructions, not launcher QA. No MCP token or development agent required.

## First connection and permissions

During Configuration the server sends a manifest. Consent is keyed by normalized
server address **and exact permission set**. A change to either prompts again.

- **Allow:** fetch missing bundle identities, check size and SHA-256, publish
  atomically to cache, activate permitted content, then complete login.
- **Deny:** disconnect without requesting, staging or acknowledging content.

`~/.krasnokamen/loader-cache/` holds `permissions.properties` and content-addressed
bundles. Isolate a profile with `-Dkrasnokamen.loader.cacheDir=/absolute/path`.
Never copy permissions between untrusted addresses. Cached bytes are rechecked;
disconnect clears active registries, HUD state and transient resources.

What bundles can use: declared keyboard actions leave vanilla movement, menus,
screenshots and fullscreen handling intact (suppressed in menus and without
window focus, reset on reconnect; no rebinding, chords or mouse/gamepad actions).
Schema-2 overlays may declare `view_request_bindings: [{key, view}]`; the key
sends the additive `view_request` message and the server accepts it only for a
connection that completed Loader negotiation, from an owner with the `views` and
`present_views` capabilities. The native settlements bundle is optional and
included in the Loader manifest; it never makes Loader mandatory by
itself; its overview is bound to <kbd>C</kbd> and opens the same dialog as
`/settlement menu`. Sound bundles request `play_sounds` with `load_assets` and
support personal and world-positioned one-shots with volume and pitch; loops and
moving sources are not implemented.

## Required-client behavior

Plugin bundles default to `required = true`. Set `required = false` in
[`[[client.bundles]]`](plugins/CONTRACT.md#package-manifest) for optional content.
The server probes every client. With only optional bundles, vanilla joins without
them. With any required bundle, a client silent for 10 s after the manifest
(no hello, request or acknowledgement) is disconnected with a Loader requirement.

Negotiation has a 120 s total deadline from manifest to acknowledgement.
Configuration keepalives every 10 s avoid the client's 30 s read timeout.
Unsupported platforms/versions, denial, missing acknowledgement, invalid bundles,
size/hash mismatch or activation failure stop login; no vanilla substitution.

Check each package's `[client]` platforms, permissions, artifact identities,
paths, sizes and hashes, then actual negotiation. Startup validates the deployment;
there is no `--check`. `content verify` checks only the vanilla cache.
See [plugin deployment](plugins/OPERATIONS.md#operator-deployment).

## Troubleshooting

- **"Loader is required":** confirm the jar is in the `mods/` of the instance
  actually launched, that it reports Minecraft 26.1.2, that the platform matches,
  and (Fabric) that Fabric API is installed; check the client log for
  `krasnokamen_loader` loading.
- **No permission prompt:** a stored decision may already match, or the plugin
  declares no client bundles. Close Minecraft and remove only the entry for that
  server from `permissions.properties` to prompt again.
- **Prompt denied:** reconnect and change the stored decision for that exact
  server only after reviewing the permissions with the operator.
- **Bundle verification or activation fails:** the operator verifies each
  artifact exists and matches `size_bytes` and `sha256`; the client does not edit
  cached ZIPs. Changing artifact bytes needs a new matching manifest identity;
  remove the failing cache identity and reconnect.
- **Platform/version mismatch:** use the matrix above and never rename one
  platform's jar. Report both the client log and the disconnect reason.

## Developer compatibility gate

The repository includes a Loader-required fixture and isolated real-client checks:

```sh
python3 -m tools.harness run loader-live --platform fabric
python3 -m tools.harness run loader-live --platform neoforge
python3 -m tools.harness run loader-live --platform forge
```

See [`examples/loader-live-gate/README.md`](../examples/loader-live-gate/README.md)
for the fixture. These gates are not an end-user installer.
