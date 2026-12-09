# MOB-ZOMBIE-HORSE-SADDLE-REFUSED — fix-hunk map

Original fix `ab6ff717297bd94653f05fbf2ae838a01954dc13`, parent
`a0e0b72d06dff8cfb6c627c297fb7c904386611e`. Frozen candidate
`8391649ca3d40e7b0aee30e7a33f7c38939f39ba`. The [companion patch](MOB-ZOMBIE-HORSE-SADDLE-REFUSED.patch)
has non-test digest `8ab37afa5fac3de5a2c6a8120e97253dc72316352b6b483ad124ff0e610e7dc5`.

| Original production hunk | Post-port control equivalent |
| --- | --- |
| `mc-blueprint/src/lib.rs`: zombie horse capabilities and `RidingProfile` | Restores `Unsaddlable` and the old zombie-horse mapping; keeps the later skeleton-horse `TamedSaddle` entry (a). |
| `mc-core/src/mounts.rs`: `action` | Restores the saddle-use predicate and wild zombie-horse ride eligibility; retains separate equine menu and armor behavior (a). |
| `mc-core/src/taming.rs`: `horse` | Removes the zombie horse from the tame-data classifier, leaving the later skeleton entry intact (a). |
| `mc-core/src/entity_life.rs`: `from_record` | Restores the old `Owner` replay arm that implies tame. |
| `mc-core/src/mounts/persistence.rs`: `from_fields` | Restores the old `Owner` and `Tame` assignments and removes the species predicate. |
| `mc-core/src/journal/replay.rs`: `from_fields` call and its species argument | Kept under (b) for the unchanged replay path. The reversed decoder takes `_name` and ignores it; this is the only adaptation to the old behavior. |

The [promotion receipt](MOB-ZOMBIE-HORSE-SADDLE-REFUSED.json) records the Rust
ref red at `crates/mc-core/src/mounts_tests.rs:493` and green on restore.
The control's `native-zombie-horse-saddle-swkr279z` reached ordinary Survival
use with one saddle and failed `tamed_saddle_transferred`; it stopped before
the wild arm. The restore `native-zombie-horse-saddle-6dzz19me` on the exact
candidate passed 28 assertions, including no rider and the rendered saddle
on the same tamed horse, and no transfer on the untamed one. The test guard
listed 11,326 names on both sides with none removed, ignored or added.

Separate Java 26.3 acceptance on Core `5f4fceb34775` exercised graceful
reopen and marked saddle custody with non-owner transfer out and back. It
is not part of the reversible Native pair and does not settle the earlier
secondary-input dispatch variance. See
`receipts/D83SaddleRestartActor/RESTART-SECOND-ACTOR.sha256` for its run.
