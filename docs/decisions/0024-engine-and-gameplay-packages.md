# ADR 0024 - The core as an engine, our gameplay as packages

**Date:** 2026-11-19  
**Accepted design, not implemented** (D66, 2026-11-19; [three review rounds](#reviews)).
Q1 accepts §3.4 in order. Q4 requires offline conversion when needed; reset
only worlds the owner explicitly declares expendable.

Prerequisite D65 (ADR 0021 Step 2): `receipts/CoreUnload/DESIGN.md`,
`REVIEW-sol.md`, `REVIEW-sol-r2.md`. Only its in-crate S3 persistence cut is
noted merged (`96ddfde87`); no settlements crate at `973e6e60e`.
**Related:** [0013](0013-core-model-v2.md) (native authority, plugin admission,
hot set), [0016](0016-mob-capabilities.md) (mob blueprints as data),
[0017](0017-tick-system-graph.md) (declared systems),
[0018](0018-in-game-computer.md) (computer), [0021](0021-build-time-and-crate-split.md)
(crate split), [0023](0023-offscreen-settlement-simulation.md) (off-screen
settlements); [plugins](../PLUGINS.md), [plugin contract](../plugins/CONTRACT.md),
[settlements architecture](../architecture/settlements.md).

`file:line` cites base `96e99cfe3` unless noted. `receipts/…` and `.analysis/…`
are private evidence outside Git, relative to the work root where indicated.

## Decision in brief

1. Keep vanilla gameplay, world/chunks, entities/physics, custody, native store
   + tick WAL, scheduling, networking and hot executors native. Move our rules,
   not per-entity/cell/hit execution, into packages (§1.1).
2. Wasm packages decide at settlement, regiment, treaty or command cadence.
   Recover required records as schema-checked native rows without guest code (§1.3).
3. Use named services (Roblox precedent), one versioned WIT package per service.
   `[services]` gates interfaces only. Check rights, subscriptions and phases
   separately; match versions exactly at first (§2.5–2.6).
4. Queue → apply one explicit native operation → journal → answer. Preserve call
   count, order and refusal boundaries at first cut (§2.2–2.3).
5. A/B every move with empty-engine control and real plugin traffic. Report exact
   TPS/MSPT deltas (§3.4).
6. D65 crate and first API cut can run together. Then computer, realms, economy,
   settlements on WIT, armies/battles. See dependency gates in §4.

## Tierras Vivas is opt-in (2026-12-15)

A world without packages keeps vanilla dimensions, items, progression,
villages and transport. It needs neither this preset nor its assets to start,
save or reopen. The core must not check a preset name. Extend the public SDK
only with a working consumer; the same services must be available to other
authors.

Tierras Vivas packages set the rules for an Overworld-only game. Provide
surface sources for essential recipes before excluding the Nether, End,
elytra, diamond and netherite equipment. The preset adds faster passenger
lines, scheduled freight and forged steel. Forging method, workmanship and
the item's variant determine different properties and bonuses.

Prove separation with one binary and three independent worlds, before and
after restart: vanilla portals, gear and travel without packages; a smith's
order and a rail delivery with the preset; and a third-party transport
package alone, with vanilla dimensions and gear. If an existing preset world
lacks a required package or has an incompatible schema, refuse before writing
and name the missing requirement. Never silently reopen it as vanilla.

## Context: owner D66

`<work>/receipts/Stage3/OWNER-DECISIONS-20261117-1000.md:567-577`, asked
2026-11-19 ~21:32, answered ~21:50. Owner verbatim: «заодно устраните
дублирующие ядро плагины, и приведите апи в порядок. можно ориентироваться на
такие штуки как платформа Roblox-а например» / «ну и из самого ядра бы
геймплейное повыносить в WIT-файлы, а ядро оставить движком». Form answers:

1. Scope: «Только наш собственный: поселения, армии и бои, державы, экономика,
   компьютер. Ванильные механики (мобы, редстоун, крафт, фермы) остаются в
   движке.»
2. Speed: «Небольшое замедление допустимо ради чистой архитектуры».
3. Settlements: «Сначала Rust-крейт, как в D65, потом перевести его на
   WIT-плагин, когда API будет готово».
4. Duplicate plugins: «Удалять по итогам аудита без твоего просмотра».
   The audit runs separately (`receipts/PluginDupAudit/`); this ADR does not
   decide deletions.
5. When: «Сейчас, параллельно, как D65».

The invariants that stay in the engine in every layout: item custody, saves
(native store plus tick WAL, `0013-core-model-v2.md:210-229`) and tick
authority (`0013-core-model-v2.md:504-512`).

## 1. Boundary

### 1.1 Mechanism in the engine, game rules in the package

Per-entity, per-cell and per-hit **execution** stays native: motion, paths,
reach, collision, damage application, custody-conserving item and block
changes, per-tick budgets, and the executor's own persisted images. This keeps
the original ADR 0013 Q7 ("Plugins compose mobs from native core building
blocks … as data. Core executes them natively each tick. Plugin code runs only
on rare decisions.", `git show 1ada2ceb9:docs/decisions/0013-core-model-v2.md`
lines 21-22), the current rejection of "guest AI on each entity tick or
synchronous in-tick plugin calls" (`0013-core-model-v2.md:564-565`) and ADR
0017's "no plugin scheduling API or second mutable authority"
(`0017-tick-system-graph.md:11-15`). ADR 0016 blueprints are the precedent: a
plugin declares a mob as data and the engine runs it.

Move constants, shares, weights, thresholds and eligibility with each domain.
Packages supply tables or periodic orders, plans and policy. Moving only
rosters/orders is insufficient. Measure even a compile-time constant becoming
a runtime lookup (§3.4).

| Executor | Mechanism that stays native | Game rules that move to the package |
|---|---|---|
| formation, steering, targeting, combat, archery, cavalry (`battle/`, 13,025 prod lines) | steering cells, target grid, reach, damage and removal application, the battle image | tactics and fatigue: decision cadence, mesh interval and depth, surge probability and length, fatigue and recovery, exhaustion, morale floor (`battle/formation.rs:11-44`); cinematic lethality and casualty policy: target removals, press exposure, fatal share, pursuit lethality (`battle/combat.rs:40-80`) |
| bed, job and meeting-point allocation (`settlements/allocator.rs`, 2,280 lines; budget `tick_budget.rs:8-9`) | exclusive claims, POI index, path budget | which beds and job slots count (certified houses and certified work points only, `allocator.rs:1243,1298-1306`), staffing priority |
| worker actions (`villager/brain.rs`, 1,577, and the villager AI submodules; generic work orders `npcs.wit:190-271`) | digging, felling, harvesting, placing and hauling with conserved loot, doors, reach | job vocabulary and eligibility (for example which trees or zones a worker may cut), schedules |
| construction cells (generic executor in `plugin_structures`, 1,732 + 3,329 lines; settlement policy in `plugin_structures/settlement_builds.rs` and `settlements/construction*.rs`, 9,592 lines) | per-cell placement paid from storage, repair-stage derivation, the structure ledger | bills, project and order caps (`construction.rs:58,60`), builder stall and shun times (`construction.rs:2144,2146`), borrowing rules; the code split is D65 S7 (`DESIGN.md` §2.5: the reserve check stays on the generic path for every owner) |
| transit custody (`settlements/transit.rs`, 1,097) | departure and arrival custody, transit records | migration weights, thresholds and arrival chances (`migration.rs:15-33`) |
| economy accrual (`settlements/production.rs`, `commerce.rs`, `caravan.rs`) | game-time watermarks, atomic transfers, retry timing | food points per day (`offscreen_production.rs:6`), wages and periods, caravan deadlines, recipes |
| zones and faction relations (`plugin_player::protects_cell`, `battle::faction`) | per-edit and per-hit evaluation | who is allowed and when (war windows) |

**Persist rule-dependent parameters.** A section stores a phase modulo the
decision period (`battle/formation.rs:205-211,419-427,748-760`). Change period
10 → 5 and saved phase 7 never fires. Bind every such executor to an immutable
validated set:

- At admission bound shares, require valid denominators and nonzero periods.
  Derive coefficients once, not per hit (`combat.rs:58-80`).
- Save and restore with battle image (`battle/persistence.rs:134-142`). Refuse
  mismatching deployed rules before first tick. New battles use current rules.
- A11 SIGKILL (`docs/DEFINITION_OF_DONE.md:37`): continue unchanged; reject
  changed rules. Escalate §3.4 lookup overruns to owner; never silently keep
  game rules native.

### 1.2 Our systems

Lines are production lines (`*_tests.rs` excluded) on the base.

**Settlements, including villager work AI.**
- Today: `crates/mc-core/src/settlements/` 39,669 prod / 59,614 test lines
  (126 files); of the prod lines, presentation 8,193 (`ui_menus.rs`, `ui.rs`,
  `ui_map.rs`, `ui_text.rs`, `presentation.rs`), construction 9,592, economy
  6,297 (below). The D65 move set (with villager AI, `plugin_structures`,
  `plugin_settlements`, the command handler) is 54,940 prod lines
  (`DESIGN.md` §1.4).
- Engine services needed: World (blocks, structure executor, zones), Entities
  (binding, membership, work orders, paged NPC reads), the allocation executor,
  Inventory (storage endpoints, carry, equipment), Scheduler (game time, daily
  phases), Storage, Presentation (dialogs, menus, map items, labels),
  Commands, Content (blueprints, recipes, items).
- State today: `settlement/<id>` and `settlement_sequence` checkpoint rows plus
  `JournalEntry::Settlement` WAL images, `transit/<uuid>` rows (`DESIGN.md`
  §1.3, [settlements architecture](../architecture/settlements.md) "Durability
  and plugin boundary"); the structure ledger as plugin-domain KV keys
  (`0013-core-model-v2.md:326-331`); membership and work cursors in the
  villager entity column (`DESIGN.md` §1.2). Target (§1.3): records become
  package-owned native rows with a declared schema, only after D65 C3 and in a
  separate D66 format cutover; membership and cursors stay in the entity image;
  the structure ledger stays with the generic executor.
- Hot paths per tick: `settlements::tick` once per dimension at the commit
  tail (`tick/dimension.rs:465-478`): the allocator under a global budget of
  256 decisions and 4,096 path nodes shared with the brain
  (`tick_budget.rs:8-9`), 8 POI chunks (`allocator.rs:30`), at most 8 projects
  and 8 orders per settlement (`construction.rs:58,60`), army, transit and
  migration (one evaluation per settlement per game day,
  [settlements architecture](../architecture/settlements.md) "Migration policy
  and physical return"); autonomy at chunk environment
  (`tick/dimension.rs:191`: 4 villages, 8 + 2 region queries, 32 binds,
  `autonomy.rs:18-21`); the villager brain right after the allocator
  (`tick/dimension.rs:470`). Production dispatches at most 16 jobs per tick,
  payroll at most 16 contracts per settlement per tick
  ([settlements architecture](../architecture/settlements.md)).
- Measured: `villager-heavy` (20,000 villagers + 100,000 mobs in pens, 100
  bots) MSPT p50 140.1 / p95 157.0 ms, 7.12 TPS, laps not instrumented
  (`docs/performance/PROFILES.md:23,83`); `native-100` without villagers
  `commit.settlements` p50 0.03 ms (`receipts/PerfAfterRename/phases-c.md:109`).

**Armies and battles.**
- Today: `crates/mc-core/src/battle/` 13,025 prod / 12,742 test lines
  (39 files); `settlements/army.rs` 430; `villager/soldier.rs` 273.
- Engine services needed: Entities, the formation and combat executors, World
  (ground), Presentation (spectator bindings, views), Commands, Content
  (weapons as items, `lifecycle.wit:69-83`; mob blueprints).
- State: the battle owner image (phase, battle clock, regiment and member
  identity, orders, morale and weapon timers) in the entities' checkpoint and
  WAL frame, full image first after a checkpoint and patches after
  (`0013-core-model-v2.md:231-247`); `Soldier` in the villager column
  (`DESIGN.md` §1.2). Target: the battle image stays executor state in the
  engine; rosters, orders, war policy and the tactics, fatigue, lethality and
  casualty rules of §1.1 become package data and decisions, and each active
  battle keeps the validated parameter set it started with (§1.1).
- Hot paths: `battle::step` every tick in the entity phase
  (`tick/entity_phase.rs:45-49`) over at most 20,000 soldiers in 128
  regiments (`battle/formation.rs:45,48`); retarget every 10 ticks
  (`battle/targeting.rs:256`), formation decisions every 10
  (`battle/formation.rs:11`), attack decisions every 20 (`battle/combat.rs:16`),
  so about 2,000 retargets and 1,000 attack decisions per tick at 20,000
  soldiers [INFERENCE: soldiers / cadence, assuming staggering];
  `soldier::attacks` at the entity tail (`tick/dimension.rs:268`).
- Measured: 22,000 units MSPT p50 25.1 / p95 35.0 ms, entity phase mean
  15.5 ms, `battle::steering::step` 3.3 ms per tick
  (`receipts/BattleMsptRnD/OWNER-REQUEST.md:20-34`); a 10k battle p50 38.1 /
  p95 85.9 ms (`receipts/BvBattleLethality/TENK-COST.md:29`).

**Realms (new, nothing to move).**
- Rules: owner D62 ([owner decisions](../settlements/OWNER_DECISIONS.md)
  "Realms, vassals, tribute and sieges", lines 363-389); plan and core API gaps:
  `receipts/Stage3/D62-REALMS-PLAN.md` (steps 0-7, lines 12-22; API points,
  lines 33-69; fit with D65, lines 73-77).
- Engine services needed: Settlements (query, steward, war declaration and
  outcome, muster), Players, Storage, Inventory (tribute is a real transfer),
  World zones with a war-window exception as data, Presentation (map item,
  dialogs), Commands, Scheduler.
- State (as in `DESIGN.md` §2.7): the treaty terms (vassalage, tribute amount
  and due dates), ransoms and the chronicle are owned by the realms package as
  bookkeeping (step 3), never `SettlementRecord` fields; the settlement records
  hold the native war state, the steward and the peace or surrender outcome with
  a reference to the treaty; from step 4 the material obligation (tribute owed)
  is a native row with one owner that changes only in the same typed operation
  as the payment that settles it (§4).
- Hot paths: none per tick; command cadence, 10–200 players
  (`OWNER_DECISIONS.md:382`). Damage legality and protection are evaluated
  natively from package data, never by a guest call per hit (§3.3).

**Economy.**
- Today native, in `settlements/`: `production.rs` 1,695, `caravan.rs` 1,173,
  `commerce.rs` 1,144, `economy.rs` 508, `autocraft.rs` 457,
  `economy_customization.rs` 416, `offscreen_production.rs` 362,
  `economy_commands.rs` 298, `production_delivery.rs` 244 (6,297 lines).
  Packages: `krasnokamen-economy` (633 source lines, the virtual-money ledger)
  and `basic-economy` (1,127, shops through inventory menus and
  inventory-storage transactions), in `solaris-default-plugins` 38a9c30.
- Engine services needed: Inventory, Entities (work orders and caravan
  movement), Scheduler, Storage, Presentation (menus), Commands, and typed
  native economy operations with durable receipts (§1.3).
- State: economy policy in each settlement record's post-image, goods in native
  containers and villager carry (Decision 006 S4, `git show
  1ada2ceb9:docs/decisions/0013-core-model-v2.md` lines 101-158); money in plugin
  KV ledgers. Target: rules and ledgers in package records; goods stay engine
  custody; every payment, wage or tribute that moves goods is one typed native
  operation.
- Hot paths: the production and payroll cursors above, daily consumption once
  per 24,000 game ticks per settlement; production portions and caravan
  walking are executors (craft receipts `npcs.wit:591`, orders `npcs.wit:374`).

**Computer.**
- Today: `crates/mc-edge/src/computer.rs` 459, `screen.rs` 1,091,
  `screen_service.rs` 248 lines; the `computer` package is a client content
  bundle only (`computer/plugin.toml`, 36 lines of guest source).
- Engine services needed: World (block-use events), Presentation (UI flow),
  Players. Authorization of every open and input (operator level 4, local-only,
  online auth), revocation, the process bridge and the screen frame stream stay
  in `mc-edge` (`0018-in-game-computer.md:14-20,29-48,118-141`).
- State: none persisted (`0018-in-game-computer.md:47-48`).
- Hot paths: none in the tick.

### 1.3 Records, commit and recovery

**Engine custody:** items, bodies, blocks and their revisions. Queue → native
apply → one tick WAL frame with all touched post-images → answer after append
ACK (`core/tick_loop.rs:86-89,293-332`, `core/journal.rs:763-781`). World
publication may follow enqueue. ACK is not directory fsync (`journal.rs:727-745`;
`0013-core-model-v2.md:215-216`).

**Atomicity:** one explicit operation, not a shared frame or request ID.

- **Inventory-storage** (`crates/mc-core/src/plugin_player.rs:257-272`): one
  live session inventory plus own KV. No durable operation ID or new receipt
  in API cut. "A missing answer does not establish refusal and must not trigger a
  blind retry" (`commands.wit:392-394`). After reopen require consistency and
  no second debit on spent KV version from a **new live session** of that player.
- **Domain operation** (`plugin.rs:823-857`): same ID and payload after lost
  answer return durable result. Changed payload → `operation-conflict`.
  `operation-status` reads these receipts only. Check storage version guard at
  apply and include in resubmission comparison; no replay check or guard write.
- **Planned economy/settlement actions** (wages, purchases, tribute, founding,
  hiring): use domain operations to validate and commit records, custody,
  membership and receipt together, never transfer then KV write. Test refusal,
  lost reply, reopen and resubmission through real host, not direct `execute`
  (`plugin_player_tests.rs:92-136`). D45 checkpoint-only durability is for new
  independent state, never custody or resubmission (`0013-core-model-v2.md:553-555`).

**Storage:** keep engine-unread bookkeeping in 4,096-byte string KV, one
`plugins` checkpoint row (`core/journal.rs:1271-1279`, `crates/mc-script/src/limits.rs:66`).
Required custody, obligations, permissions and membership need separate native
rows with touched-only WAL like `settlement/<id>`. Derive bounds per kind from
real records and check before custody changes; 16 MiB storage envelope is not
an ABI or record budget (`crates/mc-world/src/native/checkpoint.rs:30`). WIT
passes call-owned values, pages, changes, opaque IDs and revisions, never rows,
slots, pointers or `TickState`. Entity image retains membership/work cursors;
transit and reservations stay native.

**Schema:** declare package owner, independent schema version and bounded typed
validator in world contract. Live/offline recovery and WAL verification must
check every image without guests, in shared batch decoder before routing/fold.
Refuse missing owner/codec, unknown version or corruption before serving; no
later replacement or tombstone may hide it. Keep referential/custody checks at
current stages (D65 C1, `receipts/CoreUnload/DESIGN.md:39-43`, §2.8, Q2/Q7).
Bounded KV strings (`crates/mc-script/src/validation.rs:143-171`) and startup
identity without package versions (`crates/mc-core/src/plugin_startup.rs:190-195`)
are not schema validation.

**Cutover:** no `SettlementRecord` field leaves before D65 C3 passes §4 step 0.
Use separate single-writer D66 cut, never dual write or change format inside
D65 (`receipts/CoreUnload/DESIGN.md:23-27`). Q4: preserve format or convert
checkpoint + WAL offline into a new directory with custody/high-water checks.
Reset only explicitly owner-declared disposable worlds.

## 2. API: named, versioned engine services

### 2.1 Today: `krasnokamen:plugin@0.9.0`

- 18 WIT files, 3,835 lines in `crates/mc-script/wit/`. The world imports
  `host` and `command-permissions` and exports `lifecycle`, `events`,
  `precommit` (`plugin.wit:11-19`).
- Effects are return values: `on-events` returns `list<command>`
  (`events.wit:640`); `command` is one variant of 21 cases
  (`commands.wit:526-574`), `event` one variant of 30 (`events.wit:586-635`);
  domain families go through one `operation` envelope that also carries the
  storage version guards (`domain-operations.wit:10-25`). Imports are
  deliberately tiny: "no import here may take a world lock, wait for a chunk,
  or block on I/O" (`host.wit:1-6`).
- One version for everything, matched exactly
  (`crates/mc-script/src/version.rs:41-48`, checked at `manifest.rs:872`): any
  WIT change rebuilds every package ([plugin contract](../plugins/CONTRACT.md),
  "The contract is"). Capabilities are 19 strings plus `custom_payload:<name>`
  channels (`manifest.rs:301-323`).
- Production use: the first-party packages send messages, use storage (get,
  CAS, batch CAS, operation status), zones, teleport, timers, inventory menus
  and inventory-storage transactions, and read player, command, zone, timer and
  world observation events. No production package uses `npcs`, `npc-routes`,
  `settlements`, `world-structures`, inventory operations or
  `client-presentation`; the host fixture `sdk/rust/examples/hello` exercises
  them. `spawn-entity` is used by the supported example
  `sdk/rust/examples/sky-creeper/src/lib.rs:36-45`. `before-damage` exists in
  WIT (`precommit.wit:146`) but the runtime admits only build hooks
  (`crates/mc-core/src/plugin.rs:636`).
- Gaps our gameplay needs: dialog clicks ([dialogs](../DIALOGS.md), line 88),
  block-use callbacks (`0018-in-game-computer.md:14-17`), war, army, steward
  and map points (`D62-REALMS-PLAN.md:33-69`).

### 2.2 Request path: admission, execution, result

Keep today's phases in the first cut:

1. **Enqueue:** import returns only a local correlation ID. Bound callback to
   32 requests including timers (`limits.rs:29`, `crates/mc-plugin-host/src/host/clock.rs:105-115`).
   Charge bytes on enqueue, before staging. Either overflow fails the callback.
2. **Return:** validate all DTOs and capabilities; reserve batch with
   `try_reserve_many` (`crates/mc-script/src/route_authority.rs:1323-1383`).
   Trap, exhausted budget, `plugin-error`, late import failure or refusal drops
   all buffered requests and staged timers (`delivery.rs:28-35,66-84`). Never
   undo synchronous host-local imports (§2.4), e.g. immediate grant-table
   replacement (`crates/mc-script/src/command_permissions.rs:145-152`).
3. **Apply:** `plugin::pump` runs before dimension tick (`crates/mc-core/src/tick.rs:753`).
   Recheck sessions, owners, revisions and reservations per request
   (`plugin.rs:1270-1291`). Damage enters merge (`tick/dimension.rs:273-276`).
   Two imports are two operations, not one atomic batch.
4. **Answer:** no guaranteed reply or extra callback. Storage/inventory-storage
   return request ID; domain also returns operation ID (`host/conversion.rs:192-202`).
   Zone replies identify zone only; concurrent requests there are indistinguishable
   (`commands.wit:207-212`, `conversion.rs:203-211`). Menu open/close are
   fire-and-forget (`commands.wit:552-559`). Committed results go to requester
   only after append ACK (§1.3).

### 2.3 Delivery order

- **FIFO per lane only.** Keep existing arbitration between observations,
  coalesced server tick/timers, events and answers (`crates/mc-script/src/route_authority.rs:1197-1232`).
  `sequence` is a type; `first-sequence` = 0 (`events.wit:20-23`,
  `crates/mc-plugin-host/src/host/conversion.rs:290-296`, `clock.rs:79-83`).
- Preserve callback count and order: one call per event per interested package
  (`host/lifecycle.rs:458-474`), answers only to requester. Due timers share
  staging, ≤8 callbacks/pushed tick and ≤256 pending timers/instance
  (`crates/mc-plugin-host/src/timers.rs:20,27`).
- **Transient refusal** (pressure, full ledger, departed player): ordinary
  delivery drops batch and reports `command-batch-rejected` even without
  `commands` import; no right to send another request (`delivery.rs:92-102`).
  Timer delivery drops pushed tick's batch and staged schedule, keeps previous
  schedule, redelivers due timers later without notice (`clock.rs:150-166`).
  Already applied synchronous imports stand.
- Never regroup A/B/A or merge independent batches. Future aggregation only
  for adjacent same-service events in one lane, phase and tick. Native seal
  order and boundaries cannot depend on guest completion.
- Deterministic results/replay require identical tick admissions, not just
  request lists. Use persisted game-time watermarks (`0023-offscreen-settlement-simulation.md:54-61`).
  Host tick follows WAL through `/tick freeze` (`crates/mc-core/src/plugin/events.rs:122-130`,
  `tick/dimension.rs:514`).

### 2.4 Services

- **Service = one WIT package** `krasnokamen:<service>@<version>` with one
  interface per capability. Request functions are enqueue-only imports (§2.2);
  each service exports one handler interface for its events.
- **Synchronous host-local imports** (Argon2 `password-hash`/`password-verify`,
  `host.wit`; permission publication, `command-permissions.wit:8-21`; `log`;
  `plugin-id`) are not requests: they never touch the world and are not queued.
  Their effect is immediate and outside the batch-drop guarantee of §2.2.
  Which phase may call which is listed in §2.5.
- **Runtime service** `krasnokamen:runtime`: lifecycle, scheduler (game-tick
  timers, `commands.wit:340-369`), log and identity, the shared failure enum
  (`operation-types.wit`), the batch-rejected notice. There is no per-tick
  callback: Roblox's `RunService.Heartbeat` runs scripts every frame, which
  `0013:564-565` rejects.

| Service | Interfaces | From today's WIT | Roblox analogue |
|---|---|---|---|
| `runtime` | lifecycle, scheduler, log, handler | `lifecycle.wit` (minus the contribution), timers in `commands.wit`, `host.wit` log/id, `types.wit`, `operation-types.wit` | `RunService` (without per-frame scripts) |
| `content` | items, recipes, block tools, worldgen rules, mob blueprints, record schemas | `lifecycle.wit:13-110` startup contribution | packages and assets |
| `players` | roster, messaging, teleport, session, auth | send-message, broadcast, list-online-players, teleport, disconnect, unlock-session; `host.wit` password functions; join/leave/chat/death events | `Players`, `TextChatService` |
| `commands` | invocations, permissions | `command-permissions.wit`, command-invoked | chat commands |
| `storage` | kv, operation status | `storage.wit`, storage commands; record rows come with step 4 (§1.3) | `DataStoreService`, but WAL-durable and fenced with custody |
| `world` | blocks, zones, structures, observations, build rule, time | `world-structures.wit`, `world-events.wit`, zone commands, `precommit.before-build` | `Workspace` |
| `entities` | npcs, work, orders, routes, spawn | `npcs.wit`, `npc-routes.wit`, spawn-entity | `Humanoid`, `PathfindingService` |
| `inventory` | endpoints, transfers, reservations, transactions, menus | `inventories.wit`, inventory-storage transaction, inventory menus | — |
| `presentation` | Loader views, dialogs, sounds, map items, payload channels | `client-presentation.wit`, plus the gaps above | `ScreenGui`, `RemoteEvent` |
| `settlements` | query, actions, handler | `settlements.wit` | — (game-specific) |

We borrow Roblox's named services, not its dynamic `GetService`, per-frame
`Heartbeat`, cloud save semantics or permanent compatibility. References:
<https://create.roblox.com/docs/reference/engine/classes/DataModel>,
<https://create.roblox.com/docs/scripting/services>,
<https://create.roblox.com/docs/scripting/capabilities>.

### 2.5 Manifest, rights and the component world

`[services]` names the interfaces a package may link, nothing more. Everything
else stays a separate declaration with its own check, as in the current
contract ([plugin contract](../plugins/CONTRACT.md), "A minimal server-only
component", "Custom native mobs" and the permission sections):

| Declaration | Grants | Checked at |
|---|---|---|
| `[services]` | which interfaces are linked and which handlers the host may call | startup: the component's actual imports and exports equal the declared interfaces and versions; an undeclared import or export refuses |
| `events` | which events are delivered | startup: the event name exists (`manifest.rs:878-893`) and the service's handler is exported |
| `player_commands`, `command_permissions` | command roots and their nodes | startup: the `commands` handler is exported; admission: the grant table on the tick thread |
| `permission_provider` | the one live permission publisher | startup: at most one package; other importers are answered `false` (`command-permissions.wit:8-21`) |
| `custom_payload:<name>` | one Play channel | startup: one owner per channel (`manifest.rs:319-321`) |
| `spawn_entity_types` | exact entity types the package may spawn | admission, per request (`manifest.rs:407-408`) |
| `hooks` | precommit registration | startup; a hook answers a decision and nothing else (`precommit.wit:1-25`) |
| `death_graves` | a deployment surface that changes native death custody for every player (`docs/plugins/OPERATIONS.md:150-159`); kept by the audit for `graves` (`receipts/PluginDupAudit/AUDIT.md:45`) | startup: declared in the manifest, at most one declaring package (a second refuses the deployment before start, `crates/mc-core/src/plugin.rs:593-612`); deploying the package is the operator's authorization, never implied by a service |
| `[client]` bundles and their permissions | Loader content and rights | startup sha256 and Loader negotiation (ADR 0010) |
| `[worldgen]`, `required_features` | authored data the core must load | startup, as today |

**Phases.** One component is instantiated in two stores with one linker, as
today (`crates/mc-plugin-host/src/host/lifecycle.rs:193-214`). Wasmtime
resolves all of a component's imports before the first call (Wasmtime 36,
`runtime/component/linker.rs:197-213`), so the startup store links the same
declared functions; what each phase may do is enforced at call time, as
`allow_import` does today (`crates/mc-plugin-host/src/lib.rs:313-320`,
`instance.rs:574-640`). Enqueue imports are new, so their phase rule is new;
host-local calls keep today's rule (only hooks refuse them). The first cut
does not forbid the KDF in the startup store: that would be a tightening no
package needs.

| Phase | Enqueue imports | Host-local calls allowed (as today) |
|---|---|---|
| startup store: component initialization and `configure` (returns only a contribution, `lifecycle.wit:123-128`) | refused: the call fails the phase | `log`, `plugin-id`, `password-hash`/`password-verify`; `publish` answers `false` (the startup instance is handed no permission table, `host/lifecycle.rs:193-218`) |
| runtime store: component initialization, before `init` | refused: no callback batch exists yet | `log`, `plugin-id`, `password-hash`/`password-verify`; `publish` answers `false` (the table is handed over after instantiation, `host/lifecycle.rs:212-218`) |
| runtime store: `init` and ordinary handlers | allowed (§2.2) | `log`, `plugin-id`, `password-hash`/`password-verify` (auth packages), `publish` (the provider only) |
| hooks (`precommit`) | refused | `plugin-id` only; a hook answers its decision (`precommit.wit:12-17`) |
| `shutdown` (best effort, returns no commands, `lifecycle.wit:135-138`) | refused | `log`, `plugin-id`, `password-hash`/`password-verify`; an old generation cannot publish to the live table ([plugin contract](../plugins/CONTRACT.md), lines 229-230) |

Example: today's `krasnokamen-towns` (capabilities `storage`, `zones`,
`player_queries`, root `town`, timers) after the cut. Its current
`events = ["server.started"]` is dropped: no contract event carries it
(`events.wit:586-635`), and towns loads its state from `init`
(`solaris-default-plugins` `sources/krasnokamen-towns/src/lib.rs:986-1001`).

```toml
id = "krasnokamen-towns"
name = "Krasnokamen Towns"
version = "0.2.0"
entry = "plugin.wasm"
player_commands = ["town"]

[services.runtime]
version = "0.1.0"
interfaces = ["lifecycle", "scheduler", "log", "handler"]

[services.players]
version = "0.1.0"
interfaces = ["messaging", "roster", "handler"]

[services.commands]
version = "0.1.0"
interfaces = ["invocations"]

[services.storage]
version = "0.1.0"
interfaces = ["kv", "handler"]

[services.world]
version = "0.1.0"
interfaces = ["zones", "handler"]
```

```wit
package krasnokamen-towns:guest@0.2.0;

world towns {
    import krasnokamen:runtime/log@0.1.0;
    import krasnokamen:runtime/scheduler@0.1.0;
    import krasnokamen:players/messaging@0.1.0;
    import krasnokamen:players/roster@0.1.0;
    import krasnokamen:storage/kv@0.1.0;
    import krasnokamen:world/zones@0.1.0;

    export krasnokamen:runtime/lifecycle@0.1.0;
    // timer-fired, command-batch-rejected
    export krasnokamen:runtime/handler@0.1.0;
    // command-invoked for /town
    export krasnokamen:commands/invocations@0.1.0;
    // online-players answers
    export krasnokamen:players/handler@0.1.0;
    // storage get and CAS answers
    export krasnokamen:storage/handler@0.1.0;
    // zone command answers
    export krasnokamen:world/handler@0.1.0;
}
```

### 2.6 Versions and breaking changes

- First cut requires exact agreement among manifest, actual component imports
  and exports, and host per service before world open. Wasmtime 36 (`Cargo.lock:4055-4056`)
  supports [semver lookup](https://docs.rs/wasmtime/latest/wasmtime/component/struct.Linker.html)
  before type checking. Lookup alone proves neither type equality nor unchanged
  imports after growth. Do not use it initially.
- Before 1.0 every service change is an incompatible minor bump. From 1.0 only
  new optional import interfaces are additive; never require them of older
  binaries. Breaking: existing function, record or variant changes (even added
  event cases), new required exports. Only then consider import-only semver
  lookup, testing unchanged unrelated components.
- Bundle breaking changes: WIT, host, SDK, importers, exporters, transitive
  shared-type users and live pack/matrix pins. Release notes name service and
  both versions. One host version; unlike Roblox, no adapters or deprecation
  window ([P6](../../DECISIONS.md#product)).
- First cut rebuilds every retained guest and refuses old monolith 0.9.0 before
  opening. Later cuts must load an unchanged unrelated service component while
  refusing incompatible ones before world open. API cuts preserve serialized
  DTO bytes including answered requests in receipts (`plugin.rs:942-955`).

### 2.7 What the cut deletes

- `package krasnokamen:plugin@0.9.0` and its world (`plugin.wit:11-19`), the
  manifest `api` key and the single-version check (`version.rs:41-48`), replaced
  by per-service exact checks (§2.6).
- The `command` and `event` variants and `on-events`
  (`commands.wit:526-574`, `events.wit:586-640`), replaced by per-service
  request imports and handler exports with the same call count and order
  (§2.3).
- The WIT `domain-operations.wit` envelope (lines 10-25). Its storage version
  guards stay on the native request itself: they are checked at apply and are
  part of the resubmission comparison of an operation id (`plugin.rs:836-857`);
  a separate storage CAS would not replace them.
- The 19 capability strings (`manifest.rs:301-319`); `custom_payload:<name>`
  becomes its own declaration (§2.5).
- Dead contract: `precommit.before-damage` (refused at runtime,
  `plugin.rs:636`) and `hook-actor.environment`, which no path produces
  (`D62-REALMS-PLAN.md:55-61`). Damage legality for realms and war comes back
  as engine data rules (§3.3), not a per-hit hook.
- Families without a production consumer (§2.1) stay where a move in §4 or a
  supported SDK example uses them (`spawn-entity`: sky-creeper); the cut lists
  each with its consumer and deletes the rest.

### 2.8 Services provided by a package

Until step 5 the engine serves `settlements` to realms
(`crates/mc-core/src/plugin_settlements.rs`). Then the settlements package
becomes sole provider. Keep originating consumer, actor and provider distinct.

1. **Attest:** extend host plugin ID/generation provenance and non-cloneable
   admission (`crates/mc-script/src/route_authority.rs:1368-1382,1042-1059`,
   `command_admission.rs:247-257`). Record consumer package/generation, actor
   from attested input and correlation ID under a runtime host-issued handle.
2. **Route:** deliver asynchronously as event with bounded eventual answer.
   Provider names only the handle in its typed operation. Reject unknown or
   wrong-provider handles. Host attaches parties from its own record, not guest
   fields. Native owner verifies current actor rights and registered provider's
   rights to its own records. Never transfer rights to consumer.
3. **Commit:** messages commit nothing. Custody success requires native commit
   and append ACK. Bind durable receipt to provider, consumer package, stable
   actor (player UUID, not session) and operation ID. After reopen route again
   with new handle; same parties and payload recover stored outcome (§1.3).
   An old receipt never authorizes a new mutation.

## 3. Performance guard

### 3.1 Cost model of the boundary

For one move, per tick:

- **Tick thread (adds to MSPT):** building the events the package subscribed
  to, converting and applying its admitted requests in the pump, and native
  evaluation of the data rules it declared. These are O(events + requests +
  rule evaluations), never a guest call per entity.
- **Host thread (off the tick, competes for cores):** callbacks × fixed call
  cost (fuel refill and epoch re-arm,
  `crates/mc-plugin-host/src/instance.rs:12-14,123-132`; canonical-ABI entry
  and exit) + imports × enqueue cost + bytes lifted and lowered × per-byte
  cost + guest work × the Wasm-to-native factor. One thread serves every
  package, one callback at a time (`crates/mc-plugin-host/src/host.rs:1-10`,
  [callback limits](../plugins/OPERATIONS.md#callback-limits-and-backlog)). On the reference box the server
  gets four physical cores (`PROFILES.md:42-44`), shared with the parallel
  entity phase, so host CPU is not free.
- **Native fan-out:** group members touched per request and native checks per
  hit or cell driven by package data. These, not the request count, measure
  the work.
- **Latency:** at least one tick from event to effect; a request can be
  refused as stale ([plugins](../PLUGINS.md), introduction).
- **Hard bounds:** 32 requests per callback, 256 queued commands, 1,024 queued
  events (`crates/mc-script/src/limits.rs:29,31,33`); 8 MiB per host call,
  50 M fuel per call, a 30 s wall guard
  (`crates/mc-plugin-host/src/limits.rs:80-100`); 256 pending timers per
  instance and 8 timer callbacks per pushed tick (`timers.rs:20,27`). 256
  queued commands is an outstanding limit, not a per-tick throughput. Past a
  quarter of the event bound the core refuses new plugin commands, and
  unrefusable events past the bound halt the world
  ([callback limits](../plugins/OPERATIONS.md#callback-limits-and-backlog)).
- **Unmeasured:** the fixed call cost, the per-import and per-byte costs and
  the Wasm factor. The host's limits are "deliberately conservative starting
  points, not measured budgets" (`crates/mc-plugin-host/src/limits.rs:9-12`);
  no boundary benchmark exists. The first move measures them (§4.1).

### 3.2 Against A3: peaks, not means

A3 is 100+ players and 100k+ freely roaming mobs at 20 TPS
(`docs/DEFINITION_OF_DONE.md:29`): 50 ms per tick. Today `native-100` (mobs in
roofed pens, `PROFILES.md:82`) runs at p50 63.45 ms, 15.17 TPS and
`villager-heavy` at p50 140.1 ms, 7.12 TPS (`PROFILES.md:22-23`). Those are pen
profiles, not A3; A3 claims come only from the free-roam `horizon-100-roam`
scenario the definition of done names (`DEFINITION_OF_DONE.md:27,29`). The tick
is already over budget, so a move may add no per-entity work to the tick
thread, and its host-thread work must fit in spare core time at the **peak**,
not on average.

- Per-entity guest decisions cannot fit: 20,000 soldiers make about 3,000
  target and attack decisions per tick (§1.2, [INFERENCE]).
- A general order to 20,000 fighters needs at least 313 requests at 64 members
  each (`npcs.wit:473-483`), more than the 256-command outstanding capacity
  (`limits.rs:33`, a bound on commands waiting at once, not on commands per
  tick). A regiment order therefore names the regiment id and revision and the
  engine resolves membership natively, or it goes in bounded portions whose
  added delay is measured.
- 1,000 settlements cannot each hold a package timer (256 per instance, 8
  callbacks per tick). One package timer drives a native due queue that hands
  the package a bounded page of due settlements per call. A once-per-day
  evaluation of 1,000 settlements averages 0.04 per tick, but its peak is
  whatever the due queue releases at once; the page bound sets it.

### 3.3 Rules for gameplay packages

1. No guest call per entity, per cell or per hit; executors stay native.
2. **Rules as data.** Tactics, fatigue, lethality and casualty parameters,
   protection zones with war-window exceptions, faction relations, recipes,
   blueprints, migration weights and wage parameters are tables a package
   pushes; the engine evaluates them per hit, edit or decision (§1.1).
   Precedents: zone allow-lists enforced natively for everyone
   (`solaris-default-plugins` `krasnokamen-towns/README.md:5`), ADR 0016
   blueprints, the zone gate in `D62-REALMS-PLAN.md:63-69`.
3. **Group requests by handle.** A regiment, household or settlement is named
   by id and revision; per-member lists are bounded portions with per-member
   outcomes (`npcs.wit:665`).
4. **Delivery as today** in the first cut (§2.3); later aggregation only under
   the rules there.
5. **Due-driven, paged.** Policy runs on scheduler timers and native due
   queues at its own cadence, never by polling every tick.
6. **Filtered and aggregated observations.** The engine builds only events a
   package subscribed to, sheds observations per package as now
   ([callback limits](../plugins/OPERATIONS.md#callback-limits-and-backlog)), and reports aggregates (for
   example casualties per regiment per interval) instead of per-hit events.
7. **Paged snapshot reads** (`settlement-page`, `npc-page`) instead of
   per-entity queries.

### 3.4 A/B rule for every move

Pin frozen B (before) and A (after) with `tools/dev/pin-release --no-incremental`.
Name both trees in receipts. Same reference machine, quiet `tools/dev/mem-run.sh -x -p`
inside `tools/dev/measurement-windows`.

- **Separate overhead gate:** plugin-free `native-100` (pens) and `explore-20`.
  Neutral or confirmed improvement passes. Any reproducible slowdown beyond
  noise goes to owner with cause, however small. Inconclusive blocks merge.
- **Loaded boundary:** pair identical post-audit packages, world and scripted
  commands. Require nonzero callbacks, requests and completed effects on both.

| Move | Required load |
|---|---|
| Computer | `explore-20`, active terminal and viewed screen |
| Realms | 200 players (`D62-REALMS-PLAN.md:25-26`); report same-pin off/on feature cost separately from ABI |
| Economy / settlements | `villager-heavy`, `core_bench peaceful100`, one Spain trial (`DESIGN.md` §4) |
| Battles | 10k and 22k takes (`tools/battle/run-battle.py`) and battle tick micro test |
| Any A3 claim | `horizon-100-roam` |

**Report three alternating pairs B,A,B,A,B,A.** Include TPS; MSPT p50/p95/p99/max;
moved-system laps (`MC_CORE_PHASE_LOG`); host CPU; callback/import counts;
callback p50/p99; request-to-effect latency; peak backlog; refusals and lost
events. Report paired deltas, B/B noise (three B runs' spread), peak and mean,
never cross-pair mean (`DESIGN.md` §4).

**Apply in order** to full paired MSPT p50 and p95 deltas, never subtract noise:

1. New loss of required events fails regardless of speed.
2. TPS below 20 where B held 20 goes to owner first.
3. Noise ≥5% or pairs disagreeing in sign beyond noise: inconclusive, no merge;
   repeat longer or quieter.
4. All pairs within noise: neutral. Reproducible improvement beyond noise passes;
   report it.
5. All three reproducibly worse beyond noise: **small** only if both metrics
   stay under 5% worse in every pair; land with numbers. ≥5% on either metric
   in any pair is **large**; owner first.
6. Any other mix, including one worsening and two neutral pairs: inconclusive,
   no merge, remeasure as in 3.

D66 Q1 accepted this order. Main later added 6 conservatively for unmatched
patterns. Main reports exact numbers per move.

## 4. Migration order

Both reviewers chose this order. Step 1 can parallel step 0. Realms preparation
can parallel computer only after owner D62 GO.

**0. D65 settlements crate, in progress.** S0–S8 then C1–C3 (`DESIGN.md`
§3.2–3.3). Rev. 2 not accepted: `receipts/CoreUnload/REVIEW-sol-r2.md` open
items remain C3 gates. Duplicate-plugin deletions belong to D66.4 audit. Require:

- S0 byte oracle: same stages/ticks, fixed salt and UUIDs, separate base-vs-base
  processes, three isolated controls (§2.9, lines 44–47).
- S6 separate sequential cut of typed synchronous owner-thread calls (§2.4,
  lines 36–38); S7 generic `Begin` reserve check for every owner (§2.5 Q4).
- C1 shared batch decoder checks every schema before routing/fold (§2.8, lines
  39–43). Prove offline via `recover_offline` → `encode_checkpoint`, export,
  custody and crash censuses, not `compact` (§2.9). Require release speed gate (§4).

| Step | Move | Prerequisites |
|---|---|---|
| 1 | Service cut (§4.1) | Independent of 0 |
| 2 | Computer identity and UI. Keep open/input authorization, revocation, process bridge and streams in `mc-edge`, never Wasm FIFO. Smallest cut; tests presentation/block events without data migration or tick cost. | 1 |
| 3 | Separate realms package (`OWNER_DECISIONS.md:371-372`), first `settlements` consumer. Treaties, vassalage, tribute amounts/dates, capitulation, chronicle and map. Bounded KV bookkeeping only (§2.7): no engine reads, payments or arrears consequences yet. | 1, owner D62 GO, native war; D65 S2 before new settlement operations except steward (`D62-REALMS-PLAN.md:73-77`); D63 map v2 for map; captive state for ransom |
| 4 | Economy rules and ledgers. Low-frequency custody proves typed native payments/wages with receipts. One native tribute obligation owner, atomic settlement, arrears as casus belli. Engine retains goods. | 1, accepted D65 C3 (not C1), separate D66 single-writer cut (`DESIGN.md:23-27`, §1.3), declared native schemas. Only tribute and arrears also need 3. |
| 5 | Settlements on WIT (D66.3): founding, growth, certification, households, districts, migration, presentation, commands, executor rules. Switch sole service provider (§2.8). | 4 |
| 6 | Hottest path last: armies and battles. Move rosters, staging, orders, war, tactics, fatigue, lethality and casualties out of `formation.rs`/`combat.rs` as data and decisions. Keep executors and saved validated parameters. | 5, independent battle-core and battle-image persistence reviews, A11 SIGKILL continuation and changed-rule refusal |

### 4.1 First move: the service cut

1. Split `crates/mc-script/wit/` into §2.4 packages at `0.1.0`. Change
   envelopes only; preserve records, persisted DTO bytes, pump phase, request
   path, call count, order and staging (`delivery.rs:28-35`). `mc-plugin-host`
   links declared interfaces with exact versions. `mc-script` uses `[services]`
   instead of `api`, global check and capability strings. Keep §2.5 declarations;
   delete §2.7 dead contract.
2. Migrate `sdk/rust/krasnokamen-plugin-sdk`, examples, [plugins](../PLUGINS.md),
   [contract](../plugins/CONTRACT.md) and [SDK](../plugins/SDK.md). Rebuild all
   retained `solaris-default-plugins`, update live pack and matrix pins together.
3. Benchmark `mc-plugin-host` before (0.9.0) and after in reference `-p` lane:
   no-op, 0/1/32 imports, interleaved services, 1/32/256 fixed-size events,
   byte sweep to callback cap, peak due timers, busy request-to-effect latency.
   Retain both receipts. Derive fixed call, import, byte and fixed-loop Wasm
   costs for later budgets.
4. Require green L2, plugin regressions, rebuilt standard-pack load, old
   monolith refusal before world open, both §1.3 real-host reopen/resubmission
   controls and independent custody review before Main commits. Apply §3.4:
   overhead cannot worsen; report paired plugin B/A TPS/MSPT. Small slowdown
   lands, large requires owner first, inconclusive cannot merge.

No new capability, tick change, gameplay move or aggregation. Add D62 operations
later via `krasnokamen:settlements` 0.x bumps and rebuild importers.

## 5. Why settlements are native today, and what must change first

Settlements began as a plugin (`solaris-settlements`, September 2026, Lua then
Rust over the plugin API). On 2026-10-16 the owner moved them into the core
(«merge settlements straight into the core … but keep the ability to
customize»); committee decision 006 landed slices S1–S4 natively on
2026-10-16/17, and v0.0.8 retired the package. Reasons beyond the owner's
product call, from the October committee study of the Rust package (not a
measured failure of the Lua package):

1. Two controllers of one body: the guest ran housing and work while the engine
   ran movement (`no_ai`), and the 50k-villager budget needed one allocator on
   the tick owner.
2. Split custody steps: a guest-persisted intent, a native transfer, then a
   guest finalize, instead of one WAL batch.
3. 4,096-byte storage values forced sharded records and two-bank publication.
4. No housing API (occupancy, conditional home commit).
5. Out-of-tick latency is fine for rare decisions, not per-resident work.

D66 reverses the product call for our gameplay. Reasons 1, 4 and 5 do not recur
by construction (bodies, allocation and worker execution stay in native
executors). Reason 2 closes only with typed native operations with durable
receipts (§1.3). Still blocking the move back: native package rows with a
declared schema (reason 3, §1.3); one serial host thread with 256/1,024 bounds
and an unmeasured boundary cost (§3.1); API gaps (dialog clicks, block use, war,
army, steward, map, typed economy operations, package-provided services; §2.1,
§2.8); the exact-version monolith that rebuilds every package (§2.1). Step 1
removes the last; steps 4 and 5 remove the rest before any settlement record
leaves the engine. Sources: `git show 1ada2ceb9:docs/decisions/0013-core-model-v2.md`
and `<work>/solaris/.analysis/committee/q006-settlements-into-core.md`.

## Consequences and risks

- **Executor creep:** executors can grow hidden game rules again. Review rule:
  an executor takes data and names no settlement, realm or war concept and no
  tuning constant of our design; a new executor or engine point needs review,
  as the D65 S1 ratchet does for inbound references (`DESIGN.md` §3.2).
- **One host thread** may saturate as packages grow; per-package threads are
  added only after a measurement shows it.
- **Persistence format:** moving settlement records into package rows changes
  their keys and owners; it gets its own persistence review and follows owner
  question 2.
- **Churn:** step 1 rebuilds every package once; afterwards a change rebuilds
  only a service's importers and exporters.
- When the first package-owned service lands, add the D66 row to
  [open transitions](../STATUS.md#open-transitions).

## Rejected alternatives

- **Guest code per entity, per cell or per hit** (settlement brains or battle
  AI in Wasm): `0013-core-model-v2.md:564-565`; at A3 scale it cannot fit the
  queue bounds (§3.2).
- **Keeping game rules inside the executors** and moving only rosters and
  orders: the engine would keep our gameplay (§1.1).
- **One monolithic API version:** today's exact match rebuilds every package
  for any change (§2.1).
- **Widening the string KV** to hold settlement records: one aggregated
  checkpoint row, no schema, no per-record WAL images (§1.3).
- **Roblox-style permanent deprecation:** a compatibility surface of our own.
- **A per-hit `before-damage` hook for war legality:** a guest round trip per
  hit at battle volume; rules as data instead (§3.3).

## Decided with the reviews

Both reviewers agreed these follow from D62, D66 and ADR 0013; they are
decisions, not open questions:

1. Native execution, package rules/data/decisions:
   [§1.1](#11-mechanism-in-the-engine-game-rules-in-the-package).
2. Realms remains a separate package (D62, `OWNER_DECISIONS.md:371-372`);
   package routing starts only at step 5: [§2.8](#28-services-provided-by-a-package).
3. The [§4 migration order](#4-migration-order) is binding; realms preparation
   may parallel the computer step only after the owner's D62 GO.

## Answered by the owner (D66 answers, 2026-11-19)

1. **"Small slowdown."** The complete ordered verdict and separate, stricter
   plugin-free overhead gate are in [§3.4](#34-ab-rule-for-every-move).
   Q1 accepted that order; item 6 is Main's conservative gap closure, not a
   relaxed threshold. Report every move's exact numbers.
2. **Settlement records into package rows: converter or reset?** Q4 accepted
   the [§1.3 format rule](#13-records-commit-and-recovery): preserve the format
   where possible; otherwise convert checkpoint plus WAL offline into a new
   directory with custody/high-water checks. Reset only a world the owner
   explicitly declared disposable, never automatically.

## Reviews

Three rounds by committee-sol and committee-astra (bases `779ef6888`,
`6fce5d95e`, `6dade3c21`): `receipts/EngineADR/REVIEW-{sol,astra}{,-r2,-r3}.md`
on the owner host, outside Git. Every high and medium finding is resolved in
the sections above; the finding-to-section index is in Git history
(`git show 973e6e60e:docs/decisions/0024-engine-and-gameplay-packages.md`,
"Review resolution"). Review acceptance does not claim implementation.

[Architecture overview](../ARCHITECTURE.md) · [Decisions index](README.md)
