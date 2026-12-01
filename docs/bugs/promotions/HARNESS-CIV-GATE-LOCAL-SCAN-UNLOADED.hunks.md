# Local unloaded scan: promotion evidence

The original local-scan fix is in `457d777785256049be238a0244249b16db27347c`.
The stored patch reverses only the local-building `_wait_scan_loaded` call in
`tools/harness/backends/civilization_seed_qa.py`; its a/-side restores the
original remote-branch inline chunk wait from that commit's parent. The helper
and the remote call remain because reversing them would also remove the already
covered remote-scan behavior, and the retained focused Python test needs the
helper. The original commit's test hunk is kept as the regression, while its
storage diagnostics, refusal logging and planner changes are unrelated behavior.
No synthetic pre-image or behavior-changing adaptation is used.

The prior full-scene reversal passed 272 local building samples because none
attempted a scan while its client chunk was absent. The focused seed-24 scene
uses the original Mason footprint `[138,79,-228]..[146,85,-221]`. It moves the
real native client away until that chunk is forgotten, then relays the return
position while holding the subsequent chunk stream. Both arms first observe
`client chunk is not loaded at 144, 79, -224`; an independent 80-client-tick
fence releases the identical wire stream in both arms.

- Reversal: `local_building_scan_waits_for_chunks=false`; the local
  `minecraft_scan_blocks` is attempted before any wait and fails with
  `client chunk is not loaded at 138, 79, -228`, the row's own symptom. The
  focused Python regression also fails its wait-before-scan assertion.
- Restore: the same initially unloaded cell is awaited before scanning;
  `local_building_scan_waits_for_chunks=true`, the observer is not teleported
  for this local building, and the scan returns nonempty solid-block evidence.
  The focused Python regression passes.

The audit links the unmodified red and green artifacts. `ledger promote
--dry-run` runs both arms and leaves the row open for independent breaker review.

## Integrated HEAD dry-run, 2026-12-01

At `77c63fee745c`, the patch was forward-ported around `dbd862dbe`'s remote
arrival guard. Only the local `_wait_scan_loaded` behavior is reversed; the
fixture, selector registration, helper and remote refusal stay on both trees.
The HEAD-equivalent patch digest is
`patch:9d53a5cc752bc5e5a0a6fd26875f528ea8d56f60fe605116bd9238aa41214873`.
Dry-run artifact `20261201T090335-ledger-promote-49bo6jdm` observed the focused
Python and native-client selector red on reversal and green on restore; the
workspace test guard lost zero tests. Independent `CivGateFollowupQA` then passed
3/3 constrained two-CPU runs. Real promotion artifact
`20261201T095055-ledger-promote-bb9wq5rn` repeated the red/green control and
marked the row fixed. Evidence:
`docs/bugs/promotions/HARNESS-CIV-GATE-LOCAL-SCAN-UNLOADED.json`.
