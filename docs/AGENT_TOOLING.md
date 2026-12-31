# Agent tooling

Start with [L0–L2](../CONTRIBUTING.md#validation) and the
[validation plan](#validation-plan-plan). `python3 -m tools.harness list`
(profiles) and `python3 -m tools.harness explain` (scenarios) are authoritative.
Only profile runs produce canonical receipts. Never call private
`tools/harness/backends/` directly.

See [client gates](development/real-client-gates.md),
[owner-host runner](development/heavy-commands-and-memory.md),
[catalog load](development/catalog-load.md) and
[performance windows](development/performance-windows-and-profiling.md).

### D54 causal growth accounting

`tools/harness/gathering_audit.py` folds contiguous CRC-checked single-tick
native WAL frames against an immutable physical block baseline.

| Credit | Required observations |
|---|---|
| Mining/logging | Actor UUID, profession, work cursor advance, matching removal and configured inventory yield |
| Farming | Mature crop replanted, matching produce/seed custody |
| Deposit | Separate receipt naming worker and receiving container |
| Natural output | Newly handled corpse, chicken egg-timer reset or matching leaf decay |
| Expiry | Witnessed age and bounded chunk-debt spend; no credit for ambiguous final spend/cancellation |
| Warehouse soil return | Stable WAL structure ID. The snapshot origin can lie below the certified minimum; an empty coordinate match proves nothing |

Balance **every item** held by banks, villagers, players or drops. Unknown gains
or losses fail with per-item residuals. `python3 -m unittest tools.harness.test_gathering_audit`
covers fixture frames, missing attribution and missing items with attribution enabled.

The D54 converted-saturated-copy observation budget is 36,000 running ticks:
the measured 75/142 construction cells in 6,000 ticks imply about 11,360
ticks at that average rate; the larger bound includes a natural night, the
next work window and delivery margin. Its scenario wall deadline is 15,000
seconds (versus 1,693 seconds measured for 6,000 ticks), with an outer 15,600
second interrupt deadline. Exhausting either bound is failure, not completion.
Reuse the existing server pin and acceleration profile, never mutate the
source, preserve the test copy and its WAL through the audit, and check
250 GiB free plus the estimated trial footprint before launching. Then
[clean up the test output](development/heavy-commands-and-memory.md#disk).

The retained-stall follow-up uses
`python3 -m tools.harness.retained_storehouse --server <pin> --auditor <native-auditor> --source <R5/after-audit-copy> --fixture-root <R5> --out <new-receipt-dir>`.

- Start at immutable checkpoint 383732: five full banks, storehouse cursor
  64/142, four fences from the released donor.
- Derive the running-tick budget from checkpoint day phase through the next
  adult shift (2000..8999), plus 3,806 work ticks for 78 placements (R5: 61
  units/1,488 running ticks, doubled for warm-up). R6b: 13,267 + 3,806 =
  17,073. Reject derivations above `--cap-ticks` (24,000).
- Off-shift check server time, cursor and journal frontier every 2,000 ticks.
  Clamp to the shift boundary for a full frozen census. In-shift take a full
  census every 20 ticks, coarsening to 200 only after real progress.
- Crash after progress; verify frozen cursor and all physical custody on
  recovery. Stop early only for a certified extra storehouse receiving stock
  with an exact causal construction ledger.
- `growth_accounting.py`, `growth_io.py` and `journal_witness.py` probe copy,
  custody and publication. Checkpoint projects prove identity even if the first
  replayed frame completes and removes them. On setup failure before census or
  mutation, retain failure and available accounting; no empty block probe or
  invented warehouse proof.
- `PASS_RETAINED_STALL_ONLY` **does not accept D54**. `full-balance.json`
  still fails on any unexplained item, including unrelated natural output.
  `construction-balance.json` includes that status and residual alongside its
  narrower result. Missing construction items or even transient ground custody
  must reject it. Controls:
  `python3 -m unittest tools.harness.test_growth_accounting tools.harness.test_retained_storehouse`.

## Prerequisites

Run from the repository root with Python 3, the pinned Rust toolchain and
cargo-nextest (CI pins 0.9.143); builds are in
[contributor setup](../CONTRIBUTING.md#prerequisites). Linux systemd user scopes
provide the [resource bounds](#resource-bounds); without one the harness warns
and runs unbounded.

- Java profiles: Java **25**, an executable sibling Loader `gradlew`, the client
  jar in `KRASNOKAMEN_CLIENT_JAR` (CI takes it from Loader `gradle.properties`
  with the Mojang SHA-1), Weston 14, Xwayland, `glxinfo` and a hardware GPU for all graphical profiles, including CI.
  `KRASNOKAMEN_LOADER_ROOT` overrides the sibling Loader; `standard-pack` reads
  `KRASNOKAMEN_DEFAULT_PLUGINS_ROOT`, never an in-core copy.
- Native profiles: a built client and prepared data root, per
  [client prerequisites](development/real-client-gates.md#prerequisites).
- Real-client and scale profiles: a release server in
  `KRASNOKAMEN_SERVER_BINARY` (owner host: a `pin-release` pin, never pooled
  targets; elsewhere `cargo build --release --locked -p mc-edge --bin krasnokamen`)
  and the [environment block](development/real-client-gates.md#3-environment-block).
- Free loopback ports: MCP default 39095, scenario servers commonly 25565/25567,
  per-run bridge ports. Bind failures fail closed; readiness waits on
  inotify/pidfd/log/MCP events, never sleeps.
- Mojang bytes, `data/vanilla*` and `.analysis/` never enter Git.

## Harness entrypoint

```sh
python3 -m tools.harness list
python3 -m tools.harness explain [scenario-id]
python3 -m tools.harness run PROFILE [--release] [--timeout-seconds N] [--client java|native] [--platform fabric|neoforge|forge] [--plugins-dir PATH] [--windowed] [--server-bin PATH] [backend args]
python3 -m tools.harness run scenario <id>
python3 -m tools.harness client [--check] [--platform fabric|neoforge|forge]
python3 -m tools.harness mcp [--server-address host:port] [--exercise-input] [--disconnect] [--scenario-id ID]
python3 -m tools.harness plan [--base REV] [--paths PATH...] [--json]
python3 -m tools.harness ledger {probe,promote,graphical-control,show,list,edit,split}
```

`tools/harness/__main__.py` owns the typed options; a misuse exits 2.

| Option | Boundary |
|---|---|
| `--server-bin` | immutable executable for `loader-live`, `protocol-matrix`, `java-matrix`, `native-matrix`, `matrix-random`; every other profile reads `KRASNOKAMEN_SERVER_BINARY` |
| `--plugins-dir` | existing directory for native, `java-v2-p5-towns`, `scene-shot`, `loader-live`, `graves` and the matrix profiles (a matrix stages its own set) |
| `--windowed` | native only, except `scene-shot` and `settlement-map-qa`, which also accept Java |
| `--client native` | only CLI allow-listed profiles (`list` shows support); `screens-voice-qa --client native --windowed` dispatches the native and Fabric legs |
| `--release` | changes `build` only |
| `--timeout-seconds` | per-stage command deadline (default none); overrides the backend scenario default where honoured (core-client/inventory/loader-live 600 s, playable 1500, replay 180) |

**Statuses:** only completed execution can be `passed`. `prepared` covers preparation
and `--check`, even at exit 0. Unknown, unlaunchable or nonzero commands,
missing evidence and timeouts cannot pass (`failed`, `timeout`, `interrupted`).
Timeout or SIGINT/SIGTERM/SIGHUP tears down and records every descendant,
including separate process groups. Preflight rejects pooled `targets/slot-*`
pins, invalid scene steps and missing native binary/data paths.

**Java launch**

- `loader-live` waits for its MCP listener without a client-ready timeout;
  exit fails and cancellation tears down the client group. Cold NeoForge
  compiles ~7,300 sources; Gradle stays alive with the game. Neither build
  timeout nor completion proves launch. Other Java callers keep 180 s.
- Use `<game>/.home` for `HOME` and JVM `user.home`. Provision Forge assets
  there; Gradle cache is separate. Retry only explicit render-thread observation
  timeouts within the bootstrap deadline. Require the real title screen.
  Apply 512 MiB heap only to the game, never compilers via `JDK_JAVA_OPTIONS`.
- Require `ALSOFT_DRIVERS=null`, private null ALSA config,
  `PIPEWIRE_REMOTE=/nonexistent`, `PULSE_SERVER=unix:/nonexistent` and private
  `XDG_RUNTIME_DIR`. Refuse other child environments (`MissingCapability java_audio:*`);
  record `<game dir>/java-audio-isolation.json`. Named private captures monitor
  only their sink and keep `<sink>.f32le`.

## Profiles and scenarios

- `list`: profile, family and scope.
- `explain [id]`: selector, profile, tests, prerequisites, assertion sources,
  claims and limits. Read-only; no launches or downloads.
- `run scenario <id>`: execute the catalogue selector through the shared
  receipt path. No trailing free-form arguments or graphical→TCP fallback.

Fail on unknown IDs, missing required tests/counts, empty selection/execution
or selected failures. `details.named_scenario` binds ID, evidence, profile,
selector, manifest/seed/fixture, prerequisites, sources, claims/limits,
revisions, command cwds, selected/executed/passed/failed/ignored/filtered
counts and missing refs. Discovery is not execution. Register exact
[non-ignored Cargo functions](bugs/README.md), not modules. Ignored cases
need declared local inputs and explicit execution.

### Evidence boundaries

- `correctness` is the L2 close gate. It validates the ledger and collects
  its check refs before running fmt, strict workspace Clippy, `code-health`
  and the full nextest suite. The registered regressions use that plan;
  changes to the source or ledger between planning and execution refuse the run.
  `code-health` is a structural tripwire, not gameplay evidence.
- `core-client` is the server/own-chat continuity subset (Java default, native
  subset); its receipt excludes Wasm, economy and Loader-required rejection.
- `entities` summons its combat fixture with a fresh UUID and waits for that
  exact entity; natural pigs do not identify the fixture.
- `logical-native` (headless movement/look/rejected-use subset) and
  `native-scale` (non-exclusive CPU/RSS canaries) are functional-native, never
  `playable`, `regression` or `replay`; `logical-native --windowed` is rejected.
- `regression` excludes bots, wire probes, `mc-test-harness` clients and mocks.
  `playable` requires the full 20-minute no-debug survival loop in a fresh
  world (`docs/playable/real-client-playable-loop.json`). `replay` runs only
  `docs/real-client-regression/manifests/core-replay-seed-81.json`. Neither
  debug scenarios nor replay replace the required run.
- All three default to `--run`. `--check` validates the Gradle runClient
  adapter; `--prepare` creates the run directory and observation templates;
  `--validate-run <dir>` checks shape only. For `--check` and `--run`,
  `KRASNOKAMEN_REAL_CLIENT_AGENT_SCENARIO` must select exactly one declared
  scenario in `KRASNOKAMEN_REAL_CLIENT_MANIFEST`.
- `oracle` without `--run` only inspects readiness (`prepared`, or
  blocked/degraded when artifacts are absent); `oracle --run` compares against
  the local artifacts each manifest names. `quirk-parity` compares a real vanilla
  server with Krasnokamen ([QUIRK_PARITY.md](QUIRK_PARITY.md)).
- `catalog-load` and `constantinople`: [catalog load](development/catalog-load.md),
  [Constantinople](development/constantinople-fixture.md). Smoke runs and
  `ASSISTED_CHAIN_ONLY` are never capacity results.
- `seed-review` and `seed-contact-sheet` capture terrain evidence and never grant
  the owner's `ACCEPT`.
- Native `--windowed` receipts prove what their retained frames and predicates
  show; headless native receipts (`details.headless=true`) prove received state
  only ([evidence classes](development/real-client-gates.md#evidence-classes)).
- Debug numbers are not optimized performance evidence; retired
  `entity-scale`/`living-world-scale` receipts keep their original scope as
  history (use `catalog-load` for public-protocol workloads).
- Artifact builders (extract/dump scripts, fixture generators,
  `prepare-real-client-scenario.sh`) are not validation entrypoints.

### Crash recovery (`battle-crash`)

`battle-crash` drives the battle runner with a live kit, a separately
acknowledged `/give`, SIGKILL and recovery at the four WAL/checkpoint
boundaries. It needs `KRASNOKAMEN_SERVER_BINARY`, `KRASNOKAMEN_CLIENT_BINARY`,
`KRASNOKAMEN_BATTLE_CLIENT_ROOT` and `KRASNOKAMEN_BATTLE_WORLD`, uses an
explicitly empty plugin directory and retains each cut's crash copy, published
WAL and backup. Its initial recovery census is the first console input, before
any client joins.

- `--start-frozen` (an ordinary production option) freezes autonomous
  simulation before the first tick, not all mutation: joins, commands, plugins,
  chunk generation, generated-entity admission, WAL and checkpoints continue
  until `tick unfreeze`. Reconnected players are compared while frozen.
- `world crash-census --copy` may repair redb metadata in the world it opens:
  give it only the harness-created disposable copy, never a retained source or
  live world. Its holder census comes from the ordered checkpoint+WAL replay
  before live hydration; what that does and does not prove is in
  [crash census evidence](QA_AGENT_PROTOCOL.md#crash-census-evidence).
- Durable and console holder filters include case-sensitive projectile `item`
  and `FireworksItem` stacks besides the `Item` holder; the projection mirrors
  the `mc-core` capture encoders, so drift in compared fields fails as
  `changed`, but a key both filters exclude stays invisible.

## Validation plan (`plan`)

Use `python3 -m tools.harness plan [--base REV] [--paths PATH...] [--json]`
when the scope or applicable gates are unclear. Do not regenerate an unchanged
plan for handoff. The plan lists checks for the whole change; Main owns the
integrated gates, not each worker. This read-only plan uses
changed and untracked paths against HEAD or `--base`; `--paths` replaces them
and accepts sibling paths. It combines gates, exact commands, policy `why`,
strictest repeat count (variable ≥3), controls and reviewers. Classify unknown
and multi-domain paths manually.

`tools/harness/plan.py` restates policy. Update `RULES` only with its cited
contributing, persistence, protocol, client, ledger or sibling document.
`AREAS`, `BACKEND_PROFILES` and catalogue supply gates (else `no mapped gate`);
`VARIABLE_PROFILES` follows [gate hygiene](QA_AGENT_PROTOCOL.md#gate-hygiene).
New dependencies, toolchains or prerequisites need a
[decision record](development/adding-a-feature.md#new-dependencies-and-components),
not an extra reviewer.

### Pickup

From the workspace root, check and query the existing [contract index](generated/contract-index.md#mechanic-pickup).
It links the actual reads, effect owners, direct Cargo tests and consumers;
these are not additional harness scenarios. Use the owner-host runner for Cargo.

```sh
cargo run --locked --offline -j4 -p xtask -- architecture --check &&
awk -v mechanic=pickup '/^## / {show = ($0 == "## Mechanic: " mechanic)} show' docs/generated/contract-index.md
```

The first fitting **item** follows post-motion slot order. Compaction can put
a later **player** in the first slot; merge still considers `(actor ID, sequence)`.
Losing room before reservation lets the next claimant try. Losing it at commit
does not reopen the contest. Run the linked tests by function name with
`cargo test --locked --offline -j4 -p CRATE --lib NAME`, using the crate
from the test path (`mc-core`, `mc-edge` or `mc-script`).

For an ordered A/A and negative control, set `out` to a fresh receipt directory:

```sh
cargo test --locked --offline -j4 -p mc-core --lib pickup_contest_preserves_components_and_balance_through_checkpoint_and_wal -- --nocapture >"$out/run.log" 2>&1 &&
python3 - "$out/run.log" <<'PY'
import json, sys
from tools.harness.pickup_trace import check_pickup_trace

with open(sys.argv[1], encoding="utf-8") as log:
    print(json.dumps(check_pickup_trace(log)))
PY
```

The reader requires matching `PICKUP_START` hashes and nine ordered observations
per arm, including the control's recovery tail. The header covers the pre-Move
pickup projection (clock, dimension, ordered actors, inventory, capacity for this
stack, item and positions), **not** the entire world. It does not consume an
observation ordinal. Old headerless logs cannot establish equal starts.

The control changes one `Move` in the first tick. Look at the first published
pickup (item ID, collector ID, count), not just final totals. The trace observes
the tick result and offline recovery, not internal instruction order or client
delivery. `ordinal` is observation order. `input` is the ordered move batch or
the preceding WAL custody projection. RNG, FIFO and budget are null: these direct
pickup decisions have no draw, external queue or work budget. The visual event,
menu changes and appearance markers are checked at publication; recovery checks
the saved stacks, removals and statistics, not transient notifications.

## Test gate (nextest)

`run test`, also the `test` stage of `correctness`, runs:

```sh
cargo nextest run --profile default --ignore-default-filter --no-fail-fast --no-tests=fail --workspace --all-targets
```

Local runs have no retries, exclusions or fail-fast. Missing binaries, failures
and empty selections fail the gate. Use the same runner for selectors:
`python3 -m tools.harness run test -p mc-core --lib inventory`. Criterion
`harness = false` benches run in test mode; measure with `cargo bench`.
`test.log` records per-test durations.

- **L2 regressions:** discard stale JUnit, snapshot fresh `test-junit.xml`
  even on failure. Reuse it for registered Cargo refs; report row IDs for
  missing, ignored/skipped or failed exact package/function refs. L2 never
  enables ignored tests. Standalone `run regressions` discovers and runs its
  Cargo refs; Python, client and harness refs run separately.
- **Threads:** `--test-threads=N` before `--` overrides `RUST_TEST_THREADS`,
  then `NEXTEST_TEST_THREADS`, then CPU count. Reject unsupported Cargo/libtest
  and non-execution flags (`--no-run`). Keep `component-host` at four concurrent
  Wasm tests. For proven-heavy scopes use an explicit environment override,
  not a guest mutex or production Wasmtime limit change.
- **CI:** `KRASNOKAMEN_NEXTEST_PROFILE=ci` selects `.config/nextest.toml`'s
  fixed `default-filter` (tests over 3 s in the 2026-10-18 L2). Never recompute
  it or apply that shortcut to the local gate.
- **Memory:** successful `test` receipts include `memory_peak_bytes`,
  `memory_limit_bytes`, `memory_cgroup`, `memory_events`, `memory_swap_peak_bytes`,
  thread environment, `test_runner` and `nextest_profile`. Unavailable ≠ zero.
  Peaks include Cargo, compilation and page cache. To decide concurrency,
  `cargo test -p PACKAGE --test BINARY --no-run`, run just the executable in
  its own scope and compare anonymous/file pages in `memory.stat`.

Test-writing helpers with a fixed contract:

- `crate::tick_tests::warp_to_block_tick` jumps an isolated scheduled-block
  simulation to the block's real queued deadline; nothing else advances. Do not
  use it when movement, random ticks, other deadlines or per-tick effects matter;
  keep an ordinary-tick test, or compare a small continuous case with the warped
  one, including a control that skips a consequential tick. `/tick sprint`
  removes waits but still executes every tick.
- Live pause tests await `pause_when_empty_tests::wait_for_pause` (the tick
  owner's pause acknowledgement); a quiet broadcast channel is not proof of
  pause. Continued-simulation tests await a concrete tick count.
- Raider casting fixtures advance real ticks until the target owner records
  acquisition (bounded by `raiders::SEARCH_INTERVAL`) and journal every
  intervening tick, not only the casting tick.
- `inventory::conservation_tests` (proptest over one- or two-player client
  operation sequences through `run_tick`; item totals never change) runs 64
  cases; `PROPTEST_CASES=3000 cargo test -p mc-core --lib inventory::conservation_tests -- --nocapture`
  is the long form with the per-operation coverage table. Shrunk failures are not
  persisted: turn one into a deterministic regression.

## Bot scenario matrix

`protocol-matrix`, `java-matrix` and `native-matrix` share the
`matrix_api.Adapter(setup, act, oracle)` contract and the `matrix_execution`
context boundaries; the profiles own processes and receipts (`ProtocolServer`
starts through `runtime.start_server`). Missing verbs and observations raise
`MissingCapability` and never count as coverage. Adapter guidance:
[matrix domains](../tools/harness/matrix_domains/README.md),
[containers](../tools/harness/matrix_domains/containers.md),
[platform coverage](../tools/harness/matrix_domains/platform.md).

`tools/harness/matrix_specs/` holds `gen_matrix.py`, `subjects*.py`, `domains/`,
`matrix.yaml` and `MATRIX_FREEZE.json`. Frozen 26.1.2 cells and source heads
are provenance, not coverage. Generation reads this checkout and siblings under
`KRASNOKAMEN_WORK_ROOT`. Changing frozen IDs needs explicit `--refreeze`.

Use isolated worlds, never the live test server. Keep ledger JSONL, plugin
copies and runs outside Git in `<work>/scenarios/` by default
(`KRASNOKAMEN_MATRIX_DATA` for root, `SCENARIO_LEDGER` for ledger).
See the adapter contract for oracles, ports and
[plugin lanes](../tools/harness/matrix_domains/README.md#readiness-json-state-and-plugin-lanes).

```sh
python3 -m tools.harness run protocol-matrix \
  --server-bin "$KRASNOKAMEN_SERVER_BINARY" \
  --vanilla-data /absolute/path/to/data/vanilla \
  --subject block_place.full_block
```

The 26.3 cache's version metadata selects the wire protocol. Select a frozen
protocol row with `--matrix tools/harness/matrix_specs/matrix.yaml --matrix-id ID`
instead of `--subject`. Java takes `--matrix`, `--id`, `--ledger`, `--data-dir`;
native takes `--client native --windowed` and uses the checked-in frozen matrix
with a receipt-local ledger and run root. `--matrix`, `--only-id`, `--ledger`
and `--run-root` are explicit overrides and do not produce full-wave evidence.
Both graphical lanes need a plugin directory. Native accepts `--plugins-dir`
or `KRASNOKAMEN_MATRIX_PLUGINS_DIR`. The native lane runs
inside the private hardware-free `tools/harness/screen_audio_graph.sh` wrapper,
which points `XDG_DATA_HOME` at its own graph where the client finds no content:
run `sh -c 'XDG_DATA_HOME=<client data XDG> exec python3 -m tools.harness run native-matrix ...'`
inside it, with that XDG's `solaris-client/` symlinking the client content.

### Matrix runner status

True-vanilla Java needs the Loader's premain event transformer and a direct,
non-symlink protocol-775 `KRASNOKAMEN_LEGACY_CONTENT_CACHE`. Build
`:java-agent:jar` in the Loader checkout before running the matrix. A stale
Solaris-era jar is refused instead of timing out at MCP startup. If more than
one current agent is built, set `KRASNOKAMEN_JAVA_AGENT_JAR` to the exact jar.
Java matrix Play entry is **not gameplay acceptance**. The ledger can select
the frozen stock 26.1.2 rejoin cell separately, with
`KRASNOKAMEN_MATRIX_PLUGINS_DIR` pointing at a built pack containing
`krasnokamen-auth`. The cell compares the journaled leave and restore for the
same player and checks the received inventory. A skipped cell, startup failure,
or matrix-wide summary is not evidence for this ref.

Experimental `matrix-random` includes conflicting same-chest-slot quick moves with ≥2 bots; its opt-in
consumed-input/tick log must be complete, and a fixed action seed does not make
network scheduling deterministic. Fixture setup removes dropped stock and waits
for observer-confirmed emptiness; conservation covers every item type in x/z
24–44, y 79–90, and each player's received inventory supplies private evidence.
Restart tests carried-stack custody first, then crashes after the transfer/WAL
fence, comparing per-player and chest slots, item fields/component SNBT and
observed block states. Neither replay determinism nor crash atomicity follows
without real-server receipts.

`tools/dev/scenario-nightly --install --server-bin /absolute/pin/krasnokamen --vanilla-data /absolute/vanilla-data`
installs the owner-host 03:00 user timer (`systemctl --user disable --now
solaris-scenario.timer` removes it). It needs a verified pin and imported data,
runs at low priority through `mem-run` within a campaign time budget, and writes
to `<work>/receipts/scenarios` by default. Campaign `result.json` keeps manifest,
requested/attempted seeds and reductions; each seed keeps command, step/bot
counts, server commit/hash, harness fingerprint and result. Retention may prune
pass artifacts and older failure artifacts but keeps the compact seed records.
The budget is checked between seeds (not a quota), and each seed or reduction
needs ≥100 GiB free or the campaign stops with `disk_floor`; host-wide disk rules
are in [heavy commands](development/heavy-commands-and-memory.md#disk).

Optional CRAP measurement (`cargo-llvm-cov` + `cargo-crap`): keep the test
command, revision, raw LCOV, analyzer output and exact scope; a partial suite is
not workspace coverage, line coverage is not branch coverage, and missing
function coverage is unknown. The owner's `CRAP < 10` rule for new or changed
functions applies only after 1.0 ships.

## Code-health ratchets

`python3 -m tools.harness run code-health` shows the first five warning
groups even on success (one example per rule, path, symbol and either site
or loop and receiver).
The artifact holds every site in `code-health.log` and
`code-health.json`; `correctness` uses the same stage. For a standalone report
use `cargo run -p xtask -- code-health --report <file>` (optionally `--root <dir>`).
JSON schema 1 has `complete` for the production AST walk and ordered `findings`.
A warning does not fail the check. Existing failures still exit 1 even with
warnings. A required source that cannot be analyzed fails with `complete: false`,
not a clean scan. Invalid options and report write errors exit 2 in xtask.

For review, compare your working sources (including new reachable files)
to the **starting** Git commit or tree, not a previous report:

```sh
cargo xtask code-health --diff HEAD --format json
cargo xtask code-health --explain ARCH017
cargo xtask code-health --architecture
cargo xtask code-health --complexity
cargo xtask code-health --performance
cargo xtask code-health --semantic mc-world-conversion --format json
```

`--diff` defaults to HEAD. One analyzer reads both sides without checking out
or running the base. `diff.modules` shows added and removed named dependencies,
even if the largest cycle and edge count stayed constant. Value pairs are
[base, current]; null means absent. `diff.crates` shows changes in production
items plus statements, functions and explicit `pub` functions in core and
its ratcheted splits. This counts written visibility, not reachable exports.
`diff.new_warning_indices` addresses `findings`; `removed_warnings` retains
the old sites. Comparison uses source, symbol and syntax evidence with
multiplicity, not line numbers. Moving files or renaming bindings may produce
a removed and a new site. Missing required inputs fail the comparison.
No view, baseline or explanation waives an existing gate. No automatic fixes.

`architecture.modules` covers mc-core top-level modules. Fan-in/out count
distinct named neighbours. CCD sums each module's reachable set including
itself. Cyclomatic trend counts a base per body, branches, additional match
arms, loops and short-circuit operators. Nesting cost counts each such control
once plus enclosing depth, so a flat table costs much less than nested tests.
These are syntax trends, not coverage, runtime cost or a standard complexity
score. `--complexity` ranks each module's peak body. The metrics and
architecture warnings skip conditional declarations, macro expansions,
nested functions and trait defaults. `--quick` and `--performance` skip the
extra architecture pass; neither can be used for `--diff`.

**ARCH017** shows two or more plain tail calls forwarding every parameter
in order through private functions declared together. Check whether callers,
coercions or a public boundary justify them. **ARCH023** shows disconnected
groups of at least two receiver methods in one inherent impl, with named
field and direct call evidence. Other impls or shared invariants can justify
the grouping. Neither rule claims resolved calls or mandates an extraction.

`--semantic [crate]` (default `mc-core`) adds a candidate-only
[cargo-modules](https://github.com/regexident/cargo-modules) library uses
graph, depth two, without external or ownership edges (`semantic.uses_dot`).
Install that tool separately and run only on trusted workspaces. Tool failure
is not an empty graph. This is not a full call graph or a comparison mode.
The default harness needs neither cargo-modules nor Git history.

**PERF001** reports adjacent `v.retain(…); v.push(…)` statements on a named
vector bound outside a potentially repeating loop. For B initial entries and
W appends that remove nothing, the retain calls visit B×W + W×(W−1)/2 entries.
This is a syntactic witness, not type resolution, a measured cost or an autofix.
Check the reported symbol, receiver, loop and growth lines. If safe, compact
only the final publication; preserve ordering and intermediate effects
([V07 and controls](architecture/vector-execution.md#choose-one-experiment-then-rerank)).

Scope: production `mc-core` and its ratcheted split crates. Recognizes explicit
`Vec` types, `&mut Vec`, `Vec::new` and `Vec::with_capacity` in function and
method bodies. A capacity is not a bound. Skips small literal loops, possible
length guards and resets. Does not infer aliases, arbitrary control flow,
helper calls, field receivers, closures or macro expansions. Zero warnings
means no witness in this scope, not that every hot path is efficient.

**PERF002** connects a direct call inside a `for` loop to a same-file helper
whose returned value uses `state.entities.slots().filter_map(…).min_by(…)`
(optionally followed by `map`). It checks written `TickState` parameter and
`EntityStore` field paths in `mc-core`. Follow the loop, call, source and
consumer lines in the report. Count G searches **after** guards, not the whole
population. At constant E slots the reduction visits G×E rows even without a
match; otherwise sum the actual sizes. For an item-only query compare
`item_slots()` in current slot order, including unavailable items and the cost
of maintaining membership. Compare target IDs and positions across ties,
compaction and earlier claims. If almost every slot is an item, expect little
reduction in visits. This is not a CPU estimate or permission to replace a query.

This first syntax rule covers direct statements in file-level free functions,
with the state and loop binding passed directly. It does not infer method
dispatch, cross-file callers, closures, macros, callback frequency or omitted
iterator consumers. A census performed once before an observer loop does not
acquire an observer multiplier.

**PERF014** flags a filtered iterator collected through `by_ref().take(L)`
and then probed with `next()` for a continuation. The result limit does not
limit input visits. Count records before the filter, including those examined
by `next()`. For example, a full native `StorageScan` page can still read every
remaining tombstone to establish that the cursor is absent. Compare an ordered
range of live keys, including the cost of updates and rebuilds. Moving `take`
ahead of the filter can silently drop matches.

This syntax check follows three adjacent local bindings with a direct `iter()`
or `into_iter().flat_map(|rows| rows.iter())` source. It does not infer types,
hidden input limits, helper calls or aliases. `loop_line` identifies the input
iterator, `line` the filter, and `take_line` and `lookahead_line` the consumers.

`cargo run -p xtask -- code-health` (harness `run code-health`) measures
`mc-core` production code with `syn`, never text: comments are not counted by
syntax counters, though diagnostic line totals include them. Items and files
gated by `#[cfg(test)]`/`#[test]` are outside the production counters.
Attributes are inspected only for dead-code lint suppressions.
`--root <dir>` measures another checkout read-only. Crates split out of
`mc-core` (`split_crates` in `ratchet.rs`, [ADR 0021](decisions/0021-build-time-and-crate-split.md#d124d128-crate-cuts-hub-value-types-down-then-domain-crates))
keep counting toward the anti-pattern ceilings, so a move never loosens one;
the module cycle and hot files stay mc-core's. These families fail when
they rise above their ceiling in `crates/xtask/src/code_health/ratchet.rs`:

- top-level modules in the largest dependency cycle (Tarjan over
  `crate::`/`super::` paths and root re-exports): no module may join it
  ([ADR 0021](decisions/0021-build-time-and-crate-split.md#cycle-ratchet-implemented-2026-11-07),
  [new features are modules](development/adding-a-feature.md#new-features-are-modules));
- string literals starting with `minecraft:`;
- `==`/`!=` with a `.path()` call on either side;
- `panic!`;
- `allow`/`expect` attributes suppressing `dead_code`, `unused`, or `warnings`
  (including inside `cfg_attr`; conditions are not evaluated). The only existing
  exception is `StoredProgress::vertical` in `villager/lumber.rs`, retained for
  old saved records; adding a suppression elsewhere fails even if it is removed;
- `.push(..)` on `merge_block_writes`;
- production items plus non-item statements per hot file (`tick/entity_phase.rs`,
  `settlements/construction.rs`, `tick.rs`, `entities.rs` under
  `crates/mc-core/src`): item statements count once, inline modules belong to
  their file, external module declarations to the parent;
- `.projects` and `.orders` field expressions outside
  `settlements/construction*.rs` and its children: a syntactic proxy for
  `SettlementRecord`, so unrelated same-named fields count too.

Independently, `code_health/domain_boundary.rs` caps named production
references from outside settlements and villager AI into the approved D65 move
set (villager targets at submodule granularity; imports, qualified aliases,
module-relative paths and re-exports count; method resolution and opaque macro
paths are not covered). Passing one metric never compensates for failing the
other. Code-health also runs owner-boundary tripwires (lower-crate ownership,
block-placement semantics, boundary-leak scans, harness catalogue ownership, API
manifests); each failure names the rule that moved.
The protocol/domain type ownership check parses exact struct/enum identifiers
in `mc-protocol/src/packets/play.rs` and its inline production modules, regardless
of visibility or formatting. It does not cover external module files or expanded macros.

Macro bodies that parse as comma-separated expressions (`format!`, `matches!`,
`assert!`) are visited like code; other bodies are read token by token only for
vanilla ids, panics and merge-block-write pushes. Hot-file counts and
construction field expressions do not expand opaque macros.
Dead-code suppression counts are not a dead-code or duplicate-implementation
analysis: public unused APIs, macro expansions and command-line lint overrides
are outside their scope. Legitimate conditional or externally used code can
require a documented ceiling change.

Current values and the reason for every change are the comments on the
constants; the report prints them. A value below its ceiling prints
`ceiling can drop to N`: lower the constant in the same change. Raising one is an
explicit edit with a reason comment; there is no flag or override. Cycle
production lines are a printed trend, never a failure. The report also lists
per-module breakdowns, the most connected cycle modules with the cheapest cuts,
and known blind spots: dependencies through a type's methods without a module
path, ids without the `minecraft:` prefix, `.path()` right operands or
construction fields inside opaque macros, destructured construction fields.
Known false positives: vanilla ids in data/registry tables and protocol/NBT/Anvil
schemas, `path()` on non-identity types, panics on truly impossible states, the
push inside `TickState::write_block`.

## Resource bounds

`run` and `client` scope the whole invocation and every child before work;
limits are totals, not per process:

| Property | Default | Override |
|---|---|---|
| CPUQuota, CPUWeight | physical cores ×100 %, weight 50 | `KRASNOKAMEN_HARNESS_CPU_QUOTA` (`off` disables) |
| MemoryHigh | off | `KRASNOKAMEN_HARNESS_MEMORY_HIGH` |
| MemoryMax | 12G for `test`/`correctness` and `MEMORY_HEAVY_PROFILES` (`java-battle-functional`, `java`, `loader-live`, `scene-shot`, `battle-crash-recovery`); 4G otherwise; a named scenario inherits its profile | `KRASNOKAMEN_HARNESS_MEMORY_MAX` |
| MemorySwapMax | 1G | `KRASNOKAMEN_HARNESS_MEMORY_SWAP_MAX` |

When the harness creates its own scope, it requires MemAvailable of at least
MemoryMax plus 1 GiB. A refusal is not acceptance. On the owner host,
Main's [`mem-run.sh`](development/heavy-commands-and-memory.md#how-toolsdevmem-runsh-works-current-since-2026-10-28)
owns heavy-command admission and sets `KRASNOKAMEN_HARNESS_CPU_SCOPE=1` so no
second scope escapes it. Graphical runs take a scene slot before heavy
admission. These are execution bounds, not agent or product-chain limits.

## Receipts and failure diagnosis

Each `run` isolates logs, evidence and `result.json` in
`.analysis/validation/<UTC stamp>-<profile>-<id>/`. Graphical profiles share
event-driven process/log/client readiness and reap server, client and Weston.

- `result.json`: `profile`, `client`, `status`, `scope`, `commands`, `exits`
  (`null` if unlaunchable), repo-relative `logs`, `started_at`, `ended_at`,
  `duration_seconds`, `details`, `error`. Unknown profiles still produce a
  `failed` receipt (`unknown-profile`) listing known profiles.
- `details.failure`: `phase` (`preflight`, `server_start`, `client_start`,
  `join`, `scenario`, `assertion`, `teardown`, `unknown`), child `exit_code`
  or `signal`, logs and binary paths/SHA-256. Null means unobserved. Separate
  cleanup from the original failure. Match child, scope and cgroup before
  attributing a signal to cancellation or [OOM](development/heavy-commands-and-memory.md#oom-and-killed-commands).

Preflight reads `tools/harness/profiles.py`, not scope labels. Native uses
`solaris-client mcp-schema` (`tools`, `headless_tools`, same as MCP
`tools/list`). Only `unknown_command: mcp-schema` permits execution with
`details.mcp_schema` "not validated". Java MCP compiles the selected Loader's
`ClientMcpTools` and checks scene-shot inputs and literal backend/scenario
calls, not computed calls.

- Start from `result.json`: take the nonzero `exits` entry, then its `commands`
  argv and `logs` file. `details.error` names the failing backend;
  `details.mode` separates preparation from execution. A `prepared` receipt
  where you expected execution means a wrong or defaulted mode flag.
- `loader-live`, `core-client` and `inventory` also fail when the scenario report
  is not `passed`.
- CI `test` and `loader` jobs upload failed receipts as `test-failure-receipts`
  and `loader-failure-receipts` (two days); read the command error there, not
  the console's `see .../test.log` line.
- `KeyboardInterrupt` gives `interrupted`, exit 130, with every command, exit
  and log recorded. If a port stays held, stop only your own confirmed stray
  process. Keep the failure and repro; [remove your bulk output](development/heavy-commands-and-memory.md#disk)
  after investigation and release by all consumers.
- A second real client failing almost always means a missing
  `KRASNOKAMEN_REAL_CLIENT_SECOND_AGENT_SECRET` or bridge URL/port; the error
  names the variable.
- `civilization-seed-qa` awaits each console sprint's exact `tick sprint
  finished` event within the scenario deadline (not the 120 s MCP request cap);
  slow simulation shows in sprint TPS and `MC_CORE_PHASE_LOG`. Its fixture uses
  simulation distance 6 with view distance 4 so the mine stays active. House
  milestones use the received entrance door, open it ordinarily, await both open
  halves, then require the exact bed raycast and rendered capture; a found path,
  bed row or wall screenshot does not replace that, and saved-world route proofs
  are not fresh-seed acceptance.
- Verify each hypothesis in source or logs before spending another 5–60 minute
  run. Stacked causes hide each other: fix them in the order they appear and
  rerun once per fix; when many fixtures fail the same way, look for the shared
  source state, not each target.
- When the harness cannot reach crate-private state, add temporary
  `eprintln!`/`tracing` lines with one unique marker, run one serial gate so
  stderr lands in the server log, turn the finding into a failing-first test,
  then remove every trace (grep for zero markers) and rerun.
- Graphical failures: [real-client gates](development/real-client-gates.md);
  causes already seen: [pitfalls](PITFALLS.md#live-gates-and-plugins).

## Java and Loader client launch (`client`)

The default development client lives in the sibling
`../solaris-loader/fabric-agent/`; despite the name it is a **NeoForge** mod
(`dev.krasnokamen.agent.neoforge.KrasnokamenClientAgentMod`, launch task
`:fabric-agent:runClientMcp`). The Loader adapters (`loader-fabric`,
`loader-neoforge`, `loader-forge`) register the same Configuration-state
manifest/ack payloads through their native networking APIs and launch as
`:loader-<platform>:runClientMcp`. The Minecraft version is the Loader's
`minecraftVersion` in `gradle.properties`.

`client` (launch and `--check`) reads, per run:

- `KRASNOKAMEN_CLIENT_MCP_TOKEN`: a random local bearer secret you generate, not
  an account credential; without it `client` exits 2 before Gradle starts.
- `KRASNOKAMEN_CLIENT_MCP_PORT`: free IPv4 loopback port, default `39095`.
- `KRASNOKAMEN_CLIENT_MCP_GAME_DIR`: isolated game dir; default
  `../solaris-loader/fabric-agent/run-mcp`, or
  `.analysis/minecraft-loader-mcp/<platform>` with `--platform`.
- `KRASNOKAMEN_CLIENT_MCP_USERNAME`: 1–16 ASCII letters/digits/underscores;
  default `KrasnoMcp` (platformless) or `KrasnoLoader`.

```sh
KRASNOKAMEN_CLIENT_MCP_TOKEN=local-check-token python3 -m tools.harness client --check
export KRASNOKAMEN_CLIENT_MCP_TOKEN="$(openssl rand -hex 32)"
export KRASNOKAMEN_CLIENT_MCP_GAME_DIR=.analysis/minecraft-mcp-primary
python3 -m tools.harness client
python3 -m tools.harness client --platform neoforge   # another port, dir and user
python3 -m tools.harness mcp --server-address 127.0.0.1:25565 --exercise-input --disconnect
```

Launch refuses an MCP port already in use. HTTP 401 means a different bearer
token answered: check the port and process, do not retry. `--check` validates
Java 25, configuration, MCP transport tests and the Gradle adapter without
launching Minecraft. Multiplayer gates use a second port, token, game directory
and username. The endpoint is `http://127.0.0.1:<port>/mcp`. The `mcp` smoke
checks the tool catalogue, calls `minecraft_observe`, and optionally connects,
waits for Play, reads and scans blocks, lists entities, reads the recipe book,
exercises one input, runs an in-client scenario (`--scenario-id`) and
disconnects; its waits block on packet/lifecycle notifications, and interaction
checks fence reach, raycast and authoritative world state first.

## Per-run environment overrides

The harness reads no config file for these; export them before `run`:

| Variable | Effect (default) |
|---|---|
| `RUST_TEST_THREADS`, `NEXTEST_TEST_THREADS` | `run test` default concurrency (CPU count; `RUST_TEST_THREADS` wins) |
| `KRASNOKAMEN_NEXTEST_PROFILE` | nextest profile (`default`; CI sets `ci`) |
| `KRASNOKAMEN_REAL_CLIENT_MANIFEST` | regression pack manifest (`docs/real-client-regression/manifests/m94-regression-pack.json`; `playable` and `replay` preset theirs) |
| `KRASNOKAMEN_REAL_CLIENT_RUN_ROOT` | artifact root (preset under the run's `regression/`) |
| `KRASNOKAMEN_REAL_CLIENT_SERVER_CONFIG` | server config (`example.toml`; `playable` presets `playable.toml`) |
| `KRASNOKAMEN_REAL_CLIENT_FRESH_WORLD` | `1` copies the config into the run dir with a fresh world (`playable`/`replay` preset `1`) |
| `KRASNOKAMEN_REAL_CLIENT_SERVER_SEED` | optional signed 64-bit decimal overriding `data.seed` |
| `KRASNOKAMEN_REAL_CLIENT_SERVER_ADDR` | server address for the in-client driver (`127.0.0.1:25565`) |
| `KRASNOKAMEN_REAL_CLIENT_TIMEOUT_SECONDS` | Gradle runClient adapter timeout (180; `playable` 1500; `--timeout-seconds` overrides for `playable`/`replay`) |
| `KRASNOKAMEN_REAL_CLIENT_SERVER_READY_TIMEOUT_SECONDS` | server-readiness wait (120) |
| `KRASNOKAMEN_REAL_CLIENT_AGENT_BRIDGE_URL` / `_AGENT_SECRET` / `_AGENT_PORT` / `_AGENT_DRIVER` / `_AGENT_SCENARIO` | loopback JSON bridge, its per-run secret (required in agent-driver mode), port, internal driver path, scenario id; a second client also needs `KRASNOKAMEN_REAL_CLIENT_SECOND_AGENT_SECRET` plus bridge URL or port |
| `M79_ORACLE_REPORT_DIR` / `M79_ORACLE_CHECK_ROOT` | oracle report/check roots (preset under the run) |
| `KRASNOKAMEN_ENTITY_BENCH_*` | scale workload knobs (preset under the run's `bench/`) |
| `KRASNOKAMEN_VALIDATION_RUN_DIR` | canonical run dir injected into every backend |

Native-client variables (`KRASNOKAMEN_CLIENT_*`) are in the
[real-client prerequisites](development/real-client-gates.md#prerequisites).
`run` sets `KRASNOKAMEN_HARNESS_LOG_STDOUT=1` for its subprocesses so readiness
events and captured logs stay available (`RUST_LOG` controls `logs/debug.log`);
operator launches never set it, `KRASNOKAMEN_HARNESS_CPU_SCOPE` or the memory
variables.

## Decoder fuzzing (`fuzz`)

`fuzz/` is outside L2 and code-health. `release-build` depends on the CI fuzz
job, not a local dev smoke. See [decoder fuzzing](../fuzz/README.md) for
targets, workflow parity, budgets, corpus retention and handling findings.

## Other tools

- [`tools/dev/README.md`](../tools/dev/README.md): owner-host runner, watchdog,
  `scene-slot.sh`, pins and worktrees (rules:
  [heavy commands](development/heavy-commands-and-memory.md));
  [`test-server/README.md`](../tools/dev/test-server/README.md) belongs to
  [test server operations](development/test-server-ops.md).
- [`tools/worldgen_diff/README.md`](../tools/worldgen_diff/README.md): saved-block
  worldgen comparison against vanilla ([results](evidence/worldgen-diff/README.md)).
- [`examples/loader-live-gate/README.md`](../examples/loader-live-gate/README.md):
  the two-owner Loader plugin fixture.
- The client MCP (in the Loader dev client and the native client) is an optional
  helper; owner-workstation extras are never required. Do not route provider
  traffic through proxies or enable MCPs the owner did not ask for. CodeGraph's
  MCP server is disabled on the owner host; `codegraph init` builds its ignored
  `.codegraph/` index when the CLI is wanted.
- Agent runtime: account routing and model choice are separate. Use the running
  version's supported account policy for owner-designated work accounts; never
  copy credentials or rotating OAuth refresh tokens between machines, log
  accounts out or spend saved resets to force routing. Record the running agent
  build, its process scope and the time of any memory observation; RSS minus JS
  heap is not live native allocation. Diagnostic bundles can hold credentials
  and transcripts: keep them private and share only inspected, redacted,
  explicitly authorized evidence.

## Negative-code gate

Reviewers required by the [owner rules](RULES.md#commits-reviews-and-publication)
also check scope, duplicate mechanisms (not repeated calls), false abstractions
(caller-specific flags or branches), excessive configuration and stale docs.
Report findings. No reviewer for docs/test-only slices; multiple reviewer roles
only at the owner's request.
