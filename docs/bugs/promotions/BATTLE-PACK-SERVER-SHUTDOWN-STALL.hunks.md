# BATTLE-PACK-SERVER-SHUTDOWN-STALL — fix-hunk map

[Exact patch](BATTLE-PACK-SERVER-SHUTDOWN-STALL.patch) · [Promotion receipt](BATTLE-PACK-SERVER-SHUTDOWN-STALL.json).

Original fix `95e2629c17983fcb00835e249fa7bdf833301e92`, parent
`8ea330338fb75be8b9ca81bd5c180c33a5014c24`; promoted tree `0eb49c1732d9`.

| Original hunks in `crates/mc-core/src/core/journal.rs` | Promoted-tree equivalents |
|---|---|
| `@@ -756,7 +756,8 @@`, `@@ -764,22 +765,23 @@`, `@@ -789,11 +791,14 @@` | Same `extend_idle_append` contract, ACK-aware match, FIFO barriers and pending ACK collection. |
| `@@ -865,6 +870,7 @@`, `@@ -888,12 +894,12 @@`, `@@ -905,6 +911,7 @@` | Same `journal_loop` accumulator, first-tick identity and drain admission for idle appends with ACKs. |
| `@@ -917,7 +924,10 @@` | Same ordered ACK notification only after the covering append succeeds. |

No production hunk was omitted or adapted. The changes to `core_journal_backpressure_tests.rs`
and `core_stop_tests.rs` stay in both trees as guards; both ledger row edits are metadata.

The two Rust proving assertions (`core_journal_backpressure_tests.rs:270` and
`core_stop_tests.rs:473`) and native `shutdown_groups_queued_idle_wal` go red on the inverse and
pass on restore. The no-ACK Rust guard and ordinary pack gate remain green on the inverse.
The control proves bounded WAL grouping, not reproduction of the original 60-second I/O stall.
