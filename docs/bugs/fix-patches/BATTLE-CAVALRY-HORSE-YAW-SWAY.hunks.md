# BATTLE-CAVALRY-HORSE-YAW-SWAY: fix-only reversal

Candidate: `a8b2978ef5632c64a2c54363e90ef00567252a13`. The [patch](BATTLE-CAVALRY-HORSE-YAW-SWAY.patch) hashes to `9e2ddbbe7e249b0b94c1fc538ac713a20d6cec271eb5d6d73ca645d0b2f3b4e7`. It applies in reverse at that HEAD and the ledger's production-hunk filter leaves its bytes unchanged. No test, terrain fixture, or build input is reversed.

| Original fix and hunk(s), by old-side lines | HEAD-equivalent reversal or retained API |
| --- | --- |
| `1fba56a5f`, `battle/cavalry.rs` 32–65, 74–83 | `Flank::heading` and `Sweep::heading` restore the old stateless rear-plane route and chase. The direct-flank tests still construct `FlankRoute` and pass `&mut Option<FlankRoute>`, so keep that shape and ignore the option. `route.right` is the old `flank_round` sign test; reconstruct the same old lateral vector from it in `Flank::heading`. |
| Same, `battle/cavalry.rs` 139–149, 338–343 | Kept (b): `flank_round` and `Charge` construct the retained `FlankRoute`/`rear_entry` API; no reversed route reads or sets a persisted rear entry. |
| Same, `battle/cavalry.rs` 263–285, 296–302 | `sweep_drives` restores the old preconditions, no rear-entry clears and the old route request. Its call threads the existing `rear_entry` argument only to satisfy the retained signature. |
| `cd524ca56` relative to its first parent, `battle/cavalry.rs` 25–30, 341–346, 348–353, 417–428, 431–437, 453–578 | Restore the mounted run-out and target selection from the integration preimage `19750b519` (first parent of `977366e54`), with the flank reversal above composed into it. This returns the old target-coupled behavior; old mounted call sites supply `keep_bypass: false` only to satisfy the retained terrain interface. |
| Same, `battle/ground.rs` 692–703, 705–713 | Restore the old `steer`/escape handling, which cannot replace the escape bearing with the newest bypass. The terrace and other retained tests pass the trailing bool (b); the preimage keeps it as the unused `_keep_bypass` argument. |
| Same, `battle/steering.rs` 316–322, 341–348 | Keep the struct-shaped `Mover::Mounted` adapter to the retained ground test signature (b). Reversed callers pass `false`, and ground ignores the argument, so this adapter cannot renew a bypass. |
| `a33be6bd4e`, `entity_motion.rs` 663–672, 677–682 | Restore the exact old rotation dispatch from `977366e54`: after the displaced-body hold it falls through to legacy facing on resolved velocity. No changes to collision or position. |
| Same, `entity_motion.rs` 47–52; `special_mobs/raiders.rs` 295–300; `tick/dying.rs` 93–98; `tick/entity_phase/rest.rs` 294–299; `tick/entity_phase/step.rs` 531–536, 547–557 | Keep the `MotionInput` field, constructor values and common dispatch shape (b); the untouched `entity_motion_tests.rs` constructs it. With the yaw branch gone, no consumer reads the flag. The `step.rs` end hunk registers the test module and is kept as test code. |
| Same, `entity_motion.rs` 746–754 | Documentation only: leave the obsolete claim about gallop turns removed. |

## Observed evidence

Local host receipt root: `receipts/CavalrySwayFinal` beside the checkout. `cargo-control.json` and `ledger-1-run.log` record the combined production-only reversal: 7/7 failed at their assertions. `cargo-restore.json` and `ledger-3-run.log` record the same tests on the exact candidate: 7/7 passed. These are scoped check results, not a ledger promotion stamp.

- `cavalry_tests.rs:584`: horse 1035 reopens the outer flank and alternates large requested-drive turns, including +71.79°, −75.48°, +75.64°, −79.27°. `cavalry_tests.rs:300`: run-out loses its heading after the target drops.
- `ground_tests.rs:386`: retained terrace fixture reverses +90° then −90°.
- `step_tests.rs:197`: all four wire replays fail the sway assertion, not their preceding position/clipping fixture assertions. Signed byte-angle deltas: horse 2171 `[32, -32, 32, -32]`; 2173 `[93, -32, 32, -32]`; 1139 `[32, -32, 32, -32]`; 63 `[38, -38, 38, -38]`.

The matched field-1k take (natural world seed 935, battle seed 42, view 8, 240 s, 200 mounted horses) used the non-incremental candidate and the same native recorder as the pre-clip-fix take. Zero fast continuing alternating wire body-yaw windows in 94,714 eligible packet intervals (`integrated-935/measure-wire-signed.json`), versus four in the clean pre-clip-fix take. The log-only companion also scored zero on the wire (84,171 intervals) and zero requested-drive windows in 292,994 eligible server-tick steps (`trace-935/measure-wire-signed.json`, `motion-requested-full.json`). Both takes had 4,782 battle ticks and no missing telemetry ticks or recorder markers. These observations do not count slower or non-continuing turns as gallop sway.

The same combined fix-only reversal also went red in a matched native live take: 25 windows on 19 horses across 91,941 eligible packet intervals (`live-control-935/measure-wire-signed.json`). Horse 79 alternates +90°, −90°, +90°, −90° at wire ticks 3863/3866/3869/3872. The control and restored native casters used identical client bytes and the same stopped world. The registered in-tree scorer reproduces the exact fast-interval and signed-window sets of all three takes and the four-window pre-clip-fix take (`wire-oracle-parity.log`).

## Official promotion

The [ledger promotion](../promotions/BATTLE-CAVALRY-HORSE-YAW-SWAY.json) ran on clean `39476a1e02c19d8a178ef7c0b93824453ea57031`, whose product source is unchanged from the candidate above. Reversing the recorded patch made all seven Cargo refs red (`ledger-5-run.log`) and the windowed scene red at `no_fast_continuing_body_yaw_sway`: **34** windows in 106,603 intervals. Restoring made all seven Cargo refs green (`ledger-8-run.log`) and the same scene green: **0** in 88,274 intervals. The passed preflight scene independently observed **0** in 88,283 intervals. Both official arms used the same native binary and captured a completed actual-window frame; the sway verdict measures the recorder's received packets, not pixels or render interpolation. Each `client-artifacts/<run>/battle/wire-motion.json` shows the measured windows behind its `result.json`.
