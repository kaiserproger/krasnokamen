# A9 seed-100 population plateau: housing signal, cause not established

## Verdict: partial, not a fixture or product verdict

The retained trial identifies a **certified-housing shortfall**, not yet the
binding cause of the birth plateau. At the last recorded migration observation
there were 18 residents, 16 roofed physical bed pairs in certified houses, no
inbound residents, and housing attractiveness 0.00. These are not all beds in
the village: generated, uncertified houses can contain beds which residents
keep and the courtship allocator can consider. Therefore 16 certified beds does
not prove there were no reachable unclaimed birth beds. Neither does it prove
why the autonomous House lane stopped. Do not change the founding threshold or
claim this observation proves either a product bug or an adequate fixture.

## Evidence

Source: `wt/SpainF2Port/.analysis/a9-registry-corrected.d9J3syLc/trial/`
(`run.json`, `server.log`, `census.json`); server pin tree `e603e43eb428`,
SHA-256 `d36e69784133ee97fabcebe02b468b36486c8097d66a081287e291d9e6e6207c`.
All four effective multipliers were 1.0. Snapshots 0, 10, 15 and 20 show
populations 8, 11, 13 and 18. Snapshots 20 through 60 remain 18; snapshot 20
is at tick 294530 and snapshot 60 at tick 888965, a further 594435 server
ticks. The last birth audit is tick 275100; ten birth audits appear in the log.
The stopped-world native census at tick 889244 reports 18 villagers, 18
settlement members and zero orphan members. It does not replay the journal.

At snapshot 20 the last migration observation reports 18 members, 16
certified beds and 2608 food points. At snapshot 60 its observation at game
time 854465 reports 18 members, 16 certified beds, 2176 food points, one open
job, housing 0.00 and food 1.00. The migration food score saturates at
12 points per resident: 216 points for 18, versus the observed 2176. This is
stored town food, not a measurement of each prospective parent's available
rations. Snapshots 20 and 60 both report zero active projects and zero pending
orders; nine Spanish L1 houses completed by tick 274668. The manifest says it
supplied bills for four parent houses through L3 initially and four more once
population reached 16, as well as outpost and other buildings; at end 237
terracotta and 12 white beds remained in the undelivered manifest. This is not
a chest inventory or an admission/funding trace.

### House planning versus building

The server's completion audits at lines 445, 447, 456, 546, 722, 724,
838, 853 and 939 record **nine** Spanish L1 houses, not three; the last
completed at tick 274668. No house L2/L3 completion is logged. Snapshot 18
(tick 264848, population 16) still has one Spanish L1 house in `Building`;
each snapshot 19–60 (ticks 279692–888965, population 18) has no active
projects or pending orders. This excludes a house project continuously present
across the sampled plateau, not unsampled short-lived starts or planner
attempts.

Earlier house projects did experience builder route stalls: `server.log`
lines 377, 404, 405, 451 and 635 report `worksite_unreached` and
`builder_released`. They precede the final five house completions; no
house-stall warning occurs after the plateau begins. Thus these warnings do not
establish a post-plateau builder stall. The log has no post-plateau House
funding, site or priority-planner verdict; the snapshots alone cannot decide
why no house remained active. Storage search refusals at lines 265–352 concern
storage site capacity, not a House funding or site verdict.

The founding admission threshold is 24 members
(`crates/mc-core/src/settlements/construction_founding.rs`), six above the
observed population. Six further births would each need a reachable free bed;
additional capacity and a qualifying whole household, funded outpost and legal
site are also required. Merely adding eight certified beds (16 to 24) does not
prove sufficiency, because occupancy and reachable uncertified beds are not
known from the snapshot.

## Mechanics and missing discriminator

`migration.rs` counts physical roofed bed pairs **inside certified houses**,
calculates housing attractiveness from certified beds less members and
inbound, and separately calculates beds available to immigrants. The 0.00
score alone is not proof of zero free immigrant beds. `allocator.rs` searches
reachable unclaimed physical beds for a birth, including suitable nearby beds
outside the certified-house count. `villager/brain/social.rs` requires each
parent to be adult, out of the 6000-tick post-birth cooldown, and have at least
12 available food points; it also requires compatible, nearby partners and a
reachable free bed. Children mature from age -24000. The long plateau alone
cannot distinguish these gates.

The trial-version `construction.rs` uses a separate roofed physical-bed POI
count inside the whole settlement for `priority_house`, not the migration
certified-house count. It requests a funded house only when that total is no
more than the member count, and otherwise may wait for POI initialization,
funding or site admission. The trial server log has neither
`settlement_courtship_summary` nor `settlement_planner_verdict`, nor the
`priority house scan` debug records. The retained snapshots do not contain the
whole-settlement roofed bed count, bed claims, individual available food,
planner funding result or site refusals. Thus this evidence cannot choose
between missing beds, routing/claims, household/courtship gating and House
planner/funding/site admission. A food-stock score is not a birth-food proof.

A non-destructive diagnostic on a copy of the stopped world needs the same
server version and content, loaded POIs, `MC_CORE_PHASE_LOG=1` and
`RUST_LOG=info,settlements::construction=debug`; record courtship refusal and
bed-search counts alongside house roofed-bed/funding/site verdicts and chest
inventory. If necessary, add a read-only observer for actual beds, claims and
per-resident food; do not infer these from the certified housing score. Only
then can a control and a fix or a quantitative fixture verdict be justified.
No product fix, fresh trial, daughter founding, or negative control is claimed.
