# Civ gate outcome, 2026-11-29

Two harness defects are fixed on main (`6b9a5ef08` birth attribution, `b94c8b091` newborn census
veto), each with a pre-image/candidate control. The full `civilization-seed-qa` candidate run
`20261129T053014-civilization-seed-qa-3wast31e` on clean `b94c8b091` **still fails** at the
96,000-sprint-tick bound, and the reason is now product-side, not observation-side:

- the client did picture the audited newborn despite the incomplete initial census;
- population grew 5 → 6, not 5 → 7: **no second birth event**;
- **no new House certificate** was issued.

No House appeared in the sampled projects or the completion audit on this run. Related open rows
are `CIVILIZATION-FUNDED-PLANNER-IDLE`, `SETTLEMENT-ADOPTED-VILLAGE-NO-CERTIFIED-HOUSES` and
`CIV-SEED24-HOUSE-BED-IRON-NEVER-SMELTED`.

A separate diagnostic run (`20261129T043747-civilization-seed-qa-k7n76w9i`) on the same server bytes
observed a new House and two births, then hit a storage observation blocker: the bell observer waited
for a newly certified Storage chunk outside its view. The candidate was not retried. No passing
candidate receipt exists for the civ rows.
