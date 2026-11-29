# A11 — live battle continuation across SIGKILL

**A11: FAIL on `47330cbbc285` at the retained-target check.** The original
Horizon continuation driver completed **3/3**: the same battle ran after
restart, PovRed kept his hold and kit, and CamSpec rebound automatically. But
94–95% of per-unit target columns became empty on the first recovered tick in
all three rounds, while the battle clock advanced. This is a measured partial
continuation, not a clean A11 pass.

## Restart sequence

- Clean, nonincremental `pin-release` server from
  `47330cbbc2854ec03faaab88bf2f8b1645affa94`, binary SHA-256
  `725d1f1b90925c7a01ddb23997bfbb5fb0065f32e6f2bd26fa14f2bc23d772b0`.
  Sourced `receipts/D124/D124PackBattle/battle-env.sh`, overrode the world to
  `receipts/BattleYawLive/natural-site-935/world`, seed 935, and unset
  `SERVER_BINARY`. The source marker and store matched `world.sha256`.
- Slot B only, through `scene-slot.sh` and Main's `mem-run.sh -m 12G`.
  Three private clones of the same source. Existing `BattleResume` scene:
  battle seed 42, `field-1k`, 1,500 soldiers per side, 1,200 pre-stage ticks,
  view distance 18. Horizon PovRed and CamSpec used private Xvfb and offscreen
  frame capture; the recorder was a separate client. No laptop FPS or live
  footage claim.
- Reused the historical `real-crash.py` driver (`f93d90fc…`), changing only
  input/output paths and adding a read-only archive of recovery WAL. The
  existing role, kit and strike assertions were unchanged. Each repeat waited
  for live melee and an ordinary strike, captured both clients, killed the
  actual server PID with SIGKILL, and preserved the stopped world and complete
  WAL batches before any reopen. All three server exits were `-9`.
- The shipped `run-battle.py --recover-from-crash` then reopened the same world
  with the same pin and config. Both clients rejoined under the original
  names. No post-recovery `battle setup`, `start`, `live`, `spectate`, `reset`
  or other repair command was sent. The only console commands after restart
  were `battle status`, `save-all` and `stop`. All three recoveries stopped
  cleanly (exit 0); both WAL archives reported no errors.

| Round | First pre-cut strike tick (288 fighting) | Last complete pre-cut WAL → first recovered WAL | Battle-local elapsed | First observed recovered tick: fighting / strikes | Fresh strikes observed after restart |
|---|---:|---:|---:|---:|---:|
| 1 | 4308 | 4369 → 4370 | 612 → 613 | 4448: 1126 / 5 | 1891 |
| 2 | 4366 | 4423 → 4424 | 608 → 609 | 4506: 1121 / 5 | 2525 |
| 3 | 4405 | 4461 → 4462 | 607 → 608 | 4539: 1127 / 7 | 1743 |

The pre-cut observer signalled the cut; it was not the final durable tick,
because the clients took their before-cut captures before the signal was
sent. The first recovered batch has the same WAL identity and begins at
exactly the next tick in every round. The dashboard samples were taken later
and are not substituted for that boundary.

## Role and custody observations

PovRed was the only holder. All three runs preserved his survival role, health
20, side 1 / regiment 1 / file 35, corresponding donor UUID, and all five
kit pieces: one iron spear, shield, iron helmet, iron chestplate and leather.
The durable hold was identical across the WAL boundary. Recovery logged
`moved=false` and the same donor UUID and five kit slots. No dropped-item or
world-wide kit census was performed in this scene.

| Round | PovRed position before = after (x, y, z; blocks) | Kit donor UUID held across restart |
|---|---|---|
| 1 | −157.169, 95.000, 111.422 | `db8b0b09-97be-4fab-95a5-eebbde662a32` |
| 2 | −158.531, 95.000, 110.920 | `8842068d-8d5f-43f5-a83e-197eb476bfc3` |
| 3 | −157.197, 95.000, 111.640 | `1b863260-dd93-4f10-a19e-93ca044e77d5` |

CamSpec carried no kit and stayed in the spectator role. The durable named
binding `CamSpec → PovRed` survived every cut. The server initially logged
CamSpec offline when PovRed rejoined first; after CamSpec joined, the Horizon
camera target changed from PovRed's old entity `1` to his new entity `5103`
in all three rounds. Its position matched the holder after reconnect in all
three; the pre-cut camera was within 0.001 blocks of the holder. The round 1
frames were inspected: PovRed had his spear/shield and survival HUD before
and after; CamSpec showed the live field from the rebound camera. No spectator
was left behind on this **restart/reconnect** path. The separate
[BATTLE-LIVE-SPECTATOR-LEFT-BEHIND](../../docs/bugs/rows/BATTLE-LIVE-SPECTATOR-LEFT-BEHIND.toml)
death/respawn reversal was not run; this does not close that row.

## Battle state at the restart boundary

Decoded the last complete pre-cut `Battle`/`BattlePatch` image plus native
`Entity`/`EntityMotion` poses, and compared them with the first full recovered
`Battle` image and that tick's entity changes. In all three rounds:

- The battle stayed running, with the same 3,000 roster IDs and the same
  regiment, file and original rank for each. The same 17 casualties remained
  removed; 1,491 red and 1,492 blue soldiers were live on both sides of the
  boundary. All 2,983 surviving soldiers kept their UUIDs. The later live
  status reported 10 regiments and 300 horses in each round.
- All ten formation orders and enemy-regiment assignments held; the largest
  regiment-origin change was 0.066 blocks. Among surviving roster members,
  median one-tick movement was 0.000 blocks in each round, with maxima
  0.401 / 0.405 / 0.404 blocks and zero displacements over one block.
- Every existing melee windup retained its exact target, start and weapon
  across the first recovered tick (70/70, 57/57, 48/48). The one recorded
  retaliation grudge remained in rounds 2 and 3; in round 1 its disappearance
  fits the 60-tick age window. No round had pending blows at the boundary.

| Round | Target columns before → first recovered tick | Same actor and target at first tick | Lost columns whose actor chunk was inactive | Occupied columns at recovered +20 / +80 ticks |
|---|---:|---:|---:|---:|
| 1 | 1721 → 92 | 85 | 1532 | 1177 / 1402 |
| 2 | 1688 → 87 | 79 | 1504 | 1144 / 1392 |
| 3 | 1679 → 86 | 77 | 1496 | 1131 / 1390 |

In the ten ordinary pre-cut steps, **91% or more** of the previous step's
actor→target pairs stayed the same. On the restart step, only **4.6–4.9%**
stayed the same. In each round no actor with a nonempty post-restart target
was in a chunk marked inactive by that tick's `SimDebt` record. Another 98
actors with lost columns were in active chunks in each round. This is not an
army respawn or a missing WAL record: the tick was contiguous and other
persisted state was present. Most losses coincide with cold chunk admission:
`battle/persistence.rs` decodes the columns, `battle/columns.rs` gates an
actor on active simulation, and `battle/targeting.rs` clears the target of an
ineligible actor. Targets rebuilt gradually as simulation resumed. The run
exposes that transient loss; it does not establish parity with an
uninterrupted continuation or warrant changing the run's assertions.

## Evidence and remaining acceptance

Raw receipts are under `<work>/receipts/A11BattleResume/`. The combined
command/exit log is `rc6-47330cbbc.log` / `.exit`; round directories are
`real-sigkill-rc6-47330cbbc-{1,2,3}`. Each contains `crash-handoff.json`, the
original `crash-copy/`, `recovery-wal/`, command/config/manifest files,
`server.log`, `recovery.log`, both clients' JSON/PNG captures,
`resume-result.json`, `wal-continuation.json`, and the pre-cut/recovery target
timelines and first-tick target/coverage join. The instrumented driver
(`ac7bf7492d11…`) and read-only WAL summarizer are in the worker's
`.analysis/a11/`.

Existing native/WAL proof is separate: the earlier BattleResume
`capture-boundary-fixed.log` passed 12 scoped tests;
`capture-boundary-negative-control-native.log` reproduced the missing-grounded-
body and unknown-retaliation recovery refusals without those fixes. The
[windup-target promotion receipt](../../docs/bugs/promotions/BATTLE-RECOVERY-UNKNOWN-WINDUP-TARGET.json)
records an additional matched red/restore-green with the real fix hunks
reversed. Historical `MainA11ReconnectControl/horizon-negative-ae3-v1.result.json`
also recorded both clients in Play with the holder's kit intact but a null
spectator binding after a valid cut. Those are historical controls; none is
claimed as a current-tree control for the newly measured cold-target loss.

The [A11 definition](../../docs/DEFINITION_OF_DONE.md#finite-announcement-acceptance)
is not met by the successful driver exits alone. The restart path and durable
state are already described in the [persistence design](../../docs/architecture/persistence.md#battle-decision-history)
and [operating guide](../../docs/OPERATING.md#battle-staging-disposable-worlds-only).
Main owns the independent persistence review and the decision on correcting
first-tick activation/target retention. No production or ledger files changed.
