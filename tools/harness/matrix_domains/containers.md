# Container matrix adapters

`containers.py` uses the [shared adapter contract](README.md) for all 33
`containers.*` subjects (`scenarios/subjects2.py:6-40`): 268 rows, 79 protocol.
Registration is not execution.

## Fixture and oracle contract

- Use x/z 26..40, y 75..86, outside basic-economy's automatic shop zone.
  Use dimension-scoped console setup; preserve mode, permission, dimension
  and difficulty. Spectators get read-only custody checks. Creative XP/lapis
  expectations differ from survival/adventure.
- Before terrain writes, forceload all four chunks, teleport and require
  `wait_for_chunk(position)` at all corners. Never retry or credit a failed
  mutation. Observe received state after commands. Use received events or
  dashboard simulation ticks, not sleeps.
- Use finite stock and protocol indices. Count the player suffix once.
  Missing menu, inventory, components, properties or capacity raises
  `MissingCapability`, never a default.
- Call `MatrixContext.boundary()` once during the live menu/action. Reopen
  block/entity menus after reconnect. Restore transient inputs **from returned
  player inventory**, never grants. The harness owns lifecycle, permissions,
  restart/backup proof and network injection.
- Record expected/actual, vanilla `26.1.2` and subject-specific Minecraft Wiki
  URL per `Check`; cite the local contract instead for plugin shops.
- Deposits also issue `data get block 32 80 32 Items[0].count 1`. Require
  DataCommands, not the original Hotfix pin; unknown blocks as `data_get_block`.
  Direct spectator/lectern input requires an integer token and received
  `block_ack_sequence >= token`. Block Java/native without it; no revision proxy.
- Check window zero/offhand round-trip, table recomputation on input removal
  and restoration, falling fuel and rising cook progress, all three enchantment
  offer bounds and same-seed reopen, two-tool grindstone repair and beacon
  effect expiry beyond tier-four radius.

## Additional observation capabilities

The baseline shared snapshot is sufficient for simple finite-stock menu transfer. Rich subjects also require:

- `menu.slot_count`, numeric menu properties, and complete sparse menu slots (including player suffix), cursor;
- `stack.components` for potion/enchantment/name/trim/banner component checks;
- `menu.recipes` with recipe index/result, `menu.offers` with costs/result/uses/XP, merchant progress;
- `snapshot.entities` with type/id, effects with id/amplifier, map scale/locked fields, experience totals/levels;
- `read_block_state` for barrel `open` and trapped chest redstone wire `power`.
- `wait_for_chunk(position)` after a fixture teleport; a teleport acknowledgement alone does not prove the new area loaded.

The code uses canonical optional verbs: `close_container`, `open_inventory`, `read_block_state`, `interact_entity`, `toggle_crafter_slot(slot, disabled)`, `container_button`, `rename_item`, `set_beacon`, `select_trade`, `use_item`. Unimplemented methods fail with `client:<verb>`.

Numeric menu property layouts are grounded in the inspected release source: `inventory/furnace.rs:51-59`, `brewing.rs:27-28`, `inventory/stations.rs:72-76,91-92`, and `crafter.rs:512-523`. These are decoding facts, not product behavior oracles. Expected behavior comes from the separately cited vanilla sources.

Pinned 26.1.2 recipes in `data/vanilla/data/minecraft/recipe/`:
`chest.json` (3×3 ring of eight planks), `oak_planks.json` (four per log),
`iron_ingot_from_smelting_iron_ore.json` (200 ticks, 0.7 XP),
`cooked_beef_from_smoking.json` (100 ticks, 0.35 XP),
`stone_slab_from_stone_stonecutting.json` (two slabs) and
`netherite_chestplate_smithing.json` (template + diamond chestplate + netherite material).

The `two_players_same_slot_same_tick` and `break_container_while_open` origins add actions beyond context factors. Until coordinated collision/destruction receipts exist, they explicitly block as `same_tick_admission_fence` and `container_break_while_open_custody`. They must never inherit a passing ordinary transfer check.

## Oracle completeness inventory

**Subjects, not rows:** the audit went from 15 complete / 18 partial to
30 complete / 3 partial, with no spec-only subjects or stubs. Complete means
implemented actions and oracles, not available fields, product correctness or
all contexts. Shared `d4cba654` requires own/shared all-actor batches for N8
and explicit concurrent triples; block until the hook exists. Ordinary N2
requires received observer evidence. Partial clauses (`CLAUSE_GAPS`):

| Subjects | Remaining clause | Capability |
| --- | --- | --- |
| hopper | exact eight-tick transfer cadence | `observation.menu.transition_ticks` |
| brewing_stand | exact 400-tick brew interval | `observation.menu.transition_ticks` |
| plugin_chest_menu | owning plugin receives click | `observation.plugin_menu_click` |

These functions contain real actions and checks. Their otherwise-green result raises the named `MissingCapability` rather than claiming the missing clause passed; an already observed failed check remains a product failure. Dashboard polling is not an exact transition-tick trace. No new server/driver observation fields are fabricated.

The rich-observation batch adds successful anvil material repair and two-item combination, per-operation XP/input debits, trader exhaustion/refused extra payment, and villager restock verified by `data_get_entity` plus reopening the received offer. Merchant fields follow the shared `input1/input2/output` and menu `xp/show_progress` contract. Enchantment/potion numeric IDs are resolved through `snapshot.registries` from received configuration or the supplied authoritative vanilla report, never hardcoded IDs.

Native MCP's actual namespaced enchantment map/potion name is accepted directly; it need not fabricate a numeric registry. Non-storage N2 subjects without a received observer oracle block as `observer_subject_receipt`; storage must record every extra viewer. Property arrays wait for each received property packet, since OpenScreen/content can precede the last crafter property; an incomplete array is not an empty/default value.

The entity-observation batch uses shared `1e20dd5f` packets: copper golem moves 16 items **from** copper chest **to** empty wooden chest (the matrix's “sort into” shorthand is corrected to [vanilla direction](https://minecraft.wiki/w/Copper_Golem#Chest_interactions_and_item_transportation)); loaded minecart moves on powered rails and retains stock; powered/unpowered activator rails disable/enable hopper-cart pull; destroying a loaded boat conserves its 16 items across inventory plus dropped-item entities, including a later no-duplicate check. XP uses real `snapshot.xp` or native XP fields; numeric effect IDs use the authoritative mob-effect registry. These new clauses are implemented, not yet live-proven by a receipt.

Entity-menu writes wait for a received non-player window before inspecting slots. Beacon startup waits for its first actual effect packet; a not-yet-received effect map is never interpreted as an empty map.

Cooking places coal before the input. With input first, the server can consume newly placed coal in the same tick, so awaiting an intermediate fuel stack races valid smelting. The received burn/cook properties and finite output remain the behavioral oracle.

Mount cargo now deposits a finite 16-stone stack in cargo slot 2, checks retention across the requested boundary, withdraws it, and checks empty cargo plus exactly 16 returned stones. The earlier menu-size/chest-debit-only oracle did not prove cargo transfer. Lectern buttons wait for received page 1 and exactly one returned book; raw page property 0 is sourced from `fix-menus/crates/mc-core/src/lectern.rs` open/turn property emissions. These adapter regressions are contract-tested; product-fix live proof belongs to FixMenus.


## Known product gaps and verification

`<work>/scenarios/domains/containers-bugs.md` records missing mount/lectern
menus (source) and crafting-table closure on first click (live). These are
product failures. Report missing observations that block reaching them separately.

`python3 -B -m unittest tools.harness.test_matrix_containers` checks registration,
missing fields, numeric feedback, sparse capacity, custody and boundaries,
not live coverage. Follow the [canonical command](README.md#canonical-invocation-and-evidence)
with the release binary and `--port 26400 --dashboard-port 26401`. Only finished
`--matrix-id <exact id>` receipts enter the ledger. `--subject containers.chest`
is supplemental.

On release SHA `7e7ba95853ca0bdf34ec1cd23c6a6143ba03916da7c664898e95a04727f3f299`, the exact double-chest disconnect row passed five checks (90 slots, deposit 16, reopen other half preserves 16, withdrawal empties storage, total 16); receipt `20261024T034035-protocol-matrix-g_5632sk`. The crafting-table disconnect row failed before disconnect when the first inventory click closed the table; receipt `20261024T034129-protocol-matrix-p7v6hg0q`. Both used the complete ten-plugin set and shared `mem-run.sh -m 3G` admission. Neither result establishes coverage of the other matrix rows.
