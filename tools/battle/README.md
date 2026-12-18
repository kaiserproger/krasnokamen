# Battle staging and capture

Run `battle setup <seed> <field-100|field-1k|field-10k> [count]` as operator,
then `battle start`, `battle pause`, `battle status` or `battle reset`.
Count is **per side**, 1–10,000. Presets are compiled in; ticks read no
scenario files. The command origin (world spawn on console) centers the field
on flat or natural terrain.

- **Persistence:** native entities and battle history resume at the last
  complete published tick, including formations, orders, live holds and named
  spectator bindings. Setup reports an existing battle without resetting it.
- **World rules:** setup rejects Peaceful; switching to it removes even
  persistent husks and ends the armies. Ordinary distance despawn is disabled.
  Successful setup disables `mob_drops`, `mob_griefing` and `spawn_mobs`.
  Reset does **not** restore them. Restore explicitly before reusing the world.
- **Ground:** the bounded staging ticket loads the field. Before first physics,
  each foot soldier and horse stands on its footprint's collision top once
  resident. Slots on trunks, walls, water, cave openings or sinkholes (adjacent
  drop >2 blocks) move to the nearest dry clear footing within 8 blocks. Trees,
  logs and leaves never count as ground; canopies allow troops underneath.
  Start requires every live body grounded in a loaded entity-simulated chunk.
  If the reply counts bodies without dry ground within 8 blocks, stage elsewhere.
  Expect `ground: bodies=N inside=0 floating=0 wet=0`.
- **Motion:** advancing, routing and pursuing bodies keep horizontal drive,
  jump one-block steps and walk downhill. Turn 45° or 90° on the grid toward
  the nearer reachable obstacle end at trunks, walls ≥2 blocks, insufficient
  jump room, drops >2 blocks or cave mouths/overhangs. Bodies never walk from
  open sky under a terrain roof. The virtual leader never waits for stuck bodies.
- **Ranks:** staged soldiers take one fifth normal knockback
  (`SOLDIER_KNOCKBACK_RESISTANCE=0.8`). Riders match leader pace plus catch-up
  increasing with distance. Pursuers hold files and one-block rank spacing;
  horses push apart below 1.5 blocks during closing or planned motion.

`battle status` ends with `grounding=` (awaiting ground) and the last ten-second
census: `advancing=` live steady soldiers in regiments whose leader advanced
≥4 blocks and which are >6 blocks from the enemy front; `stalled=` those moving
<1 block; `engaged=` melee regiments within 6 blocks.

`cargo test -p mc-core --lib battle::ranks_tests::rank_and_heap_table -- --ignored --nocapture`
prints slot error, line wobble and heap shares every 100 ticks
(`BATTLE_UNITS_PER_SIDE`, `BATTLE_RANKS_TICKS`). `BATTLE_RANKS_DUMP=<dir>`
writes positions at ticks 400/560/800/1400 for top-down rendering.

The side mix is 50% sword/shield infantry, 20% spearmen, 20% archers and
10% cavalry (integer rounding goes to infantry). Regiments are homogeneous:
archers deploy behind the foot and mounted troops on the flanks, with two-block
cavalry frontage. At 10,000 per side, seven foot regiments deploy 46 files each
(322 front positions); cavalry deploys behind their flanks to fit the staging
ticket. Units use husks with vanilla combat item identities and
`krasnokamen_battle` appearance components: red or blue surcoats, shields and
horse caparisons distinguish the sides. The client needs the authored battle
resources to render these custom models.

`run-battle.sh` requires a new directory, a `tools/dev/pin-release` server
with recorder/telemetry and a client with the headless recorder. `--world`
copies a **stopped** native world including terrain and spawn. Set
`--world-seed <seed>` if its generation seed differs from the battle seed.
Otherwise, omitting `--world` generates a fresh, not necessarily flat world.

```sh
tools/battle/run-battle.sh --pin /absolute/server-pin --client /absolute/krasnokamen-client \
  --client-data /absolute/client-data --cache /absolute/vanilla-cache \
  --world /absolute/stopped-flat-world --run-dir /absolute/new-run \
  --seed 42 --scenario field-10k --duration 180
```

For Java clients, `--resource-pack-url URL --resource-pack-sha1 SHA1`
adds the vanilla `[resource_pack]` offer to the effective server config.
The offer is optional because the headless native recorder declines packs;
Java clients download it from the server URL, not a local resource-pack folder.
`python3 -m tools.harness run java-battle-functional --client java --platform fabric|neoforge`
delegates the graphical scenario to `krasnokamen-loader/tools/battle_scenario.py`.

`--dry-run` prints commands without creating directories or starting processes.
A live run:

1. Verify server pin checksum. Record effective config, commands, provenance and
   logs. Wait for recorder Play, pose and tick marker **before** setup.
2. Publish the console-only `battle roster` atomically. Wait for every soldier
   and horse UUID before combat (900 s post-join deadline). Only then start
   the requested recording duration.
3. Stream dashboard telemetry and normally stop the server after recorder exit.
   With `--completion-timeout SECONDS`, publish `RUN_DIR/completion.ready` and
   wait on a filesystem event for `RUN_DIR/completion.done`. The live scenario
   writes it only after all combat and shield captures succeed, possibly before
   recorder exit. Never pause or stop before completion. Deadline or server
   exit fails the barrier and cleans up owned processes.

The barrier extends live capture only, not the recorded window. No real-time
performance or all-dirty residency claim.

For crash drills, `--crash-handoff` writes `server-pid.json` for the direct
server process. If it is SIGKILLed, the runner stops its recorder and hashes the
stopped original world, backups, WAL archive, log and any pre-cut
census/inventory witnesses, then copies them into `crash-copy/`. Before any
restart, it refuses a copy that differs. `crash-handoff.json` and `result.json`
record both file manifests (relative path, size and SHA-256) and the SHA-256 of
`crash-manifest.json`. Inspect only a derived copy verified against that
manifest, never the primary evidence. Other failures still fail. WAL pruning
remains normal; an event-driven hard-link archive captures immutable published
batches in `crash-copy/wal-archive`. A missed segment or inotify overflow fails the run.
The crash census records each persisted non-player's dimension, UUID and wire
ID; players use dimension, UUID and holder images because reconnect may assign a
new runtime ID. A clean checkpoint alone does not prove a restored live ID:
the frozen recovery gate observes actual spawn packets through a protocol client.
Missing spawn evidence is incomplete, never a match; an observed ID or
dimension mismatch fails the cut.
Restart the original world and server with
`python3 tools/battle/run-battle.py --recover-from-crash /absolute/run-dir`.
This replaces the runner process with the server, using the original config;
its console is on stdin. The crash copy stays untouched. This mode requires a
stopped `--world` or `--arena` fixture and refuses server wrappers and systemd
scopes so the published PID is the server PID.

## Offline 400-tick WAL census

Use a disposable run and pinned server. Set checkpoint cadence longer than
setup plus capture; require no checkpoint in the window.

1. Before warmup start `run-battle.py`'s `WalArchive` on the world's filesystem.
   It hard-links only immutable published `batch-*.bin` files. `--crash-handoff`
   enables it even on clean exit; tick-gated drivers can use it directly.
2. Anchor on acknowledged `Battle started tick=T`. Warm up `T+1..T+200`,
   measure `T+201..T+400`, stop battle at the last tick.
3. Wait for final batch publication, close the archive, require no archive
   errors, then stop the server gracefully. The final checkpoint can empty
   the original journal without invalidating a complete detached archive.

After stop, run the read-only example on that archive (or on a stopped world
or journal that still holds the full range):

```sh
tools/dev/mem-run.sh -m 6G cargo run --release -p mc-world-conversion \
  --example battle_wal_census -- "$RUN/wal-archive" "$((T + 1))" > "$RUN/wal-census.json"
```

It requires one batch per tick, rejects missing/duplicate ticks and malformed
records, and reports exact serialized bytes: `Dimension` owns only wrapper
bytes, newlines are separate, and frame bytes include the fixed WAL header.
Battle list bytes include list syntax; element bytes are the serialized
values only (on-disk escaped widths for a full `Battle` string). Patch
element-pair bytes additionally include the index and pair syntax. Entity
chunk association compares consecutive observed poses from the captured
window, split by dimension and ID. The first observation is not a crossing,
and an association is not proof that the crossing caused the writer.

For baseline and candidate, keep the same staged roster, seed and window
protocol, and retain the pin manifests, tick-boundary/stop evidence, server
logs, archive errors, original batches and both census JSONs. Compare
`measured` only, including `frame_bytes`, `by_variant` and `battle` (an absent
variant has zero records/bytes). Capture exit status separately: output is
emitted only after the native reader and byte accounting agree for all 400
ticks. This is journal attribution, not world replay or battle acceptance.

## Take mode (the recorded shot)

`--take` records a shot, not a measurement ladder:

- **Checkpoints:** set `checkpoint_every_ticks = (duration + 120) * 20` in
  `server.toml`. `--checkpoint-every-ticks N` requires `N > duration * 20`.
  After the final census, force `save-all` and await `Saved the game` before
  `battle start`. This resets the counter so the next periodic capture falls
  after recording (20k ladder: 97–219 ms on the tick thread). Require
  `95c4bc59` or later. Older pins such as `2df71e49` ignore `[data]` cadence
  and default to 1200. `ignoring unknown config key` refuses the take.
- **Phase log:** remove `MC_CORE_PHASE_LOG` even if exported; `--phase-log`
  restores it.
- **Status:** before start request `battle status` per telemetry batch
  (~100 ticks, dashboard long-poll, no timer) for the population barrier.
  Stop polling after it closes. `--status-every N` overrides (0 disables,
  default 100 outside a take).
- **Gaps are recorded, not fatal** (`--allow-marker-gaps`, implied): recorder
  marker gaps and skipped telemetry ticks go into `take.json`. Any gap, a phase
  log, status polling or a checkpoint spike in the window marks the take not
  clean (`take_clean` in `result.json`, reasons in `take.json`).
- **Deterministic staging.** The battle is `battle setup <seed> ...` from
  `--seed` (default 42) on a copied flat world; `take.json` records the seed, the
  setup command and the census (`side1/side2/resident/active/horses/regiments`)
  taken right before start. Entity UUIDs are random per run; the census is the
  comparison between takes.
- **Telemetry.** `telemetry.jsonl` is the E1 per-tick export (see the contract:
  `tick`, `wall_us`, `phase_us`, `host` with `process_rss_bytes` and cgroup
  series, `battle`, `recorders`), written without gaps filled. `take.json`
  summarises the shot window `battle_start+1 .. recorder last_tick`: samples,
  missing ticks, `wall_us` mean/p50/p95/p99/max, TPS from `wall_start_unix_ns`,
  max `process_rss_bytes`, deferred updates.
- `--view-distance N` sets the server and recorder view distance (default 12;
  the staging ticket stays 12 chunks, so more only adds terrain around the
  field). `--server-scope [SLICE]` starts the server in its own transient
  `systemd-run --user --scope` unit (`server-scope.json` records its cgroup), so
  the `cgroup_*` host series is the server alone, not server plus recorder.

Evidence for "no checkpoint in the window" is two independent records.
`server.log` keeps the INFO line `checkpoint committed tick=N` for every
checkpoint even with the phase log off; `take.json` lists them under
`server_checkpoints` (`in_window`, the last one before the window, and the
ticks left until the next periodic one). The telemetry is the second record: a
capture runs inside `owner_post_us` (in the 20k ladder 100.8-247.5 ms there
against a 23.8 ms maximum on every other tick), so ticks of the window with
`owner_post_us >= 50 ms` are listed as `checkpoint_spike_ticks`. The spike
threshold is a heuristic calibrated on that ladder; the log line is exact. Either
one inside the window makes the take not clean.

`--trace X,Z,R` (off by default) is a diagnostic for one spot of the field. Right
after `Battle staged:` the runner sends one `battle trace X Z R` as a probe; a pin
without the command (older than `b31c2540`) fails the run there, before the
roster. From the end of the population barrier until the recorder stops it sends
the command about every `--trace-every` recorded ticks (default 20; the
telemetry long-poll then asks for batches of that many samples instead of 100).
Each reply goes to `trace.jsonl` beside `take.solrec`, paired with the telemetry
tick it was requested after (`requested_after_tick`, `null` for the probe) and
parsed per member: `id`, `side`, `regiment`, `order`, `flags`, `pos`, `to` (the
heading target), plus `more` when the core's 400-member cap cut the list.
The radius must be in (0, 32], the core's bound. A traced take is never clean:
`take.json` lists `battle trace polled after start`.

```sh
tools/battle/run-battle.sh --take --pin ... --client ... --client-data ... --cache ... \
  --world /absolute/stopped-flat-world --run-dir /absolute/new-run \
  --seed 42 --scenario field-10k --duration 180 --server-scope
```

## Dismounted-rider exposure log

A soldier of a regiment riding a sweep plan (`sweep_drives`, `cavalry.rs`) whose
horse is gone is the case the D1 bound counts: before the seat check he took the
plan heading — a displacement in blocks — as a drive in blocks per second and
skated. The client wire cannot see the plan, `active`, `wounded` or `routing`, so
it cannot count that exposure; the core logs it. With the default `info` filter
every battle run writes one line per exposure episode, where an episode is a run
of consecutive battle ticks in which one member passes every other
`sweep_drives` guard (alive, not wounded, not routing, active, untargeted, no
wounded action) and is not seated:

```
INFO mc_core::battle::exposure: Battle exposure: id=1076 tick=5142 ticks=7 motion=5143-5149 plan=chase \
  from=[-12.345,64.000,88.100] to=[-14.100,64.000,87.200] travel=1.985 peak=0.412 excess=0 \
  outcome=targeted
INFO mc_core::battle::exposure: Battle exposure summary: start=5142 episodes=37 bodies=12 \
  member_ticks=214 excess_episodes=0 suppressed=0 capped=false
```

- Evaluate guards before entity motion. Motion publishes at the next marker:
  join wire packets to `motion=FIRST-LAST` (`tick+1..tick+ticks`) without fitting
  an offset. `ticks` is duration, `travel` horizontal displacement, `peak`
  largest horizontal step including the final exposed tick's closing sample.
- `outcome`: `reseated`, `dead`, `wounded`, `routing`, `inactive`, `targeted`,
  `plan_end`, `gone` (left formation), `stopped` (pause, reset, shutdown or
  journal halt with trustworthy final sample), `unsettled` (boundary without
  that sample; incomplete).
- `excess=1` and `excess_episodes` use the exact peak >2 blocks/tick, not the
  rounded printout. This is diagnostic, not a D1 verdict: knockback also moves
  bodies.
- Every started run writes a summary, even at zero episodes. `/tick freeze`
  skips the battle step without closing episodes: `ticks`/`motion` include the
  frozen interval. Limits: 256 episode lines and 64 bodies. Any suppression or
  cap (`suppressed`, `capped`) invalidates a bound. `BattleState::exposure` is
  `serde(skip)`; recovery starts a fresh run identified by `start=`.

`python3 -m tools.harness.battle_exposure --take yaw-1=RUN_DIR --positions yaw-1=POSITIONS.json --fling-json yaw-1=FLING.json`
joins `server.log` with `wire_jitter.py --positions-out`, cross-checks
`fling_analysis.py` dismounts and D1 count, and reports exposed bodies and
intersecting D1 steps (>2 blocks between packets ≤6 ticks apart).

- No records: exit 2. Missing/inconsistent summary, resumed or capped take:
  `INCOMPLETE`. Aggregate gaps across the run; never report zero instead.
- `usable_for_d1` requires every window joinable and fully observed: no missing
  IDs, uncovered tails or `unsettled` closures. One step covers only its interval.
  Require `--recording` with the take's own `take.solrec` to judge whole windows,
  including those without steps. No recording or unseen ID means `unresolved`
  in `coverage_gaps`, unusable for D1.
- `lost`: removal or death during the window; the tail after `coverage_end` is
  unseen. `unresolved`: `teleport_entity` jumps absent from the position stream.
  `observed_zero`: tracked body with no movement packet. Otherwise `covered`.

## Checkpoint observation

`checkpoint-report.py TELEMETRY.jsonl SERVER.log --output REPORT.json` joins the
E1 per-tick telemetry with `MC_CORE_PHASE_LOG=1` checkpoint-capture messages.
It reports tick gaps and capture ticks outside the retained telemetry instead of
inventing samples. The tool does not verify population, movement or dirty
counts; report those from independent observations rather than inferring them.
It also summarizes tick-owner `journal_build_us` and `journal_queue_us` where
present; these are not physical WAL byte counts or background fsync latency.

For the paused-versus-running ladder, add `--paused-ticks 1200
--minimum-battle-ticks 1200 --duration 600` to the runner. The recorder's
duration includes the paused interval; increase it if load slows the server.
The run fails closed if its recorder receipt lacks a continuous marker range or
fewer than the requested running ticks. `phase-boundaries.json` records the
paused sample window, server transition ticks and the last recorded marker.
Pass it to the analyzer as `--boundaries RUN/phase-boundaries.json` to get
sample counts, missing ticks and p50/p95/p99/max for each phase. These are
per-run sampled percentiles, not a population guarantee.

For the 20,000-moving-unit experiment, run the staged battle across at least
two periodic checkpoints with `MC_CORE_PHASE_LOG=1`, retaining the full server
log and exporting telemetry before the 16,384-tick ring wraps. Record the pin,
world, seed, CPU quota, allocator, and `battle status` counts for each side
and resident/active units. Outside take mode the runner requests status about
every 100 recorded ticks (`--status-every`); the report pairs each checkpoint with the nearest sample and shows its
signed tick gap. Nonzero velocity is a snapshot,
not proof that every unit changed position since the preceding checkpoint; a
true all-dirty claim requires actual movement or dirty-set evidence. The ADR
marks position writes dirty, so measured moving units contribute dirty rows.
Report capture duration, telemetry gaps and ordinary ticks alongside the
50 ms budget, and describe the observed population without calling an
unmeasured all-dirty set proven.
The operator-triggered status command scans retained entities and decodes their
owner tags; this is not per-soldier per-tick staging work, and its cost is
included in the sampled tick.
`MC_CORE_PHASE_LOG` also emits per-tick phase logs, so these timings include
diagnostic logging overhead and are not an uninstrumented TPS measurement.

ADR 0020 records 50.8 ms at 10k and 279.2 ms at 100k on a historical setup;
its 20k cost is not measured. If all-dirty capture violates the budget, evaluate
immutable paged copy-on-write snapshots (ADR 0020 option A) or a consistent
multi-tick snapshot with a retained mutation log. Either requires a separate
persistence change proving a single snapshot fence, WAL-first ordering, bounded
nonblocking handoff, tombstones, crash recovery and memory bounds. Merely
spreading reads of mutable rows across ticks is not a consistent checkpoint.
The `~100 ms` figure in the simulation research is an extrapolation, not a
measurement or a promise on the battle host.
