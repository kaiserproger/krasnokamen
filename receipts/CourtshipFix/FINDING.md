# Seed-24 second birth: neighbor order and housing

Branch `wt/CourtshipFix`; base `71cab560463f4fad1d4698cb735bc122cc2dface`; fix `eb3df754173031d179d028141286c2563295f297`. No ledger status changed.

## What the seed-24 run reached

Read the retained `wt/CivPlanner/.analysis/validation/20261129T065533-civilization-seed-qa-0o8hfbgf/` run (`100bf73bd6e7`, seed 24) and its `.analysis/civ-planner/candidate-trace.txt` summary. `server.log:100411` records the first birth (population five to six) at simulation tick 2,690. The 95 complete windows after it had 953 willing initiations, zero `neighbors_in_range`, zero compatible pairs, zero courtships and zero pairing-bed searches of any outcome.

- The first recorded refusal was **neighbor screening**, not a rejected bed search. On the preimage, `crates/mc-core/src/villager/brain/social.rs:890-897` requires a greater dense slot, an active body and a distance of at most eight blocks before incrementing `neighbors_in_range`. The neighbor's own food, age, activity and partner checks and household compatibility are later (`:898-907`). The pairing bed search is only at `:936-939` after all those checks and the initiator's ration deadline. There is no population cap in `settlements/households.rs:625-674`.
- At tick 106,200 the grown first child (Farmer, UUID `30e35f6f-f6ea-4ac6-adf6-c028773aea6f`) was awake at the plaza with an awake Weaponsmith 1.08 blocks away and an awake Miner 1.35 blocks away (`server.log:3985643-3985648`). In that window all six got the full brain on each of 60 courtship cadences: 360 unpaired checks, 60 willing, 300 food refusals, no other initiator refusal, zero neighbors (`:4018008`). The 60 planner samples show the grown Farmer's `ration_at` unchanged at 78,707 while each of the other five advanced its ration deadline 30–31 times. **Inference:** the Farmer was the recurring lone willing adult, while nearby founders were still trying to get food into carry. These positions and ration clocks were sampled before courtship; no per-decision dense slots or food inventories were logged, so the exact split between order, distance and activity refusals across all 953 cannot be reconstructed.
- This is not exhaustion of food in town storage. A complete terminal storage scan measured 5 bread, 39 carrots and 18 potatoes, and the snapshots bracketing the plaza window at game times 103,101 and 108,123 held those same counts (`civilization-seed-qa/scenario.json`, `autonomy_acceptance.snapshots[*].planner.storage_now` and `storage_observation`). For a hungry resident without an ongoing storage route, a reachable spare bed must admit the ration trip (`crates/mc-core/src/villager/brain.rs:1005-1058`). The planner reported six beds for six residents and no funded new House; the independent torch supply shortage is recorded in `receipts/CivPlanner/FINDING.md`. Letting the Farmer consider smaller slots does not make a hungry neighbor willing or an occupied bed available.

## Fix and control

`crates/mc-core/src/villager/brain/social.rs:890-908` excludes self rather than all lower slots. A neighbor may be willing but not eligible to *initiate* on this tick because its brain or its own ration/bed search is not due. The initiator's search is directional and starts at its own position. Both partner fields are set immediately after successful admission; the existing stable-ID owner for completing a pair, food checks and bed rules are unchanged.

`sixth_resident_can_initiate_the_second_birth` (`crates/mc-core/src/villager/breeding_tests.rs:213`) starts with five founders and six roofed beds, observes a real first birth and the child claiming bed six, then replays the six-resident plaza conditions. With only the grown sixth resident fed and all beds taken, it gets no birth. After providing a reachable seventh bed and the nearby founder's ration, only the sixth resident is due to start the bed search in the tested window. The unchanged first-birth assertion passes on both trees. The final assertion is an actual second spawn (seven residents), followed by the child's claim of the seventh bed and both rations consumed.

| Check | Tree | Exit | Result |
|---|---|---:|---|
| `cargo test -p mc-core --lib sixth_resident_can_initiate_the_second_birth` | Actual preimage plus the final regression | 101 | 6 residents vs 7 at `breeding_tests.rs:284` |
| `cargo test -p mc-core --lib villager::brain::tests` | Fix plus the same regression | 0 | 149 passed, 2 ignored; regression passed |
| `rustfmt --edition 2024 --check` on `social.rs` and `breeding_tests.rs` | Fix | 0 | Both files formatted |

Cargo used Main's `mem-run.sh -m 12G`. Logs and exit files: `wt/CourtshipFix/.analysis/courtship-fix/{preimage,brain,format}.{log,exit}`. The earlier candidate fixture run (`fixture-stale-poi.log`) omitted the allocator's changed-POI notification, so the new bed was invisible to that test cache; the final red and green both use the real revision handoff.

No civilization-gate retry. The regression proves the order fix after the ordinary ration and housing prerequisites are restored; it does not prove an autonomous second birth in the original seed-24 run, which never produced the spare bed.
