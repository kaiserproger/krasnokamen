# ArmourBaby — MODEL-OPUS-N5/N6/N7 state and evidence

Prepared 2026-11-28 on the owner host. Client worktree
`/run/media/kaiserroman/games/solaris-work/wt/ArmourBabyClient` (branch `wt/ArmourBabyClient`, base
`client:8a54bdaa`, published tip); core worktree
`/run/media/kaiserroman/games/solaris-work/wt/ArmourBaby` (branch `wt/ArmourBaby`, base
`main 87aa8447`).

Row status is **not** changed here (`status = open` in `docs/bugs/rows/`); nothing was promoted.
Promotion is Main's `ledger promote`; the hunk maps are in `docs/bugs/promotions/MODEL-OPUS-N{5,6,7}.hunks.md`.

## Headline

The three rows' production fixes are **already published** in the client; what was missing was a
witness per row. This work adds those witnesses, a new scene, and re-derives every number from the
26.3 jar instead of trusting the old review:

* **N6** as worded is not true of vanilla: `CubeDeformation` grows the drawn box but not its texture
  rectangle, so *every* vanilla baby armour face resamples (`rect / (box + 2 * grow)` = 0.42..1.15
  here). The real defect was the shells being fitted to the oversized authored bodies; `da704d9b`
  fixed that. The client docs claimed "1:1 texel density" and a test name that does not exist; both
  are corrected (commit `89a56056`).
* **N5**'s only client assertion was `band >= 1 px`, which the hand-fitted pre-image passes (1.0 px),
  so it could not witness the row. It now asserts the jar's exact 1.9 px (1.5 px piglins).
* **N7**'s generic shells have no vanilla counterpart (the jar has per-family `*_baby#*` layers and
  `armor_stand_small#*` for small stands); deleting them (`dcbb8916`) is the right fix, and the
  inventory regression + new scene assertion prove the family shells are what the client submits.

## Rows

| row | published fix | row assertion (new witness) | control → restore |
|---|---|---|---|
| MODEL-OPUS-N5 | `client:da704d9b` (20 baby armour shells) | `harness:scene-shot:native-baby-armor-shells` / `baby_leggings_band_is_the_jars`; client `entities::krasnokamen_models::tests::baby_leggings_stay_visible_above_boots_in_every_family` | `client:7c3c72e9` → `client:a8d34e7d` (tree = `89a56056`) |
| MODEL-OPUS-N6 | `client:da704d9b` | same scene / `baby_armor_shell_faces_sample_the_jar_rects`; client `baby_armor_shells_match_the_vanilla_baby_armor_meshes` | same pair |
| MODEL-OPUS-N7 | `client:dcbb8916` (generic shells removed; `3dcc56ad` small-stand layers) | same scene / `baby_armor_family_shells_reachable`; client `entities::resources::tests::baby_armor_only_embeds_reachable_family_shells` | `client:c410861d` → `client:a8d34e7d` |

N5 and N6 share one production fix, so they share one pair and each states its own claim with its own
assertion (the same convention as `MODEL-OPUS-N1.hunks.md`).

## Client commits (branch `wt/ArmourBabyClient`, not pushed)

| commit | content |
|---|---|
| `89a56056` | row tests + docs: exact jar band; the pre-image's boot-on-leg layout stays measurable; `docs/AGENT_TESTING.md` no longer claims 1:1 density or a phantom test name |
| `7c3c72e9` | N5/N6 control: the 20 shells at their pre-`da704d9b` bytes |
| `6fc12acb` | N5/N6 restore: the same 20 files back at `89a56056` bytes (tree equals `89a56056`) |
| `c410861d` | N7 control: `armor_baby_{head,chest,legs,feet}.json` restored from `dcbb8916^` |
| `a8d34e7d` | N7 restore: removed again; tree equals `89a56056`; asset bytes equal the published tip `8a54bdaa` (`git diff 8a54bdaa 89a56056 -- assets/krasnokamen/models/entity` is empty) |

## Pins (both clients and the server at one core HEAD)

Server: `/run/media/kaiserroman/games/solaris-work/pins/964d7f628927-server-x86_64-unknown-linux-gnu-incr/krasnokamen`
sha256 `253d895543da855816d5b1cf9ae4f6784abedb2a79120461ab55405682196dac`, built from the core worktree
(`964d7f628927`, base `87aa8447`).

| role | client head | client binary sha256 | pin |
|---|---|---|---|
| N5/N6 control | `7c3c72e9e69fa3cf17509bcfe94e7823afaf317f` | `593dc97d40dea83f58e70d6971815f1d56d3e9432d7afdebe522443333ec4391` | `pins/7c3c72e9e69f-client-…-incr` |
| N7 control | `c410861df6e711787f9a86d505b2927bd45108a7` | `5cf7672ff0fcc9ab8d79691c128305afa38ea654dfef1f8f10a27f3f661820ee` | `pins/c410861df6e7-client-…-incr` |
| restore (N5/N6/N7) | `a8d34e7d490d19b0c5c6b4dab177f6603b84ba1f` | `45199320bc15e9a52c5e7a14482599efe26df62eb707409f262d69f4103272a1` | `pins/a8d34e7d490d-client-…-incr` |

## Scene receipts (`native-baby-armor-shells`)

Run from the core worktree with
`KRASNOKAMEN_CLIENT_ROOT=/run/media/kaiserroman/games/solaris-work/wt/ArmourBabyClient` (the worktree
checked out at the pin's commit during each run) and the `qa-armada/template-data` client data
assets; `details.root` in each receipt records that same root.

| role | receipt (`wt/ArmourBaby/.analysis/validation/…`) | status | row assertions |
|---|---|---|---|
| N5/N6 control | `20261128T164422-native-baby-armor-shells-m0olun6v` | failed | `baby_leggings_band_is_the_jars` **false** (bands 1.0/1.0/1.0/1.5/1.0/1.0 px), `baby_armor_shell_faces_sample_the_jar_rects` **false** (30/45 cubes, 180/270 faces, density 0.50..0.89), N7 true |
| N7 control | `20261128T164506-native-baby-armor-shells-toilq9k8` | failed | `baby_armor_family_shells_reachable` **false** (`armor_baby_{chest,feet,head,legs}.json` present), N5/N6 true |
| restore | `20261128T164540-native-baby-armor-shells-2r78q2a_` | **passed** | all three true: bands 1.9/1.9/1.9/1.9/1.5/1.5, 45/45 cubes, 270/270 faces, density 0.4167..1.1538, no generic files, frame `ArmorCutoutNoCull` slice 324 indices = 54 quads |

Copies: `receipts/ArmourBaby/{N5N6-control,N7-control,restore}/result.json` and `shells.png`.

Frame content (inspected): the restore frame shows one baby drowned in a diamond helmet and
chestplate with the golden leggings band visible above dark boots; the control frame shows the
oversized hand-fitted helmet and the thick gold waist, the pre-image shape.

## Client test receipts

`receipts/ArmourBaby/logs/` (all run through `tools/dev/mem-run.sh -m 6G`,
`KRASNOKAMEN_CLIENT_RESOURCE_ROOT=…/qa-armada/template-data/resources`):

| log | tree | result |
|---|---|---|
| `N5-control-7c3c72e9.log` | control | FAILED — `drowned right_leg: leggings band 1 px (chest bottom 19, boot top 20) is not the jar's 1.9 px` |
| `N5-restore-a8d34e7d.log` | restore | ok |
| `N6-control-7c3c72e9.log` | control | FAILED — `zombie head bones: left ["head"]` against the jar's 11-bone shell |
| `N6-restore-a8d34e7d.log` | restore | ok |
| `N7-control-c410861d.log` | control | FAILED — `assertion failed: authored("armor_baby_{part}").is_none()` |
| `N7-restore-a8d34e7d.log` | restore | ok |

The restore tree's whole baby-model filter (`baby_`, six tests) also passed with the resource pack,
including the two atlas-texture tests that need a client pack.

## Oracle provenance

* Installed 26.3 client archive:
  `deploy-rc1/client/profile/xdg/solaris-client/mojang/versions/26.3/client.jar`,
  sha256 `4508d006323f24fa02876310c192d739af56516eb259000ac50f0909a68c9a2d`. `javap -p -c` on
  `net/minecraft/client/model/HumanoidModel` (`createBabyArmorMesh`, `createBabyArmorMeshSet`) and
  `net/minecraft/client/model/geom/LayerDefinitions.<clinit>` gives the boxes, texOffs, joints and
  deformations the check and the client test assert:
  `BABY_OUTER_ARMOR_DEFORMATION = (-0.1, 0.5, 0.3)`,
  `BABY_INNER_ARMOR_DEFORMATION = (-0.1, 0.3, 0.3)` with `extend(-0.1)` on the waist and leg boxes
  (drawn as (-0.2, 0.2, 0.2)), the piglins' uniform `0.7` outer / `0.7` inner (drawn 0.6 on
  waist/legs), and `BABY_PIGLIN_ARMOR_ARM_OFFSET = (0.5, -0.5, 0)`.
* Machine dump of vanilla layers (cross-check, external receipt):
  `/run/media/kaiserroman/games/solaris-work/receipts/XHarnessGates/models/vanilla_layers_26_3.json`,
  sha256 `0f16da914cb2a51ef49ef0fd603df88c1a44df64f928151b0bcae0bcc98f95bd`. Every one of the 20
  shells' 324 wearer faces (5 families x 4 slots + husk sharing the zombie files) matches it.
* Source review: `/run/media/kaiserroman/games/solaris-work/scenarios/terra-armada-20261101/model-audit/model-review-opus-finish-20261102.md` §2 (N5 line 124, N6 line 129, N7 line 136).

## Core change (branch `wt/ArmourBaby`)

The core branch adds `native-baby-armor-shells`:

* `tools/harness/baby_armor_shells_scene.json` — baby drowned wearing all four slots.
* `tools/harness/backends/scene_shot_checks.py::check_baby_armor_shells` — reads the pinned client's
  authored rigs (`KRASNOKAMEN_CLIENT_ROOT`) and the frame; records all three row verdicts before
  failing, so one control run states every row.
* `tools/harness/scenarios.py` — the scenario entry with proves/limits.
* `tools/harness/backends/scene_shot_scenario.py` — fixture + dispatch.

The three rows now register the ref (status stays `open`):
`regression = proving_refs = ["harness:scene-shot:native-baby-armor-shells"]` with the row's own
`proving_assertions` entry. Rows are under `docs/bugs`, which `ledger.tree_fingerprint` excludes, so
this does not move the candidate fingerprint.

Harness tests run and green on the core tree: `test_scene_shot.NamedFixtureClientTests`,
`test_scene_shot.HeldScreenshotSchemaTests`, and
`test_scene_shot.SceneShotTests.test_every_registered_scene_runs_its_own_fixture_without_an_override`
(the registry test that validates the new fixture).

## Gaps / limits

* Frames exist for the **drowned** family only; the other four families' band/density numbers are
  authored-file checks inside the scene run, not frames. Stated in the scenario `limits`.
* N5 and N6 share one reversal pair because one client commit fixed both; each row's own assertion is
  separate. If Main's promotion requires a distinct pair per row, the same two commits serve both.
* **Promotion mechanics (read this before promoting).** A client-fix promotion requires the
  *restore* and *control* receipts to name a server binary the ledger tooling built from the candidate
  (`.analysis/ledger-builds`), so the runs above (server from `pin-release`) are evidence, not the
  promotable pair. Run `ledger probe --client` on the candidate twice: once with
  `KRASNOKAMEN_CLIENT_ROOT`/`_BINARY` at the control commit (`7c3c72e9` for N5/N6, `c410861d` for N7)
  for the red receipt, once at the restore (`a8d34e7d`) for the green one. Both receipts record the
  same core fingerprint.
* **fix_commit to record.** `_check_client_control_delta` compares the control-to-restore client
  patch by patch-id with the fix commit's own non-test patch, so the row cannot keep
  `client:da704d9b`/`client:dcbb8916` (their patches also carry the baby bodies/models.rs and the
  docs/test half). Use the re-land commits whose diffs are exactly the pair:
  N5/N6 `client:6fc12acb` (its parent is the control, `7c3c72e9`; bytes equal `da704d9b`'s shells),
  N7 `client:a8d34e7d` (parent `c410861d`; bytes equal `dcbb8916`'s four deletions).
* The client branch is not pushed; the core branch is not pushed.
