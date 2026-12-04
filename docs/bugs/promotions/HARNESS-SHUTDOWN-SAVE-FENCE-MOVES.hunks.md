# HARNESS-SHUTDOWN-SAVE-FENCE-MOVES — fix-hunk map

[Exact patch](HARNESS-SHUTDOWN-SAVE-FENCE-MOVES.patch) · [Promotion receipt](HARNESS-SHUTDOWN-SAVE-FENCE-MOVES.json).

Original fix `c1cd6bbf9660d6583a600422131d459a286374a0`, parent
`2718aaacc6b76f90f85005c611e29b178bfb5251`; promoted tree `ee542ed926a5`.

| Original hunk in `tools/harness/battle_shutdown_order.py` | Promoted-tree equivalent |
|---|---|
| `@@ -92,6 +92,14 @@` | Unchanged `checkpoint_tick` marker version and checksum check. |
| `@@ -130,14 +138,14 @@` | Unchanged pre-save producer fence and post-ACK marker check before arming. |
| `@@ -146,6 +154,7 @@` | Unchanged refusal to hold a WAL tick already covered by the marker. |
| `@@ -190,12 +199,7 @@` | Unchanged use of the same marker reader for the final checkpoint. |

No production hunk was omitted or adapted. Retained the test file (both original hunks and
the later attribution fix) and ledger metadata.

`tools/harness/test_battle_shutdown_order.py:169` records the original valid-save refusal
(checkpoint 2452, later producer 2458) before the fix; the retained real-FIFO case passes on restore.
