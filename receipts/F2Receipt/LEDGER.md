# SPAININTEG-F2-FOUNDING-OUTPOSTS: real-client evidence

Status: **partial; row remains open**. No discriminating red/green pair was obtained.

## Frozen candidate

- Candidate commit: `48faa3b0388bd4a0051aa21766c28d6bfb1d0070`; Git tree: `5a0d42605d3839da39e8690096ef69be6d67c1f4`.
- Candidate server pin: `/run/media/kaiserroman/games/solaris-work/pins/48faa3b0388b-server-x86_64-unknown-linux-gnu-incr/krasnokamen` (pin-release reused the existing pin).
- Native client pin: `/run/media/kaiserroman/games/solaris-work/pins/ff677dfca12f-client-x86_64-unknown-linux-gnu-incr/krasnokamen-client`.
- Command: `BUILDINGS_QA_SELECT=house .../scene-slot.sh .../mem-run.sh -m 12G python3 -m tools.harness run buildings-qa --client native --windowed --timeout-seconds 1800`, with the pinned binaries and prepared template data. Fresh world, seed 100.
- Run ID: `20261129T132331-buildings-qa-dy0rrc7m`; result: `/run/media/kaiserroman/games/solaris-work/wt/F2Receipt/.analysis/validation/20261129T132331-buildings-qa-dy0rrc7m/result.json`. The profile passed; `buildings_house_founded` is true and `house.settlement_founded` is PASS (`bqa_house r=64`).

## Control blocker

No control pin, run ID or result.json exists. Before modifying the tree, `git apply --reverse --check` of `docs/bugs/fix-patches/SPAININTEG-F2-FOUNDING-OUTPOSTS.patch` failed on `settlements/registry.rs`, `settlements/construction_preparation.rs`, `settlements/construction_founding_split_tests.rs`, and `settlements/construction_founding.rs`. Excluding test files still fails on all three production files. A three-way reverse check also reports conflicts in the three production files. Thus the canonical patch cannot be reversed as-is at this tree; no reversed server was pinned and no red assertion is claimed. The earlier fix receipt documents controls on a different tree; it does not establish a control for this frozen candidate.

## Assertion scope and A9

The registered assertion does **not** observe daughter founding or a household split. `tools/harness/backends/buildings_qa_flows.py:35-80` flattens terrain in creative mode, issues the operator command `settlement create bqa_house 64`, and checks its `Founded bqa_house` chat echo before the subsequent building flow. This is creation of the fixture parent settlement, not a founded house or autonomous daughter. It is not a fresh S1 paid-Spanish-construction scenario: the profile uses seed 100 and selects the `house` blueprint. Later building actions do not turn this particular early assertion into a daughter-founding witness. The green result therefore cannot establish A9's paid Spanish parent growth or daughter split; a real-client scenario observing those events and a fix-only red control are still required.
