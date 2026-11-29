# Datapack batch

Base: `d25ad6fed34e1e42d0c04e2fef2380531a102bd5`. The three existing scoped regressions were run on the unmodified base with Main's `mem-run.sh -m 12G`, each as `cargo test -p mc-core --lib <filter>`. Each ran one test and exited 0. These are functional checks, not current real-client receipts.

## DATAPACK-LIST-HOVER

`list_entries_are_chat_links_with_title_and_description_hover`: 1 passed, exit 0. It lists enabled and disabled packs and checks their hover descriptions. The original plain-name emission was `ba2b3a98a^:crates/mc-core/src/datapacks.rs:549-550`; original fix `ba2b3a98a13d079a56ddaab5385d1bdd53e56dee`. Current emission calls `chat_link` at `crates/mc-core/src/datapack_management.rs:248-250`, with the hover at lines 166-195. No new product fix was made. The old client receipt and the reason no mechanically admissible current-tree control was established are in `receipts/CmdBlocks/DATAPACK-LIST-HOVER/REASON.md`; that historical client pass is not a fresh base run. Main needs `harness:entities:native-v2-ledger-datapack-hover` on the pinned candidate and a ledger-acceptable negative control; the latter requires the proof-shape decision already recorded in the row.

## DATAPACK-NEW-PACK-WORLDGEN-SKIP

`start_skips_a_new_worldgen_pack_it_cannot_prepare_and_loads_the_rest`: 1 passed, exit 0. The test adds a function pack and a new structure-set pack with no vanilla gameplay cache, recovers the world, and checks the first is enabled and the second is named in the skip warning. Current cause of the fixed behaviour is the per-new-pack trial and skip at `crates/mc-core/src/datapacks.rs:710-727`, from `1d8e57dd8943e8d41797c0edd04cf6f674b27950`; the row already registers the narrower patch and regression. Historical red control is recorded in the row and `receipts/CmdBlocks/DATAPACK-NEW-PACK-WORLDGEN-SKIP/control.log`; not rerun here. Main needs the pinned windowed `harness:datapack-reload:native-datapack-reload` and its `new_worldgen_pack_skipped_and_named` assertion; `receipts/HarnessAsserts/REPORT.md` explicitly says its full scenario was not yet run.

## DATAPACK-WORLDGEN-OVERRIDES

`unsupported_worldgen_refusal_names_every_entry_and_supported_packs_load`: 1 passed, exit 0. It checks all three unsupported selected-pack resource names are in the refusal and supported content still loads. The bounded collection and refusal are at `crates/mc-core/src/datapacks.rs:812-825,842-849`, from `1d8e57dd8943e8d41797c0edd04cf6f674b27950`; the row already registers the narrower patch and regression. Historical red control is recorded in the row and `receipts/CmdBlocks/DATAPACK-WORLDGEN-OVERRIDES/control.log`; not rerun here. Main needs the pinned windowed `harness:datapack-reload:native-datapack-reload` real-client receipt. This tests the existing fail-closed contract, not the excluded general terrain-customization feature.

The two worldgen rows share the historical commit but describe distinct code paths and distinct defects: trial admission of a new pack versus gathering every unsupported selected-pack entry. Neither defect reproduced in the scoped current-base checks; no duplicate fix was invented. All rows remain open for Main's promotion process.
