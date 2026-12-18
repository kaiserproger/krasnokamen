# Contributing to Krasnokamen

Krasnokamen is a Rust server for unmodified Minecraft Java 26.1.2–26.3
(canonical 26.3), with deterministic parallel ticks, WAL saves and sandboxed
Wasm plugins. Core builds must not depend on sibling repositories.

Start with the [README](README.md) and [docs index](docs/README.md).
We welcome reproducible bugs, focused fixes, docs and
[plugins](docs/PLUGINS.md) (`krasnokamen-default-plugins`). Discuss material
scope or design changes in an issue first.

## Prerequisites

| Need | Used for |
|---|---|
| rustup | installs the toolchain pinned in [`rust-toolchain.toml`](rust-toolchain.toml) (1.99 with rustfmt and Clippy) on first use |
| Clang and mold | Linux x86-64 only: [`.cargo/config.toml`](.cargo/config.toml) selects them as linker; other targets use the default linker |
| JDK 25 (`java`, `javac`) | `content import` and the Java-backed harness profiles; plain builds and Rust tests do not need it |
| Python 3 | the validation harness, `python3 -m tools.harness` |
| cargo-nextest | the test runner behind `run test` and `correctness`: `cargo install cargo-nextest --locked` |
| Hardware GPU, Weston 14, Xwayland, `glxinfo` | `harness-check`, `regressions`, L2 and graphical profiles; Java profiles also need [client jars](docs/AGENT_TOOLING.md#prerequisites) |

## Build

From the repository root on Linux, macOS or Windows:

```sh
cargo build -p mc-edge --bin krasnokamen
```

Debug is the default; build `--release` only when a gate or a release needs it.

## Content import (once per checkout)

Krasnokamen ships no Mojang files. One import installs all test caches as
**real checkout directories, not symlinks**: `data/vanilla/` (26.3),
`data/vanilla-26.1.2`, `data/vanilla-26.2` and `data/vanilla-steps`.

```sh
# downloads the official server bundles (needs JDK 25 and network access to Mojang)
cargo run -p mc-edge --bin krasnokamen -- content import --version 26.3 --download --cache data/vanilla
# or from server jars you own; --from and --download cannot be combined
cargo run -p mc-edge --bin krasnokamen -- content import --cache data/vanilla \
  --from /path/to/26.3/server.jar --gameplay-from /path/to/26.1.2/server.jar
```

Without `--cache`, import writes to `$XDG_DATA_HOME/krasnokamen/content/26.3`
(default `~/.local/share/krasnokamen/content/26.3`). The server prefers a
complete user cache over the checkout; tests never read it. The run below
selects the checkout. `[data].vanilla_data_dir` overrides both
([cache selection and `content verify`](docs/OPERATING.md#vanilla-content-cache)).

**Never stage Mojang bytes**, including extractions, decompiled content,
`data/vanilla*` and `.analysis/`. Get packet IDs and layouts from local
`wire-probe`/`javap` runs on your jars, not memory
([protocol changes](docs/development/protocol-changes.md)).

## Run

`example.toml` listens on all interfaces with **offline authentication**. For a
local run, make an ignored copy of it:

```sh
mkdir -p .analysis
cp example.toml .analysis/local-server.toml
```

Set `[network].bind_address = "127.0.0.1"` in `.analysis/local-server.toml`
before starting the server:

```sh
KRASNOKAMEN_CONTENT_CACHE="$PWD/data/vanilla" cargo run -p mc-edge --bin krasnokamen -- --config .analysis/local-server.toml
```

Connect a Java 26.3 client to `127.0.0.1:25565`. Type `stop` in the server
console to shut down cleanly. For non-local use, enable `[auth].online_mode`
and review the listen address and firewall ([operating guide](docs/OPERATING.md)).

## Validation

**Docs only:** `python3 tools/doclinks.py` checks links, anchors and reachability
from `AGENTS.md`; no Cargo. For code, run from the repository root.
`python3 -m tools.harness list` shows profile requirements.

| Level | Command | When |
|---|---|---|
| L0 | `python3 -m tools.harness run test -p <crate> --lib <filter>` for the touched scope, plus diff/syntax checks of what you changed | while editing |
| L1 | L0 + `python3 -m tools.harness run fmt` + `python3 -m tools.harness run code-health` | finishing a change |
| L2 | `python3 -m tools.harness run correctness`: ledger preflight, fmt, strict workspace Clippy, code-health, every nextest workspace/all-target test, then the registered bug regressions | before a code PR |

- L2 needs cargo-nextest, ~12 GiB RAM and [Loader](https://github.com/kaiserproger/krasnokamen-loader)
  for manifest tests. Clone it as `../solaris-loader` or set
  `KRASNOKAMEN_LOADER_ROOT`. Allow ~45 minutes on a warm 16-thread machine,
  plus a full build if cold. If unavailable, open a **draft** with L1 receipts
  and the limitation. PR CI covers fmt, Clippy, code-health, bug regressions
  and sharded short tests; the maintainer runs L2 on the merge candidate.
  Set the repository variable `KRASNOKAMEN_GPU_RUNNER` to the label of an
  isolated, single-use Ubuntu GPU runner with Weston 14, Xwayland, `glxinfo`
  and hardware GL. Shard 1 runs the live focus regressions; Release tools
  tests simultaneous private displays. Both run PR code. Never use a
  persistent workstation. Missing configuration fails CI.
- At L0 cover the changed modules and their direct consumers. Check that the
  intended tests ran and cite `.analysis/validation/<UTC>-<profile>-<unique>/result.json`
  (`status`, `commands`, `exits`, `logs`, `details`, `error`). Check the test
  command's exit, not the last pipe stage. Zero tests, missing inputs,
  `prepared` and `--check` are not passes. Run `run regressions` separately
  only if integration skipped L2.
- Graphical, oracle and performance profiles prove only their named scope.
  Check [tooling](docs/AGENT_TOOLING.md) and [real-client gates](docs/development/real-client-gates.md)
  for private displays, JDK 25, client jars and a release `KRASNOKAMEN_SERVER_BINARY`.
  Protocol bots cannot replace a real client.

## Making a change

**Define success first.** Give a concrete input, the expected outcome and
what must stay unchanged. Trace the actual callers to the [state owner](docs/architecture/state-ownership.md)
and on to the [consumer](#where-tests-go). Read the area's guide,
[pitfalls](docs/PITFALLS.md) and [decisions](DECISIONS.md). Update a changed
decision in the same commit.

**Fix the rule in one place.** Reuse the owner's [mechanism](docs/development/adding-a-feature.md#mechanisms-not-code)
or explain which rule differs. Similar calls are fine; two sources of truth
are not. During [open transitions](docs/STATUS.md#open-transitions), extend
only the replacement. Migrate all callers and remove the old path together,
without shims. Choose the simplest complete fix. No speculative APIs, flags
or unrelated cleanup. Report the failing operation, target and cause instead
of hiding failure behind a default, fallback or retry.

[New features](docs/development/adding-a-feature.md#new-features-are-modules)
own their state, logic and tests in one module or, if independent of `mc-core`,
a separate crate. Use a narrow interface and one registration point. Don't
grow the largest `mc-core` dependency cycle or bypass `code-health` limits.
Use `#[expect(lint, reason = "…")]` instead of `#[allow]` in touched code.
Comment on hidden invariants, vanilla references or traps, not change history.

**Preserve the [core model](DECISIONS.md#core-model).** `mc-edge` translates
protocol versions and presents results; `mc-core` decides gameplay. Recheck
live state at commit. Merge deterministically: apply debits, credits and
dependent effects together or reject them all. Keep durable changes on the
same tick WAL and checkpoint path. Bound queues and keep blocking I/O and
plugin callbacks off the tick.

**Fix the mismatch, not the check.** Never weaken an assertion, edit a fixture
or recording, or widen a bound, tolerance or timeout to get a pass. After two
failed fixes, verify their premise. After three identical failures, report
the mismatch and premise in the issue or PR before trying again.

[File observed bugs](docs/bugs/README.md#filing-a-bug) in `docs/bugs/rows/<ID>.toml`.
Add `regression` refs with the fix; leave `fix_commit` for the maintainer.
Only `ledger promote` sets `status = "fixed"`. For [intentional vanilla differences](docs/QUIRK_PARITY.md#known-differences),
record the reason and exact `[path, vanilla, krasnokamen]` rows in
[known-diffs.json](tools/harness/quirk_parity/known-diffs.json).
Unexpected and obsolete differences fail; remove closed ones.

## Where tests go

**Test at the consumer.** Name what existing tests miss; extend a scenario
before adding another. For server gameplay, run the smallest [game test](docs/DEFINITION_OF_DONE.md#feature-acceptance)
that drives real inputs through ticks and observes the result. In the
[contended door case](crates/mc-core/src/build_precommit_tests.rs), two players
build in the same space in one tick. Only the plank lands, only its builder
pays, and the server corrects both predicted door halves before acknowledging
the losing click. An acknowledgment alone, a mock call, a source-text match
or a copy of the implementation's formula cannot prove that.

For a fix, revert only the fix and run the unchanged regression. It must fail
at the expected assertion, not during compilation or setup. Restore the fix
and require both the regression and the original repro to pass. A game test
proves only the server behavior observed; a client-visible failure still
needs a real client ([evidence](DECISIONS.md#evidence)).

| Behaviour | Where | Run |
|---|---|---|
| Server gameplay | `mc-core` game test, normally sufficient for a server fix | `python3 -m tools.harness run test -p mc-core --lib <filter>` |
| Vanilla parity for mechanics, redstone quirks or farm rates | [record on real vanilla](docs/QUIRK_PARITY.md), then replay the same scenario on Krasnokamen | `python3 -m tools.harness run quirk-parity -- --family <family>` |
| Movement and physics | local vanilla captures ([physics oracles](docs/physics-oracles.md)) | as that page says |
| What a player sees or does in a client | a harness real-client scenario ([native scenario rules](docs/development/real-client-gates.md#native-scenario-rules)) | `python3 -m tools.harness run <profile>` |
| A bug fix | the [ledger](docs/bugs/README.md#filing-a-bug) row's `regression` | look up with `python3 -m tools.harness ledger show <ID>`, then run the named checks |
| Logic inside one module | a focused sibling `<module>_tests.rs` beside the module | `python3 -m tools.harness run test -p <crate> --lib <filter>` |
| Saves, WAL and recovery | `crates/mc-core` tests through checkpoint, action and restart with replay ([persistence](docs/architecture/persistence.md)) | same |
| Packets and codecs | `crates/mc-protocol/src/**/*_tests.rs` from wire-probe bytes; version steps in `crates/mc-edge/src/translation/adjacent/*_tests.rs` | same |
| World import and export | `crates/mc-world-conversion/src/*_tests.rs`, on worlds vanilla wrote | same |
| Content data (recipes, loot) | `crates/mc-data/tests/<target>.rs` | `python3 -m tools.harness run test -p mc-data --test <target>` |
| Plugin host and package contract | `crates/mc-plugin-host/tests/<target>.rs` | `python3 -m tools.harness run test -p mc-plugin-host --test <target>` |
| The harness itself | `tools/harness/test_*.py`, for a failure the harness really had | `python3 -m unittest tools.harness.test_<name>` |
| Performance | a profile, not a test ([performance profiles](docs/performance/PROFILES.md)) | as that page says |
| Native client, Loader, plugins | their own repositories | their READMEs |

## Pull requests

- Use a fork branch. The owner reviews, merges and controls upstream pushes,
  tags and publication. One change per PR and revertible **Conventional
  Commit** (`fix(scope): …`, `docs: …`).
- Describe the repro, player impact, owner, paths reused or removed, and
  what the test observed before and after. Name untested cases and platforms.
  Include L1/L2 receipts or the draft note; for docs, include doclinks.
- For performance claims, [compare](docs/development/performance-windows-and-profiling.md#comparing-builds)
  the same workload and behavior on a quiet machine. Report the command,
  hardware, core count, mean and slow cases before and after.
- Preserve hooks, signing and unrelated edits. Justify any `Cargo.lock`
  change. Never stage ignored state, worlds, logs or scratch directories.

## Coding agents on a fork

Read [AGENTS.md](AGENTS.md), the [code rules](docs/RULES.md#code) and
[test pitfalls](docs/PITFALLS.md#controls-and-tests). Use the same
[standards](#making-a-change) as any contributor. Run the [validation commands](#validation)
directly on your fork and report only what actually ran.

## Licence

Dual-licensed under [Apache-2.0](LICENSE-APACHE) or [MIT](LICENSE-MIT), at your
option. Krasnokamen is unofficial and not affiliated with Mojang Studios or
Microsoft.
