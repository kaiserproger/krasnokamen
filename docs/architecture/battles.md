# Battles

Staged faction battles run on the native tick. See [staging commands](../OPERATING.md#battle-staging-disposable-worlds-only),
[persistence](persistence.md#battle-allegiance) and `crates/mc-core/src/battle/`.
Moving rules to packages is [planned](../../DECISIONS.md#plugins-and-the-engine).

## Order in the tick

Before EntityStep admission the tick owner prepares one frozen `Frame`, not a
separate graph node. Order: dense columns/member snapshot → formation → target
pairing → steering → combat (archery/cavalry included) → morale → native-slot
drive. A stable formation prefix and derived faction-body/horse tail share one
index for targeting, classification and drive. Refresh slot caches first;
compaction/removal never transfers identity.

Production consumes indexed contexts/columns directly. Stable-ID adapters,
explicit withdrawal/interval controls and fixture rank diagnostics are
`cfg(test)` only. Guarded advance/pursue uses normal order transition effects.
Inactive battles clear projection lengths, not population-sized arrays.
Missing slots mean zero drive and no look.

## Rest and facing

Workers read slot-indexed drive/look arrays. After `Columns::project`,
`battle::facing::project` computes one result per targeted zero-drive row
per battle tick (D36). Both `early_entity_rest` and `MotionInput::facing`
consume it. Rest also requires grounded, stationary, unchanged geometry,
no impulse, hurt or effects.

- **Standing:** rest only on bit-identical stored rotation. Head yaw uses a
  20° dead zone on smoothed bearing, 15°/tick to current bearing; pitch dead
  zone 8°. Body follows client `BodyRotationControl` (75° cone, align over 10
  ticks after 10 stable). Holds return stored bits without journaling. D48
  lazy projection leaves wire yaw unchanged until motion or projection exit;
  head and drawn body can turn independently.
- **Riders, head-on-body mobs and active charge bonus:** keep whole-body turn
  from final position and half-quantum rest guard. Project only that decision.
- **Exit** (including pause, stop or unsimulated chunk): hand drawn body to
  step until consumed. Without projection, vanilla head rule returns head to
  body. Rebuild runtime facing from stored rotation on restart. Use ordinary
  collision, ordered writeback and native merge, never another position writer.

## Steering, targeting and combat

- **Steering:** reserve half the gap per simultaneous neighbour. After direction
  projection and field clipping, apply one bounded scale across all five limits
  so gaps cannot reopen. Use frozen roster and stack storage; never move another
  body. Preserve bounded inward escape for bodies already outside the ticket.
- **Targeting:** exact nearest enemy within six blocks for melee. Registered
  archers select a live member of the cached nearest enemy regiment in constant
  work; validate side and range. Standalone units use local spatial query.
  Stagger decisions by stable ID across ten ticks, recheck retained targets
  every tick. Keep deterministic output order.
- **Parallelism:** columns alone do not enable it. Use `MC_CORE_PHASE_LOG`;
  evaluate indexed sub-steps on existing workers only above 5 ms measured kernel cost.
- **Arrows:** exclude same-faction mobs from shared swept collision so rear
  volleys cannot rout their own archers. Keep player, unaffiliated mob and
  scoreboard checks unchanged.

Melee removal odds follow §4.7 of `receipts/BattleVideo/research-combat-behavior.md`
(owner host, outside Git): the reference
10,000-man army, 600 front files and 600-second contact phase is scaled to the
deployed army size/front files and a 180-second film contact phase. The declared
width is retained after losses, not turned into a last-survivor damage bonus.
Shield reactions, human windup/recovery clocks and animation cadence are not
accelerated. The native 20k diagnostic reports deaths and removals per simulated
engaged minute; those rates are not wall-clock TPS or a recorded-video receipt.

## Counters

Sample sparse native faction membership before motion, refresh after merge,
then freeze `TickTimes.battle`. Count observer work as tick CPU, not storage.
Rebuild derived columns and counters; see [durable decision history](persistence.md#battle-decision-history).

## Combat state and actions

`mc-core/src/battle` owns kernels; `hostile` holds state only. `combat.rs`
owns timers and finite ammunition, `archery.rs` volleys, `cavalry.rs` charge
and refusal timers. Pause holds battle time. Remap actions/ammo by identity
when formation-aligned dense fighter and charge indices change. Only native
projectile code moves arrows and resolves hits.

Combat decides shield guard; shared changed-only setter updates `appearance.extra`.
Never copy or republish unchanged guard. Stage raised shields to avoid mass
writes on first running tick. See [shield recovery](persistence.md#battle-allegiance).

**Melee:** sword/spear/mace cycles 21/23/25 ticks, contact 10/11/12. Deterministic
unparried removal ~8/1,000, 70% fatal; survivors withdraw wounded. A landed blow
finishes a wounded fighter. Pursuit removes nearly every hit, 90% fatally.
These are [Sabin](https://gwern.net/doc/history/2000-sabin.pdf)-inspired rules,
not historical rates. Film pacing affects lulls, not swing speed.

Front sections pulse; fatigue follows pulsing share. Between pulses trade
cautiously in reach. Riders/pursuers fight from any rank. Foot fugitives turn
at bay where they meet the edge, never slide to corners. Near-floor regiments
in contact erode until break; those whose opponent breaks steady.

**Archery:** sustained 220-tick volleys, 60 arrows/archer. ~1/70 kills through
armor; others deal one HP. Absolute phases stagger regiments across wavering
and rejoin; members draw/release together. No opening burst. Spent archers
switch to sword even at range and never redraw empty bows. Hold while fighting
archers have ammo (exclude wounded/routing) or any live unwounded melee fighter
remains. Spent archer regiments advance under melee orders against live formations.

**Cavalry:** refuse steady frontal foot ranks. Keep selected flank exit through
target/range changes until arrival, wound, rout or 60 ticks blocked. Charge
bonus decays over 260 ticks. After friendly foot closes, free riders sweep
behind nearest enemy foot, pursuing nearest broken foot to field edge. Fleeing
riders rally there and return until killed even if their regiment broke.

Use file/rank offsets about live centroids, not one point or virtual leaders.
After passing rear plane turn inward on the same side until sweep ends or target
regiment changes. Crossing back toward the inward waypoint never reopens the
outside leg. Close on golden-angle rings 1.2–3.6 blocks from target. Counters
bound visits, target/reaction checks, strikes, arc iterations and charge decisions;
they do not prove 20 TPS.
Mounted terrain turns are retained for up to 60 ticks, including while pursuing a
target or formation slot. A side slide must retain the headroom required by
steps in its projected direction; otherwise steering weighs another direction
instead of pressing into a canopy-blocked step. When a riding horse needs
another bypass during a detour, it retains the new way without extending the
deadline. Withdrawing horses continue probing their original escape heading
so they can climb out of narrow gullies.
A mount keeps its terrain escape by entity identity, even when the derived
battle columns are rebuilt in a different order. Mounted pursuit selects its
course before crowd push and gap reservation. The body faces that course or
the terrain's selected bypass; the stride left by a gap projection, slide or
physics clip does not rewrite the steering choice.
For a foot soldier fitting a stationary held slot, two individually clear
bypasses can undo each other across the nearest-grid-axis boundary. If the
nominal slot's footprint intersects the solid column refusing the direct
probe, and the next tick's bypass would reverse the current one, the soldier
stands. This lookahead is stateless: a new reachable slot moves the same
soldier normally. Marching, pursuit, wounded and routing movement, and walking
out from under rock do not use this stand decision.

The ten-second stall census runs after target validation. A soldier holding a
live enemy within six blocks is in contact, not advancing, even when its virtual
leader is farther ahead. An invalid retained target cannot hide a blocked soldier;
the census is derived telemetry and never changes motion.

Battle staging resolves its vanilla item carriers and husk/horse type IDs once
in the stable registry tables. Loadout component variants still use the canonical
item codec; resolved equipment enters the summon image before normal attribute
and wire-appearance restoration. No per-fighter item-name NBT round trip or
entity-name registry lookup is needed, and no combinatorial loadout cache is kept.

A new `battle live` hold replaces the holder's entire inventory with a fresh
copy of his kit. It retires plugin reservations before changing stock, clears
the old inventory, and routes the close through the ordinary
native/plugin/settlement menu owners. The cursor and crafting grid fit in that
emptied inventory, then are discarded with all non-kit contents; no overflow
item entities are minted. Menu ownership and the client's open window close
together. A held player's respawn, reconnect (once per connection) or repeated
`battle live` re-arms him under the same custody, but only with the kit pieces
he still carries (matched by every identity field except count and wear, wear
kept): a piece he dropped or stored is never issued a second time.

Large projectile batches (at least 16 shots) derive a reusable, counting-sorted
two-block XZ grid from the frozen native body snapshot. Conservative half-extent
expansion covers wide bodies, Y bounds reject other heights, and canonical
candidate sorting preserves hit order. Dragon/deployed geometry remains an
explicit exceptional superset. Sparse world spans fall back to the existing
native chunk query before allocating empty-world cells (maximum 1,048,576).
Differential flight tests exercise both paths against exhaustive collision.

Battle arrow/spectral-arrow ground lifetime is captured at launch as 100 admitted
ticks, independent of later owner death. Ordinary arrows retain their previous
1,201-tick expiry. Settled arrows anchor to native entity lifetime age; idle
projectile ticks neither take `row_mut` nor publish appearance merely to age.
Pickup, expiry and physical-profile custody changes still use native owners.
`grounded_at_age` and `ground_lifetime` persist in projectile state, paired with
native `krasnokamen:LifetimeAge`; vanilla `life` projects the effective ground age.
Hydration refuses an anchored projectile without a native lifetime-age long;
retained lifetimes accept only 1,201, or 100 for Arrow/SpectralArrow.
Block impact establishes the native-age anchor. Loss of support exits the idle
path and clears both the anchor and ground age before falling; a later landing
starts a fresh ground lifetime, including across checkpoint/WAL recovery.
Active-clock WAL replay, frozen chunks and wrapping entity age retain elapsed
time without one arrow image per tick. Loyalty tridents keep their dynamic
return path and are not treated as idle arrows.

Native mob NBT writes `krasnokamen:Faction` exactly once for a nonzero faction;
ordinary faction-zero mobs carry no faction key.

Mob riders use the same horse-owned UUID relation as player riders. Staging
uses `battle::cavalry::mount`, requires a nonzero rider faction and copies it to
the horse so native battle motion is not suppressed as ordinary tamed AI.
Recovery allows a live mob passenger rather than requiring a player UUID,
rejects item/boat/dead/nested passengers, and rebuilds reverse links/appearance.
Native regressions include checkpoint/WAL mount custody, real mounted movement,
100-tick grounded expiry, idle no-touch pickup, native lazy-clock replay, and
matching uninterrupted/restarted expiry through actual checkpoint and WAL producers.

## Factions on the wire

- **Source:** persisted mob `Body::faction` → `EntityView::faction`. Player
  faction stays 0; `battle live` hold → `WorldSnapshot::player_factions`
  (reuse `Arc` until changed). Spectating or disconnect does not clear holds.
  For reset/restart see [battle history](persistence.md#battle-decision-history).
- **Projection:** `mc-edge/src/faction_teams.rs` sends client-only `sf <faction>`
  teams per connection: mob UUID strings, player names, red/blue, collision
  always, nameplates always hidden including hidden HUD, friendly fire on,
  see-friendly-invisibles off. No core team, persistence or gameplay effect.
- **Lifetime:** retain through respawn, resync on dimension change, remove team
  only when no member row or player remains. Reset removes staged rows, not
  summoned faction rows. Ex-holders retain hidden names and color until team ends.
- **Membership:** track sent entries. Use create (0), remove-team (1), add (3),
  never remove-entry (4). Ending faction leaves entry until team removal; add
  moves it to another nonzero faction. On routed core `/team` add forget
  projection without removal. Removing from the wrong team disconnects vanilla.
- **Conflicts:** `/team` names are single tokens, but matching `WorldSnapshot::team_names`
  blocks projection. `scoreboard::require_no_team` gates UUID summon, battle
  mount and `battle live`; `/team join` rejects faction UUIDs and holders.

`battle::faction::relation`: either zero → Neutral; otherwise equal → Same,
different → Enemy. Melee selects Enemy, support Same, arrows exclude Same.
`battle_row(faction)` separately marks native roster/AI (currently nonzero)
for AI suppression, columns, sparse roster and arrow lifetime. Neither changes
persisted format.
