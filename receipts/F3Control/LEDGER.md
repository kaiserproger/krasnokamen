# F3 construction-supply fix-only control

Row `SPAININTEG-F3-CONSTRUCTION-SUPPLY` remains open. The frozen base is main
`c1ef4534508c80dbd7a8cbf6282dbca176e47389`; both runs used HEAD
`044a3c8fe941a48527e526c62dc4e228cceb4e50`, with the same uncommitted
documentation and patch files and only the five production lines below changed
between sides. Receipt and row metadata were updated after both runs, so those
later documentation edits are not part of the recorded tree fingerprints.

The production-only patch is
`docs/bugs/fix-patches/SPAININTEG-F3-CONSTRUCTION-SUPPLY.patch`, SHA-256
`98ca096bc4d56b141849a80c4692c72500bcffddcaf00daccc945f0daf1f685a`.
Its sole hunk reverses the `Index::build` stone-recipe initialization added
by `bb064e097c542b80553624bc04a27a77194323f4`; the actual parent
`05bd511fda091bf3d59467dc49f9be58977597b2` had no such block. There are no
minus lines. Exact provenance and scope are in the accompanying `.hunks.md`.

Main approved this narrower control because full reversal removes `Product`
and the smelting table that later charcoal commit `c207b67d4` depends on.
The control isolates derived masonry demand, not direct stone demand, fuel
reservation, or all other F3 behaviours. No scene assertion was modified.

Both runs used the same native client source checkout
`/run/media/kaiserroman/games/solaris-work/solaris-client`, client binary
SHA-256 `e422e47d7ecd2abe67adc762fdd2ed91ea8f6d3d23efe5cf4b564127e4eb853e`,
and independent copies of the retained checkpoint described in
`receipts/F3Scene/LEDGER.md`. The ledger runner was invoked with
`KRASNOKAMEN_LEDGER_ROOT` set to this worktree and the inherited
`KRASNOKAMEN_SERVER_BINARY` unset; it selected each separately pinned and
registered release server. Both used the scene slot and Main's `mem-run.sh
-m 12G`. The native scene sprints 3000 ticks; it is not normal-rate proof.

| Side | Run ID under `.analysis/validation/` | Server SHA-256 | Result |
|---|---|---|---|
| Reversed | `20261129T092107-native-f3-construction-supply-q9qw6hqe` | `e1aca85b96866873e9108770234c9d5a1b8ad7871002a5e26f031a354e5558a7` | red: `f3_stone_smelted_contains_0` false; furnace `RecipesUsed: {}` |
| Restored | `20261129T092309-native-f3-construction-supply-qlccq515` | `daa3acfaab32c3be247fb90f604e6d905f6f9480347887b484b26940c5fa2a9d` | green: assertion true; furnace `RecipesUsed: {"minecraft:stone": 8}` |

The run fingerprints were respectively
`f0622456138c06e866ac01168a5c5c6e037609ed30182ed3a60945164997f635` and
`e12998cf04f1eae2425fb1e3204e67e4b79995dda3caf0c649bcf0e1bfdee8f8`.
The first invocation refused before scene launch because the reversed server
pin had not yet been registered; pinning the reversed tree fixed the setup.
The patch reverse-apply check passed before the scene pair. Historical
additional F3 controls are in `receipts/SpainF3Port/RECEIPT.md`.
