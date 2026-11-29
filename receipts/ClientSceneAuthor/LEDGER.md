# Client scene observations

## CLIENT-DECORATED-POT-NECK

`harness:scene-shot:native-decorated-pot-neck` captures the existing placed-pot fixture and asserts `pot_neck_above_body`: terracotta pixels in the fixed-camera region above the body. This observes the raised neck, not every body and neck proportion or exact Java parity. Both screenshots were inspected: the fixed frame has a neck above the body; the control has no raised neck.

Both scene runs used clean core tree `eea0a6d25fd55ec40e5219534135757e2d51f4ab`, server pin `7d9b9efdf1da-server-x86_64-unknown-linux-gnu-incr` (SHA-256 `aa7656f6f132e2ce1464cb6931843ba4d822c2de4e6f7e300b8448956a0fbf9d`) and client base `085bbf0bceca8077e0267fcfc41d0cf91534d442`.

| Arm | Run under `.analysis/validation/` | Result | Neck pixels | Client binary SHA-256 |
| --- | --- | --- | ---: | --- |
| Control | `20261129T054040-native-decorated-pot-neck-tr39xhpx` | failed at `pot_neck_above_body` | 0 | `c966463b9f5f960bbada8d66d8522e65b1a71de2aa1ad1dbe72a20c0f1161cfe` |
| Fixed | `20261129T054100-native-decorated-pot-neck-8jpkui9m` | passed | 2400 | `92fa0357c57a15a471e3c69b23dd8a42665882e536b23f1d0c58565ee34c1174` |

The control worktree `wt/ClientSceneAuthorClient` replaces only `assets/krasnokamen/models/entity/decorated_pot_base.json` with the exact bytes from `f4bd26d4^:assets/solaris/models/entity/decorated_pot_base.json` (both SHA-256 `e690d96c26d024fa87dd74746109e55a9a8976c20c5e2cb49c152b6ac03dd56a`); the pin records the dirty tree. The fixed worktree is `wt/ClientSceneAuthorFixed`. The preceding original-scenario runs (`20261129T053401-native-decorated-pot-nq9350vb` and `20261129T053901-native-decorated-pot-9xc4h0r5`) both passed, confirming that its existing sherd assertion alone did not observe the neck.

Scoped tests: `python3 -m unittest tools.harness.test_scene_shot.NamedFixtureClientTests tools.harness.test_scene_shot.HeldScreenshotSchemaTests tools.harness.test_scene_shot.SceneShotTests.test_every_registered_scene_runs_its_own_fixture_without_an_override`, through `mem-run.sh -m 12G`: 5 passed on `eea0a6d25f`.

These are scene evidence, not promotion receipts: the server pin predates the harness-only commit, the control is dirty, and `f4bd26d4` bundles many other client changes. The ledger's client-delta matching requires an appropriate clean control/restore commit pair and ledger-built server. Recording this receipt in a later commit also changes core HEAD; rerun the pair at the eventual integration tree before promotion. Row status remains open.
