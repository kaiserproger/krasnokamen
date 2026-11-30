# REVIEW-HELD-FIXES — four held fixes reviewed on Kimi (2026-11-30)

All writers verified: opencode-go/kimi-k3, fallback=false (session dir
2026-11-22T09-53-40-699Z_01a202ac-…/; StyledNames vote 07:31:50.602Z,
PackReload 07:32:47.252Z, Cavalry 07:31:18.281Z, Basin 07:25:30.832Z).
Cross-vendor hold satisfied (implementer OpenAI, reviewer Moonshot Kimi).
Prior Sol-fallback votes invalid (A11-REVIEW-INVALID.md), not reused.

## 270d78001514 styled names — PASS
Whole component projection: recursive `Projector::append` over compounds and
non-empty lists (`crates/mc-data/src/text_component.rs:203-215,217-244`),
recursive translate args (`:283-318`). Consumers get the same full text
(`command_execution.rs:240-245`, `item_nbt.rs:226-231`); regression test
`command_execution_tests.rs:2241-2277` covers siblings, nested args, `%`,
known/unknown translations. Empty/style-only cases refuse partial projection;
style-only refusal test `text_component.rs:485-493`; vanilla oracle confirms
empty-extra refusal (`.analysis/styled-names/projection/vanilla-bootstrapped.log:7`).
Protocol unchanged: original network-NBT bytes kept (`text_component.rs:90-108`),
encoder sends them (`mc-protocol/.../entity.rs:452-470`); Mojang wire fixtures
byte-exact (`protocol.log:127-131`). Parent control red at the new test
(`red.log:403-420`), fixed tree green; core 154/154, data 19/19.

## 31af4a946 pack reload interaction tags — PASS
`Session::install_reloaded` no longer calls `configure_interaction_tags`
(`src/session/actions.rs:1348-1393`); `Content::stage_reload` keeps published
registries/tags (`src/protocol/content.rs:1136-1140`). Rebinding preserved at
FINISH_CONFIGURATION and Play UPDATE_TAGS (`src/session/packets.rs:62-75,987-995`).
No stale-ID accumulation: set cleared then refilled
(`src/entities/physical.rs:280-291`), `clear_connection` clears on connect/
disconnect/re-configure (`src/entities.rs:459-466`, `src/session.rs:662,782`,
`src/session/packets.rs:933-946`). Root cause fixed at origin: pre-publication
`registry_tag` legitimately unavailable (`content.rs:1974-1977`).
Unchanged windowed scene red on parent ecf81006c3ed at
`battle_pack_applied_and_visible` with wire `FailedReload(6)`, green on the fix
with `SuccessfullyLoaded(0)` (receipts/PackReloadFix/control+fixed).

## cd524ca56 / a26ea5a2bd cavalry — CHANGES (held, row stays open)
Fix hunks themselves bounded and correct: bypass retention only while riding
normally (`battle/ground.rs:675-748`, gate `cavalry.rs:529-537`); refused-charge
run-out in world space, precedence over target loss/swap
(`cavalry.rs:349-376,470-488`); old-image legacy fallback (`:349-355,595-603`).
Tests discriminate (pre-fix exit 101 on both new tests;
wt/CavalryYaw/receipts/CavalryYawFix/LEDGER.md:84-99).
BLOCKER: row acceptance is ≥45° alternating horse yaw
(docs/bugs/rows/BATTLE-CAVALRY-HORSE-YAW-SWAY.toml); fix removes only the
80–100° repeating case — five unclipped ≥45° alternating windows remain on
horse 1035 (receipts/CavalryYaw/motion-prior.json:6-14,
motion-matched.json:6-35), attributed to the unengaged flank planner crossing
its rear-plane threshold (receipts/CavalryYawFix/RESIDUALS.md:1-7,28-88).
Must not be promoted as fixing the row. Residual mechanism = follow-up work.

## aab173f14 villager roofed shallow basins — PASS
Only the control-lift calculation changed: distance to current liquid-cell top
instead of fixed 0.6 (`villager/brain/motion.rs:782-803`); full AABB collision
check first, no direct position change. Reservation rules untouched (allocator,
POI claims, construction reservations unchanged); regression test drives a real
composter through `step` to `Profession::Farmer`
(`villager/stroll_swim_tests.rs:350-381`). Generic pathfinding untouched;
17/17 stroll_swim_tests, 500/500 settlements::construction green. Parent
control red for the right reason (villager stuck at [8.699,200.627,8.5] with
job and path), fixed green.
