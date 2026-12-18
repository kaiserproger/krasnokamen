# Long decision records

[DECISIONS.md](../../DECISIONS.md) owns choices and reasons. These records
expand the linked rows.

| Record | Rows |
| --- | --- |
| [0010](0010-krasnokamen-loader-contract.md) one untrusted client-bundle contract | C5 |
| [0013](0013-core-model-v2.md) native core model v2 | K1–K4, W1–W3, R1 |
| [0015](0015-multiversion-protocol-translation.md) adjacent protocol translation | P1, C4 |
| [0016](0016-mob-capabilities.md) mob capabilities and blueprints | M1, M2 |
| [0017](0017-tick-system-graph.md) tick system graph (proposed) | K8 |
| [0018](0018-in-game-computer.md) in-game computer | E1 |
| [0019](0019-voice-chat.md) proximity voice chat | E2 |
| [0020](0020-entity-checkpoints-at-one-million.md) entity checkpoints at one million | W5 |
| [0021](0021-build-time-and-crate-split.md) build time and the crate split | B1, B2 |
| [0022](0022-content-without-java.md) content without Java (proposed) | C6 |
| [0023](0023-offscreen-settlement-simulation.md) off-screen settlement simulation | R3 |
| [0024](0024-engine-and-gameplay-packages.md) engine and gameplay packages | X2 |

Older references: ADR 0001/0002 mean [C1/C2](../../DECISIONS.md#content-and-protocol).
Rows retain binding parts of retired 0003–0009, 0011, 0012, 0014; e.g.
`git show 973e6e60e:docs/decisions/0012-earth-worldplan-and-native-overlay.md`.

For changes to authority, threading, waiting, persistence order or module policy,
update the row and any record together. Keep binding rules here, implementation
in code and [architecture](../ARCHITECTURE.md#find-the-contract). Add a row
**before** any new external crate, toolchain, language, runtime, persistent
format, daemon, service or prerequisite binary
([dependency rules](../development/adding-a-feature.md#new-dependencies-and-components)).
