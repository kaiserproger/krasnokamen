# Civ gate outcome, 2026-11-29

Two harness defects are fixed on main (`6b9a5ef08` birth attribution, `b94c8b091` newborn census
veto), each with a pre-image/candidate control. The full `civilization-seed-qa` candidate run
`20261129T053014-civilization-seed-qa-3wast31e` on clean `b94c8b091` **still fails** at the
96,000-sprint-tick bound, and the reason is now product-side, not observation-side:

- the client did picture the audited newborn despite the incomplete initial census;
- population grew 5 → 6, not 5 → 7: **no second birth event**;
- **no new House certificate** was issued.

So the remaining blocker is the settlement planner: after one birth the village neither admits a new
House nor breeds again. That is the same symptom family as `CIVILIZATION-FUNDED-PLANNER-IDLE`,
`SETTLEMENT-ADOPTED-VILLAGE-NO-CERTIFIED-HOUSES` and `CIV-SEED24-HOUSE-BED-IRON-NEVER-SMELTED`.
The gate was not retried for green. Until the planner predicate is fixed, no `status: passed`
candidate receipt exists for the twenty-odd civ rows.
