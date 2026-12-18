# Krasnokamen Rust plugin SDK

Guest bindings for `krasnokamen:plugin@0.9.0` in the independent `sdk/rust`
workspace. Match SDK, checkout WIT and server.

- [Build and deploy](../../../docs/plugins/QUICKSTART.md) the minimal
  [`/hello` plugin](../examples/first-plugin/src/lib.rs).
- [SDK capabilities and limits](../../../docs/plugins/SDK.md) ·
  [Manifest and lifecycle](../../../docs/plugins/CONTRACT.md).
- Examples: [hello](../examples/hello/src/lib.rs) (multi-mode host fixture),
  [sky-creeper](../examples/sky-creeper/src/lib.rs) (native mob blueprint).

Implement `Plugin` on a `Default` type and invoke `export_plugin!(YourType)`.
`configure` and `init` run in separate stores; return commands from callbacks
and handle their typed results instead of assuming direct effects. Deploy an
encoded WebAssembly component, not the core wasm module.
