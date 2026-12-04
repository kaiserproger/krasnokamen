# BATTLE-FOOT-RELIEF-ADVANCE-STALLS — fix-hunk map

[Exact patch](BATTLE-FOOT-RELIEF-ADVANCE-STALLS.patch) · [Promotion receipt](BATTLE-FOOT-RELIEF-ADVANCE-STALLS.json).

Original preimage: `8fde3cca1466cec47e1bb86ca42a349018948ba0`. Production
hunks from `615e2339e62eeb0b26f7b5295d75a263cbfbf1c4` and its follow-up
`2718aaacc6b76f90f85005c611e29b178bfb5251` match the promoted
`00e337a932204a4cd41982972c413c842ac3c863`.

| Original changed lines in `crates/mc-core/src/battle/ground.rs` (`git show -U0`) | Promoted-tree equivalent |
|---|---|
| `615e2339e6`: old 935–937, 944 and 955; `2718aaacc6`: old 948 | `@@ -932,27 +932,39 @@`: `forward_slide` takes the unnormalized heading, requires a turn within `AROUND`, and checks the entire forward lane and onward corner. |
| `615e2339e6`: old 1013 | `@@ -1010,7 +1022,7 @@`: pass the same heading at the foot-steering call site. |

The patch is the verbatim preimage-to-promoted diff for `ground.rs`. No
production hunk was omitted or adapted. Both proving refs share the
`battle::ground::tests` module; the reversal fails these retained assertions
in `crates/mc-core/src/battle/ground_tests.rs`:

- `foot_detours_when_a_clear_corner_is_behind_a_wall_on_the_slide_lane`, line 244:
  it chose `[0.06, 0.0]` instead of the reachable west detour.
- `armies_advance_over_relief_to_contact_without_stalls_or_teleports`, line 517:
  29 of 160 advancing soldiers stalled at tick 400.

Restoring the patch passed both Cargo refs. This does not prove a
native-client cave scenario.
