# Residency, activation and tickets

[ADR 0013](../decisions/0013-core-model-v2.md): `crates/mc-core/src/tick/residency.rs`,
`world/residency.rs`, `chunk_tickets.rs`, `forceload.rs`.

| Boundary | Rule |
|---|---|
| Resident | Storage, hydration and collision reads. Demand: view + margin, active chunks, tickets and dirty checkpoint pins. Simulation distance never caps view. |
| Active | Gameplay requires resident, legible chunks. Dirty pins alone do not activate. Retain a one-chunk player exit band for previously active chunks; clip on simulation shrink. Activation changes neither content nor wire revision. |
| Remote tickets | Require owner, area, reason and budget. Refuse excess. `/forceload` persists additions/removals per dimension. |
| Forced and pearl | Load two rings, block-tick one; without players only the center simulates entities. |
| Pearl lifetime | Live pearls with online owners only. Cap 32 distinct chunks per owner. Expire after 40 ticks outside the chunk; never journal. |

Native WAL and checkpoints fence activity clocks and nonzero catch-up debt.
Inactivity and downtime add none. Pay prior debt before the live step. Reject
partial or malformed persisted pairs. Checkpoint ACKs cannot release newer
dirty state ([persistence](persistence.md)).
