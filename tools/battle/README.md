# Battle staging and capture

The operator command is `battle setup <seed> <field-100|field-1k|field-10k>
[count]`, followed by `battle start`, `battle pause`, `battle status`, or
`battle reset`. The optional count is per side and must be 1–10,000. Presets
are compiled in; scenario files are not read by the tick. Run setup on the
chosen battlefield, flat or natural relief: its centre is the command origin
(the world spawn for console). Battle history is saved with the native entities:
a running battle resumes after restart at its last complete published tick,
including formations, orders, live holds and named spectator bindings.
`battle setup` reports that existing battle instead of resetting it.
Every foot soldier and horse stands on the collision top of its own footprint
as soon as its chunk is resident (before its first physics tick); a slot on a
trunk, a wall, water, a cave opening or a sinkhole (a drop of more than two
blocks beside the footprint) moves to the nearest dry, clear footprint within 8
blocks. Trees, logs and leaves are never ground; soldiers stand under canopies.
`battle start` refuses until all live staged entities occupy loaded,
entity-simulated chunks and every body is grounded (it counts bodies with no
dry ground within 8 blocks: stage elsewhere); the staging ticket covers the bounded
battlefield. Its reply ends with the ground census of the standing bodies,
`ground: bodies=N inside=0 floating=0 wet=0` on a correct staging.
In battle, soldiers and horses keep the formation's horizontal drive over
relief: one-block steps are jumped, slopes walked down, and a drive into a
trunk, a wall of two or more blocks, a step with no room to jump (a canopy
overhead), a drop deeper than two blocks, or a cave mouth or overhang (no
body walks from open sky under a terrain roof, so fugitives never vanish
underground) turns 45 or 90 degrees (on the block grid) toward the
obstacle's nearer reachable end. Advancing, routing and pursuing soldiers
steer alike. The
formation's virtual leader never waits for its soldiers, so a body that is
stuck or falls into a hole anyway does not hold its regiment back. `battle
status` ends with `grounding=` (bodies still awaiting ground) and the last
ten-second stall census: `advancing=` live steady soldiers of regiments whose
leader advanced at least four blocks and are not within six blocks of their
enemy front, `stalled=` those of them that moved less than one block;
`engaged=` counts melee regiments within six blocks of their enemy front.
Ranks and files hold until contact: a staged soldier takes only a fifth of the vanilla
knockback of a hit (`SOLDIER_KNOCKBACK_RESISTANCE`, 0.8), so arrow fire does not scatter a
marching regiment, and a rider dressing his place keeps the leader's pace plus a catch-up that
grows with his distance from it instead of trotting at full speed for a hand's breadth. Pursuers
close on a routed enemy as a block, each keeping his file and his place in the depth (ranks a
block apart), and horses push apart below 1.5 blocks while they close on a foe or ride a plan.
`cargo test -p mc-core --lib battle::ranks_tests::rank_and_heap_table -- --ignored --nocapture`
prints per-100-tick slot error, line wobble and heap shares (`BATTLE_UNITS_PER_SIDE`,
`BATTLE_RANKS_TICKS`; `BATTLE_RANKS_DUMP=<dir>` writes positions at ticks 400/560/800/1400 for a
top-down render).
Battle setup rejects Peaceful: its hostile-mob policy removes even persistent
husks. Switching to Peaceful during a battle therefore ends its armies; ordinary
distance-based natural despawn is disabled. Successful setup sets world rules
`mob_drops`, `mob_griefing` and `spawn_mobs` to false. These changes persist
after reset; restore them explicitly if the world is reused.

The side mix is 50% sword/shield infantry, 20% spearmen, 20% archers and
10% cavalry (integer rounding goes to infantry). Regiments are homogeneous:
archers deploy behind the foot and mounted troops on the flanks, with two-block
cavalry frontage. At 10,000 per side, seven foot regiments deploy 46 files each
(322 front positions); cavalry deploys behind their flanks to fit the staging
ticket. Units use husks with vanilla combat item identities and
`krasnokamen_battle` appearance components: red or blue surcoats, shields and
horse caparisons distinguish the sides. The client needs the authored battle
resources to render these custom models.

`run-battle.sh` creates a new run directory and never overwrites an existing
one. `--world` copies a **stopped** native world, including its spawn and
terrain; without it the server generates a fresh world, not necessarily flat.
Pass `--world-seed <seed>` if the copied world's generation seed differs from
the battle seed.
The server pin comes from `tools/dev/pin-release`; the client must contain the
headless recorder, and the pinned server must contain the recorder/telemetry
slice. Both are required for an actual run. For example:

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

Add `--dry-run` to print the planned command list without starting processes or
creating the run directory. The runner verifies the server pin checksum, writes
the effective config, commands, provenance and logs, starts the headless
recorder and waits for Play, pose and a tick marker **before** setup. It then
requests the console-only `battle roster` of soldier and horse UUIDs, publishes
the roster atomically, and waits until every UUID is observed before combat.
The recorder gets a 900-second post-join roster deadline for large setups;
its requested recording duration starts only after that roster is observed.
It streams dashboard telemetry and normally stops the server after the recorder
exits. With `--completion-timeout SECONDS`, it first publishes
`RUN_DIR/completion.ready` and waits on a filesystem event for
`RUN_DIR/completion.done`. The live scenario creates that file only after all
combat and shield captures succeed (it may complete before the recorder).
Until then neither `battle pause` nor `stop` is sent. A deadline or server exit
fails closed with a completion-barrier error; owned processes are cleaned up.
This extends only the live capture lifecycle, not the recorded take window.
This does not establish real-time performance or all-dirty residency.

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

Use a disposable battle run with a pinned server, a checkpoint cadence longer
than setup plus the capture window, and no checkpoint inside the window.
Start the existing `WalArchive` in `run-battle.py` before warmup, on the same
filesystem as the world. It retains only published `batch-*.bin` files as
immutable hard links. The existing runner enables it with `--crash-handoff`
even on clean exit; a tick-gated driver can use `WalArchive` directly. Use
the acknowledged `Battle started tick=T` as the boundary: warm up on
`T+1` through `T+200`, measure `T+201` through `T+400`, and stop the battle
at the last tick. Wait for the last batch to be published, close the
archive, require no archive errors, and gracefully stop the server. The
final checkpoint can empty the original journal even with a long cadence;
this is expected and does not invalidate a complete detached archive.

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

`--take` records a shot, not a measurement ladder. Everything that costs ticks in
the shot window is off or moved before it:

- **Checkpoint cadence.** `server.toml` gets `checkpoint_every_ticks =
  (duration + 120) * 20` (`--checkpoint-every-ticks N` overrides; a value not
  above `duration * 20` is refused). The server counts ticks since its last
  checkpoint; the runner forces one (`save-all`, waits for `Saved the game`)
  right after the final census and just before `battle start`, which restarts
  that counter outside the window. The next periodic capture is then due after
  the recorder has stopped. A capture is 97-219 ms on the tick thread in the
  20k ladder, so this is the spike the shot must not contain. The server must
  be built from `95c4bc59` or later: older pins (for example `2df71e49`) do not
  map `[data] checkpoint_every_ticks` and run on the default 1200 with only a
  `ignoring unknown config key` warning; the runner refuses a take when it sees
  that warning.
- **Phase log off.** `MC_CORE_PHASE_LOG` is removed from the server environment
  even if the caller exported it (`--phase-log` brings it back).
- **No status polling.** Before start, each telemetry batch (about every 100
  ticks, a long-poll on the dashboard, no timer) requests `battle status` only
  to drive the population barrier. After the barrier closes there is no poll
  (`--status-every N` brings it back, 0 = never; default 100 outside a take).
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

The guards are evaluated in the battle step of tick `tick`, before that tick's entity motion, and the
motion the step causes is published under the next marker; `motion=FIRST-LAST` therefore names the
published ticks the exposed movement belongs to (`tick+1..tick+ticks`), and a wire packet joins the
episode on that window with no offset to fit. `ticks` is the duration, `travel` the horizontal
start-to-end distance, `peak` the largest single-tick horizontal step — the closing sample is taken
when the episode ends, so the movement of the last exposed tick is always inside it. `outcome` is
`reseated`, `dead`, `wounded`, `routing`, `inactive`, `targeted`, `plan_end`, `stopped` (a run
boundary closed it: pause, `battle reset`, shutdown or the journal halt with a trustworthy final
sample), `unsettled` (a boundary closed it without one — the episode is observation-incomplete, never
silently clean) or `gone` (the identity left the formation). `excess=1` and the summary's
`excess_episodes` are the core's own per-tick > 2 blocks signal, computed from the exact peak rather
than the three decimals printed beside it: the server-side analogue of the D1 step, reported but not
the verdict, because knockback moves a body too. A run that started always writes its summary, even
with zero episodes, so a clean take is never indistinguishable from a filtered log; `/tick freeze`
is not a boundary (the battle step is skipped, so an episode spanning a freeze keeps the frozen ticks
in `ticks`/`motion` — the window only widens). One run logs at
most 256 episode lines and 64 distinct bodies; `suppressed` and `capped` in the summary report what
those caps dropped, and a take that reports either is not usable for a bound. Nothing is persisted:
`BattleState::exposure` is `serde(skip)`, so a recovered battle starts a fresh run and its summary's
`start=` names that run.

`python3 -m tools.harness.battle_exposure --take yaw-1=RUN_DIR --positions
yaw-1=POSITIONS.json --fling-json yaw-1=FLING.json` reads the lines out of a take's `server.log`, joins
them with `wire_jitter.py --positions-out`, cross-checks them against `fling_analysis.py`'s real
dismounts and D1 count, and reports the at-risk bodies and the D1 steps (> 2 blocks between two
packets at most 6 ticks apart) whose interval intersects an exposure window. It fails closed: any take with no records exits 2, and a take whose log is missing its summary or
whose summary disagrees with its lines, which resumed or was capped, is `INCOMPLETE`. `usable_for_d1`
additionally needs every counted window joinable — no uncovered wire tail, no episode without a wire
step, no `unsettled` close, no exposure id the wire never carried — and both are aggregated over the
run instead of reading as zero exposure. `--recording` is required for a take whose verdict counts toward D1: a step inside a window
witnesses its own interval only, so a window with no recording (or whose id the recording never saw)
is `unresolved` and the take is UNUSABLE, named in `coverage_gaps`. With `--recording` the take's own
`take.solrec` judges each window over its whole length, steps or not: a window is `lost` when the observer removed the body or
it died inside the window (the tail past `coverage_end` is unobserved), `unresolved` when a
`teleport_entity` for that id falls inside it (the jump is not in the position stream), `observed_zero`
when a tracked body sent no movement packet, and `covered` otherwise. Only windows that are not
fully observed block `usable_for_d1`.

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
