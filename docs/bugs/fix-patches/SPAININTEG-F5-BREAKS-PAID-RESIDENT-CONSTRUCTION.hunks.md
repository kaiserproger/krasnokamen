# F5 paid-resident construction control

`SPAININTEG-F5-BREAKS-PAID-RESIDENT-CONSTRUCTION.patch` SHA-256:
`45ce85fd02c4d8ad63bf6d61715b4d5e936b6348bf0c2a55eb094cedf1eddd47`.
The fix is `102ed9d6a2b6f79325b6f54c48374a6d8f05d601`, its preimage is
`c31777b9b152ee7b5e1d01b02194db428f5f9c87`, and the candidate is
`39ca95138f8a054085188e1764d239efec2549d7`. The fix is an ancestor of the
candidate. All hunks are in `crates/mc-core/src/plugin_structures/settlement_builds.rs`.

| Patch hunk (old → new) | Hunk in `102ed9d6a` (old → new) | Provenance and effect when reversed |
|---|---|---|
| `1779 → 1779`, `haul_plan_for` docs | `1715 → 1716` | Drops the fix's documentation about using caller carry; the old `haul_request` had no such function comment. No `-` lines. |
| `1786 → 1790`, `haul_plan_for` entry | `1715 → 1716` | Restores `haul_request`'s exact canonical `VillagerCarry` load at parent line 1731. Its `?` propagates `NotFound` when the brain holds the detached villager. |
| `1813 → 1816`, `haul_plan_for` bill and haul | `1755 → 1758` | Restores the exact parent lines 1758 and 1763, so the bill and plan use the slots read from the entity row. |
| `2232 → 2235`, `bank_admissible` docs | `2180 → 2177` | Restores the parent line 2183; it no longer describes route admission as using detached caller carry. |
| `2289 → 2293`, `pickup_point` | `2231 → 2231` | Removes the bank fallback and its duplicate debtor lookup. As in the parent, the bank is returned only if admissible; otherwise execution falls through to the existing debtor lookup, which can return `None`. Keeps the current seven-argument admissibility call and its equivalent nested condition as context. No `-` lines. |

The four `-` lines were checked against `git show 102ed9d6a^:crates/mc-core/src/plugin_structures/settlement_builds.rs`. There is no adapted or synthetic `-` line. The caller carry parameter remains in `haul_plan_for` but is shadowed on the control by the historical canonical load. `fetch` still runs with the builder attached; the retained `HaulPlan`/`bank_haul` plumbing and caller carry arguments are not undone. **(b)** Those interface changes preserve the test callers of `pickup_point` and `bank_admissible` and their production path. The `fetch` transaction-shape changes are part of that interface migration, not a change to the detached probe. No caller, test hunk, or committed product file is edited.

The proving ref is `cargo:mc-core:settlements::construction::culture_tests::spanish_blueprints_finish_through_paid_resident_construction`. The row's symptom is the bounded completion check at `crates/mc-core/src/settlements/construction_tests.rs:448`, reached by the unchanged ref at `construction_culture_tests.rs:20`. See `receipts/F5Control/LEDGER.md` for both results.
