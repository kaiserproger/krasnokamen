# SETTLEMENT-ADOPTED-VILLAGE-NO-CERTIFIED-HOUSES — patch-mode map

`patch:c9dd841809210d3c974e112ee08a7748bed8b8323626b6035d0217cb8dcece02` = the SHA-256 of the
non-test patch for `crates/mc-core/src/settlements/buildings.rs`.
Every deleted line on the forward patch's preimage side comes from
`5060bc323f19^:crates/mc-core/src/settlements/buildings.rs`. The patch is
[`SETTLEMENT-ADOPTED-VILLAGE-NO-CERTIFIED-HOUSES.patch`](SETTLEMENT-ADOPTED-VILLAGE-NO-CERTIFIED-HOUSES.patch).

Why patch mode: the row's behaviour was closed by more than one commit (the review asks for
`5e073d9f5c`, `cc1d848f6b`, `5060bc323f19`), and `fix_commit` holds a single digest. `5e073d9f5c` and
`cc1d848f6b` are the classification half (beds kept, the House+Workshop pair); they are already in the
tree and already have their own recorded manual reversal, so this patch carries only the assessment half.

| commit | what it closes | buildings.rs hunks |
|---|---|---|
| `5060bc323f19` fix(settlements): an adopted generated piece certifies by function and substance | the row's cause: `assess`'s all-or-nothing envelope over the whole piece box refused every generated House | `GENERATED_STRUCTURE_CELLS`, `generated_requirements`, `assess_generated`, `inspection_points`, `inspect_generated`, `Caller` and the `certify_impl` wiring |
| `75910f878a9b` fix(settlements): an adopted House needs a roofed bed | ReviewD123Civ13-Opus finding: the substance floor counted any solid cell | the `allocator::roofed` condition on the bed count in `assess_generated` |

Omitted hunks, with the README reasons:

- `crates/mc-core/src/settlements/autonomy.rs` (removal of the paced refusal retry) — reason (a): it changes
  no verdict this row asserts; the refs that flip are buildings.rs behaviour. Reversing it would only
  restore a retry the run measured as useless.
- `crates/mc-core/src/core/village_generation_tests.rs`, `crates/mc-core/src/settlements/*_tests.rs` — test
  files stay (README rule 4).
- `docs/**`, `tools/harness/**`, `docs/bugs/**` — documentation, harness verdict registry and the row
  itself: not part of the control.

Proving Rust refs from the observed reversal (the three certification-error
panics are named at their exact source locations in the row):

- `cargo:mc-core:settlements::autonomy::tests::generated_certification_tests::a_real_plains_small_house_box_certifies_as_a_house`
- `…::a_real_plains_medium_house_box_certifies_as_a_house`
- `…::a_piece_that_holds_its_own_workstation_certifies_as_the_pair`
- `…::a_lone_bed_and_door_do_not_make_a_house`
- `…::a_real_house_reduced_to_its_furniture_refuses`
- `…::a_floor_only_ruin_does_not_certify`
- `…::a_stone_floor_with_an_open_bed_does_not_certify`
- `…::an_air_box_certifies_nothing`
- `…::the_structure_floor_is_the_boundary`

The four classification refs stay registered and stay green on the assessment reversal:

- `an_adopted_house_piece_that_holds_a_workstation_certifies_both`
- `the_pair_rule_is_only_for_the_generated_caller`
- `piece_kinds_separates_the_house_the_workstation_and_neither`
- `a_piece_over_an_unreadable_column_is_classified_later_not_never`

The graphical ref `harness:civilization-seed-qa:adopted_houses_certified` observes
`adopted_houses_at_claim` on the control. The historical restore `jbedwskp` passed with a
local focus-discovery change. Neither that run nor the earlier `3114` pair substitutes for
a new same-tree restore and independent client QA.
