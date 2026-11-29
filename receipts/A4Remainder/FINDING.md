# A4 — copper, Explore25, and laptop FPS

**Release A4 is open.** The [stock Horizon functional recheck](../A4HorizonClient/FINDING.md) passed the seven paths 3/3. This receipt uses the **same** clean server pin for the Explore25 and copper follow-ups, not a new server build from this worktree. No product code changed.

- Server pin: `1033fa2b2d607d81681a0ed2138ca52f6d5990d3`, non-incremental, SHA-256 `87a6eb9c1368273d46b85d07c8bfaf0ee7522801d2c54f5d7fdb7c8f82adc482`.
- Stock Horizon `0a4dc7ca2923da8f3629c57706e44ad4bc59915f`, binary SHA-256 `a1c0936eeece21cb65a048200cf8f68c2e69820b11c882b0dd40fbe043b03ac2`, unchanged from the prior recheck.
- Raw receipts below are relative to the owner host's external `<work>/receipts/A4Remainder/`, not the tracked directory containing this report.

## Copper: 3/3 pass on native golem custody

The [corrected launcher](copper_gate.py) keeps the stock client, seed-5 world, actors, player-menu phase, two controls, random-tick settings, age budgets, and final Play witness. The replacement golem assertion observes action `1` at `(2,201,12)` on the client's unmodified loopback stream. Only the golem can open that chest in the fixture. The server computes the action parameter from whether its opener count is nonzero. The new gate requires a fresh chest at `1`, full oxidation of the never-opened `(16,201,12)` control before `0`, no earlier aging of the watched chest in that interval, and a genuinely aged chest visible in Horizon after release. The lid is logged for diagnosis, not used as evidence of custody.

The edge planner emits a block-state update immediately before a block event, so a changed state directly paired with the `0` event is a release state, not evidence of aging earlier in custody. The gate counts **all** Play packets and only accepts that pairing when the state update and `0` event have consecutive packet indices and matching block type. This uses `expire_native_openers` before random ticks, the final custody bit in `animate_openers`, and the state/event pair in `plan_block_event`. An unmatched earlier age update fails the gate.

**Old-proxy control:** [the replay](check_copper_controls.py) runs the untouched old loop on the real red `A4HorizonClient/runs/copper-chest-1.log` sample: `exposed_copper_chest` at `(2,201,12)`, `lid=1.0`, old assertion red. The independent original wire traces `91/92/93` pass the new order check (their capture only indexed matching packets); shifting an aging observation earlier into the held interval makes the new check red on each. These are distinct samples, not a wire trace of run 1. `copper-controls.log` records both controls; exit 0 means both behaved as expected.

Admission was fenced behind the earlier A11 reversal/restore job (`TargetLossFix`, one B allocation). After that process released the fence, the shared `scene-slot.sh` acquired the next free slot, A; no A9, A10, or A11 work was interrupted. The three runs used Main's `mem-run.sh -m 12G`, private Xvfb, and null audio. `copper-campaign.log` records admission and command timing (exit 0).

| Run | Exit / verdict | Open (`1`) | Control fully oxidized | First age update | Close (`0`) | Horizon lid at aged sample |
|---|---|---:|---:|---:|---:|---:|
| `copper-chest-1` | 0 / PASS | 7,722 | 8,249 | 9,082 | 9,083 | 0.4 |
| `copper-chest-2` | 0 / PASS | 7,882 | 8,397 | 9,289 | 9,290 | 0.3 |
| `copper-chest-3` | 0 / PASS | 7,616 | 8,146 | 8,952 | 8,953 | 0.6 |

Numbers are Play packet indices, except for the diagnostic lid sample. The first watched age packet was `exposed_copper_chest`, the exact prelude to the exposed chest's `0` event, in all three. Each player-menu phase passed, each wire had one Play connection and zero decoder errors, and each client was still in Play before `quit`. Per-run verdicts and traces are in `runs/copper-chest-N.result.json` and `runs/copper-chest-N/copper-wire.json`. `COPPER-SHA256SUMS` seals the live runs and controls; manifest SHA-256 `d091d237d52e8098c159695365025392b1a530a0e21bc9e77d5a95b8fecfefdf`.

## Explore25: 3/3 pass

The retained `HzClientQA/explore25.py` ran unchanged except for the pinned server line, via `MainA4ExecuteRedirect/explore25_on_pin.py`. Each run started a fresh seed-12345 loopback server and used the same Horizon bots binary (SHA-256 `ed9115e337ae16e32d04c2f5094be64ab6fee057ce46a56672d7b0e454c6a6d1`): 25 creative-mode bots, one join per second, the 120-second `explore` scenario. It requires the bot driver to exit 0, all 25 to join without bot-reported errors, no dashboard sampling errors, no input-log gaps, at least one recorded move for every named bot, and successful telemetry parsing.

| Run | Exit / verdict | Joined | Bot errors | Dashboard errors | Input gaps | Bots with moves (minimum per bot) | Received chunks | `pulled_back` |
|---|---|---:|---:|---:|---:|---:|---:|---:|
| `explore25-1` | 0 / PASS | 25 | 0 | 0 | 0 | 25 (1,960) | 24,939 | 32,484 |
| `explore25-2` | 0 / PASS | 25 | 0 | 0 | 0 | 25 (1,960) | 26,199 | 31,198 |
| `explore25-3` | 0 / PASS | 25 | 0 | 0 | 0 | 25 (1,960) | 25,240 | 29,343 |

Campaign: `explore25-campaign.log` (exit 0). Each `explore25-N.runner.log` has the exact command and exit; its sibling run directory has `commands.json`, `assessment.json`, `bots.json`, `input-progress.json`, `dashboard.jsonl` and the server/bot logs. Each assessment has `violations: []`. The moves are *submitted positions at server ingress*, not accepted movement; chunk and correction counts are observations, not pass thresholds. The logs also retain unrelated worldgen missing-template warnings and slime spawn collision warnings (runs 1 and 3 for the latter).

`EXPLORE25-SHA256SUMS` seals the drivers and completed-run evidence; manifest SHA-256 `9d09ce19c22cb78dab5dc1a37c36b60af1c66c92b49b4c7b1080ad8dc6b9ee28`.

## Laptop FPS: delegated, no accepted result in this lane

Main handed the comparison to the laptop lane in the external `receipts/Stage3/LAPTOP-TASK-A4-FPS.md`. This worker ran on `muddy-lime` (Ryzen 7 7700), not the target Ryzen 5 7535HS / RTX 4050 laptop. No laptop FPS numbers were produced here, and the offscreen copper runs are not a substitute for the paired, quiet, visible-composited drawn-frame comparison. No screen, pointer, keyboard, or audio session on the laptop was taken. Pending the laptop receipt, A4 does not close.
