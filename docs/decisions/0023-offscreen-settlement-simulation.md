# ADR 0023 - Off-screen settlement simulation

**Date:** 2026-11-16  
**Status:** Accepted design; migration transit, migration flows, game-time economy
clocks, and deferred production/consumption are implemented and integrated.
Construction labour and birth credit (slices 4–5) remain planned, not implemented.  
**Related:** [0013](0013-core-model-v2.md) (native authority, one tick WAL),
[0020](0020-entity-checkpoints-at-one-million.md) (entity tombstones),
[0021](0021-build-time-and-crate-split.md) (module cycle),
[settlement jobs](../settlements/jobs.md), [persistence](../architecture/persistence.md).
The retired v1 regional simulation (0005, 0009) is not a precedent.

## Problem

Owner (2026-11-16): accrue production, consumption, construction, births and
migration deterministically outside simulation. Require tested reconciliation,
one native owner and double-count test per accrual, explicit placement policy,
native store + tick WAL only. Fail closed; no duplication or downtime accrual.

## What already advances off-screen

[Runtime](../architecture/settlements.md): simulated = `ChunkWorld::is_active`;
resident = `has_chunk` (wider). Entities stay in memory unless in transit.
Freeze and downtime add no periods. See runtime for legacy clock conversion.

- Payroll accrues in game time, pays from resident treasury. Caravan deadlines
  can expire without movement.
- Outside station simulation, even resident, defer bounded production without
  touching carry/storage. Reconcile via recipe planner and fenced storage on
  active visit when all storage is resident. Drop unaffordable or excess output.
- Charge living body-backed members daily even without jobs. One game-time
  watermark; deferred demand consumes real food on active visit.
- Transit owns absent members' complete images. Require simulated destination
  for due entry. Runtime policy owns migration and resident-death safety.
- Construction, recruitment, births and brains still require simulation. Labour
  and birth credit remain [planned](../STATUS.md#open-transitions).

## Decisions

### 1. Clock and cadence

Use `tick_control.game_ticks(tick)`, not `world.tick`. It stops for downtime
and `/tick freeze`. For unsimulated subjects run only at the system's fixed
period and settlement-ID phase. Count whole periods since persisted watermark;
no work between periods or extra catch-up.

### 2. One owner per accrual

One persisted counter per accrual (`next_due`, job progress, consumption or
labour watermark). One owner chooses active or off-screen path once per period
(e.g. station simulated). Both advance the same counter; no period remains
available twice across load. Never count wall time or write another owner's counter.

| Accrual | Owner | Off-screen rule |
|---|---|---|
| Wages | `commerce` (today) | unchanged authority; its clocks use game time (slice 2, merged) |
| Caravan deadline | `caravan` (today) | `game_deadline` in game time (slice 2, merged) |
| Production portions | `production` | stays its only writer; off-screen periods become deferred portions in the job (slice 3) |
| Consumption | `production`'s consumption owner (slice 3) | food demand per member per game day as a deferred debit |
| Construction labour | `construction` | labour credit in the project (slice 4) |
| Births | `households`/birth path | birth credit, materialised on load (slice 5) |
| Migration | `transit` (slice 1) | durable transit record, below |

Legacy clocks: convert once after WAL fold and restoration of global game time.
`commerce` keeps whole overdue wage periods as one-time `legacy_owed` debit;
`next_due` remains sole watermark. Convert caravan deadlines too. Recovery
neither pays nor forgives valid debt. Refuse inconsistent clocks or overflow.
[Conversion and removal rules](../architecture/settlements.md).

### 3. Block and item placement: deferred materialisation on load

Never edit nonresident blocks, block entities or containers. That would load
and pin every dirty settlement and create competing writers. Keep abstract
portions, debits or credits in owner records. At the first active visit with
required chunks resident, use ordinary physical storage and (planned slice 4)
structure executor under existing WAL/checkpoint fences. Apply affordable
portions within space and drop the rest in that visit; see labour exception below.

### 4. Construction progress (planned, not implemented)

Off-screen construction accrues labour credit in the project (assigned builders
× elapsed game-time periods, capped by the work left in the structure ledger).
No block is placed off-screen. On load the executor spends the credit at an
accelerated, bounded rate with physical materials from storage; credit without
materials stays in the project until materials arrive or the project ends.

### 5. Births (planned, not implemented)

On game-time days evaluate existing household eligibility (bed, food). Accrue
bounded credit, never create off-screen entities. On load realize births in
one tick via the ordinary home-bed path. Transit needs a previously existing
body for recovery and census, so cannot hold unborn UUIDs.

### 6. Migration transit (slice 1)

`settlements/transit.rs` implements `receipts/SpainCulture/IMMIGRATION-DESIGN.md`
("Durable transit record").

1. **Edge:** `edge_point` = farthest standable simulated surface cell along
   bearing ≥16 blocks from anchor, independent of civil radius (owner 21:50).
2. **Refuse before mutation:** founding household; another dimension, conversion,
   wandering, smelting, economic reservation, owed wages or construction work.
   Include borrowed builders: `leave` changes builder profession (Main 2026-11-16).
   Automatic selection/departure also requires release of certified jobs,
   including mine, lumber camp and workshop; empty carry is insufficient.
3. **Depart in one tick:** `households::leave`, capture full WAL images, remove
   bodies without death, insert record keyed by lowest member UUID. Allow 10
   game ticks per block from exit to destination anchor.
4. **Enter:** when due and anchor simulated, restore identical entities at
   reverse-bearing edge, `join` and delete record atomically. Otherwise
   `awaiting_entry`. If destination disappears, try source, nearest settlement,
   then unbound at old destination edge. Accepted deviation: fallback omits
   bed checks; destination policy owns admission.
5. **Retry:** if no edge, try nearest standing foot cell within four horizontal
   and two vertical blocks of anchor. If absent or restoration refuses, log
   first reason, retain custody, retry in 100 game ticks. Deadline runtime-only,
   never alters record/WAL. Cap attempts at four per tick including failures.
6. **Observe:** `transit::tick` returns joined `Arrival` (source, destination,
   household, member UUIDs) to policy that tick only. Native damage records
   deaths, not successful zombie conversions, for seven-game-day safety.
   Allocator → policy → brain ([migration](../architecture/settlements.md#migration-policy-and-physical-return)).

**Record:** source, destination and anchor, departure/arrival game time,
bearing, exit, status, removed household and member WAL images. Only record
owns household in transit. Member images omit household and settlement (codec
forbids household alone); restore on join.

**Recovery:** `transit/<uuid>` checkpoint rows, `Transit` WAL images,
`deny_unknown_fields`. Older binaries refuse unknown kinds; restore pre-upgrade
backup to downgrade. At each committed tick require exactly one world entity
or transit record per UUID. Recovery, offline census and `world custody-census`
reject violations ([custody](../architecture/persistence.md#migration-transit-custody)).
Only return from transit can reverse that identity's tombstone (0020).

**Commands** (Main A): `settlement transit depart <settlement> <household> <destination>`
(current position as exit, full validation), `settlement transit list`. Handlers
in `transit.rs`, parser/tree with settlement commands.

### 7. Reconciliation tests

Each slice lands with native tests on real terrain and a negative control:

- a **double-count test** per accrual: one job, wage or project crosses
  simulated → unsimulated → simulated, with a checkpoint and reopen between,
  and the total equals the elapsed game-time periods exactly; the control
  disables the shared watermark and must count twice;
- WAL-replay disk tests at each new cut (commit, in progress, apply);
- for new custody, one real-process SIGKILL scenario per cut followed by the
  offline census, at least three runs per cut on the laptop lane.

Slice 1's evidence is `transit_disk_tests.rs` (departure published and
unpublished, in transit from the checkpoint row, arrival and its later
checkpoint, and a body-plus-record negative control) and the `transit-crash`
harness profile ([transit custody](../architecture/persistence.md#migration-transit-custody)).
Its controls: a forged published batch that re-adds a member body beside its
record (census FAIL, recovery refuses) and a binary whose departure leaves the
record out of the departure tick's WAL (the departure cut turns red).

### 8. Module boundaries

Each slice owns state, systems, tests and row codec behind a narrow interface.
Use a `settlements` child or top-level module outside the cycle; register once
in `settlements::tick` or command host, not [ADR 0017](0017-tick-system-graph.md).
Registration alone does not cut cycles. Child `crate::`/`super::` refs count
under host. Report integrated `cargo run -p xtask -- code-health` largest
module cycle; never increase it (K5).

## Slices

Write sets are disjoint; each slice owns its tests and docs paragraph.

| Slice | State | Delivers |
|---|---|---|
| 1 Migration transit | integrated | section 6 |
| Migration flows | integrated | runtime policy owns membership relocation and immigrant spawn; weak physical return goals; [migration policy and physical return](../architecture/settlements.md#migration-policy-and-physical-return) |
| 2 Game-time economy clocks | integrated | wages and caravan deadlines stop under `/tick freeze`; double-count test across freeze; one-time legacy conversion (section 2) |
| 3 Production and consumption | integrated | deferred portions and daily food debit; shared game-time watermarks, physical load reconciliation and WAL/recovery tests |
| 4 Construction labour | planned: `settlements/offscreen_construction.rs`, one call in `construction.rs` | labour credit and accelerated application on load |
| 5 Births | planned: `settlements/offscreen_births.rs`, one call in the birth path | birth credit realised through the existing path |

The remaining slices 4–5 depend on sections 1–3 and use the integrated
game-time clock and native reconciliation boundaries.

## Consequences

Deferred production replaces resident-but-inactive production. No chunk loads
for accrual. Portions and daily debit/credit share owner watermarks, settlement
WAL and checkpoint. Runtime idle/retry schedules add nothing. Treasury rules
remain physical; planned credits do not enable construction or births today.
