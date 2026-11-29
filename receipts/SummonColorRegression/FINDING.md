# TEST-SUMMON-UNREAD-NBT: stale summon oracle

Base `1da7268e5bfc474e444c069cdd20c12b7f8a0455`; fix commit
`411f649b3aec5b3968016e29cc324ae2a0cb9dca` (`wt/SummonColorRegression`).
This is an open **test-oracle** row, not a reopening of the fixed
`SUMMON-REJECTS-UNUSED-ENTITY-NBT` product defect. Production code is unchanged.

## Vanilla 26.3

- **Read:** a cow does not read `Color`. `javap -p -c` on the local inner server
  jar `versions/26.3/server-26.3.jar` (SHA-256
  `a362163eec5d1612d520772bc16e5b39c09e3b234fdc045f56bf544284ee8ae6`;
  `version.json`: `id=26.3`, world version 5023, protocol 777) shows
  `Cow.readAdditionalSaveData` delegates to the superclass and reads the cow
  `variant` and `sound_variant`; `Sheep.readAdditionalSaveData` instead
  explicitly reads `Color` with `DyeColor.LEGACY_ID_CODEC` and calls `setColor`.
- **Accept:** vanilla `/summon` accepts the compound and ignores unread keys.
  `SummonCommand.createEntity` copies the compound, sets `id`, and invokes
  `EntityType.loadEntityRecursive`; there is no command-level key allowlist.
  The exact console commands on a fresh localhost vanilla oracle (seed 42,
  force-loaded chunk 0,0, Temurin 25.0.5.1, bundler
  `tools-cache/minecraft/26.3/server.jar`, SHA-256
  `d052f14d7a173734fba553711e5b570162e2f2a313267ee31a21b975a679be64`)
  returned the following. Log: this worktree's
  `.analysis/summon-color-vanilla-26.3/vanilla.log`, SHA-256
  `af914cc15c498d46d099364c48670653e54ea42c72516485d128c686f182d10b`.

| Console command | Vanilla feedback |
|---|---|
| `summon cow 2 80 3 {Color:1b}` | `Summoned new Cow` |
| `data get entity @e[type=cow,x=2,y=80,z=3,sort=nearest,limit=1] Color` | `Found no elements matching Color` |
| `summon cow 2 80 3 {Unknown:1}` | `Summoned new Cow` |
| `data get entity @e[type=cow,x=2,y=80,z=3,sort=nearest,limit=1] Unknown` | `Found no elements matching Unknown` |
| `summon sheep 2 80 3 {Color:1b}` | `Summoned new Sheep` |
| `data get entity @e[type=sheep,x=2,y=80,z=3,sort=nearest,limit=1] Color` | `Sheep has the following entity data: 1b` |

This agrees with the prior `receipts/SummonNbt/RECEIPT.md` probe for keys a
chicken does not read. The sheep readback is the positive control for `Color`.

## Cause and correction

`git log -p -G 'NBT field|Ignored|ignores' -- crates/mc-core/src/command_summon.rs`
identifies `24e204903486238ed797dec6ce8796a45c23c2d0` (`fix(summon): ignore NBT keys
 the target entity does not read`). Its parent `d3b459f55210056d70dc17625555fed742f042f7`
returned errors for both `supports == Some(false)` and `supports == None` in
`authored_fields`; the commit replaced them with `continue`. `supports` uses
`Some(false)` for cow `Color` (sheep-only) and `None` for `Unknown`.
The change first reached main in merge `3b5268749e79460dac09b1423be47d3f3738cc83`:
its first parent still rejects those cases; the merge result skips them.
`git log -L :summon_rejects_malformed_unsupported_and_duplicate_identity_before_spawn:crates/mc-core/src/command_execution_tests.rs`
shows the old assertion survived that change.

The existing selector now requires exactly one new entity for each cow command,
a cow identity, and the corresponding unread field absent from the full native
NBT image. The malformed health, motion, NoAI, and Owner inputs and the
unsupported equipment slot stay in the same rejection loop, in the same order,
with both assertions unchanged. The duplicate UUID and duplicate-key checks
were not edited or moved relative to that loop. Only the two unread-key cases
moved, into the positive loop after the rejection checks.

## Red and green

Ledger selector:
`cargo:mc-core:command_execution::tests::summon_rejects_malformed_unsupported_and_duplicate_identity_before_spawn`.
Exact harness command:
`python3 -m tools.harness run test -p mc-core --lib command_execution::tests::summon_rejects_malformed_unsupported_and_duplicate_identity_before_spawn -- --exact`.

| Tree / check | Result | Artifact (`.analysis/validation/` under the indicated checkout) |
|---|---|---|
| Clean base; exact, run by Main | Exit 100, 0/1 passed; panicked at `command_execution_tests.rs:2462:9` with `summon cow 2 80 3 {Color:1b}` | Main `20261129T113448-test-wzln90hn/{result.json,test.log}` |
| Candidate; exact | Exit 0, 1/1 passed | Worker `20261129T114249-test-_mkyvbrs` |
| Candidate; `run test -p mc-core --lib summon` | Exit 0, 97/97 passed | Worker `20261129T114633-test-_v29hhzk` |
| Candidate; `run test -p mc-core --lib command_execution` | Exit 0, 83/83 passed | Worker `20261129T114719-test-t8rb1db0` |
| Candidate; `run fmt` | Exit 0 | Worker `20261129T114739-fmt-bqhjmjcv` |
| Candidate; `run code-health` | Exit 0 | Worker `20261129T114752-code-health-k0uw09in` |

Candidate checks ran through Main's `mem-run.sh -m 12G` on base plus the two
changes subsequently committed as the fix; harness dirty-tree SHA-256:
`2bab5af12056300704f2cc94edd34af0dabe50c691354c6a20497673ee511a92`.
The pre-fix red is control A's old-oracle evidence, not a failed product check.

`docs/bugs/test-only/TEST-SUMMON-UNREAD-NBT-defect.patch` is the promotion control B:
it reintroduces only the historical fail-closed branch; its added lines are
from the real parent of `24e204903` (same lines as the merge's first parent).
`git apply --check` passed; the patch was not applied in this worker tree.
SHA-256 `f566114d78fba6cc29f325289844be3ede2fdedbad8e94454c799dcea6eb592d`.
The row and this receipt are left for Main's metadata commit: the row must
reference the already-created test-fix SHA. Main owns the frozen-worktree
promotion and its control B execution.
