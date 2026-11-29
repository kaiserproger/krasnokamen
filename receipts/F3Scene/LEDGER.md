# F3 construction supply: real-client scene

Row `SPAININTEG-F3-CONSTRUCTION-SUPPLY` remains open. Registered ref:
`harness:scene-shot:native-f3-construction-supply`; proving assertion:
`f3_stone_smelted_contains_0`.

The same harness candidate was used for both runs: HEAD
`de6c5c2aabb928c71ccb2a90faa40c40b5279168`, working-tree SHA-256
`ffcb002b708a11a1b0f211d82e9849aee52c2d43bcfdbf5cdf0dd049547ef871`.
The candidate includes this scene and row registration, but not this subsequently
written receipt. Both runs use the same pinned native client and independent
copies of the same run-2 checkpoint 309939. The scene refuses a different
checkpoint or a nonempty journal. Set `KRASNOKAMEN_F3_SCENE_WORLD` to the
retained `receipts/SpainFounding/integ-r2-seed100-x4-d12/world` directory on
the owner host. Its marker SHA-256 is
`e0357e385d99f496d62306a2a12708cd1f6b668e60eab656bb10c77bc9e26a09`;
`native/state.redb` SHA-256 is
`a8091a364c9c81fd957c32012129e7f79941e2d8448847a48927410ae90764c8`.

Both windowed runs displayed the unfinished Spanish fortress at 261/426, origin
91 71 76; the original retained-world bill had 24 stone bricks and 54 stone
brick stairs still needed (`receipts/SpainFounding/run2-planner-refusal-94adae5/actual-house-decision.json`
on the owner host). Both read the owned furnace at 79 71 76 empty, set the day
to 3000, and waited for completion of a 3000-tick sprint. No furnace inventory
or recipe data was injected. The real client read `data get block` after the
sprint; the screenshot shows that server reply. The active-project screenshot was
visually reviewed. This is an accelerated, retained-world observation, not a
claim about normal-rate timing, fuel reservation, or construction completion.

| Side | Run ID (under this worktree's `.analysis/validation/`) | Server | Exit | Result |
|---|---|---|---:|---|
| Fixed | `20261129T090916-native-f3-construction-supply-qxf4ia7v` | clean `de6c5c2aabb9`, SHA-256 `09016c939ecf4d074ab702f119a3d94838cc703786b4712567c7eea3000e5949` | 0 | `RecipesUsed: {"minecraft:stone": 8}`, 16 cobblestone and 1 coal in furnace; proving assertion true |
| Pre-port | `20261129T091012-native-f3-construction-supply-5t_f4flt` | clean ancestor `05bd511fda09`, SHA-256 `31961cab3a4690d9da9e31147124bd7af5cb7e6bc112eac4494ced98e1327b25` | 1 | furnace remained empty with `RecipesUsed: {}`; proving assertion false |

Each run's `scene-shot/scenario.json`, `f3_stone_smelted.json`, `result.json`
and `screenshots/` retain assertions, replies, provenance and frames. The
pre-port server is the actual ancestor, not a synthetic stub; it is nevertheless
an older whole tree, **not** a fix-only reversal on the candidate. At the base,
`git apply --reverse --check docs/bugs/fix-patches/SPAININTEG-F3-CONSTRUCTION-SUPPLY.patch`
exited 1 because the smelting implementation and test files have since moved or
changed. Thus this pair demonstrates the requested pre-port difference but does
not replace the fix-only control required by `ledger promote`; Main must rebase
the existing fix patch against the integration candidate before promotion.
The full port's existing one-hunk Cargo controls remain in `receipts/SpainF3Port`.

Scoped check on the scene candidate: `python3 -m unittest
 tools.harness.test_f3_construction_supply tools.harness.test_scene_shot` through
Main's `mem-run.sh -m 12G`, exit 0, 63 tests, 1 skipped; log
`.analysis/f3-harness-tests-final.log`. Earlier attempts: a missing explicit
native/windowed selector failed preflight; a run reached the project dialog but
its general parser rejected the newly translated `Spanish fortress` label; and
one mistyped world path failed preflight. The dedicated scene reads the actual
dialog text without changing existing assertions. An earlier diagnostic omitted
the sprint-completion fence and is not counted as evidence.
