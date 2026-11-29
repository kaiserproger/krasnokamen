# Executable matrix adapters

This is an extension of the canonical harness, **not a second runner or DSL**.
`python3 -m tools.harness run protocol-matrix` uses the shared process lifecycle,
receipt writer and release-binary option. Java/native profiles use the same
`matrix_execution.run_subject(MatrixContext)` primitive with their own real
client factories. YAML selects a subject/context; it never contains Python,
shell fragments or arbitrary executable steps.

## Domain contract

`tools/harness/matrix_domains/<domain>.py` exports
`ADAPTERS = {"domain.subject": Adapter(setup, act, oracle)}`. Import `Adapter`,
`Check`, `MatrixContext`, `MissingCapability` from `..matrix_api`.

- `setup(ctx)` builds finite, observable fixtures. It must not override the
  selected mode, dimension, difficulty or operator level.
- `act(ctx)` sends ordinary client input. Call **`ctx.boundary()` exactly once**
  after the first acknowledged state-changing input and before completing the
  action. This lets the shared driver apply disconnect/reconnect, save/restart,
  direct SIGKILL, backup or pause at a real semantic boundary. The call is a no-op
  for normal/steady contexts. A nonsteady adapter that omits it is blocked.
- `oracle(ctx)` returns a nonempty `list[Check(name, passed: bool, detail)]`.
  Every required observation must be present. All checks must pass; a packet
  write, fixture console echo, elapsed timeout or missing observation is not a
  successful oracle. Generic login/lifecycle probes never cover subject rows.
- `ctx.state` is adapter-owned per-run state. `ctx.row`, `ctx.factors`,
  `ctx.clients`, `ctx.server`, `ctx.artifact_dir` are supplied by the driver.
- `ctx.wait_until(predicate, description=..., timeout_seconds=30)` takes a
  **zero-argument predicate** and waits on received packet/state notifications.
  Never sleep, retry-mint fixtures or busy-poll. Server-only waits use server
  console/log event fences instead.

See `block_place.py` for the concrete finite-stock placement example.

## Observations and verbs

The exact client/server method signatures are in `matrix_api.py`. Inventory
`slot` numbers use **window-0 protocol slots**: hotbar 36..44, main 9..35,
armor 5..8, offhand 45. A menu's sparse `slots` use that menu's protocol indexes;
`slot_count` gives full capacity. Menu contents already include the player
inventory suffix, so do not add both to a conservation total. Item IDs are
namespaced registry strings. Unknown components/fields remain unavailable,
not empty/default data. Drivers may expose richer received observations.

Optional domain verbs must use `getattr` with a callable check and raise
`MissingCapability("client:<verb>")` if absent. Missing rich snapshot fields
raise `MissingCapability("snapshot:<field>")`. Never swallow those errors or
manufacture a passing fallback. Packet writes do not claim action completion;
the domain waits for its received-state oracle.
The protocol driver's held-item use waits for its submitted admission ACK and
then for a fresh `SetTime` before counting the requested hold ticks. The
periodic clock observed before admission may be stale; neither the ACK nor
elapsed time proves the item action succeeded.

`server.command(text)` / `query(text)` return exact fresh console feedback,
fenced by a read-only scoreboard query whose unique holder name stays out of
player chat. The server facade scopes world commands to the scenario dimension.
Fixture commands use console authority; **the tested action must use client authority**
except a scenario whose permission context explicitly is console.
`execute if block ... run say <unique marker>` can prove a block condition;
a bare condition or the harness's echo cannot. On the original frozen binary,
`data get entity`, general `data get block`, and `execute store` are unavailable;
these must block until Main supplies a binary containing those commands.

## Context and lifecycle ownership

Before server start, drivers call
`matrix_execution.prepare_access(server_dir, names, permission)` to write an
isolated `ops.json` with exact levels (vanilla `/op` only grants level 4).
After real clients join, `run_subject(ctx)` applies difficulty/mode/dimension,
loads the adapter and enforces oracle/boundary shape. The profile is responsible
for checking every returned check and persisting it in its canonical receipt.

All profiles may reuse `backends.protocol_lifecycle.ProtocolServer` with
`port_range=(min,max)` (default RunProto 26100..26199; Java262xx/native263xx).
It provides command/query/save_all/clean_restart/kill9_restart/hot_backup/
restore_proof/dashboard_stats/mark_boundary/wait_empty_pause. SIGKILL requires
exit -9 and reopens the same world; backups verify manifest hashes and a restored
native store. World directories, plugin copies, access files and logs are per
artifact. Restart logs append; they are never truncated.

`kill9_restart(mutation_tick_bounds=(before_give, after_received_ack))` records
inclusive dashboard tick bounds for a mutation. After SIGKILL has exited, before
starting the successor, it copies the complete stopped world and current log to
`crashes/<unique-id>/` and writes `proof.json` there. Copy failure refuses restart.
Use the retained native checkpoint plus framed, CRC-validated player WAL
post-images to decide custody, not merely `published_prefix_before_kill`: that
field is a maximum batch filename/checkpoint tick, sampled after process exit,
not a payload/contiguity check or proof that the mutation's tick was published.
Later checkpoints can prune the working journal; the crash copy stays unchanged.

For a cut meant to prove survival after publication, fence on the mutation's
durable record before the kill. A mid-action cut instead proves consistent
recovery within the [documented WAL-tail boundary](../../../docs/architecture/persistence.md);
it does not require the survival of an unpublished input.

## Canonical invocation and evidence

Use the [matrix invocation](../../../docs/AGENT_TOOLING.md#bot-scenario-matrix)
on the exact candidate. For a ledger row select its frozen matrix and stable
`--matrix-id`; supply the matching `--plugins-dir` for a plugin-profile row.

`--subject block_place.full_block` is an explicit supplemental adapter probe
(default ordinary survival/overworld/non-op/one player), **not** a matrix row
receipt and must not be entered in the matrix ledger. `--capability <name>`
likewise exercises a named primitive, never a matrix subject by substitution.

`result.json` is the canonical receipt; `protocol-result.json`, server.log and
wire JSONL provide detailed evidence even when an adapter raises. Append ledger
lines only from finished receipts, with full server SHA, exact stable matrix ID,
absolute run directory and real pass/fail/blocked status. Append via
[`matrix_specs/gen_matrix.py`](../matrix_specs/gen_matrix.py) `--record-file`,
which validates and locks the ledger. Missing capabilities are blocked, not
skipped/pass; a registered cell is not an executed one.
Native matrix client startup that reports a missing content file is recorded as
blocked, not as an executed scenario failure. Other client exits remain failures.
An unoverridden native-matrix run uses the checked-in frozen matrix and writes
its ledger and run root under its own receipt directory. Set
`KRASNOKAMEN_SERVER_BINARY` and `KRASNOKAMEN_MATRIX_PLUGINS_DIR` for this mode.
Each exercised row publishes `details.verdicts["26.3.<scenario id>"]`, while
`blocked_rows` and `failed_rows` distinguish declared transport blockers from
other incomplete outcomes. A false or absent verdict is not a pass.
Native action intervals require a live server, a clean server log and contiguous
raw `/load-metrics` samples with every owner tick below 50 ms. Missing, skipped
or overwritten samples are blocked, not passed; the receipt retains the ticks.
Clean restart, SIGKILL/WAL replay and configuration-driven restart use a
per-process tick-owner stream in addition to `/load-metrics`. The harness drains
the FIFO through outgoing process exit, matches the last HTTP sample, and
checks every later tick for a matching start and duration below 50 ms. A lost
sample, overflow or SIGKILL during an unfinished tick blocks the row. The
receipt retains the raw stream, terminal tick and intervening durations; the
replacement process opens a fresh segment.
Health evidence never replaces the row's gameplay oracle.

## Readiness, JSON state and plugin lanes

Before world fixture writes use
`ctx.server.ensure_loaded(((min_x,min_y,min_z),(max_x,max_y,max_z)))`.
It marks the region forced, then uses the driver's **received chunk packets**
as a residency fence. Protocol binds `ensure_loaded_callback` to the real
client observer and, when needed, fixture-teleports through the region before
returning to the original position. Java/native bind an equivalent real-client
signal or raise `MissingCapability("server:chunk_loaded_signal")`. A
`forceload add` feedback line alone is not this fence. Current protocol
`snapshot.loaded_chunks` and `wait_for_chunk(position)` expose only actual
current-dimension received chunks; unload/respawn invalidates them.
Java visits each requested chunk as a spectator before its loaded-block observation,
then restores the actor's position, rotation and game mode, including on a failed
chunk observation. This is fixture preparation, before the domain action or reconnect;
server forceload alone cannot publish a distant fixture to a client still at spawn.

`ctx.state` and every `Check.detail` must be JSON values (dict/list/string/
number/bool/null); no `Check` objects, callbacks, Paths, bytes, clients or sets.
The shared executor validates this contract and fails before receipt writing.
Store a path as `str(path)` and checks as plain dictionaries, not objects.

Default package selection is the complete supplied live set. A row may declare
`exclude_plugins: [graves]`; a domain may use
`Adapter(setup, act, oracle, exclude_plugins=("graves",))`; a supplemental probe
may use `--exclude-plugin graves`. Selection uses actual `plugin.toml` **IDs**
(computer's ID is `krasnokamen`), not guessed directory names. Unknown exclusions
fail. Shared `matrix_execution.copy_plugins` makes a private copy and returns
effective IDs. Profiles record enabled/excluded IDs, expose
`ctx.state["enabled_plugins"]` and `ctx.server.enabled_plugins`, and ledger notes
must preserve that lane identity. Vanilla death and full-set graves custody are
distinct lanes; never describe one as the other.

For plugin-sensitive matrix rows, the ID's `@vanilla`/`@live` suffix and
`context.plugin_profile` instead select the exact package set from
`matrix.ledger_contract.plugin_profiles[subject]`. Shared
`select_plugin_profile(row, contract, adapter_exclusions=(), requested_exclusions=())`
returns `(excluded_ids, expected_fingerprint)`. Exact profiles override adapter
defaults, so `@live` cannot silently inherit an adapter's graves exclusion.
Contradictory explicit exclusions fail. Canonical protocol receipts include
`plugin_set`, computed over the private deployed manifest and entry-WASM bytes
by `plugin_set_fingerprint(path)` and checked against the authoritative profile.
The ledger requires that field for profile-suffixed IDs, including blocked
attempts; package selection/fingerprinting precedes an unsupported adapter error.

**Re-pin package bytes, not scenario IDs.** Use the tracked generator to
compute `@live` (full set) and `@vanilla` (the set without the subject's
excluded packages) fingerprints. Verify the old fingerprints against the
previous manifest/entry bytes. Regenerate from an isolated checkout; a
package-only change must leave `wave1_id_set_sha256` unchanged, with new
matching `matrix.yaml` profile fingerprints and `MATRIX_FREEZE.json` YAML hash.
If the generator refuses due to unrelated ID drift, investigate the added
and removed IDs and their generator inputs. A command lost in a merge is a
regression, not a reason to `--refreeze`; use it only for an explicitly
approved ID-set change. Record old/new package hashes and executed row
receipts, separating protocol, Java and native evidence.

`server.reconfigure(overrides, plugins_dir=None)` applies explicit scalar core
TOML section fixtures and restarts the same world. Adapters disconnect clients
before it and reconnect afterwards; they must not change selected context
factors. Package-specific configuration remains in the private package copy.
`dashboard_full_stats()` exposes raw `/stats`; the smaller `dashboard_stats()`
continues to provide `simulation_tick`, integer `players`, and `uptime_secs`.

Native matrix startup failures before a subject oracle runs are blocked, not
executed product failures. Before a native row passes, the harness checks the
live server, its complete log for ERROR/panic, each client's Play state and tick
response, and advancing server simulation with a fresh, nonempty dashboard tick
sample whose p50 MSPT is below 50. This final rolling-window observation is not
proof of every tick throughout the run.

Input submission is not completion. There is no general click/trade/button ACK.
Wait on the exact expected inventory/cursor/menu/block/feedback state before
`ctx.boundary()`. `snapshot.revision` is a received-packet revision, not a success
counter; unrelated updates cannot stand in for the expected effect. While a
menu is open, protocol inventory uses its fresh 36-slot player suffix instead
of the stale window-0 cache. Supported received stack component patches are
preserved; unknown patches and unreceived block states remain unavailable.
When the server opens a menu ID, previously cached contents and properties for
that ID are discarded until new contents arrive; server close also invalidates it.

`client.set_auto_auth(False)` disables only the protocol driver's automatic
register/login commands for subsequent reconnects. It does not disable the
server auth plugin or bypass its lock. Authentication-negative adapters must
set it before reconnecting, then submit and observe their own credentials.

Protocol `use_item_on` and `break_block` return the submitted prediction sequence.
Protocol snapshots expose `block_ack_sequence` from actual `BlockChangedAck`
(`0x04`), initially `None`. Waiting for that sequence fences processed input,
including rejected/no-change interactions, but never proves accepted placement
or mining success. Keep a separate exact world/inventory oracle. Mining
`phase="complete"` only submits start/stop; it does not simulate tool-dependent
hold timing. Block observations include both single `BlockUpdate` and batched
`SectionBlocksUpdate` deltas; neither invents unreceived initial chunk contents.
Drivers unable to expose the real request sequence return `None`. ACK-dependent
adapters must reject a missing/noninteger token or missing ACK field with
`MissingCapability("block_ack_sequence")`, never compare `None` or substitute
another driver's generic ACK-version counter.

## Concurrent actor coverage

N8 rows and explicit concurrent multiplayer triples exercise all N actors
on their own targets and on a shared target, with separate domain state oracles:

```python
ctx.concurrently(own_actions, target="own")
ctx.concurrently(shared_actions, target="shared")
```

Each action is `(client, verb_name, kwargs)`. The driver hook receives
`same_tick=False` by default: release is coordinated and each exact consumed
input must be identified, but ordinary concurrent actors may cross core ticks.
The two explicit same-tick dupe origins and `triple:multiplayer_x_same_block`
instead require `same_tick=True` on both batches. A singleton batch without
`target` may fence an ordinary exact input; it does not cover multiplayer.
Ordinary N2 rows instead have one actor and an independent observer. Their
domain oracle must check the observer's received result; they do not require
the observer to mutate its own or the shared target.

Only actual driver receipts for every distinct scenario actor register these
targets; setting a public state flag cannot satisfy `run_subject`. A passing
oracle on such a row without both batches is blocked as `concurrent_subject_actors`. Proven
product failures remain failures rather than being hidden by incomplete actor
coverage. Composite dupe/same-block adapters also need their origin-specific
oracle and `state["composite_origin_verified"] = row["origin"]`; concurrency
alone is not proof of item conservation, world success, or observer agreement.

The Java live-grave `destroy_during_interaction` lane submits a container click
and an instant block break (vanilla's start-destroy input alone) in one
client-thread batch. The consumed click and dig start, matched by the ids the
click packet carried, and the two attributed block-log WAL records must agree
on one server tick, so the break was not deferred; unknown record ticks do not
qualify. Its survival instant-mining fixture derives the
barrel hardness and axe speed from local vanilla reports and checks received
haste and player state. No fixture-type item may be on the ground before the
batch. After the menu closes, its component-sensitive census compares
inventory and dropped entities against inventory plus grave contents before
the batch, over the fixture item types plus any type now in the inventory;
ambient ground drops of other types (kelp popping far below the arena) are out
of scope. It excludes the newly broken holder's barrel item, and normalizes
the selected axe's legitimate durability change; the block pre-image is a
cross-check, not custody.

## Received components, offers and chat

Protocol stacks carry `components` (actual added patch keyed by namespaced
component ID) and `removed` (actual removed component IDs). Supported additions
are custom data/name, maximum damage, damage, lore, enchantments and potion
contents. An empty patch is observed absence of overrides, not a claim that all
vanilla prototype defaults are absent. Unknown additions fail closed for that
menu rather than discard a component or poison unrelated packet observation.

Received merchant packets populate `menu.offers` with `input1`, optional
`input2`, full `output`, use/max-use/XP/price counters, plus menu-level `level`,
`xp`, `show_progress`, and `can_restock`. Item IDs are registry names; component
enchantment/potion IDs remain numeric wire IDs, not guessed names.

Resolve those numeric IDs through `snapshot()["registries"][registry][str(id)]`.
Each registry is an ID-string-to-namespaced-name mapping, never an assumed
registration order. Dynamic registries (including enchantments) come from
received configuration RegistryData entry names, even when KnownPacks omits
their NBT payloads. Potion and effect mappings come from the supplied vanilla
registry report. `registry_sources[registry]` distinguishes
`received_configuration` from `vanilla_report`; received mappings take
precedence. Missing registries or IDs are unavailable, not a different item.

`chat_components` preserves decoded literal/translation structures. `events`
contains clean literal text or structured translation JSON, never raw NBT
decoded as UTF-8 or fabricated localized wording. `observation_errors` reports
unsupported menu/offer/chat payloads explicitly. Malformed/truncated framing
still fails the reader. Every inventory/menu/cursor stack shares one decoder.

`snapshot.events` retains actual received texts for the entire client scenario,
including closed connections before reconnect/restart boundaries. Event indices
do not reset or roll over; `snapshot.generation` identifies the current socket
generation. Authentication still examines only that generation's received
prompts. Structured `chat_components` remains the current connection's bounded
diagnostic view; use cumulative `events` for cross-boundary assertions.
The Java adapter maps the agent's applied system-chat journal to `events` and
rejects a missing or nonzero loss counter; GUI chat history is not a fence.
Java respawn uses the agent's `minecraft_respawn` action, which waits for
received live-player confirmation.


Protocol `snapshot.uuid` is the UUID accepted in LoginSuccess, not the requested
offline identity. `snapshot.entity_id` is the actual LoginPlay local entity ID.
Both describe the current connection and are omitted until received.

Protocol `entities` is an array of actual tracked spawn packets: numeric `id`,
wire `uuid`, registry-named `type`, current `position`, and immutable
`spawn_position`. Received metadata may add `item`, `health`, `xp_value` or
`effects`; absent metadata is unavailable, not a default. Relative/absolute
movement changes current position only; remove/respawn packets invalidate
tracking. `xp` contains received progress/level/total. Local `effects` uses the
actual LoginPlay entity ID, never an invented local spawn; effect keys are
numeric-ID strings resolved with the mob-effect registry above.
`entity_lifecycle` separately records received spawns and removals in order,
including the UUID and registry-named type associated with a known removed ID.
It is per connection; an unknown removal has null UUID and type. On overflow
(4096 events), or an undecodable spawn or removal, the journal is omitted and
`observation_errors.entity_lifecycle` reports the reason, even after respawn.
An empty final census alone cannot distinguish no spawn from later removal. Wire
events do not carry authoritative simulation ticks: fuse-time checks block rather
than infer tick counts from receipt timing.

Malformed/unsupported entity packets leave sticky
`observation_errors.entities` and omit the entity/XP/effect observations until
respawn. An unrelated successful packet cannot reconstruct lost state. These
observations do not expose custom names, equipment, passengers, leashes, pose
or movement velocity.
