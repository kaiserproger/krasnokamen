# Plugins

Deploy compiled WebAssembly components for `krasnokamen:plugin@0.9.0`, not
source or Bukkit/Paper, Forge or Fabric JARs. Server-only plugins work on vanilla.
The pre-1.0 WIT may require rebuilding every plugin; match the server checkout.

Each sandbox has only manifest capabilities. [Callbacks](plugins/OPERATIONS.md#callback-limits-and-backlog)
run serially per plugin, outside the tick. Native owners recheck requests
against current state; stale changes may be refused.

## Players and operators

- [Deploy, configure, protect zones, manage graves and diagnose](plugins/OPERATIONS.md).
- [Install the optional Krasnokamen Loader](KRASNOKAMEN_LOADER.md) for client bundles.

## Plugin developers

- [Your first plugin](plugins/QUICKSTART.md): a minimal `/hello` template, build and deployment.
- [SDK reference and limitations](plugins/SDK.md), [Rust SDK](../sdk/rust/krasnokamen-plugin-sdk/README.md) and the
  [manifest and lifecycle contract](plugins/CONTRACT.md).
- Rust examples: [first-plugin](../sdk/rust/examples/first-plugin) (one command),
  [hello](../sdk/rust/examples/hello) (host test fixture) and
  [sky-creeper](../sdk/rust/examples/sky-creeper).
- Real packages: [krasnokamen-default-plugins](https://github.com/kaiserproger/krasnokamen-default-plugins).
- [Experimental offline Bukkit/Forge converter](plugins/CONVERTER.md): a small,
  explicitly bounded subset, not general compatibility.
