# Your first plugin

Use the [first-plugin template](../../sdk/rust/examples/first-plugin) for a
server-only `/hello`, not the larger `hello` host fixture.

## Prerequisites

Install Git, use rustup for Rust and Cargo, then install the remaining
[build toolchain](../../README.md#build-from-source): JDK 25 for import, Clang
and mold on Linux x86-64. Use **one checkout** for SDK, WIT, server and cache.
`krasnokamen:plugin@0.9.0` alone does not ensure binary compatibility.
RC5 predates the rename and template; do not mix its artifacts with main.

`plugin_component` builds host dependencies, not the server. No `cargo-component`,
`wasm-tools` or code generator needed. Allow for downloads and compilation.
From the checkout, run these commands in the same POSIX shell:

```sh
export KRASNOKAMEN="$(pwd)"
cargo build --manifest-path "$KRASNOKAMEN/Cargo.toml" -p mc-edge --bin krasnokamen
export SERVER="$KRASNOKAMEN/target/debug/krasnokamen"
"$SERVER" content import --version 26.3 --download --cache "$KRASNOKAMEN/data/vanilla"
export CONTENT="$KRASNOKAMEN/data/vanilla"
rustup target add wasm32-unknown-unknown
export TUTORIAL="$(mktemp -d "${TMPDIR:-/tmp}/krasnokamen-plugin-tutorial.XXXXXX")"
export CARGO_TARGET_DIR="$TUTORIAL/target"
mkdir -p "$TUTORIAL/plugins/hello"
cp "$KRASNOKAMEN/sdk/rust/examples/first-plugin/plugin.toml" "$TUTORIAL/plugins/hello/"
```

## Build and deploy

The template has three files: `Cargo.toml`, `src/lib.rs` and `plugin.toml`.
Read `src/lib.rs`: it returns a message for the session that invoked `/hello`,
not for a UUID that may belong to a new session after reconnect. Edit the reply
there to make your first change. `plugin.toml` owns the `hello` command root;
no subscription or capability is needed for this message.

```sh
cargo build --manifest-path "$KRASNOKAMEN/sdk/rust/Cargo.toml" \
  -p first-plugin --target wasm32-unknown-unknown --release
cargo run --manifest-path "$KRASNOKAMEN/crates/mc-plugin-host/Cargo.toml" \
  --example plugin_component -- \
  "$CARGO_TARGET_DIR/wasm32-unknown-unknown/release/first_plugin.wasm" \
  "$TUTORIAL/plugins/hello/plugin.wasm"
```

Always build the **guest** with `--release` (~0.5 MB). Debug (~22 MB) exceeds
the 16 MiB startup limit (16,777,216 bytes). Explicit `CARGO_TARGET_DIR`
selects the encoder input. Deploy only the encoded component and package files,
never the raw module or Cargo sources.

## Run and observe

Create an isolated loopback/offline server, with a new world. Set another free
port if 25565 is in use. All data and plugin paths below are absolute: relative
paths are resolved against the process working directory, not the config file.

```sh
cat > "$TUTORIAL/server.toml" <<EOF
[network]
bind_address = "127.0.0.1"
port = 25565
[auth]
online_mode = false
[plugins]
directory = "$TUTORIAL/plugins"
[data]
world_dir = "$TUTORIAL/world"
vanilla_data_dir = "$CONTENT"
EOF
"$SERVER" --config "$TUTORIAL/server.toml"
```

**Keep offline mode on loopback:** it does not authenticate players.
Join and send `/hello` as a player, not from the console. Expect
`Hello from a WASM plugin.` or your edited reply. A build or listening socket
is not proof. After edits run console `stop`, rebuild, encode and restart.

## If it does not work

- `can't find crate for std`: install the target with the rustup command above.
- `carries a …-byte artifact, the bound is 16777216`: you deployed a debug
  build; rebuild with `--release` and encode the release module again.
- SDK path or WIT missing: use the complete matching checkout; the SDK generates
  bindings from `crates/mc-script/wit`.
- Invalid component or wrong world: encode the core module and use matching SDK,
  WIT and server revisions.
- Duplicate id/command, unknown manifest field, capability or event: fix the
  manifest conflict; startup fails closed rather than skipping the package.
- `/hello` fails: use a connected player, not the console. If an authentication
  plugin is deployed, log in first. Inspect logs for trapped or retired components
  and restart after fixing them. See [deployment diagnostics](OPERATIONS.md#diagnosing-a-deployment).

For joins, timers and durable operations, continue with the [SDK reference](SDK.md)
and the existing examples. This template deliberately implements only one command.
