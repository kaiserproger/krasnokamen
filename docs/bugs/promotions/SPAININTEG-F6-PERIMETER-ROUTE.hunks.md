# SPAININTEG-F6-PERIMETER-ROUTE — forward-ported patch map

Original fix: `ebba113ff932faf13c7557813e7bfb85c7dbf43e`; its parent
`af9094c23373c99c033ceeb2759591c95bbf8272` and the fix are both ancestors of
`e893778a987ce8ed5d0115c32e33dd23b92d0d41`. The row patch, SHA-256
`709e8c24f33885528c5a3a26d9f101e251b18c4c107969dff9b5ba048449f97f`, reverse-applies
on that base and each contiguous minus block matches the Git parent byte for byte.

| `villager/building.rs` change | Reversal |
|---|---|
| Perimeter-specific `STAND_ROUTES` and `ROUTE_NODES` | Remove; keep `WALK_NODES` and `walks` for the retained Rust test. `REACH` visibility is unchanged context. |
| Original parent lines 278, 320, 323–328 | Restore nearest-supported-stand selection and the original unchecked committed goal. Keep the later body and placement-distance vetoes. |

The six retained-gate Python refs stay registered: they exercise day-phase
timing, census cadence, failure finalization and transient ground, not the
production route choice. Their harness modules remain unchanged in the control.

Replay the same exported seed-42 stopped checkpoint on both servers with the
same windowed native client:
`civilization-seed-qa --client native --windowed -- --scenario church_roof_uses_walkable_perimeter`.
`KRASNOKAMEN_SPAIN_CONSTRUCTION_FIXTURES` points to the fixture parent;
the ignored `export_spain_construction_control_worlds` test can create it under
`SPAIN_CONSTRUCTION_FIXTURE_OUT`. The exporter sets up a paid project with four
roof cells pending and checks the router rejects the neighboring roof but accepts
a west-side stand from the initial pose. The client reads a pending roof cell
and project progress before and after simulation, without moving the builder.

Historical evidence is not current-tree proof: the `1f769dfa…` patch and
`receipts/SpainCloseout/probe-20261129.json` describe `42c2bb8fb`; the later paired
graphical observations are recorded in the `SpainF4F6Batch` handoff.
