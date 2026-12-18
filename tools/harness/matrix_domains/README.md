# Executable matrix adapters

`python3 -m tools.harness run protocol-matrix` uses the harness lifecycle,
release binary and receipts. Java/native use the same
`matrix_execution.run_subject(MatrixContext)` with real client factories.
YAML selects subject and context only. No code, shell steps or separate runner.

## Domain contract

`tools/harness/matrix_domains/<domain>.py` exports
`ADAPTERS = {"domain.subject": Adapter(setup, act, oracle)}`. Import `Adapter`,
`Check`, `MatrixContext`, `MissingCapability` from `..matrix_api`.

- `setup(ctx)`: finite observable fixtures. Preserve mode, dimension,
  difficulty and operator level.
- `act(ctx)`: ordinary client input. Call **`ctx.boundary()` exactly once**
  after the first acknowledged mutation, before finishing the action. The
  driver applies disconnect/reconnect, save/restart, direct SIGKILL, backup
  or pause there. Steady contexts do nothing; omission blocks nonsteady ones.
- `oracle(ctx)`: return nonempty `list[Check(name, passed: bool, detail)]`.
  Require every observation and passing check. Packet writes, fixture echoes,
  timeouts and generic login/lifecycle checks cannot prove subjects.
- Own `ctx.state` per run. The driver supplies `ctx.row`, `ctx.factors`,
  `ctx.clients`, `ctx.server`, `ctx.artifact_dir`.
- `ctx.wait_until(predicate, description=..., timeout_seconds=30)` uses a
  **zero-argument predicate** and received packet/state notifications. Use
  console/log events for server-only waits. No sleeps, fixture retries or polling.

See `block_place.py` for the concrete finite-stock placement example.

## Observations and verbs

See `matrix_api.py` for signatures.

- Window-0 protocol `slot`: hotbar 36..44, main 9..35, armor 5..8, offhand 45.
  Sparse menu `slots` use menu protocol indices; `slot_count` is capacity.
  Count the player suffix once. Use namespaced item IDs. Unknown fields and
  components stay unavailable, not empty.
- Check optional verbs with `getattr` and `callable`. Raise
  `MissingCapability("client:<verb>")` or `MissingCapability("snapshot:<field>")`
  for absent verbs or observations. Never swallow or fabricate a fallback.
- Protocol held-item use waits for its admission ACK and a fresh `SetTime`
  before counting hold ticks. Earlier clocks may be stale. Require the received
  result; neither elapsed time nor ACK proves success.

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
inclusive dashboard bounds. After SIGKILL exits, copy the stopped world and
current log to `crashes/<unique-id>/` and write `proof.json` before restart.
Copy failure blocks restart. Keep this copy unchanged despite later pruning.

Determine custody from the checkpoint and framed CRC-validated player WAL
post-images. `published_prefix_before_kill` is only the maximum batch
filename/checkpoint tick sampled **after exit**; it proves neither contiguity,
payload nor publication. To prove survival after publication, witness the durable
mutation before killing. A mid-action cut checks consistency within the
[WAL-tail boundary](../../../docs/architecture/persistence.md), not survival
of unpublished input.

## Canonical invocation and evidence

Use the [matrix invocation](../../../docs/AGENT_TOOLING.md#bot-scenario-matrix)
on the exact candidate. For a ledger row select its frozen matrix and stable
`--matrix-id`; supply the matching `--plugins-dir` for a plugin-profile row.

`--subject block_place.full_block` probes an adapter (default survival,
Overworld, non-op, one player). `--capability <name>` probes a primitive.
Neither is a matrix row or ledger result.

- Canonical `result.json`; keep `protocol-result.json`, `server.log` and wire
  JSONL even on exceptions. Append finished receipts via
  [`matrix_specs/gen_matrix.py`](../matrix_specs/gen_matrix.py) `--record-file`
  (validation and lock). Include full server SHA, stable ID, absolute run
  directory and actual pass/fail/blocked status. Missing capabilities block;
  registration is not execution.
- Native defaults: checked-in frozen matrix, receipt-local ledger and run root.
  Set `KRASNOKAMEN_SERVER_BINARY` and `KRASNOKAMEN_MATRIX_PLUGINS_DIR`.
  Missing content at client startup blocks; other client exits remain failures.
  Check `details.verdicts["26.3.<scenario id>"]` for each exercised row;
  missing/false never passes. `blocked_rows` and `failed_rows` separate
  declared transport blockers from other incomplete outcomes.
- During native actions require live server, clean log and contiguous raw
  `/load-metrics`, every owner tick **below 50 ms**. Retain ticks. Missing,
  skipped or overwritten samples block.
- For clean, SIGKILL/WAL and config restarts, also drain the per-process
  tick-owner FIFO through exit. Match the last HTTP sample; require a matching
  start and duration below 50 ms for every later tick. Loss, overflow or
  SIGKILL mid-tick blocks. Keep raw stream, terminal tick and intervening
  durations. Start a fresh segment per successor. Health never replaces gameplay.

## Readiness, JSON state and plugin lanes

Before fixture writes call
`ctx.server.ensure_loaded(((min_x,min_y,min_z),(max_x,max_y,max_z)))`.
Force-load alone is insufficient; require **received chunks**.

- Protocol binds `ensure_loaded_callback` to the observer, teleporting through
  the region and back if needed. `snapshot.loaded_chunks` and
  `wait_for_chunk(position)` track current-dimension packets only; unload
  and respawn invalidate them.
- Java/native need equivalent real-client evidence or
  `MissingCapability("server:chunk_loaded_signal")`. Before action or reconnect,
  Java visits each requested chunk as spectator, observes loaded blocks and
  restores position, rotation and mode even on failure.

`ctx.state` and `Check.detail` must be JSON (dict/list/string/number/bool/null).
Use `str(path)` and plain check dictionaries. Objects, callbacks, Paths, bytes,
clients and sets fail before receipt writing.

**Package selection**

1. Default to the whole supplied live set. Exclude via row
   `exclude_plugins: [graves]`, `Adapter(setup, act, oracle, exclude_plugins=("graves",))`
   or supplemental `--exclude-plugin graves`. Use `plugin.toml` IDs (computer:
   `krasnokamen`); reject unknown IDs.
2. For plugin-sensitive rows, `@vanilla`/`@live` and `context.plugin_profile`
   select `matrix.ledger_contract.plugin_profiles[subject]`.
   `select_plugin_profile(row, contract, adapter_exclusions=(), requested_exclusions=())`
   returns `(excluded_ids, expected_fingerprint)`. Exact profiles override
   adapter defaults and reject contradictory explicit exclusions.
3. `matrix_execution.copy_plugins` copies privately and returns effective IDs.
   Record enabled/excluded IDs in receipts and ledger notes; expose
   `ctx.state["enabled_plugins"]` and `ctx.server.enabled_plugins`. Vanilla
   death and full-set graves custody are different lanes.
4. Before adapter refusal, compute `plugin_set_fingerprint(path)` over deployed
   manifests and entry WASM. Check against the profile. Canonical protocol
   receipts include `plugin_set`; suffixed IDs require it even when blocked.

**Re-pin bytes, not IDs.** Verify previous fingerprints against original
manifest/entry bytes. Regenerate in isolation with the tracked generator:
`@live` full, `@vanilla` minus subject exclusions. Package-only changes update
`matrix.yaml` fingerprints and `MATRIX_FREEZE.json` YAML hash, never
`wave1_id_set_sha256`. Investigate added/removed IDs and generator inputs.
A command lost during merge is a regression; `--refreeze` requires explicit
ID-set approval. Record old/new hashes and separate protocol, Java and native
row receipts.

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

- Actions are `(client, verb_name, kwargs)`. Coordinate release and identify
  each consumed input. Default `same_tick=False` permits different core ticks.
  The two same-tick dupe origins and `triple:multiplayer_x_same_block` require
  `same_tick=True` for **both** batches. An untargeted singleton may fence
  one input, never multiplayer.
- Require driver receipts for every distinct actor in both batches, not state
  flags. Otherwise block an apparent pass as `concurrent_subject_actors`;
  retain proven failures. Composite dupe/same-block cases also need an origin
  oracle and `state["composite_origin_verified"] = row["origin"]`. Concurrency
  alone proves neither custody, world changes nor observer agreement.
- Ordinary N2 needs one actor and an independent observer's received result;
  the observer need not mutate either target.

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
