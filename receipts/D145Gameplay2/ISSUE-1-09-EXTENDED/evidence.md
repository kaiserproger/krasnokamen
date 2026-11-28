# ISSUE-1-09 breaker coverage — extended native-settlement-buildings-upgrade

Main's decision (2026-11-28): the row stays open on the qa-breaker verdict; grow the
forward scene so the breaker's gaps are covered instead of promoting the old pair.

Worktree: `wt/D145Scene` from `af014f2d77`; scene extension committed in
`890d1fcc65`, then `7d00007dd9`, `7120807cc5`, `5156961129`, `2e6dd09c8b`
(each a harness-only fix found by the previous run).
Gates: `fmt` green (`20261128T104834-fmt-pg8nq4va`), `code-health` green
(`20261128T110246-code-health-g19zstfn`), `tools.harness.test_scene_shot` 61 tests OK.

## What the scene now covers (`tools/harness/settlement_buildings_scene.json`)

- wall, tower (fortification), barracks (military), farmer workshop and **mason
  workshop with a stonecutter** (second production kind) all certified by chat.
- `server_restart` step: clean SIGINT stop (drain + checkpoint) and reopen of the
  same world on the same port through the harness-owned process, then `reconnect`.
- `upgrade_listed` step: after the restart the wall is still level 1 in
  `/settlement building list`; the scenario sends the explicit
  `/settlement building upgrade <id>` order itself and asserts both the reply and
  the **list's own new level**.

## Candidate (green)

`/run/media/kaiserroman/games/solaris-work/wt/D145Scene/.analysis/validation/20261128T123516-native-settlement-buildings-upgrade-muev690j/result.json`
(status passed, 23/23 assertions true, `server_restarts: 1`), tree
`2e6dd09c8b19` clean, server pin `pins/2e6dd09c8b19-server-x86_64-unknown-linux-gnu-incr`,
client stand `529ed2dfe4c1` (sha256 `31cf6545…`).

Key assertions: `wall/tower/barracks/farmer/mason-certified`, `wall_listed_at_level_1`,
`wall_upgrade_reply`, `wall_upgraded_to_level_2`, `wall_listed_at_level_2`,
`farmer_upgraded_to_level_2`.

## Control (red at the row's own assertion)

`/run/media/kaiserroman/games/solaris-work/wt/D145Ctl09/.analysis/validation/20261128T123237-native-settlement-buildings-upgrade-d8yc3rw_/result.json`
(status failed), tree `2e6dd09c8b19` + `git apply -R fix-patches/ISSUE-1-09.patch`
(buildings.rs, dirty sha `303e19a0…`), control pin `pins/2e6dd09c8b19-303e19a0-server-x86_64-unknown-linux-gnu-incr`.

- `wall_listed_at_level_1: true`, `wall_upgrade_reply: true` (the reply arrived:
  `Upgraded building #8589934593 to level 1.`)
- **`wall_upgraded_to_level_2: false`** — `scene-shot assertion failed: wall_upgraded_to_level_2`.
  Not a timeout: the reply and the list both arrive, the reversed fix simply leaves
  the level at 1.

## For the row (Main owns `status`/`promotion`)

- the extended scene replaces the old scene for this row's graphical ref;
- `proving_assertions` should name the graphical ref's assertion, e.g.
  `"harness:scene-shot:native-settlement-buildings-upgrade": "wall_upgraded_to_level_2"`,
  so the control's red is the row's assertion (ledger M4);
- remaining breaker limits recorded in `scenarios.py`: level 3, gates, the other
  workshop kinds, and the Buildings dialog Upgrade button (army-qa) stay out.
