# COMPOSTER-SAME-TICK-HOPPER-FILL-LOST — control map

The [production patch](COMPOSTER-SAME-TICK-HOPPER-FILL-LOST.patch) carries the changes from `d79f406d434d` to `a2ad07eb987f` in both affected modules. No production hunk is omitted. The tests stay in the candidate.

- `composter.rs` (old lines 201, 224, 275, 304): a successful hopper fill or harvest updates the current block-phase write and notifies neighbours. Player input still stages its earlier write. Maturation replaces the level at the same position rather than appending another image.
- `redstone/containers.rs` (old lines 990, 1049, 1100, 1121, 1132, 1143, 1165): carry that write list through the hopper pass, including feeding and collection. Notify for a level change, not for an unchanged composter treated as an inventory.

## Four proving refs

[Reversing both modules](COMPOSTER-SAME-TICK-HOPPER-FILL-LOST.json) fails these assertions under `crates/mc-core/src/`:

| Test | Observed failure |
|---|---|
| `player_and_hoppers_publish_the_final_compost_level_each_tick` | `composter_tests.rs:143`: wrong final world level after the player and hopper spend their items. |
| `due_maturation_and_final_player_fill_publish_only_the_ready_level` | `composter_tests.rs:147`: the published block change is not the ready state. |
| `hopper_fill_notifies_observer_and_comparator_through_stone` | `redstone/gap_tests.rs:190`: the observer pulse and comparator level after filling do not match `(true, 1)`. |
| `hopper_extraction_notifies_observer_and_comparator_through_stone` | `redstone/gap_tests.rs:190`: the corresponding pair after extraction does not match `(true, 0)`. |

## Five guards green on both arms

- `fill_debits_once_matures_after_twenty_ticks_and_collects_one_bone_meal`: ordinary player use and later maturation, not competing writes in one tick.
- `wal_restart_matures_and_checkpoint_restart_collects_without_recrediting_or_redebiting`: persistence across separate actions, without a hopper overwriting an earlier player fill.
- `automation_regression_hopper_composter`: standalone automation has no earlier player image and does not measure the neighbour pulse through stone.
- `hopper_composting_consumes_seeds_even_when_level_does_not_advance`: consumption on a failed roll has no new level to publish.
- `hopper_composting_skips_ineligible_items_and_keeps_input_when_full`: refusal and input selection do not exercise competing post-images or the downstream signal.
