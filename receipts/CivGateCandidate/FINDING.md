# Seed-24 civilization candidate on main

Run **`20261129T101421-civilization-seed-qa-46gack6b`** exited **1** in 775.204 s. The windowed native client joined and the village was claimed; the observer failed during sprint **3,000**, after ten complete snapshots (last: sprint **2,700**, client game time **11,345**). This is an observer coverage failure, not a product stall, the 96,000-tick limit, or a passed gate. The gate was run once; no retry, control, or promotion.

## Fixture and pins

Clean main at dispatch: `47ecf9a2feffdd3dc735a7ec4ae99f4b97c7380f`. Used the unchanged windowed seed-24 scenario from [CivPlanner](../CivPlanner/FINDING.md), including center `[136,70,-216]`, the same client bytes, default 96,000-sprint-tick bound, four-chunk view distance and six-chunk simulation distance. The historical invocation generated a fresh world and retained it as output; this profile explicitly rejects resuming a checkpoint. The resident stock fixture was unchanged: 32 oak logs, 16 bread, eight raw iron, eight coal and 32 cobblestone.

| Pin under `<work>/pins/` | SHA-256 |
|---|---|
| `47ecf9a2feff-server-x86_64-unknown-linux-gnu-incr/krasnokamen` | `b98fa30a7cca897a4b6cc42676bdc72b524148e7372887724e63d2afa6123e4d` |
| `47ecf9a2feff-bots-x86_64-unknown-linux-gnu-incr/player-scale-bots` | `8eb1e735174cc1f39c6a311c0881931d4f944c62a71e836d69782ff10a542323` |
| `95d3e340fc4c-client-x86_64-unknown-linux-gnu-incr/krasnokamen-client` | `24d8d978e50328ab2bb86fad5f39e810fbe2523c50510b4d2ff8885a8404c1bc` |

From `wt/CivGateCandidate`, with the three pins and matching client resources, `MC_CORE_PHASE_LOG=1` and `RUST_LOG=info,settlements::construction=debug`:

```sh
<main>/tools/dev/scene-slot.sh <main>/tools/dev/mem-run.sh -m 12G \
  python3 -m tools.harness run civilization-seed-qa --client native --windowed --timeout-seconds 7200
```

Raw artifacts in this worktree: `.analysis/validation/20261129T101421-civilization-seed-qa-46gack6b/{result.json,server.log,civilization-seed-qa/{scenario.json,transcript.json}}`. Preflight, runner exit and independent read-only checkpoint audit: `.analysis/civ-gate-candidate/`.

## Why the workstation scan failed

1. At sprint 3,000 `_planner_status` read the founding bank, then `scenario` called `observe_baby` before `building_blocks` and `workstation_blocks` (`tools/harness/backends/civilization_seed_qa.py:1257,1270–1277`). The second newborn aim miss is recorded in `scenario.json`: the ray hit white terracotta at `[119,71,-292]`. `server.log:576234` records a teleport beside the newborn to `[122,71.69,-291.5]`.
2. `capture_target` saves the initial player position (`:694–698`). `_aim_at_baby` can move the observer (`:637–648`) and then raise `_BabyLeftView` (`:652–655`). That bypasses the return logic after the successful aiming/screenshot path (`:794–816`). `capture_baby` catches the miss (`:678–685`), so the scenario continues without resetting the observer. `building_blocks` restores each remote scan only to its own starting pose (`:978,1009–1018`), not to the founding bank. The last return in this run was to `[122,71.5625,-291.5]` (`server.log:590484`), and the transcript confirms that position and a successful loaded-block wait at `[122,71,-292]`.
3. `workstation_blocks` assumes its founding-bank columns are within the observer's loaded area: it scans immediately without moving the observer or waiting for that chunk (`:1029–1041`). With chest `[132,78,-217]`, its first scan starts at **`[134,70,-217]`**, five chunks away on Z from the retained observer pose. `transcript.json:9564909–9564954` records the loaded remote position and the resulting `client chunk is not loaded at 134, 70, -217` refusal. The baby miss itself was handled; the downstream workstation scan is the fatal call. This is distinct from CivPlanner's late remote Storage-container failure.

## Observed before the abort

- **Births:** one post-claim server-audited birth (tick **8,125**, `server.log:304765`; baseline query tick **1,486**). Client census went **5 → 6** and received the audited child at sprint 2,700, but neither of the two aim attempts produced the required baby image. The independent `--native-snapshot` read of the stopped world succeeded at checkpoint tick **15,827**, with six villagers including the audited child. The gate's `births` verdict remained false/unverified; this does not test whether a second birth would occur.
- **Housing:** five adopted House certificates at claim; zero new House projects or certificates observed. The planner logged six post-birth priority checks with **six beds / six residents**, all `funded=false` (`server.log:309849–333118`). No funded priority House was observed; this is not a full-day funding test.
- **Fuel and masonry:** the last complete stock sample held **5 coal, 0 charcoal, 3 torches, 0 stone**. The complete bank read during the aborted iteration records **5 coal, 0 charcoal, 1 torch, 0 stone**, with the original **8 raw iron** and **32 cobblestone** still in storage (`scenario.json` → `storage_observation`; `server.log:484654`). No furnace or smelted stone was observed by the cutoff; cobblestone is not smelted stone. The run does not reach a charcoal or active masonry production proof.
- **Early work:** wheat seeds rose from zero to **3** in the complete snapshots and **4** at the interrupted one, before any authored Farm certificate. Road `[176,70,-218]` advanced **0/19 → 18/19** from sprint 1,500 to 1,800 (also visible in the inspected `screenshots/civilization-project-001800.png`). These observations are not the full row-specific repros.

## Assigned rows

Every disposition refers to run `20261129T101421-civilization-seed-qa-46gack6b`. **Not reached** means the observer coverage failure at sprint 3,000 prevented row-level attribution. It does not mean the defect reproduced or that the row passed. Ledger statuses remain open.

| Row | Disposition | What was observed by the cutoff |
|---|---|---|
| `CIV-SEED24-CROSS-VILLAGE-TREE-SWEEP` | Not reached | 32 → 21 oak logs in bank; no observed lumberjack haul or tree-sweep comparison. |
| `CIV-SEED24-FARM-SEEDS-NEED-A-FARM` | Not reached | Four wheat seeds reached storage without an authored Farm; the 12-seed bill and first-Farm funding were not observed. |
| `CIV-SEED24-FORESTRY-STAFFING` | Not reached | Natural LumberCamp candidates were queued, but no certified camp or lumberjack staffing was observed. |
| `CIV-SEED24-FURNACE-OUTPUT` | Not reached | No observed furnace or output collection after a profession change; eight raw iron remained in storage. |
| `CIV-SEED24-HOUSE-BED-IRON-NEVER-SMELTED` | Not reached | No iron smelt or shears observed; no full housing/bed production interval elapsed. |
| `CIV-SEED24-ROAD-CLEAR-STALL` | Not reached | Early roads advanced, including 0/19 → 18/19, but not the reported 0/33 road/clear-cell case or its stall interval. |
| `CIV-SEED24-STALLED-PROJECT-HOLDS-SLOT` | Not reached | No authored LumberCamp project or funded House waiting behind it. |
| `CIV-FIXTURE-INACTIVE-MINE` | Not reached | Config used simulation distance 6, view distance 4; a different natural Mine was listed at minimum `[140,58,-203]`, with no observed mining route/work. |
| `CIV-HOUSE-CAPTURE-CLOSED-ENTRANCE` | Not reached | Zero new House certificates; no new-House door/bed capture attempted. |
| `CIV-IRON-CAPTURE-OUTPUT-COLLECTED` | Not reached | No furnace output-slot sample or menu capture. The failed workstation scan did not reach that race. |
| `CIV-STALL-ORACLE-WAITING-MATERIALS` | Not reached | No 24,000-sprint-tick stable-active-project window; stop was the observer scan, not the stall or bound oracle. |
| `CIV-GATE-BIRTHS-MILESTONE-NEEDS-NET-GROWTH` | Not reached | One audited birth; population 5 → 6. Neither a pictured baby nor the bounded missing-milestones diagnostic was reached. |
| `CIVILIZATION-FUNDED-PLANNER-IDLE` | Not reached | Early roads made progress and the generic signal was true; the row's full-day funded-idle interval was not exercised. |
| `CIVILIZATION-NATURAL-FOREST-SITE-PREPARATION` | Not reached | No funded House in the planner trace, so no funded forest-lot clearance comparison. |
| `CIVILIZATION-STREET-BUILDER-RETENTION` | Not reached | Road work gave way to lamp projects; no full post-street day observing builder release to extraction/wool. |
| `CIVILIZATION-MIXED-LOG-HAUL-STARVATION` | Not reached | Only oak logs in sampled storage (21 at the interrupted read); no mixed load or its delivery window observed. |
| `CIVILIZATION-INACTIVE-SHEEP-TARGET` | Not reached | No wool in sampled storage and no observed shearing attempt at the simulation boundary or full-day worker trace for it. |
