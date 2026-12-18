# Platform domain adapters

Use the [shared `Adapter` contract](README.md) in `matrix_api.py`, not a new
runner or executable YAML. Domains: `advancements_stats`, `block_log`, `computer`,
`loader_content`, `monitor`, `plugins`, `resource_packs`, `scoreboard_teams`,
`sculk_trials`, `ui_presentation`, `voice`.

**Observations**

- `_platform.py` raises named `MissingCapability` for absent fields, verbs or
  fixtures. Unknown is not air, empty inventory or success.
- Force-load the full arena via the received-chunk callback. Wait on dashboard
  `simulation_tick` events. Negative block-use checks need the returned sequence,
  received `block_ack_sequence`, then a block/inventory oracle.
- Plain-carrier refusal: publish stone then air. Wait for both states on every
  observer before input. Missing deltas stay pending. Assert authoritative
  state, not an unseen graphical correction.
- Ordinary N2 needs a received observer result. Simultaneous custody and
  all-actor rows require authoritative concurrency receipts and own/shared
  checks. Protocol login never proves graphics, capture, custom channels,
  audio, SVC or native voice. A complete oracle can still be blocked.

**Plugins**

- Copy the full selected package set into the artifact. Change only requested
  configuration, then `server.reconfigure`. The checkpoint binds startup policy:
  missing packages block setup, never swap packages or edit live sources.
- Preserve auth and login automation except in auth-negative fixtures: require
  server login, disable only client automation before reconnect.
- The deployed chisel manifest (`required = false`) overrides prose (README
  corrected in `2ed597a1`). Vanilla sees the stick carrier; consenting Loader
  clients must prove custom rendering. Required-bundle refusal uses a modified
  isolated fixture.

Source references and IDs: `scenarios/domains/<domain>.yaml`. Keep capability
requests, counts and receipts separate. `python3 -m unittest tools.harness.test_matrix_platform`
checks admission, observer routing, copied config, sequence fences and failure
retention only. Use canonical `protocol-matrix`, Java or native runs under
current memory admission for live proof. Never ledger supplemental `--subject`.
