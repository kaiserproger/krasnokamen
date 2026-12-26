# Operating Krasnokamen

Current binary: `krasnokamen` (`mc-edge` over `mc-core`). Related references:

| Topic | Owner |
|---|---|
| Configuration keys and defaults | [`example.toml`](../example.toml) |
| Moving a vanilla or Paper world in, and rolling back | [MIGRATION.md](MIGRATION.md) |
| Plugin package layout, deployment and limits | [PLUGINS.md](PLUGINS.md) |
| Client-side Loader install | [KRASNOKAMEN_LOADER.md](KRASNOKAMEN_LOADER.md) |
| What works and how it was last checked | [STATUS.md](STATUS.md) |

Contents:
[Startup and content](#startup-and-content) ·
[Small hardware](#small-hardware) ·
[Configuration, network and security](#configuration-network-and-security) ·
[Administration](#administration) ·
[World operations and backup](#world-operations-and-backup) ·
[Observability](#observability)

## Startup and content

### Running the server

```sh
krasnokamen --config server.toml
```

`--config` defaults to `server.toml`. For services, `--no-console` disables
stdin. Unknown keys and sections warn and are ignored. No `--check`: startup
validates content, world and plugins before serving. Traces go to stderr
(`RUST_LOG`), command replies to stdout.

`content`, `world`, `backup` and `restore` run offline. Commands opening a
world take an exclusive lease and refuse live worlds.

### Vanilla content cache

Use licensed server bundles and JDK 25 (`JAVA`/`JAVAC` overrides); no Minecraft
data ships here. **26.3** supplies protocol identities, client registries and
per-state light, mining, explosion and map-colour reports. **26.1.2** supplies
the supported gameplay JSON: worldgen, loot, recipes, advancements, tags and structures.

```sh
krasnokamen content import --version 26.3 --download --cache /path/to/cache
# or from jars you already have:
krasnokamen content import --from /path/to/26.3/server.jar \
  --gameplay-from /path/to/26.1.2/server.jar --cache /path/to/cache
krasnokamen content verify --cache /path/to/cache
```

- `--version` selects canonical 26.3. Import also installs both older endpoints
  and adjacent mappings. Missing bundles download with size/SHA-1 checks.
  Do not combine `--download` with `--from` or `--gameplay-from`.
- Registry capture uses disposable vanilla worlds for Configuration only.
  Reimport if 26.3 console/RCON English `assets/minecraft/lang/en_us.json` is missing.
- Each cache or step publishes atomically after validation. A failed artifact
  keeps its old copy; any required failure fails import. Offline `verify`
  checks canonical gameplay content only.
- First start without a cache imports before opening a world or listener.
  Existing caches are reused offline. A broken canonical cache requires reimport.

Selection order: `[data].vanilla_data_dir`, `KRASNOKAMEN_CONTENT_CACHE`,
`$XDG_DATA_HOME/krasnokamen/content/26.3` (otherwise
`~/.local/share/krasnokamen/content/26.3`), then `data/vanilla` in the working
directory and checkout ancestors. An explicit invalid override fails without
silently choosing another source. `--cache` affects only that offline command.

### Client protocol compatibility

Krasnokamen serves **every Minecraft Java release from 26.1.2 through 26.3**:

| Client release | Protocol |
|---|---|
| 26.1.2 | 775 |
| 26.2 | 776 |
| 26.3 (canonical) | 777 |

`content import --download` and a fresh first start install the entire window;
no cache from an earlier installation is needed. With a canonical cache at
`.../content/26.3`, endpoint caches live at `.../content/26.1.2` and
`.../content/26.2`; independent mapping snapshots live at
`.../content/steps/776-775` and `.../content/steps/777-776`. For an arbitrary
explicit canonical path `/path/cache`, companions are `/path/cache-26.1.2`,
`/path/cache-26.2`, and `/path/cache-steps/<pair>`.

Startup loads every available profile and logs its release/protocol. A missing
or unusable **endpoint** cache disables only that client version. A missing
**step** snapshot disables all client routes crossing it, naming that pair in
the log; there is no direct nonadjacent bypass. Canonical clients are unaffected.
Rerun `content import --download` with the same canonical `--cache` to repair
missing artifacts. Valid older steps are retained across a re-import or bump.

Status advertises each available client's own release/protocol. Unsupported or
disabled Login versions receive vanilla's `multiplayer.disconnect.incompatible`;
unsupported Status requests advertise canonical so the list marks them incompatible.
A bump adds a step and retains every older release
([ADR 0015](decisions/0015-multiversion-protocol-translation.md)).

Each profile sends its own registries, tags and known pack. Missing features
use the nearest representation: for example, cinnabar is granite for 26.1.2
but remains cinnabar for 26.2. Dynamic registries and `item_model` with a
server resource pack may provide client-accepted data; blocks, entities and
mechanics cannot be added by datapacks. Unknown/malformed payloads fail closed.
This is protocol compatibility, not identical rendering or mechanics.

## Small hardware

[Weak-hardware measurements](performance/BENCHMARKS.md#weak-hw-the-6-vps-shape)
are workload-specific, not minimum requirements. Dedicated CPU and memory limits
exclude the graphical client; singleplayer includes it. `explore-3` means three
exploring players, not twenty.

**Reliable tick → network queue:** `[data] outbox_queue_bytes` defaults to
256 MiB. Inspect the byte count in the warning (once per 8 MiB crossing)
before raising it. Dashboard `reliable_drops` tracks individual connection
queues instead.

The tick never waits. If a batch cannot fit or none drains for 10 s, halt
without publishing or checkpointing. Kick clients with the reason where
possible, flush the journal and exit. A wedged edge triggers a 60 s OS watchdog.
Restart [replays retained WAL](architecture/persistence.md#hazards-and-defense-layers).

### Singleplayer with software Vulkan

On 2026-11-07, fresh seed 42, installed 26.3 content, 1280×720 Low preset,
Vulkan lavapipe, and client plus server sharing four logical CPUs (`0-3`) and
an 8 GiB cgroup cap:

| Quiet release run | Play → usable world | Play → observed look input | Combined peak |
|---|---:|---:|---:|
| RC5 defaults, near 8 / far 1024 | 17.87 s | 18.17 s | 2.87 GiB |
| Automatic software-adapter defaults, near 4 / far 256 | 11.38 s | 11.52 s | 2.37 GiB |

Receipts under `.analysis/validation/`:
`20261107T125724-native-sp-weak-hardware-1ev8zgzc/result.json` and
`20261107T125848-native-sp-weak-hardware-jd4y97cu/result.json`.
Each has `singleplayer/scenario.json` with the actual-window readiness,
ordinary-input observation, process RSS and cgroup peak. Both runs closed the
loading overlay before control was measured. These are startup measurements;
the captured 124 ms candidate frame interval is not a sustained-FPS result.
They exclude first-time content installation and do not establish a physical
laptop's minimum RAM or integrated-GPU performance.

Software adapters use the existing background CPU far-terrain generator,
instead of placing software compute on the frame queue. An unconfigured
software adapter uses near distance 4 and far distance 256. Explicit valid
saved settings win; changing another option does not persist the automatically
selected distances as user choices. Hardware-adapter defaults are unchanged.

The choices were also measured one at a time in the same diagnostic `-p`
lane (four logical CPUs `8-11`, shared 8 GiB, lavapipe, same fresh world and
display settings). Each step retains the preceding step:

| Step | Play → usable world | Play → observed look input |
|---|---:|---:|
| RC5, software GPU far generation, near 8 / far 1024 | 27.80 s | 29.10 s |
| Route software far generation to the CPU | 18.81 s | 19.30 s |
| Then far 1024 → 256 | 17.18 s | 17.42 s |
| Then near 8 → 4 | 14.77 s | 14.99 s |

Diagnostic receipts under `.analysis/validation/`, each ending in
`/singleplayer/scenario.json`:
`20261107T121704-native-sp-weak-hardware-zzxm8lss`,
`20261107T122303-native-sp-weak-hardware-ahrtobcc`,
`20261107T122448-native-sp-weak-hardware-lm6cmhn2`, and
`20261107T122606-native-sp-weak-hardware-cn16cmcw`.
These single profiled samples select useful defaults; they are not quiet-lane
publication numbers or a statistical guarantee. The separate quiet pair above
measures the combined automatic policy with no saved-settings override.

Singleplayer startup listens for the local server's actual progress,
Listening, failure and process-exit events. Slow startup is not failure merely
because 180 seconds elapsed. The loading screen publishes each changed
startup status; Cancel remains available. World-entry readiness still requires
the normal terrain/light and GPU-completion fences, not an elapsed-time bypass.

## Configuration, network and security

### Supported configuration

[`example.toml`](../example.toml) documents every section and its starter
values: `[server]`, `[network]`, `[auth]`, `[proxy]`, `[dashboard]`,
`[recorder]`, `[properties]`, `[rcon]`, `[query]`, `[resource_pack]`,
`[anti_xray]`, `[lod]`, `[distant_horizons]`, `[mob_griefing]`, `[anti_cheat]`,
`[plugins]`, `[data]`, `[voice]` and `[computer]`. Keys it omits:

```toml
[server]
max_players = 20                 # concurrent Play sessions
enable_command_block = false     # command-block execution gate
# whitelist = true               # initial enforcement, see access control
[data]
# backup_dir = "/srv/krasnokamen/backups"   # console `backup` destination
# journal_fsync_every_batches = 10  # 1..=1200 published ticks between
#                                    # directory fsyncs; power loss can drop
#                                    # up to this many (see "What a crash can lose")
# outbox_queue_bytes = 268435456  # tick→edge reliable backlog cap (256 MiB)
[block_log]                      # history behind /co
enabled = true
retention_days = 30              # 0 keeps records until max_records
max_records = 200000             # per dimension; oldest go first
[dashboard]
# metrics_bearer_token = "..."   # protects /metrics only
[recorder]
# world_queue_bytes = 16777216   # a recorder's world-queue byte bound
# allow_remote = false           # true: recorder mode from any address or proxy
[msmp]                           # see "Minecraft Server Management Protocol"
enabled = false
bind_address = "127.0.0.1"
port = 25585
bearer_token = ""
allow_remote = false
```

Missing sections use **built-in defaults**, not starter values: loopback TCP
25565, `world`, seed 0, view 8, simulation 6, 20 players, **offline auth**.
Set values explicitly. World, content and plugin paths are relative to the
process working directory. Access lists live beside the TOML.

`crates/mc-edge/src/config.rs` lists supported keys. No `[admin]`, `[simulation]`,
`[autoscale]`, `[chunk_pipeline]`, worldgen-mode or per-package grants/roster/reload.

**Restrict the TOML to the service user.** Debug output redacts `proxy.secret`,
`msmp.bearer_token`, `dashboard.metrics_bearer_token` and `rcon.password`.
On Unix, any group/other permission bit with these secrets warns at startup:

```sh
chown krasnokamen: server.toml
chmod 600 server.toml
```

- `view_distance`: live minimum of client request and server cap, floor two
  chunks. Residency combines views, simulation radius and margin. Tickets and
  dirty pins can retain extra unsent chunks.
- `[network] chunks_per_tick_per_player`: 1–64, default 16 chunk packets per
  published tick. Client batch acknowledgements may lower it. Raise with spare
  CPU/bandwidth for faster loading; lower to smooth simultaneous joins.
- `pause_when_empty_seconds` (`pause-when-empty-seconds`): after this long
  empty, checkpoint once and pause simulation including weather, daylight,
  mobs, random ticks and redstone. Network, console and saves continue. First
  join resumes; ≤0 disables.
- Native singleplayer `krasnokamen_pause on|off`: menu pause requires a
  level-four operator alone online. Join or disconnect resumes. Unlike
  `/tick freeze`, world tick numbers stop.
- `spawn_protection`: square radius around Overworld spawn (default 16).
  Operators bypass; zero or empty `ops.json` disables.
- `[server].overworld_monster_cap`: base limit for naturally appearing
  Overworld monsters, 1–70 (default 70). The shared limit is the base times
  the number of eligible active chunks divided by 289, rounded down. At 48,
  six chunks allow none, seven allow one and a full 17×17 area allows 48.
  Overlapping areas count once. Each nearby player also has the base limit.
  Lowering it does not remove existing mobs or change normal despawning.
  Other mob categories, other dimensions, commands and spawners are unchanged.
- `[mob_griefing]` can only narrow `mobGriefing`. Disabling blast block damage
  retains entity damage and client events. These switches are not gamerules.
- `/gamerule randomTickSpeed` (`random_tick_speed`): `0..2147483647` draws per
  eligible active section per simulated tick. WAL/checkpoints preserve the
  exact value. Zero stops random ticks; high rates can stall the server.
- `worldgen_gpu = true` requires `--features gpu` and hardware; otherwise
  startup logs the reason and uses CPU.

### Finite liquids

The local candidate runs [finite water](../DECISIONS.md#residency-and-simulation)
throughout a **new** world. Do not use it to open a previous store. See the
[storage boundary](architecture/persistence.md#finite-liquids).

- In Survival a bucket transfers 1,000 litres. A pour needs room for all of
  it; a scoop needs that much accessible water. A thin flow is not a full
  bucket. Both `water_source_conversion` and `lava_source_conversion` stay
  false; enabling either rule is refused, including by its legacy name.
- A paced tick can process more pending liquid updates when recent ticks
  have time to spare. Worlds share the extra time. Slow ticks cut the extra
  work first. Paused steps and tick sprints use the base allowance. Pending
  updates keep their deadlines and order, but a transfer can happen sooner
  under light load. Large backlogs can still grow.
- Plant kelp in a full cell. An existing tip can grow into flowing or falling
  water, naturally or with bone meal. The segment holds exactly that water
  until broken; it cannot also supply a bucket or irrigate soil.
- Rain draws from the atmosphere. Roofs catch it before the ground does.
  Evaporation returns water as vapour after 1,200 simulation steps. Irrigation
  spends water. Outside simulation, flow, irrigation and evaporation pause;
  a registered catchment receives its paid rain once on return. The rates
  and starting atmospheric reserve are provisional.
- From the console or as an operator (level 2 or higher), use `/hydro` for
  the dimension balance and work queue or `/hydro x y z` to inspect a cell
  without loading it. Amounts ending in `_q` use 48 units per litre. Visible
  block levels alone omit fractions below a layer.

### Test-only settlement acceleration

For explicitly accelerated diagnostics only, `[test_acceleration]` accepts
`gathering_yield`, `construction_speed`, `birth_chance` and `migration_rate`.
Each defaults to `1.0` and must be finite and greater than zero. Every core
startup prints all four values on stderr, even when the section is absent and
whatever `RUST_LOG` filters:

```text
test_acceleration gathering_yield=1 construction_speed=1 birth_chance=1 migration_rate=1
```

- `gathering_yield`: scales crops, seeds, mining and lumber, not crafting.
  Full output must fit carry.
- `construction_speed`: scales one-cell advances per admission. Every cell
  checks reach, materials and admission. Fetching and advancing stay separate.
- Both round deterministically: whole units plus a draw for the fraction,
  including values below one.
- `birth_chance`: divides courtship and parent cooldown, rounded up to at least
  one tick. No change to food, beds, pairing or maturation.
- `migration_rate`: configures migration policy; does not create migrants.

Report all four with accelerated results. **Not normal-rate acceptance.**
For culture-spread acceptance set all to `1.0` and extend observation.

### Network bind and port

`network.bind_address:port`: `127.0.0.1` is local; `0.0.0.0` listens on all
IPv4 interfaces. Configure TCP firewall/NAT separately. **Offline names,
including operators, can be impersonated.** Use trusted players only, or
authenticate with `auth.online_mode = true` or Velocity.

Offline non-loopback with `proxy.mode = "none"` and no plugin login gate
(`auth.require_plugin_login` or an auth-capable package) warns with the bind
address. It does **not** prevent startup.

| Admission control | Behavior |
|---|---|
| `connection_throttle_ms`, `max_connections_per_ip` | Minimum gap and concurrent limit per address; both default `0` (off). Refuse before handshake. |
| `max_pre_play_connections` | Global until Play. `0` derives `max_players * 2 + 64`. Excess closes before handshake; `cap`/`live` logged at most once/s. Bounds memory across many addresses (up to 1 MiB decoded input per socket), not total time. |
| `max_pre_play_connections_per_ip` | Direct socket IP only; default `8`, `0` off. Raise for shared NAT/load tests. Ignored behind Velocity. Established players do not count toward either pre-Play cap. |
| Listener failure | Skip aborted/reset pending connections. Descriptor or socket buffer exhaustion with open sessions warns and pauses admission until one ends. Without sessions, or for other errors, stop the server. |

Handshake, Status and Login share 30 s. Every pre-Play packet read has 10 s.
Configuration is outside the shared deadline: ≤96 packets and 512 KiB decoded,
then 10 s for core Join and a 5 s join-write stall limit. A slow client can
hold a slot for minutes. In Play, keepalives run every 15 s; a missing matching
echo disconnects after 30 s.

#### Velocity proxies and transfers

```toml
[server]
accepts_transfers = false
[proxy]
mode = "velocity"  # or "none"
secret = "..."     # the proxy's forwarding.secret
```

Use `auth.online_mode = false` and a nonempty `secret` or configuration fails.
Velocity authenticates. **Bind privately; expose only the proxy.** The hostname
is not identity. Modern forwarding verifies one `velocity:player_info` answer
by HMAC-SHA256 and adopts UUID, name, skin and real address for access lists,
`/ban-ip` and dashboard. Direct joins, wrong secrets, name mismatches and
unknown versions disconnect during Login.

`/transfer <hostname> [port] [players]` (level 3) sends the vanilla Transfer
packet (default port 25565). Incoming transfers are refused with
`multiplayer.disconnect.transfers_disabled` unless `accepts_transfers = true`.

### Packet and movement anti-cheat

Play packet ids in the implemented prefix (`0x00`–`0x44`) each have a token
bucket; all other ids share one overflow bucket, so an unknown id cannot renew a
burst or grow limiter storage (at most 70 buckets per connection). Defaults:
500 packets per second, burst 1000; an exceeded bucket disconnects with a clear
message. Set either packet value to `0` only when an upstream boundary owns this
protection.

Survival players who repeatedly report an unsupported position without
descending are corrected after `max_airtime_ticks` (default 80) and then
disconnected with "Flying is not enabled on this server". Creative/spectator
flight, elytra, levitation, slow falling, water, climbables, vehicles, upward
knockback and slime blocks reset or bypass the check. `0` disables it; do that
only when another authoritative movement check replaces it.

### Anti-xray

`[anti_xray] overworld` / `nether` (both default true; the End has no ores).
Engine mode 1 (Paper style): an ore whose six neighbours are all opaque solid
blocks is sent as the surrounding rock (`stone`, `deepslate`, `netherrack`); an
ore touching air, fluid, glass or another non-opaque block is sent as it is.
Exposing a hidden ore (mining) sends its real state at once. It hides ores only
from a client reading chunk data: cave- and tunnel-exposed ores stay visible, as
in vanilla, and chunks next to an unloaded chunk are not hidden on that side.

### Far terrain (LOD)

`[lod]` serves **native clients only**. Tiles contain 16×16 samples spaced
2–64 blocks. Stored columns use last saved `MOTION_BLOCKING`-style tops
(collision, water or lava; skip flowers, grass and thin snow). Later edits
are invisible. Unstored columns use the server's cave-free router; cost grows
with fresh area. `workers` limits CPU. Drop requests beyond `max_distance`,
`max_inflight_tiles` per connection or queue capacity; clients retry.

**Treat `share_terrain_keys = true` as publishing the world seed.** Clients
receive a compiled program for GPU generation of unstored terrain. Neither
seed is sent directly, but positional-seed noise uses a reversible,
non-cryptographic generator. Seed recovery has not been ruled out.

### Horizon far terrain

`[horizon_lod]` is off by default. When enabled, the server offers Horizon
protocol 1 during configuration; vanilla ignores the unknown payload.
`distance_chunks` is in 1–1024 chunks, and sampling shares `[lod].workers`.
Only stored overworld columns are served. A tile with any unstored column is
refused whole and Horizon retries it every 2 seconds. An offered Horizon client
draws only server tiles within `distance_chunks`, not its own server-terrain
cache or BlueMap. Enable this only after pregenerating approximately that
distance around the play area using [`world pregenerate`](#offline-chunk-pregeneration).
Stored terrain can help recover the world seed. Surface samples use the last
stored image and extend the top block down to overworld min Y; actual subsurface
layers and water depth are unavailable. Lighting is a fixed presentation value.

### Distant Horizons

`[distant_horizons]` serves Java Play `distant_horizons:msg` protocol **16**,
`radius_chunks` 1–128. Separate from native `[lod]`; non-DH clients receive
no such service. Initial endpoint: 26.1.2/DH 3.3.3. 26.2/DH 3.3.3 and
26.3/DH 3.3.4 need matching presentation profiles. Wire agreement is not
[client acceptance](STATUS.md#feature-areas).

- Stop and [pregenerate](#offline-chunk-pregeneration) the initial radius in
  blocks plus boundary/light halo. Start normally; blobs build on demand.
- The shared `[lod]` worker samples resident, committed unflushed, then stored
  chunks off-tick without residency or native writes. Generate never-stored
  coverage normally. Corrupt data fails; never substitute generated terrain or air.
- Use authoritative position, dimension, border and vanilla anti-xray.
  Send no seed, density program, noise tables or terrain keys.
- Per player: 2 requests/s, 2 outstanding sections, 4 MiB pending DTOs,
  500 KB/s. Global: 8 pending sections, 64 MiB encoded cache, 2000 KB/s.
  Alternate dirty edits (8192 leaves) with requests to preserve initial sync.

Known client limitation: DH 3.3.3 may not propagate material-only block swaps
(unchanged geometry) to parent LODs, so the live-edit gate changes geometry and
material together; no synthetic version bits are sent to work around it. The
graphical gate is `python3 -m tools.harness run dh-gate --platform fabric|neoforge`;
its prerequisites, pinned artifacts and evidence rules are in
[`tools/harness/dh-artifacts.json`](../tools/harness/dh-artifacts.json) and
[real-client gates](development/real-client-gates.md).

### RCON and UDP Query

Both default off. Bind failures refuse startup.

- `[rcon] enabled = true`: nonempty `password`, independent `bind_address`
  (loopback), `port` 25575. **Plaintext password and level-four commands:**
  trusted network or SSH tunnel only, never public. `--no-console` disables
  stdin, not RCON. Commands serialize with stdin and other clients. Console-only
  `backup` reports admission and logs completion; deferred plugin feedback is
  not a receipt. Requests and reply frames ≤4096 bytes; 16 clients, 30 s I/O stall.
- `[query] enabled = true`: GameSpy4 UDP on `network.bind_address`, `query.port`
  25565, separate from TCP. Basic: MOTD, map, counts and address. Full adds
  version and **player roster**, cached 5 s. Session challenges expire in 60 s;
  128 requests/s.

### Server-offered vanilla resource packs

`[resource_pack]`: `url` (HTTP(S) only; empty disables), optional `sha1` (40 hex
digits), `required` (default false), `prompt` (a JSON text-component string) and
optional `id` (UUID, derived from the URL when absent). The client downloads the
ZIP, so serve it from a client-reachable URL.

The edge offers the pack during Configuration and waits for the matching
terminal client status before Finish Configuration; accept/download progress is
not enough. For a required pack, decline, invalid URL, download/reload failure
or discard disconnects the client; optional failures still join. Unknown pack ids
and malformed statuses refuse the connection. Negotiation is bounded to 120
seconds and 32 packets. Required-pack policy trusts the client's acknowledgement,
not a proof of rendered assets, and is independent of Loader bundle negotiation.

### Authentication and chat

- Chat is **unsigned system chat** (`enforces_secure_chat = false`). Signed
  command and chat-session metadata is bounded and decoded, but signatures and
  certificates are not verified: online login authenticates the connection's
  identity, not each message.
- With an auth-capable plugin (for example `krasnokamen-auth`) or
  `[auth] require_plugin_login = true`, a pending session gets an empty,
  temporary presentation at a fresh spawn rather than the saved inventory,
  vitals, position or operator advertisement; the saved record stays untouched
  until the plugin unlocks that exact session. Pending sessions cannot trigger
  pressure plates, travel dimensions or ask for LOD terrain, and are excluded
  from persistence and the authenticated roster. Deployment details are in
  [plugin operations](plugins/OPERATIONS.md#operator-deployment).
- Chat and native communication commands share a per-sender spam counter: 20
  points per input, one removed per tick, disconnect at 200 (vanilla's
  threshold). Operators share it; console commands are not charged.
- Player capacity is reserved atomically after Configuration and rechecked with
  the access lists before Join.

### Importing `server.properties`

**Explicit TOML leaf → supported property → built-in default.** Startup reads
but never rewrites `server.properties` beside `--config`. Override with
`[properties] file = "migration/server.properties"` relative to TOML; an
explicit missing file fails. Java `Properties` rules apply: Latin-1, comments,
`=`/`:`/whitespace, continuations, `\uXXXX`, last duplicate wins.
Unsupported keys warn by name only; invalid supported values fail startup.

Check the [mapping](MIGRATION.md#serverproperties-mapping). Empty `server-ip`
means `0.0.0.0`. Text seeds use Java UTF-16 hashing; empty uses the default,
not randomness. `level-name` does not import Anvil: [convert offline](MIGRATION.md).
`gamemode` has no TOML key. New players use world default (`level.dat` `GameType`
after conversion, changed by `/defaultgamemode`).

## Administration

### Server console and access control

Stdin runs at level four, with or without `/`. No player or inventory:
relative coordinates and nearest selectors use world spawn. Name an executor
where needed. English feedback goes to stdout and RCON. Try `help`, `list`,
`op`, `deop`, `save-all`, [hot `backup`](#hot-backup-of-a-running-server) and `stop`.

**Shutdown:** `stop` or SIGINT/SIGTERM requests a final durable checkpoint.
Allow minutes for large dirty sets. A second signal during shutdown logs and
exits `130` without that checkpoint. Use only for a stuck stop: restart replays
the retained WAL and may roll back acknowledged work beyond the last durable batch.

Beside the TOML, use vanilla `ops.json`, `banned-players.json`, `banned-ips.json`
(temporary bans use `expires`) and `whitelist.json` unchanged, plus native
`muted-players.json`.

- `/whitelist on|off|add|remove|list|reload` and `/banlist players|ips` need
  level 3. Enforcement persists in `whitelist.enabled` (`true`/`false`) beside
  the list; `[server] whitelist` (or imported `white-list`) initializes it only
  when that file is absent, so a restart keeps console changes. Malformed state
  refuses startup rather than disabling admission. Bans win; operators bypass
  the whitelist as in vanilla, and the player cap only with `bypassesPlayerLimit`
  in `ops.json`. `reload` re-reads a hand-edited list; `add` resolves a live or
  already-known player, or an offline-mode name.
- `/op`, `/deop`, `/whitelist add` and `/whitelist remove` also resolve online
  player selectors. Balanced selector arguments preserve quoted spaces, for
  example `@a[name=!"Nobody Here"]`; they are not split at the inner space.
- `/kick`, `/ban` and `/pardon` accept selectors such as `@a`, which resolve only
  online players; literal profile names can also target known offline players
  (or offline-mode names). `/ban-ip` takes an IPv4 address or an online player
  name; `/pardon-ip` takes only an IPv4 address. `/ban` adds one optional token
  to vanilla's order: a duration (`30m`, `2h30m`, `1d`, `1w`); anything that does
  not parse as a duration is the first word of the reason.
- `/mute <player> [duration] [reason]` and `/unmute` stop ordinary chat and the
  native communication commands (`/me`, `/msg`, `/reply`, `/tell`, `/w`,
  `/teammsg`, `/tm`, `/say`, `/tellraw`, `/title`); other rights are unchanged.
  `/warn <player> [reason]` sends one private line and keeps no record.
- Selectors support type filters on `@s`, several score objectives in one
  `scores={...}`, repeated positive or negated NBT filters and empty `tag=` /
  `tag=!` tests; `/tag` updates the same retained entity data.

### Minecraft Server Management Protocol

Krasnokamen exposes the vanilla 26.1.2 management-protocol subset as JSON-RPC 2.0
over a Bearer-authenticated WebSocket (`rpc.discover`, player list/kick,
allowlist, bans, operators, status, save, stop and system messages). It is off by
default and refuses startup without a `bearer_token` (see the `[msmp]` keys
above). The endpoint is plaintext: keep it on loopback, or terminate TLS at an
authenticated reverse proxy; `allow_remote` is required for non-loopback binds.

### Announcements, tick control and `/locate`

- `/tellraw`, `/title` and `/bossbar` (level 2) use vanilla syntax with SNBT
  components; `nbt` components are refused and targets may be in any dimension.
  Custom boss bars are one global registry, saved through the tick WAL and the
  checkpoint; vanilla's `custom_boss_events.dat` export is not wired.
- `/tick query|rate <1-10000>|freeze|unfreeze|step|sprint` (level 3). `freeze`
  holds the autonomous world (entities, random and scheduled block updates,
  redstone, fluids, spawning, weather, daylight) while players still move, build
  and chat. The WAL tick number keeps advancing, so absolute-tick deadlines fire
  on `unfreeze`. Rate, freeze and sprint state is never saved, but the game age
  (`/time query gametime`) survives a restart: a world restarted while frozen keeps
  the age it was frozen at.
- `/locate structure|biome|poi` (level 2) runs on a worker thread and never
  blocks the tick; a request is refused while two are pending or eight queued.
  Structure searches walk up to 100 placement-grid rings, scaling each grid by
  its own spacing rather than treating rings as chunks. Fixed stronghold
  candidates are searched independently of that radius. At each candidate,
  saved native or imported start metadata overrides generation, including
  covered empty chunks; uncovered candidates are planned without generating
  chunks. Exploration-map `search_radius` also counts placement rings.
  Biomes are searched out to 6400 blocks and POIs within 256 blocks of loaded
  chunks. Corrupt or unsupported start metadata fails closed.

### Datapacks and command blocks

Load directories or ZIPs from `<world_dir>/datapacks/`. Require root
`pack.mcmeta` with a `pack` object. ZIP limit: 16 MiB, 16384 entries.
Default order is by directory name; later resources win. Symlinks, escaping
ZIP paths and unsupported kinds invalidate the whole pack. No partial loads.
Selection determines whether this blocks startup (below).

Supported resources (singular 26.1.2 directory names):

- `data/<ns>/function/<path>.mcfunction`: native commands, blank lines and `#`
  comments; macros and a leading `/` are refused.
- `data/<ns>/tags/function/<path>.json`: `values`, nested `#tag`, optional
  `{ "id": "...", "required": false }` entries and `replace`. `minecraft:load`
  runs on installation/reload; `minecraft:tick` every simulation tick. Cycles and
  excessive expansion are rejected.
- `data/<ns>/recipe/<path>.json`: serializers the native recipe parser already
  supports; an existing id is replaced in place, new ids are appended.
- `data/<ns>/loot_table/blocks/<block>.json`: plain `minecraft:block` tables with
  one `minecraft:item` entry per pool, supported roll counts and
  `minecraft:set_count`; an empty table suppresses drops. Other conditions,
  entry types and loot domains are refused.
- `data/<ns>/worldgen/{structure_set,structure,template_pool,processor_list}/<path>.json`,
  `data/<ns>/structure/<path>.nbt` (binary, directory or ZIP), and
  `data/<ns>/tags/worldgen/biome/<path>.json`: experimental selected jigsaw
  inputs. Any other worldgen refuses the pack as described above.
  Biome tags merge by pack priority with `replace` and required/optional nested
  references. The selected tree overlays vanilla at its actual priority.

**Level 2:**

- `/function <id|#tag>`, `/schedule function <id|#tag> <time> [append|replace]`,
  `/schedule clear <id|#tag>`. Delays must be positive (ticks or `t`/`s`/`d`).
  Schedules persist. Schedules and load/tick tags use the Overworld source;
  invoked functions keep the source dimension.
- `/reload`, `/datapack list [available|enabled]`, `/datapack enable <pack> [first|last|before <pack>|after <pack>]`,
  `/datapack disable <pack>`. `list` scans disk on a worker without reload.
  Links are clickable and Shift-click insertable. Hover shows title/description
  or a broken selected pack's error. `file/<name>` denotes world packs.
  Disabling an unselected on-disk pack returns "not enabled".

**Level 4:** `/datapack create <id> <description>` writes a disabled directory
with `data/` and `pack.mcmeta` (JSON text description).

**Selection and reload:**

- Restore saved selection before spawn search, generation or replay chunk
  reads. Unknown/corrupt selection refuses open. Missing files for a whole
  pack drop that pack with a warning. An existing **selected** pack that
  no longer loads blocks startup and `/reload`; name the pack and resource.
- Discover new packs on startup and `/reload`, never by enabling another.
  Skip and warn on stray files and invalid **new** packs (including corrupt
  ZIP, bad metadata/filter, unsupported resources, failed worldgen preparation
  or replay baseline mismatch). Even a refused live enable cannot make an
  unselected pack block startup. No vanilla `--safeMode`.
- Log all warnings, naming skipped packs again on each reload. Chat shows
  the first three and a count of the rest.
- Compile off-tick. Concurrent `enable`, `disable` or `reload` returns
  "Datapack reload already in progress". Reject a failed candidate or unencodable
  recipe atomically, retaining old packs, selection and registry.
- At a tick boundary swap functions and tags and rebuild recipes, block loot
  and predicates from startup content plus enabled packs. Update every world,
  resend recipe lists/books and recompute open crafting outputs without
  changing inputs or cursor. `pack.mcmeta` `filter` entries under `block`
  use optional `namespace` and `path` patterns to hide lower resources,
  including vanilla. Private staging is bounded and removed after compilation;
  vanilla alone needs none. Never modify the shared cache.

**Worldgen changes require restart.** Live `enable`/`disable` or selected
pack `/reload` changing worldgen fail atomically. Gameplay-only and identical
worldgen reloads work. On `/reload`, skip new worldgen changes with "restart
the server to apply the selected inputs"; reconsider at startup.

Reject `dimension`, `dimension_type`, unlisted worldgen domains, structure
types and `tags/worldgen` kinds, including Moog `msl_pieces_spawn_counts` and
`msl_pieces_spawn_counts_additions`. Report the pack, first eight offending
paths and remaining count (`DATAPACK-WORLDGEN-OVERRIDES`).

Startup records effective input SHA-256. Pack, priority or cache changes log
old/new identities and sources, invalidate the terrain epoch and affect
**new chunks only**. Fresh worlds and pregeneration persist identity at first
checkpoint. Older worlds without it adopt in memory until the next positive-tick
checkpoint; a crash repeats adoption. Removed structures retain saved starts,
inactive for generation and locate. Loading logs once per missing ID with likely
pack. Restoring it reactivates starts; no scan or deletion.

`/debug start|stop|function <id|#tag>` (level 3) follow vanilla: `start` and `stop`
report the elapsed seconds, ticks and ticks per second; `function` runs the
function (or every function of a tag) on the calling tick and writes the trace
`debug/debug-trace-<yyyy-MM-dd_HH.mm.ss>.txt` (UTC; vanilla uses the host's zone) in the
server directory, beside the world folder (`[C]` command, `[R]` result,
`[F]` function, `[E]` error, `[M]` message); `[M]` lines are what the command
source is sent, not text that commands deliver to players (`/tellraw`, `/say`,
`/msg`). `/debug give`/`menu` keep their Krasnokamen fixture grammar.

`@e[predicate=<id>]` selects by a datapack loot predicate
(`data/<ns>/predicate/<path>.json`) evaluated with the candidate as `this`;
`entity_properties`, `inverted`, `all_of`, `any_of`, `random_chance`,
`time_check`, `weather_check`, `entity_scores`, `location_check` and
`block_state_property` (both read the candidate's location) are evaluated.
`match_tool` is accepted at load, but a selector has no tool to test, so it
sees nothing. A pack carrying any other condition, or a field these do not
read, is refused at load.

Execution is bounded: each root command or function invocation gets its own
`minecraft:max_command_sequence_length` budget shared by nested functions and
`execute` branches; `minecraft:max_command_forks` bounds the contexts one
modifier stage produces; recursion uses an explicit stack with a 64-frame bound
across dimension dispatch; at most 65536 due schedules run per tick; pack
compilation is limited to 16 MiB of text, 16384 entries and 32 nesting levels.
Excess work aborts with feedback. Nothing reads the filesystem on the tick path.

Command-block execution is off unless `[server] enable_command_block = true`;
then impulse, chain and repeating blocks run native commands. Placement needs
creative mode and operator permission; configure a placed block with
`/data merge block <x> <y> <z> {Command:"time add 1",auto:1b}`. Impulse blocks
fire on redstone rising edges, repeating blocks use the durable scheduled queue,
chains follow facing with bounded traversal and run once per tick, and
**conditional blocks** check the success count of the command block behind their
facing. Commands whose native owner reports no outcome count as unsuccessful for
that check. Relative coordinates resolve at the command block. The client editor
packets, comparator result output and command minecarts are not implemented.

Map-making command surface (known gaps in [STATUS.md](STATUS.md#known-gaps-by-area)):

- `send_command_feedback false` suppresses player-source success replies for
  the native command paths that honor it and for the replies the connection layer
  writes itself (`/list`, `/help`, `/stop`, `/save-all`, `/transfer`, `/whitelist`,
  `/banlist`, kick, ban and pardon results); failures remain visible and console
  success remains enabled. Command execution and ordinary chat are unchanged.
- A client's chat setting (`ClientInformation.chat_visibility`, admitted before
  Join and on every change) filters what it is sent, as in vanilla: **Full**
  receives everything; **Commands only** receives system text (command
  feedback, announcements) but no player chat (`/say`, `/me`, `/msg`, team
  messages, public chat, and the sender's own `/msg` copy); **Hidden**
  receives no text lines at all, including the join tip and the `/help` and
  unknown-command lines the connection layer writes itself (titles and
  the action bar still arrive), and its own chat is refused with the red
  `chat.disabled.options` message.

- `/data get entity|block` (level 2) reads native owners, including live
  inventory and timers, without editing state; paths accept dotted keys, indices
  and compound filters and must select one value. Namespaced storage supports `get`,
  `merge`, `remove` and `modify` (world-global, journaled), and `from` accepts
  storage, entity or block sources. `/data merge|modify|remove` also edits:
  - **block entities** at a loaded position of the command's dimension: the edited
    native NBT image is validated and installed through the same path `setblock`
    NBT uses, so a container's slots, a furnace's clock, a sign, a brewing stand,
    a spawner and every other kind with a native image keep their own owner
    state, and viewers receive the new data. `id`, `x`, `y` and `z` stay the
    block's own. Command blocks accept only `Command` and `auto`; any other
    changed field refuses the whole edit.
  - **one entity** in any loaded dimension (a selector or UUID from another
    dimension edits the entity where it lives), by loading the edited NBT back
    through the summon field set. Item entities take `Item`, `Age`,
    `PickupDelay`, `Motion`, `NoGravity` and `Invulnerable`. A changed field
    `/summon` cannot author, `Pos`, and players are refused with a message and
    nothing changes; a removed field reverts to its default and the entity keeps
    its UUID and place.
- `/summon` accepts the vanilla string `variant` field for cows, pigs and chickens
  (`minecraft:temperate`, `minecraft:cold`, `minecraft:warm`) and zombie nautiluses
  (`minecraft:temperate`, `minecraft:warm`). For example,
  `/summon cow ~ ~ ~ {variant:"minecraft:cold"}`. The species' registry validates
  the value before allocation; typed appearance metadata, the tick journal and
  vanilla checkpoint fields retain it. Painting variants keep their painting
  registry and holder codec. See the vanilla [cow](https://minecraft.wiki/w/Cow),
  [pig](https://minecraft.wiki/w/Pig), [chicken](https://minecraft.wiki/w/Chicken)
  and [zombie nautilus](https://minecraft.wiki/w/Zombie_Nautilus) entity data.
- `/clone <begin> <end> <dest> [replace|masked|filtered <block|#tag>]
  [normal|force|move]` copies loaded regions within the `max_block_modifications`
  gamerule limit. Block-entity copies use the command-data snapshot; live state
  held outside it (crafter, lectern, campfire) is not fully covered. `/place` is
  not implemented.
- `/execute` supports `as`, `at`, `positioned`, `rotated`, `facing`, `anchored`,
  `align`, `in`, `if|unless entity|block|score` and `if|unless blocks <a> <b>
  <dest> all|masked`, and `store result|success score` for commands that report
  an outcome (others refuse with "Command does not support execute store").
  Block conditions match ids and properties, not block tags or SNBT; general NBT
  predicates and non-score store destinations are not supported.
- `/playsound` delivers positional sounds; `/particle` supports parameterless
  particles only.

### Forced chunks and ender-pearl loaders

`/forceload add|remove|query` (level 2) is vanilla's command: block-column
coordinates, at most 256 chunks per command, per dimension (the console is the
overworld; `/execute in` selects another). A forced chunk is a persisted ticket
(restored after restart and written to Anvil `chunk_tickets.dat` on export) that
keeps the chunk plus a two-chunk ring loaded and the chunk plus a one-chunk ring
block-ticking with nobody nearby; entities simulate only in the central chunk
unless a player's simulation distance covers its neighbours.

A thrown ender pearl holds an `ender_pearl` ticket (same extents, 40-tick timeout
refreshed while it flies, never persisted) while its owner is online in any
dimension. An offline owner's pearl is parked in the checkpoint and does not fly
or age until the owner returns. One owner's pearls hold at most 32 distinct
ticket chunks; excess pearls stay frozen outside simulation. Bubble-column
stasis chambers are not supported (no bubble-column entity physics).

### Battle staging: disposable worlds only

`battle setup|start|pause|reset|status|roster|watch|live|spectate` is a
console command for staged battle recordings. Run it only on a disposable
world or a copy restored from backup: several of its effects stay after
`battle reset` and after a restart.

- A successful `battle setup` sets the gamerules `mob_drops`, `mob_griefing`
  and `spawn_mobs` to `false` for the whole world. `battle reset` does not
  restore them; set them back with `/gamerule` if the world is kept.
- `battle live <player> <side>` sets `keep_inventory` to `true` (not restored)
  and replaces the player's whole inventory with the rank's kit: open menus
  are closed first, every other slot is emptied and the overflow is discarded,
  not dropped. Each respawn and re-arm (a reconnect, or `battle live` again for
  an existing hold) puts back only the kit pieces the player still carries
  (wear kept) and discards the rest the same way; a piece he threw away, stored
  or broke is not issued again, and a fresh kit needs a new hold after
  `battle reset`. The player's previous items are gone; `battle reset` does not
  give them back.
- `/spectate [<target> [<player>]]` (permission level 2) binds an existing
  spectator to one entity; without arguments it releases the executing player's
  camera. Sneak and leaving spectator mode also release it. A dead or disconnected
  target releases the camera without automatically resuming the vanilla command.
- `battle spectate <player> <target>` switches the player to spectator mode and
  follows the target's actual camera, retaining named intent across target death,
  respawn and reconnect. Explicit stop, sneak, mode exit or viewer disconnect
  cancels that intent. Reset does not switch the player's mode back.
- Staged units, the `krasnokamen:battle` chunk ticket and battle decision history
  survive restart together. A running battle resumes automatically at the last
  complete published tick; a paused battle stays paused. Formations, orders,
  retained targets, morale/rout and action clocks are not reset or advanced for
  downtime. `battle setup` reports the restored battle instead of spawning a
  second army; use `battle status` and `battle roster` to inspect it.
- Existing live holds re-arm once when the named player reconnects, without
  taking another slot; restored named spectator intent resumes the native entity
  camera. The existing inventory-replacement rules above still apply.
- Missing, malformed or unsupported battle history refuses startup; tagged mobs
  or a staging ticket without history are not reconstructed into a fresh battle.
  Restore a consistent native backup, not an Anvil export. `battle reset` removes
  the durable battle history, tagged units and ticket together on the next
  published tick; it does not restore the other world/player settings above.
- Known limit: foot units visibly jitter in dense combat; battle movement remains **not-ready** ([BATTLE-FOOT-STEERING-REVERSALS](bugs/rows/BATTLE-FOOT-STEERING-REVERSALS.toml)).

### Block log and rollback

A CoreProtect-style log records player, mob (`#creeper`, `#tnt`, ...), `#fire`
and plugin (`#plugin:<id>`) block changes with the previous block state and
block-entity contents, plus per-slot player container transactions. Natural
changes (fluids, growth, decay, redstone, pistons) and console/command edits are
not recorded. Operators (level 3):

- `/co inspect` (`/co i`) toggles the inspector: clicking a block prints its
  history without touching it.
- `/co lookup [u:<players>] [t:<time>] [r:<radius>] [page]` (`/co l`): newest
  first, ten per page; `u:` takes names or `#sources`, `t:` takes `30s`, `15m`,
  `1h30m`, `2d`, `1w`, `r:` is a square in x/z over all heights.
- `/co rollback u:<players> t:<time> [r:<radius>]` (`/co rb`) reverts matching
  changes newest first in one tick; `/co restore` (`/co rs`) re-applies rolled-back
  changes oldest first. `t:` is required; without `u:` the radius defaults to 10.

Rollback is one fenced native command: every cell of the selection must be
loaded or nothing changes, the count is bounded by `max_block_modifications`, and
a record whose block (or container slots) someone else changed afterwards is
skipped and counted, never overwritten. A rolled-back chest gets its recorded
contents back; items the griefer already took stay with them. Rolled-back
records stay listed `(rolled back)` and are skipped by a second rollback.
Each listed record shows its committing server tick as `[tick=N]`; records
written before ticks were recorded show `[tick=unknown]`.
Commands and records are per dimension.

Records ride the tick WAL and live in the `block_log` table of
`native/state.redb`, so they survive restarts, hot backups and restores (Anvil
export does not carry them) and carry across game-version upgrades; a row naming
a block or item the new version lacks stops startup like any unsupported native
state. Retention follows `[block_log]`; `enabled = false` stops recording but
keeps existing history queryable until it expires.

### Plugins

`[plugins] directory = "plugins"` selects packages; omit to run without them.
Missing directories are created empty and logged. Malformed packages,
duplicate IDs/roots or failed initialization stop startup. Any `auth` package
locks new sessions until unlocked, regardless of `require_plugin_login`.
No sibling source or runtime compilation required. See [deployment and Loader](PLUGINS.md),
[first-party packages](https://github.com/kaiserproger/krasnokamen-default-plugins)
and [offline grave checks](#probing-a-stopped-world).

## World operations and backup

### Changing the binary

**Never downgrade a written world.** Incompatible state refuses publication
([W4](../DECISIONS.md#persistence)). Older binaries may refuse a tail or silently
drop fields, including cow, pig, chicken and zombie-nautilus variants on checkpoint.

1. `backup` the entire world; retain its matching binary.
2. Run `save-all flush`, then `stop`. Wait for the final checkpoint tick on
   console. Many format fences affect only unclean tails.
3. Try the new binary on a copy. On refusal restore the matching backup and
   binary. **Never edit, delete, rename or move journal files to bypass a
   refusal.** Covered batches at or below the checkpoint are replay-inert.

The only native conversion paths are explicit stopped-world commands:
[`world upgrade-worldgen`](#native-worlds-and-anvil-interchange) and
[`world upgrade-game-clock`](architecture/persistence.md#explicit-conversion-of-legacy-frozen-clocks).

Fences this build enforces, and what to do:

| Saved state | This build | Do |
|---|---|---|
| A store from RC5 or older (header without `store_uuid`) | refuses direct open | Rehearse the [RC5 export/import procedure](MIGRATION.md#a-world-from-solaris-100-rc5-or-older) on a stopped copy. Exports with legacy simulation clocks still refuse import; Anvil does not preserve native-only state. Keep the original until the imported world is checked in play. |
| Older native schema, earlier manifest, `fluid_ticks` 1–2 or WAL frame 1–4 | The finite-liquid build requires native schema 4, manifest 3, `fluid_ticks` 3 and WAL 5, even on an empty initial checkpoint. This also excludes earlier finite-liquid development worlds. | Keep the original binary, packs, journal and backup together. A clean stop, checkpoint or worldgen revision change does **not** convert a world. No in-place conversion is supported. |
| The old scalar `rider` in a WAL tail, or `krasnokamen:Rider` in a checkpoint | refuses both, the checkpoint key even after a clean stop | Stop cleanly before deploying and test opening a copy first. |
| **Structure ledger format**: a structure ledger stored as one image (the "single-image format of older binaries" error) | refuses it | A world that never wrote a structure, survey or worksite upgrades in place; any other stays on the old binary or is reset (an Anvil export drops settlements too). |
| Battle history written after the first battle tick, before the fight-loop clock | refuses it | With the old binary: `battle reset`, wait one tick, `save-all flush`; or restore a backup saved without a battle. |
| A world saved without `KrasnokamenWorldgenInputs`, with an unclean WAL | refuses: "missing immutable baseline" | Start the previous binary once and stop it cleanly (its final checkpoint stores the chunks), then upgrade. |
| Pending paid charters and delegated management rights | Old villages start with no delegates or pending claims. | Older binaries do not understand the new records. Restore the matching pre-upgrade backup with the old binary. |
| Settlement rows with `founding` (written by this build) | — | Older binaries refuse them: roll back the binary together with its pre-upgrade backup ([daughter founding](architecture/settlements.md#native-daughter-founding)). |

The worldgen identity is written only by a checkpoint, so a crash after changing
packs or the content cache, before the next checkpoint, can refuse the next
start even with the new packs: put the previous packs and cache back, start,
stop cleanly, then change them again. Each dimension holds at most 1024
generated baselines waiting for the native writer; a replay that must
regenerate more chunks with WAL edits and no stored baseline (practically only
a legacy builtin-generator world with a long unclean WAL) refuses with
"required generated baseline capacity exhausted" on every start. Recover the
same way: start the previous binary and stop it cleanly.

### Native worlds and Anvil interchange

Live saves use `native/state.redb` and tick WAL, never Anvil or dual writes.
Player, world and plugin effects recover together. Corrupt/incompatible state
fails closed. Preserve seed, cache and deployment; back up before identity or
binary changes. Never edit metadata to bypass checks.

**What a crash can lose:** acknowledgement is not fsync. Clean stop flushes
both windows.

1. Clients may see queued ticks before publication (write, fsync, rename).
   Any crash, including SIGKILL, can lose the in-flight frame plus up to 128
   queued batches and 1024 held behind checkpoint work for generated baselines.
   That backlog is 1152 items (~57.6 s at 20 TPS for empty batches), bounded
   to 256 MiB estimated payload. Clean stop admits no ticks during drain;
   consecutive idle ticks may share a frame.
2. Power loss can also lose published ticks between directory fsyncs
   (`journal_fsync_every_batches`, default 10 covered ticks).

Convert only stopped worlds; the destination must not exist, the source is left
unchanged and a receipt is written:

```sh
krasnokamen --config server.toml world import-anvil \
  --source /srv/anvil-world --destination /srv/native-world --receipt /srv/import.json
krasnokamen --config server.toml world export-anvil \
  --source /srv/native-world --destination /srv/exported-world --receipt /srv/export.json
```

The full procedure (preparing a Paper or vanilla source, what survives, receipt
review, rollback) is owned by [MIGRATION.md](MIGRATION.md). Facts specific to
the converter:

- Import accepts Java worlds through 26.1.2 and native 26.3 worlds
  (`DataVersion` **5023**); intermediate snapshot versions are refused.
- Ordinary exports stay **4790 / 26.1.2**. A record is promoted to **5023** only
  when it keeps a native 26.3 chunk origin or contains new component or named
  pot-template shapes; `level.dat` and the receipt then report `26.3` / `5023`,
  otherwise `26.1.2` / `4790`. A promoted export needs a 26.3 vanilla server.
- Native-only plugin and settlement state and the block log have no vanilla
  equivalent; Anvil is not a backup format for them. Use native backup/restore.
- Simulation tickets are not an offline generator (they advance simulation and
  persist ticket ownership); use [`world pregenerate`](#offline-chunk-pregeneration).
- The headless fixture gate is `python3 -m tools.harness.anvil_interchange
  --binary <krasnokamen> --jar <26.1.2 server-bundler.jar> --eula-file
  <already-accepted eula.txt> --cache <content> --output <new dir>`. It supplies
  no legal acceptance and claims no real-client coverage.

A worldgen revision bump refuses existing worlds (`identity mismatch`). To keep a
stopped world, back it up and run `krasnokamen --config server.toml world
upgrade-worldgen`: it rewrites only the stored revision (refusing any other
difference), leaves generated chunks as they are and applies the new generator
to chunks generated afterwards, with a hard seam at the old explored border. See
[Village generation](VILLAGE_GENERATION.md#keeping-a-world-across-a-revision-bump).

#### Probing a stopped world

`world census` counts stored entities, villagers, chunks and settlements, and
`world probe` reads exact blocks, container slots, stored player inventories and
stored item entities, both read-only on a stopped world and writing a JSON
receipt that must lie outside the world directory:

```sh
krasnokamen --config server.toml world census --source WORLD --receipt census.json
krasnokamen --config server.toml world probe --source WORLD --receipt probe.json \
  --block X,Y,Z
```

A probe receipt is PASS only when every step completed; it is refused when the
journal holds complete batches after the checkpoint (start and stop once more to
fold them). The harness profile `graves` uses it end to end:
`python3 -m tools.harness run graves -- --plugins-dir DEPLOYED_PACK`.

### Offline chunk pregeneration

`world pregenerate` fills the native store with overworld terrain before players
connect. Stop the server first: it opens the world exactly like serving (same
plugin-applied registry, village plans and worldgen rules), holds the exclusive
lease and refuses a live world. A missing world directory is created fresh.

```sh
krasnokamen --config server.toml world pregenerate --radius 512
krasnokamen --config server.toml world pregenerate --radius 256 --center=-1024,2048
```

`--radius` is a block radius on both axes (`512` covers 65×65 chunks) and fails
closed above 4,194,304 chunks; `--center` defaults to the world spawn. Chunks
are written as immutable native baselines in batches of 64, using the same
workers and light bake as the live world, so a pregenerated chunk is what a join
would have generated. Stored chunks are skipped, so an interrupted run resumes
and a rerun only fills what is missing. Only the overworld is pregenerated; there
is no in-game pregeneration command.

### World size, pruning and compaction

Chunk baselines and side-state rows are stored zstd-compressed with a checksum (a
pregenerated overworld chunk costs about 3.7 KB of rows instead of 126 KB). Rows
from older builds stay readable and are rewritten compressed on the next save of
that chunk or by `world compact`. A row failing its length, frame or checksum
validation is refused like any corrupt native record.

These commands need the server stopped, take the exclusive lease and refuse a
running world. Back up first.

```sh
krasnokamen --config server.toml world compact
krasnokamen --config server.toml world prune --keep-radius 4096 --dry-run
krasnokamen --config server.toml world prune --keep-radius 4096
krasnokamen --config server.toml world prune --keep-radius 2048 --center=-1024,2048 --max-inhabited-ticks 600
```

`world prune` removes only Overworld chunks outside `--keep-radius` blocks
of `--center` (default spawn) that match their native generated baseline:
no edits, persistent entities or side-state changes, and inhabited ticks
≤`--max-inhabited-ticks` (default `0`). Keep Anvil imports and chunks without
generator provenance ("kept not generator-made"). Revisit regenerates with
the current generator, so `upgrade-worldgen` can change terrain. Nether and
End are untouched.

**Even `--dry-run` writes a checkpoint.** Copy crash evidence first. The initial
open/close replays a crash tail, checkpoints and removes covered batches even
on a clean world. Dry run skips only pruning and compaction. Normal runs compact
and report before/after size.

A refused checkpoint or panic can leave edits only in the tail. Prune then
refuses with `the last shutdown did not checkpoint the published journal tail`
and the affected ticks. Nothing is pruned; the journal remains for replay.
Fix the logged cause and start/stop until `checkpoint committed` before retrying.

Pruning itself never stops the server. A batch it cannot remove (read-only or
EIO journal directory, changed permissions) is warned once per checkpoint with
the directory, the count and the retained bytes, and shows as
`krasnokamen_journal_prune_failures_total` and
`krasnokamen_journal_prune_retained_bytes` on `/metrics` (and under `journal` in
`/stats`). Covered batches stay replay-inert, so the world stays correct while
the journal grows; the next failed append is what halts the server.

Journal write cost is observable without attaching a profiler: under `/stats`
`journal` (and on `/metrics` as `krasnokamen_journal_*`) the process reports
`append_bytes_total`/`batch_bytes_last` (bytes of the batch frames written, not
yet renamed), `file_fsyncs_total` and `dir_fsyncs_total` with their cumulative
service time `fsync_nanos_total` and the slowest single fsync since start
`fsync_nanos_max`. A receipt takes the delta between two samples, so a slow
fsync shows up as a window figure instead of a hidden stall; see
[persistence](architecture/persistence.md#write-errors-and-publication-order) for which write
the counters cover.

`journal_fsync_every_batches` sets only the power-loss window described in
"What a crash can lose" above; 1 closes it at one directory fsync per tick. The
process-crash window (the batch being written plus the queued ones) stays.

### Native backup and restore

Offline commands need the server stopped: they take the exclusive world lease,
lock the native database and refuse live worlds.

```sh
krasnokamen backup --world-dir /srv/krasnokamen/world --out /backups/world-2026-10-15
krasnokamen restore --from /backups/world-2026-10-15 --world-dir /srv/krasnokamen/restored
krasnokamen --config restored-server.toml
```

Pass the world's serving config with `--config` when its content cache or plugin
deployment differs from the defaults. Backup and restore read an existing config
for verification and reject a malformed one. Only an absent config uses defaults.

A versioned SHA-256 manifest covers the native database, WAL and world files,
not leases. Save TOML, plugin artifacts and access lists separately. Backups
are never automatically pruned.

**Move only whole worlds.** Keep `native/`, `journal/` and `checkpoint.marker`
together. Batches bind store ID, branch and block-palette digest. Foreign tails
fail, but swapping `native/state.redb` from another copy at the same or later
checkpoint may pass marker checks and replay the wrong branch. A tick-range
refusal is not guaranteed.

**Restore:**

1. Use Linux or macOS. Windows refuses restore; move the completed world whole.
   Choose an empty or absent target separate from backup, not a mount point
   or `*.restore-staging`.
2. Restore verifies full inventory and hashes before writing. Missing, changed
   or extra files, symlinks and incompatible manifests fail. A restored copy
   missing `journal/` cannot be backed up or restored, even without a content
   cache: the WAL tail is lost.
3. Each restore retains store ID, creates a random 64-bit branch in
   `checkpoint.marker` (neither root nor backup branch; collision probability
   2^-64) and moves the copied tail to it. Restores reject each other's journals.
   Filesystem copies keep their branch; restore each copy run beside the original.
4. Restore builds and syncs `<target>.restore-staging` beside the target,
   then renames it into place. Server, offline tools and backup refuse that
   suffix even with a valid marker. **Never rename staging by hand.**
5. Interruption leaves the prior target or completed world and may leave
   staging. Remove abandoned staging before retrying. Without `checkpoint.marker`
   restore again first: starting on an absent/empty target creates a new world.
   A refused restore cleans its staging and only a still-empty target it created.

**Verification:** `backup` restores privately and runs ordinary recovery and WAL
replay. Repair redb on scratch only, never in the backup. Failed replay withdraws
the copy. Without a content cache, `complete but NOT verified` means no replay proof.

Hot copies require redb repair and verification through the highest published
WAL tick. Allow the finished backup **plus one database**. Scratch
`.verify-<pid>-<n>` lives in the destination's parent on the same filesystem.
Cleanup follows store close; failures log, crashes may leave scratch for manual cleanup.

Database copies read through the file handle holding the lease, including on
Windows; they do not release the lock or reopen `state.redb` to copy it.
Anvil conversion and census receipts use `/`-separated world-relative paths on
every host. The Windows `.krasnokamen-world.lock` file is coordination, not imported
world metadata or backup contents.

#### Hot backup of a running server

Set a destination and type `backup` in the server console (not available to
in-game players; refused while `backup_dir` is unset or `--no-console` is used):

```toml
[data]
backup_dir = "/srv/krasnokamen/backups"
```

After a forced checkpoint, the single writer copies `native/state.redb` and
subsequent WAL batches with the offline manifest. A hidden `.backup-<UTC>.partial`
becomes `backup_dir/backup-<UTC>-tick<N>/` only after manifest durability.
Play and WAL appends continue; periodic checkpoints and generated-chunk saves
wait, retaining dirty state in memory.

`krasnokamen restore --from <backup> --world-dir <new>` recovers world state
through tick `N` on open. A plain copy as `world_dir` keeps the backup branch.

## Observability

### Dashboard and metrics

The dashboard is off by default. With profiling disabled it only reports
observations. It serves JSON at
`/stats`, `/tps` (rolling TPS plus p50/p95/p99 MSPT), `/profile` and
`/load-metrics`, JSON lines at `/telemetry.jsonl`, and a Prometheus text scrape
at `/metrics`.

Rolling TPS counts ticks per active second over the last 1,200 publications.
The dashboard and profiler exclude time spent in an empty-world or singleplayer
pause, including when a single console command wakes the server. The grace period
before a pause and delays during active play still count. Uptime and raw sample
timestamps include pauses.

```toml
[dashboard]
enabled = true
bind_address = "127.0.0.1"
port = 8080
allow_remote = false
metrics_bearer_token = "replace-with-a-secret"   # optional, /metrics only
```

The scrape includes TPS, tick p50/p95/p99, the latest per-phase timings, online
players, loaded chunks, entity count, resident memory, network bytes, reliable
drops, input drops, skipped pump ticks and the journal prune counters. A token
protects only `/metrics`: keep the loopback bind or put the JSON endpoints
behind an authenticated reverse proxy. Use a numeric loopback address:
the HTTP listener refuses a remote bind even with `allow_remote = true`.
Operators at level 2 can run `/tps` and `/mspt` in game; both report
the same rolling window and are observation only.

#### Operator profiler

Set `profiler_token` in `[dashboard]` to a separate random secret (printable
ASCII without spaces). Protect the config with `chmod 600`. Restart, open
`http://127.0.0.1:8080/profiler` locally and enter that token. Do not put it
in a URL. An absent, empty, invalid or reused scrape token leaves profiling
off. The viewer does not upload data. Disconnect clears its local view; it
does not stop a recording shared with other operators.

Start from the viewer, console or, at operator level 4, in game:

```text
/tps profiler start [seconds] [min_tick_ms]
/tps profiler status
/tps profiler stop
```

Start with an empty duration to record until **Stop**. No recording starts
on its own. An explicit duration of 1–60 seconds selects a short timer.
One operator recording is shared by all viewers. During a manual recording,
open the latest cumulative report after the first 30 seconds. Each new report
covers the time since Start; **do not add reports together**. Stop and wait
for **Ready** and a successful save before shutting the server down.

The server archives each completed snapshot and final report as a private
`profile-*.json.zst` file under `[dashboard] profiler_dir` (default
`<world_dir>/profiles`). Use a dedicated directory, mode 0700 on Unix,
without symlinks. Relative paths start at the server working directory.
The server holds the archive lease while profiling is enabled and never
deletes or rotates archives on its own. An archive at 1 GiB or 16,384 files
rejects new saves with a **Failed** capture. A failed write, including on
Stop or timer expiry, ends the capture as **Failed**, not **Ready**. Retrieve
the in-memory report with `GET /profiler/report` before restarting or starting
another capture. On restart only the last successfully archived report is
loaded, not the recording itself. An interrupted snapshot (`complete: false`)
omits work after that checkpoint. Decompress earlier reports with `zstd -d`.

Stop the server before moving a full archive. To keep every report while
freeing the archive for new saves:

1. Choose a new private destination directory and receipt path outside the
   archive, then run:

   ```text
   krasnokamen --config server.toml profiler export \
     --profiler-dir <archive> --export <new-dir> --receipt <new-receipt.json>
   ```

   Without `--profiler-dir`, the command uses `[dashboard] profiler_dir` or
   `<world_dir>/profiles` from the configuration. Export refuses a live
   archive, an existing destination or receipt, and paths overlapping the
   archive. Offline export and retirement require Unix. It verifies each
   source file against its copy with SHA-256 and creates the receipt only
   after all copies verify. The source archive stays untouched. Do not modify
   the archive or export while either command runs. A failed export may leave
   an incomplete destination; use a new destination and receipt path to retry.

2. Confirm that every operator and consumer has released the archive and that
   the verified export and receipt are preserved somewhere safe. Then remove
   the old archive entries explicitly:

   ```text
   krasnokamen --config server.toml profiler retire \
     --profiler-dir <archive> --export <dir> --receipt <receipt.json> \
     --confirm-release
   ```

   Retirement re-verifies the source inventory, export inventory and all
   hashes against the receipt. It refuses without `--confirm-release`, and any
   verification mismatch leaves the remaining source entries untouched. After
   verification passes, verified source entries are removed one by one. If a
   removal is interrupted or fails, the verified export remains complete and
   rerunning the same command with the same receipt resumes removing only the
   remaining verified source entries. Keep the export outside `profiler_dir`
   so it is not treated as a live archive.

3. Restart and start the next capture. The emptied archive loads nothing and
   saves a new report numbered from 1; restarting again restores that saved
   report.

Health is a rolling observation, not an average over just the selected
interval. Cgroup CPU is per logical core and includes descendants. Missing
measurements are not zero.

- **CPU samples** (Linux x86-64 GNU): a 99 Hz process CPU timer samples
  native stacks. Do not combine with another user of `SIGPROF` or
  `ITIMER_PROF`. Symbols, blocked signals and optimizations affect coverage;
  the number of lost signals is unknown. Symbol resolution can use substantial
  memory. Samples are not invocation counts. Normal snapshots keep the timer
  armed. Under collector pressure `cpu_gap_us` reports a conservative total
  for rearming; tick wall time continues through this interval.
  **Depth limit** counts retained samples that reached the native stack
  limit or lost inline frames to the depth cap. **Shortened names** counts
  retained samples with abbreviated symbols, not missing frames. These
  counts can overlap. Numbered markers distinguish names within one report.
  **Excluded** includes samples omitted to fit the report (`excluded_budget`)
  and those over the symbol or thread limit (`excluded_resolution`). A hot
  path appearing later can displace a colder one. Its earlier excluded
  samples stay excluded. Compare retained weight, exclusions and missing
  frames together; this still cannot count undelivered signals.
- **Wall spans**: complete tick-thread intervals, including waits. Set
  `min_tick_ms` (0–60000, default 0) to exclude faster ticks from this view
  only. Calls count measured section entries, not every Rust function.
  Child time is included in **Total**, excluded from **Self**. Worker stacks
  are not part of this tree. Check the retained and dropped counts.
- Select a thread or search by name. Click a frame to zoom; use **Back** to
  return. Switch between the flame graph, call tree and flat costs. One source
  can be unavailable while the other reports data.

For automation use `Authorization: Bearer` with the profiler token for
`GET /profiler/status`, `GET /profiler/report`, `POST /profiler/start`
(optionally `?min_tick_ms=50` or `?seconds=15&min_tick_ms=50`) and
`POST /profiler/stop`. Status includes `report_ms`, `saved` and `archive_error`.
`/profile` remains the existing JSON snapshot.

The HTTP report and the decompressed archive use the same JSON. New CPU
reports carry their own name tables. For example, this synthetic `cpu`
excerpt records two different paths ending in the same function:

```json
{
  "encoding": "indexed-v1",
  "threads": ["tick"],
  "frames": ["run", "move", "check"],
  "rows": [
    {"thread": 0, "stack": [0, 1, 2], "weight": 7, "calls": 7},
    {"thread": 0, "stack": [0, 2], "weight": 3, "calls": 3}
  ]
}
```

Look up `thread` in `threads` and each stack entry in `frames`, starting
at zero and reading from root to leaf. Here `tick: run → move → check`
has seven samples; `tick: run → check` has three. Before comparing reports,
decode each with **its own tables** and match by thread name and full path.
The next snapshot can assign different numbers. Older CPU reports without
`encoding` and all wall reports use names directly. Use the current viewer
to open indexed reports.

`excluded_budget` sums `excluded_frames`, `excluded_threads` and
`excluded_bytes`. Each sample counts against the first limit reached, in
that order. The CPU section has a 4 MiB budget, the whole report 8 MiB.
Repeated names usually save space; unique names still need dictionary
entries. Older reports may lack the breakdown. `lost: null` means unknown.

#### Dashboard counters

Read these counters at payload time, not on the tick path. Compare deltas:

- **Input drops** (`/stats` `network.input_drops`, `/metrics`
  `krasnokamen_network_input_drops_total`): the fixed core queue (4096 +
  `max_players`) refused inputs. Players see corrections/rubber-banding.
  Growth means a tick's arrivals no longer fit. No tuning knob. Warnings
  include totals at most every 10 s.
- **Abnormal ends** (`network.close_causes`,
  `krasnokamen_network_close_causes_total{cause="…"}`): count once per session.
  Causes include reliable overflow (`reliable-queue-full`,
  `route-changes-reliable-full`, `command-reliable-full`, `disconnect-reliable-full`,
  `roster-reliable-full`, `screen-control-reliable-full`), socket writes
  (`reliable-write-failed`, `world-write-failed`, `keepalive-write-failed`,
  `dh-write-failed`), keepalive (`keepalive-timeout`, `keepalive-invalid-reply`)
  and protocol/edge errors (decode or administration).
- **Not counted:** EOF `read-frame`, `pump-closed`, `keepalive-closed`,
  `core-disconnect`, `removed`. An already released reliable queue
  (`TrySendError::Closed`) leaves routing without a cause or drop; the session
  owner cleans up its registry entry.

`/telemetry.jsonl?after_tick=N` (same `wait` and `min_samples` as
`/load-metrics`) returns one JSON object per retained core tick: the
`/load-metrics` sample plus `host`, a host sample taken on the first tick of
each 20-tick window (`null` on the others). `host` holds the server cgroup's
`memory.current` and `cpu.stat` `usage_usec` (cgroup v2), the `/proc/stat`
CPU total and `steal` in `USER_HZ` ticks, and the process RSS; an unreadable
value is `null`. Counters are cumulative: graph CPU and steal as differences
between samples. While battle units exist (staged, paused or running), each
sample (here and in `/load-metrics`) also carries `battle`, counted after the
tick's merge so it matches that tick's snapshot: `units`, the battle units
(nonzero faction) in the entity store, and `alive`, alive units per faction
keyed by the faction number as a string
(`{"units":20000,"alive":{"1":9870,"2":9640}}`); without battle units the key
is absent. The ring keeps 16384 ticks (about 13.6 minutes), so export a run by
polling with the last tick seen:

```sh
last=; while :; do
  curl -sf "http://127.0.0.1:8080/telemetry.jsonl?${last:+after_tick=$last&}wait=true&min_samples=200" >> run.jsonl
  last=$(tail -n1 run.jsonl | jq .tick)
done
```

Ticks fanned out with a recorder connection also carry `recorders`:
`{"connections":n,"deferred_updates_sum":n,"deferred_updates_max":n}`, the
entity removals, spawns and updates that the tick's fanout left without
world-queue credit, summed over recorders, plus the largest single recorder's
count. They go out on a later tick. Each counted tick of a complete recording
shows 0 in both fields. `/telemetry.jsonl` serves a tick only after the edge
has fanned it out. A tick the edge skipped under lag is served without
`recorders`, which looks the same as having no recorder. The recording's
`krasnokamen:tick` markers decide: a tick whose marker is missing never reached
that recorder (skipped, or its queue had no free frame slot), whatever
`recorders` shows.

A tick missing from the stream was skipped or overwritten, never filled in.

### Recorder connections

`[recorder] players` lists camera login names for offline stream replay.
Default: direct loopback only, no proxy. Elsewhere a listed name joins normally
with a warning. **Offline clients can claim any name.** Enable `[recorder] allow_remote = true`
only on trusted networks: it allows any address or proxy. For recorders only:

- the view distance is the server's `view_distance`, whatever the client asks;
- every entity type vanilla sends is tracked to that distance, instead of
  vanilla per-type ranges (arrows normally stop at 4 chunks, most mobs at 8);
  types vanilla never sends (`minecraft:marker`) stay unsent;
- the world queue holds 65536 frames and `world_queue_bytes` bytes (default
  16 MiB) instead of 16384 frames and 1 MiB, so a loopback recorder is never
  thinned;
- every published tick starts with a `krasnokamen:tick` custom payload: `tick`
  then `wall_ns`, both u64 big-endian, where `wall_ns` is that tick's
  `wall_start_unix_ns` in `/load-metrics` and `/telemetry.jsonl`. All world
  packets after one marker and before the next were planned from that tick,
  except `krasnokamen:lod/tile` frames, which are queued when their tile is
  ready; reliable packets (chat, inventory, keepalive) are not ordered
  against them. A skipped tick, or a tick whose world queue had no free frame
  slot, has no marker.

Every other player keeps vanilla tracking and the normal queue. With fewer
free bytes than its pending entity updates need, a viewer gets the nearest and
longest-waiting units first; far units update less often but are not dropped.

### Input log

`[server] input_log = true` (default off) writes, per executed tick, the inputs
that tick consumed to `<world_dir>/input-log/<start_tick>-<unix_ms>.jsonl`:
player inputs, synthetic leaves, debug spawns, remote chunk tickets and any
additional liquid allowance as JSON lines. A grant alone creates a tick record.
The optional `flow_extra` array lists extra search visits in Overworld, Nether,
End order. Missing grants mean base service, not a new timing decision.
A dedicated writer thread behind a bounded queue never blocks the tick; a
stalled disk drops records and leaves a `Gap` marker, and a crash can lose the
unflushed tail. The log contains what players sent, so **treat it as sensitive**:
`login`/`register`/`changepassword` commands and all text of a session the login
gate still holds locked are withheld, but text typed into an unlocked session
(chat, plugin commands under other names) is written as sent. Plugin commands,
wall-clock reads and live chunk-load timing are not inputs of this log; only the
test-only replayer consumes it today. Format: `crates/mc-core/src/input_log.rs`.
