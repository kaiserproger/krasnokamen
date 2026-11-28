# civilization-seed-qa on the candidate — FAILED at the stall oracle

Tree: `503e95bd03e30b0eb4275f15160b4bdeba6867b2` (clean; `wt/D145Gameplay2`)
Server pin: `/run/media/kaiserroman/games/solaris-work/pins/503e95bd03e3-server-x86_64-unknown-linux-gnu-incr/krasnokamen`
(sha256 `d9f6264ffcc2e2e423ff37fce990c20567b2fdf11ef4ecded0b2ed425e08acc2`)
Client: shared stand `pins/529ed2dfe4c1-client-x86_64-unknown-linux-gnu/krasnokamen-client`
(sha256 `31cf654585586062a7024fccae05e6c2ca37bfda4414084c8d472db78be5fbb5`)
Seed 24, village center `[136, 70, -216]`, `--timeout-seconds 3600`.

Artifact: `.analysis/validation/20261128T092332-civilization-seed-qa-ex2fwwe3`
(44 min 27 s). `result.json` copied here.

## Outcome

| verdict | value |
|---|---|
| `adopted_houses_certified` | **true** (the adopted generated village certifies its Houses; this is row `SETTLEMENT-ADOPTED-VILLAGE-NO-CERTIFIED-HOUSES`'s own symptom, and it is gone) |
| `iron_smelted` | **true** |
| `new_house` | false |
| `second_building` | false |
| `births` | false |
| `all` | false |

Run error: `sustained unchanged project status and buildings for one full game day`
(the stall oracle). The profile only reports `passed` when all four milestones
land, so **no passed receipt exists** for any of rows 1/4/5 on this tree.

## Why it stalled (from `server.log`, `settlement planner:` lines)

At tick 74 760 the planner's waiting list is every project, all short of planks:

    cobblestone 24/43, birch_planks 0/106, torch 0/3, chest 0/1,
    crafting_table 0/1, furnace 0/1, birch_fence 0/9, birch_stairs 0/44,
    birch_pressure_plate 0/1, birch_door 0/1, white_bed 0/1   (the House bill)

`birch_planks` is 0 in every bill while the settlement also waits for a
`crafting_table` (0/1). Residents at the same tick: a Lumberjack is working a
tree at `[55, 67, -182]` (`path=99`, `building 4294967305`), a Builder, a Mason,
a Weaponsmith, a Librarian and two Nitwits; storage holds 0 planks. The
settlement therefore never funds a project and never progresses — the last
planner line is reproduced verbatim in `planner-last-line.txt`.

This is a distinct defect from rows 1/4/5 and out of this lane's assignment; it
is the actual gate blocker for the three civ-seed rows.
