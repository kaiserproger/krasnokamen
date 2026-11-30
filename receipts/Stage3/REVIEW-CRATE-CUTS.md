# REVIEW-CRATE-CUTS — mc-entity-motion + mc-plants (2026-11-30)

Both writers verified: opencode-go/kimi-k3, fallback=false (MotionCutReviewKimi
vote 15:52:16Z; PlantsCutReviewKimi vote 15:53:21Z). Implementer OpenAI Sol →
cross-vendor hold satisfied. Entity-tick review required by RULES.md:68 and
completed before publish (advisor hold).

## mc-entity-motion (merge 7013f05cb, lane a89fb828) — PASS
- Callers step/prepare/rest/raiders invoke the lower crate directly, same
  argument order and MotionResult handling (tick/entity_phase/step.rs:533-578,
  prepare.rs:552, rest.rs:286-320, special_mobs/raiders.rs:262-316). Lower crate
  depends only on mc-blueprint + mc-physics.
- Clipped-step yaw branch byte-identical (mc-entity-motion/src/lib.rs:684-699);
  mount selector unchanged (step.rs:554-560); dismount/dying only crate-name
  changes. Dolphin air helper moved with original assertions.
- No facade/re-export shim; old entity_motion path gone (mc-core/src/lib.rs:250-251
  keeps only integration-test registration).
- 65 test registrations preserved (52 lower + 5 tick integration + 8 mounted);
  all 8 replays still drive production read_row → step_entity → lower step.
- Reviewer: static source comparison only, no reruns.

## mc-plants (merge 2dc46ce0a, lane 4dbabb3f0) — PASS
- Growth/support/chorus rule bodies equivalent modulo mechanical
  TickState → PlantBlockRead adaptation; Roll::new/below sequence and SplitMix64
  unchanged (mc-plants/src/plants_growth.rs:36-1062, roll.rs:5-36).
- No facade/hooks/old re-exports (mc-plants/src/lib.rs:1-8); registry fields
  passed directly (mc-core/src/registry.rs:304-310).
- World mutation, loot, births stay in core (farming.rs:630-690,953-981,
  tick/blocks.rs:39-93); crate returns plans only.
- Exactly four rules-only tests moved; tick/loot/chorus integration and all
  fluid scenarios remain in core. Cycle 172/172 receipt verified by reviewer;
  229 tests / 5616 parity numbers NOT independently verified by reviewer.
