# BENCH-REDDIT-20261129 — reconciliation of every recorded comparison wave

Owner asked for Krasnokamen compared with Horizon, Pumpkin, vanilla, Folia, Paper,
Fabric+Lithium/FerriteCore and possibly Moonrise, and asked where that stopped. This revision
supersedes the first version of this note, which wrongly implied a single wave and treated
"endpoint displacement not demonstrated" as "bots never moved". No new cells were run for it, and no
old cells should be rerun just to fill the table: the next measurements belong on pinned, same-window
workloads once validity is established.

## The three recorded waves

| Wave | What actually completed | Why it stopped | Validity today |
|---|---|---|---|
| **HzServerBots** (2026-11-15, LAN) | `krasnokamen-mixed-100`: 100/100 bots joined, 300/300 samples, 65.015 s warm-up, all 60 walk bots and 1/20 explore bots displaced; `krasnokamen-mixed-1` also completed with byte-identical canonical samples. | The session stopped **before the vanilla and Horizon controls** and before the remaining matrix and the physical-core scaling curve. Its handoff records that no benchmark process was left running. | The Krasnokamen pin of that day is **not chunk-equivalent**: chunk batch start/finished boundaries are absent, so its received-chunk rate is not the same work as the other servers'. A completed cell, but not a comparable one. |
| **HzBenchW1** (later on 2026-11-15, LAN) | Vanilla 26.3 vs Horizon (`parallel_tick` off/on) at 50 and 100 bots, mixed and explore, common seed, view/simulation distances and CPU sets; vanilla JVM heap fixed at 4 GiB, raw receipts per cell. | `vanilla-mixed-100` never started: the exclusive lane waited and its 1200 s deadline expired. `horizon-mixed-50-parallel` was not started: under 12 minutes remained after the final drain. Krasnokamen was excluded from these cells pending fix pins, with only an unverified config plan in `CONFIG.md`. | Every measured cell is marked invalid: displacement was not demonstrated for a large share of bots, and `vanilla-explore-100` ended in a vanilla watchdog kill on a 60-second tick. **"Not demonstrated" is not "bots never moved"** — it is an unproven measurement, possibly an artefact of respawns, teleports or identical endpoints after a loop. No cross-server conclusion exists. |
| **HzRemoteBots / W2** (internet and Wi-Fi, explicitly **not comparable to LAN**) | Two-bot smokes on all three servers with `/tick query`, joins, chunk receipts and clean exits; several specific defects found (an auth-read race in the bot patch, the chunk batch-boundary gap). | The initial 247.07 GiB preflight was below the 250 GiB floor; `HEADROOM-GO` restored 260.41 GiB and W2 resumed at 19:14. Krasnokamen r1/retry1 and vanilla r1 never reached ready while waiting for `-x`; both Horizon modes reached bot 11 and hit the server's 10-per-address limit. The campaign ended at 20:55 without repeats. | Five invalid attempts, no valid timing. W9 needs an available exclusive lane and a solution for the source-address limit (`HzRemoteBots/REPORT.md:47–54`). |

No comparable Krasnokamen result against Pumpkin, Folia, Paper, Fabric+Lithium/FerriteCore or
Moonrise was found in these waves. The retained W1 driver already includes Paper, Fabric+Lithium
and Pumpkin setup (`HzBenchW1/server_bench_w1.py:262,275,322–341`); audit and reuse that infrastructure
rather than starting from scratch. Horizon's upstream 2026-10-31 Pumpkin comparison ran on an EPYC
7662 with different pins and no Krasnokamen: it is a reference, not a cell in this matrix. Folia,
FerriteCore and optional Moonrise still need a pinned version and compatibility check.

## The actual stopping reasons, not a narrative

- The **Krasnokamen cell completed** in HzServerBots and then the *session* ended before the controls
  and the curve; it was not abandoned for being unmeasurable, but its pin was not chunk-equivalent.
- The **Horizon/vanilla cells** were lost to an exclusive-lane timeout and to the clock, and the
  measured ones are invalid as measurements, not as servers.
- **W2** resumed after the disk-floor preflight; three attempts never reached host readiness and
  two hit Horizon's server-side address limit before warm-up. The allotted window then ended.

## What is still to do, and where it is queued

The [current plan](PLAN.md#bench-reddit-20261129-binding-in-the-current-queue) binds the existing
benchmark items, in their historical order, after the active ledger work. `QUEUE-PRESERVED.md` is
an archived workspace receipt, not the current queue or a path in this checkout.

- **A2**: local Horizon/vanilla reference matrix against Krasnokamen, plus independent repeats.
  Pending comparable pins and an authorized measurement window.
- **A2b**: separate physical-core scaling and repeats. Pending a scaling window and valid pins.
- **A2c**: separate laptop-owned WAN matrix. Pending laptop coordination, a quiet host window and
  resolution of Horizon's server-side source-address limit. W2's `HEADROOM-GO` was for that run only.
- **A3**: 100 players and 100,000 freely roaming mobs at 20 TPS. Pending the PerfRoam dependency
  and an authorized measurement window; the retained 80-mob smoke and old 100k preparation are not
  the 100k-mob measurement (`PerfRoam/REPORT.md:7,43–48`).
- **Added owner scope, pending after A3**: Pumpkin, Folia, Paper, Fabric+Lithium/FerriteCore, and
  optional Moonrise. These do not expand the meaning of historical A2. Audit and reuse the W1
  Pumpkin, Paper and Fabric+Lithium setup; verify or add missing configurations and pins. No
  comparable result against these additions has been established.

Prerequisites before any of those numbers means anything, in order:

1. **Establish validity per cell**: displacement and join evidence must be demonstrated, and an
   invalid cell stays marked invalid instead of becoming a datapoint. Where displacement was merely
   not demonstrated, re-measure the check rather than concluding the bots were idle.
2. **Verify equivalent chunk delivery on the selected pins.** In the retained pre-fix Krasnokamen
   smoke, chunk-with-light (`0x2e`) arrived but batch boundaries (`0x0b`, `0x0c`) and ACKs did not.
   Verify current batch/ACK behaviour and distinguish received chunks from generated work.
3. **Use the current host headroom and authorized quiet window.** For the separate WAN matrix, the
   server-side per-address limit must permit the intended cohort before timing starts.
4. **Run the next cells on pinned, same-window workloads**, with readiness, acknowledged activity,
   TPS/MSPT, RSS, configuration, provenance, repeat counts and failure limits preserved. Keep the
   historical unrun cells as unrun; no obsolete-version rerun or new window is scheduled here.

Tonight's ledger queue continues independently; the only shared resource is the exclusive measurement
window, which the benchmark does not have.
