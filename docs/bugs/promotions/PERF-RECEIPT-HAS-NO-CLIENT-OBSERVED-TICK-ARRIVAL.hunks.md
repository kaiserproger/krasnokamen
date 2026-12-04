# Client-observed tick arrival: writer reversal

Fix `2941bc91f88f537c0bf113c43cbac46717ac2b79`; parent `0e996223513899e943f0d3f13ede8054fddce691`. The patch reverses the receipt writer, not the heartbeat producer or any other measured field.

| Fix hunk in `tools/coreperf/profiles.py` | Equivalent at `94ab1fda59ab` |
|---|---|
| `@@ -1344,6 +1344,183 @@`, helper starts at 1437 | Remove `client_tick_arrival` and its two trailing blank lines, 1646–1671. Leave the schedule, WAL, and error code for other rows. |
| `@@ -1612,6 +1795,7 @@`, writer insertion at 1798 | Remove the single `result["client_tick_arrival"]` insertion, 2061. The surrounding bytes match the Git parent. |

The same offline bot, dashboard, process, and snapshot inputs drive the real `measure()` writer on both trees. The scenario finishes with server MSPT but the old receipt lacks `client_tick_arrival`; restore emits the window distribution and names the unavailable window. The test does not measure live client timing. Rust bot, dashboard and journal hunks remain outside this receipt-writer reversal. See `receipts/D83PerfReceipt/arrival-{preimage,red,green}.log`.
