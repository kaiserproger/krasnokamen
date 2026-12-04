# HARNESS-NESTED-COLD-LEASE-SHIELDS-FOREIGN-CACHE — fix-hunk map

[Exact patch](HARNESS-NESTED-COLD-LEASE-SHIELDS-FOREIGN-CACHE.patch) · [Promotion receipt](HARNESS-NESTED-COLD-LEASE-SHIELDS-FOREIGN-CACHE.json).

Original fix and promoted candidate `0306c05affc95b27b5716086a753dc26c42314a9`,
parent `fa9dbb4481614abe09cb8e53c7ab868afacc4058`.

| Original hunk | Promoted-tree equivalent |
|---|---|
| `tools/dev/mem-run.sh` `@@ -284,10 +284,9 @@` | Use a warm-only lease before reclamation. Otherwise select after both the collector and the disk recheck. |
| `tools/dev/slot-select.sh` `@@ -59,23 +59,37 @@` | Use the same pool and use locks to claim an already same-tree slot, checking the marker under lock. The warm search stops before looking at other idle or new slots. |
| `tools/dev/slot-select.sh` `@@ -84,7 +98,7 @@` | Do not re-mark a target when obtaining the warm lease. |
| `tools/dev/slot-select.sh` `@@ -93,12 +107,18 @@` | For explicit targets, the warm lease takes only an exact, already same-tree pooled slot. The ordinary selection path still handles other targets. |

No production hunk was omitted or adapted. The proving ref
`DiskGuard.test_cold_nested_guard_reclaims_the_only_idle_slot_before_selecting_it`
fails on reversal at `tools/dev/test_disk_guard.py:193`: the real collector
skips the idle foreign slot B as busy and its sentinel survives. Restoring the
patch passes. The fixture scripts free-space readings; it uses real locks and
the real collector, and does not fill or benchmark the host disk.
