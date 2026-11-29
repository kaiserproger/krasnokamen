# BENCH-REDDIT-20261129 — status of the owner-promised server comparison

Owner asked for a comparison of Krasnokamen against Horizon, Pumpkin, vanilla, Folia, Paper,
Fabric+Lithium/FerriteCore and possibly Moonrise, and noted that comparisons had started and stopped
somewhere. This note records where they stopped, what is still undone, and how that work fits the
existing queue. No new benchmark run was started for this note.

## Where it stopped: `receipts/HzBenchW1/`

The only completed comparison wave is **W1** (`receipts/HzBenchW1/REPORT.md`, `CONFIG.md`, 92 files of
raw receipts). It compares **vanilla 26.3 against Horizon** with `parallel_tick` false/true, at 50 and
100 bots, in mixed and explore scenarios, with identical seeds, view/simulation distance 10, heap
4 GiB, CPU quota 1600%, 12 GiB cap, and pinned CPU sets for server and bots. Every cell carries its
own command, per-bot positions, samples and lifetime RSS.

**No valid cross-server conclusion exists from that wave.** Every measured cell is marked *invalid*:
most because a large share of bots never demonstrated endpoint displacement (up to 52 of 100 in
`horizon-explore-100`, 7 of 80 in the mixed cells), and `vanilla-explore-100` because the vanilla
watchdog killed the server on a 60-second tick. The report itself says not to compare raw tick numbers
as equal work until chunk rates and validity are compared.

Two cells never ran at all:
- `vanilla-mixed-100`: the exclusive lane waited for other commands and its 1200 s outer deadline
  expired before the driver started — no measurement exists.
- `horizon-mixed-50-parallel`: not started, fewer than 12 minutes remained after the final drain.

**Krasnokamen was deliberately excluded from W1** pending fix pins. `CONFIG.md` records only a
source-based, unverified plan for the settings it would need (`gamemode`, `force-gamemode`,
`allow-flight`, `pvp`, seed, distances, online-mode), explicitly marked "not runtime verified".

**Pumpkin, Folia, Paper, Fabric+Lithium/FerriteCore and Moonrise do not appear anywhere in the
receipts**: they were promised but never reached, and there is no second wave (`W2`) in the tree.

## What is actually left, in order

1. **Make the measurement valid before adding servers.** The dominant defect in W1 is bots that never
   move: without demonstrated displacement, a TPS/MSPT/RSS number measures an idle server, not a
   loaded one. Any new wave needs the bot-driver's displacement check to pass *before* its numbers are
   recorded as a result, and an invalid cell must stay marked invalid rather than becoming a datapoint.
2. **Run the two missing W1 cells** (`vanilla-mixed-100`, `horizon-mixed-50-parallel`) in an
   authorized quiet window, since the first was lost to a lane timeout and the second to the clock.
3. **Add Krasnokamen on a current fix pin**, validating each setting in `CONFIG.md`'s unverified plan
   on the actual pin first (game mode enforcement, airtime exemption, pvp, seed, distances,
   online-mode). Its inclusion must not reuse the old exclusion as a silent non-result.
4. **Only then add the other servers** (Pumpkin, Folia, Paper, Fabric+Lithium/FerriteCore, Moonrise)
   under the identical environment, with versions, configs, repeats, errors and limits recorded per
   cell. Their harnesses do not exist in this tree and have to be built; that is new work, not a
   continuation.

## Fit with the existing queue

This is **not** started as a new foreground task and does not displace the open-ledger work. The
current queue is closing bug-ledger rows; the pieces of the benchmark that touch it are:

- the bot drivers and their displacement/validity checks (`tools/harness`, `mc-test-harness`
  player-scale bots), which several lanes already exercise for real-client receipts;
- the performance program (D161), whose `PerfTickProfile` and `PerfObservationBatch` lanes measure
  tick hotspots on this same host — any benchmark window must be coordinated with them so the two
  never claim the same quiet window;
- the exclusive-lane rule that already cost `vanilla-mixed-100` its run: benchmark cells need an
  owner-dated `-x` window, and none is granted tonight, so no cell was started here.

When a window and a valid bot driver exist, the next concrete step is item 2 (the two missing W1
cells), not a fresh comparison from zero. The other servers' harnesses are a separate, larger work
item and are recorded here as not started rather than implied to exist.
