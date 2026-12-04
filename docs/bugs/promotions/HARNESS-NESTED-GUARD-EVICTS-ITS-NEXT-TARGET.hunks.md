# HARNESS-NESTED-GUARD-EVICTS-ITS-NEXT-TARGET — fix-hunk map

[Exact patch](HARNESS-NESTED-GUARD-EVICTS-ITS-NEXT-TARGET.patch) · [Promotion receipt](HARNESS-NESTED-GUARD-EVICTS-ITS-NEXT-TARGET.json).

Original fix `b46eabbf5e77b186c7823942ffbd172b36bc1e43`, parent
`321b3a711d57bcf00ff9f5b1ba9ddb68a58e2efb`. The identical production hunks
landed on the promoted tree as `1b5070f55f89fcc8670d01b92b7ecedf3c0596c4`.

| Original hunk in `tools/dev/mem-run.sh` | Promoted-tree equivalent |
|---|---|
| `@@ -282,10 +282,17 @@` | Take the nested target lease before reclamation; close the lease descriptors in the collector. |
| `@@ -298,7 +305,9 @@` | Select after reclamation only if the target was not already selected. |

No production hunk was omitted or adapted. The test file stays fixed on both
sides. `DiskGuard.test_nested_guard_preserves_warm_slot_and_reclaims_other_idle_slots`
fails at `tools/dev/test_disk_guard.py:162`: `slot-b artifact was reclaimed`.
Restoring the patch passes. The separate exhaustion tests still refuse both
below-floor cases without starting the nested command.
