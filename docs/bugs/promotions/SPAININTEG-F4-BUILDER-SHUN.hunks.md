# SPAININTEG-F4-BUILDER-SHUN — forward-ported patch map

Original fix: `23444357e9715cbdafccca0e573ee377cea6921d`; its parent
`af9094c23373c99c033ceeb2759591c95bbf8272` and the fix are both ancestors of
`e893778a987ce8ed5d0115c32e33dd23b92d0d41`. The row patch, SHA-256
`95373eec138f2d23fea296872d109edbfc82b84085ad4e08ceeae7452e320c6a`, reverse-applies
on that base and each contiguous minus block matches the Git parent byte for byte.

| File | Minus blocks in the original Git parent | Reversal |
|---|---|---|
| `settlements/construction.rs` | 2205, 2213, 2222–2223, 2345–2355 | Restore global `state.tick` sampling and the original inline release/shun deadline. Keep the directly tested `shun` helper, later route progress/admission changes, and their comments. |
| `settlements/construction_builders.rs` | 253–266, 275–287, 291, 301–302 | Restore native-first assignment, the old retrain priority and cap, and the old shun lookup. |

All seven Rust regressions remain registered. The sole-builder and held-day
tests also pass on the reversal and are not proving refs. The frozen-world test
puts the next pickup out of immediate reach so the first-fetch gate does not hide
a release due to a prematurely expired window.

Replay the same exported seed-42 stopped checkpoint on both servers with the
same windowed native client:
`civilization-seed-qa --client native --windowed -- --scenario builder_shun_rotates_on_simulated_ticks`.
`KRASNOKAMEN_SPAIN_CONSTRUCTION_FIXTURES` points to the fixture parent;
the ignored `export_spain_construction_control_worlds` test can create it under
`SPAIN_CONSTRUCTION_FIXTURE_OUT`. The early-release assertion is
`builder_stall_requires_simulated_window`; the separate rotation assertion checks
who is assigned on both sides of the simulated shun deadline.

Historical evidence is not current-tree proof: the `9f86e05c…` patch and
`receipts/SpainCloseout/probe-20261129.json` describe `42c2bb8fb`; the later
windowed pair at `92b892b54596` is recorded under
`receipts/SpainF4CleanCandidate/`.
