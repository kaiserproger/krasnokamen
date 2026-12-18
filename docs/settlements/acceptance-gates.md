# Settlement real-client acceptance

Native-client checks for [construction](construction.md) and [production](production.md).
Follow the [gate procedure](../development/real-client-gates.md#village-autonomy-qa).

## Autonomous village

`village-autonomy-qa` requires an unowned generated village, production without
player supplies, client-verified Storage L1, another authored building and an
authored L2+ building before claim. Then check dialog claim, second-claim refusal,
owner order and project resume after restarting server and client.

The primary player is not an operator. Disable spawn protection only in the
isolated fixture. The second player has operator permission for teleport,
not as a claim requirement. Allow 90 s for shutdown, record `restart_shutdown_seconds`
and fail clean stop on nonzero exit.

## Owner order

`village-owner-order-qa` checks the [text contract](menus.md#construction-text-contract-d8)
on fresh seed 100. Operator teleport to the anchor and supplied stock prove
neither navigation nor autonomous production.

1. Claim, freeze, empty the founding chest and queue House then Farm.
2. Use bounded console `item replace block` to fund Farm, Storage and incumbents
   but withhold House wool. Farm must start as one new site; the waiting House
   blocks autonomous admission. Order Storage beside Farm and observe both
   advancing. Every sample needs a spare slot under the eight-project cap and
   no unadmitted site.
3. At night queue Barracks behind House. Check every active site on the map.
   Restart both server and client; require identical projects and orders.
4. Fill the queue to eight. Require `Construction queue is full: MAX_ORDERS=8.`
   without a queue change, then cancel order #2 by index.

**Control:** run the unchanged gate against a separate tree's `pin-release`
binary with `MAX_PROJECTS` reverted to one. Parse displayed capacity; require
failure at `two_projects_advance`, not parsing. No environment bypass or
manufactured failure.

## Civilization observation

`civilization-seed-qa` defaults to seed 24, center (136, 70, -216).
`VILLAGE_AUTONOMY_SEED` and `VILLAGE_AUTONOMY_CENTER` override manual runs.
Ledger `harness:civilization-seed-qa:<verdict>` refuses both: seed 24, 7200 s.
Use an absolute executable `KRASNOKAMEN_SNAPSHOT_BINARY` pinned outside pooled
targets from the same tree. Record path and SHA-256.

Claim as an ordinary player, certify founding storage and transfer the granted
32 oak logs, 16 bread, 8 raw iron, 8 coal and 32 cobblestone through the chest.
Observe in Creative, not as a player-survival test. Generated buildings, beds
and residents are baseline only.

**Timing:** snapshot projects, buildings, storage, ecology and client views
every 300 accelerated ticks through tick 3,000, then every 3,000 using
300-tick sprints. Fail after 24,000 unchanged ticks of project status, project
UI and buildings. Only the active project's dialog line counts while occupied;
waiting-project materials do not reset the clock. Require all four by tick 96,000:

1. New resident-built House with bed.
2. Membership at least two above claim baseline and an observed baby.
3. Second resident-built authored building, not a House.
4. Resident-placed furnace with iron output visible in the menu.

**Visual evidence:** inspect an aimed screenshot for each milestone;
`result.json` flags alone cannot prove pixels. Walk to House, second building
and baby; raycast the bed, a block inside bounds or the baby's UUID respectively,
then walk back. Obstruction or unreachable targets fail. For certified buildings
over 48 blocks away, scan client blocks after teleporting above and loading
every intersecting chunk. Return and wait for the original chunk. Teleports
can change simulation; this is not stationary observation.

**Births:** baseline from `/settlement info`, not bounded client entities.
Then query fresh server game time via console. Immediately after census, before
scanning buildings, aim at a received baby named in the claimed settlement's
post-baseline `settlement_birth` audit.

- Cleanly stop. Read-only checkpoint membership must match the last observed count.
- Each counted `settlement_birth` must follow both `settlement_claim` and the
  baseline query, name this settlement and match checkpoint UUID and birth tick.
  Require the pictured baby among those births and enough births for net growth.
  Later binding from elsewhere does not count. Missing events, incomplete
  checkpoint or mismatch fail as unverified.

**Buildings:** require a new non-natural certificate and observed planner
project matching kind, level and legal origin. Between-snapshot completions
may not count. Exclude furnaces seen before transfer. On ingot observation,
`tick freeze`, reread, capture the furnace menu and unfreeze. If residents
collected it before freeze, wait for another snapshot.

### Negative controls

Run the same seed-24, fresh-world, windowed `civilization-seed-qa` command with an immutable `pin-release` server built from local `main` before the wave/civ ration-starvation and mixed-wood funding fixes. Keep the same client, snapshot reader, stock, observation bounds and timeout. The old server must fail a construction/growth milestone or the sustained-stall oracle; a startup or prerequisite failure is not evidence that the gate detects these bugs. Retain both `result.json` and the scenario observations.

For birth attribution, `python3 -m unittest tools.harness.test_civilization_seed_qa.CivilizationEvidenceTests` covers the live census veto and the checkpoint oracle. A child from another settlement, a pre-baseline birth, and a generated baby cannot supply the client witness. The checkpoint control refuses a mismatched settlement or an invalid birth household ID; subsequent movement from a valid birth household does not rewrite the audit event. These are focused oracle controls, not additional graphical gameplay passes.

## Completion and production observations

Derive legal origins/rotations from certificate bounds using maximum authored
width and depth across levels. Check all non-air cells and stable rotated
properties, even outside bounds. Allow mutable gameplay states and symmetric
rotations. Oak-authored cells use one wood species per project; upgrades change
only the diff, leaving earlier species intact elsewhere. After restart require
the saved origin, not necessarily the certificate minimum.

Open the founding chest in-client (15 s menu wait). Within certified Storage
query chests, trapped chests and barrels with bounded read-only console
`data get block`. Count a double chest once, reading each physical half once.
A failed read invalidates the total.
