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

## MODEL-OPUS-2

`harness:scene-shot:native-pig-silhouette` holds the pig side-on and observes `pig_head_above_torso`, the visible head-height difference in the historical row note. Both screenshots were inspected: both show a horizontal body, but the control head is level with the torso while the fixed head projects above it. This check does not establish exact body proportions or animation parity.

Both runs used clean core `327a9cd7ba9c8f2de1903157fbc5254fc701631a`, the same server pin and client base as above, and this scene's fixed camera. The control `wt/ClientSceneAuthorPig` reverses the pig rig geometry changes from `4092ac53` only; its JSON was reformatted by the editor. Client pin `085bbf0bceca-c11148ad-client-x86_64-unknown-linux-gnu-incr`, SHA-256 `078e9cc49fd7d65da15129b2efae124f7c7b547da6ad157648f219b15dcec4c3`.

| Arm | Run under `.analysis/validation/` | Result | Head pixels | Body pixels |
| --- | --- | --- | ---: | ---: |
| Control | `20261129T054832-native-pig-silhouette-_e5syz22` | failed at `pig_head_above_torso` | 0 | 11859 |
| Fixed | `20261129T054851-native-pig-silhouette-gyryea4b` | passed | 1125 | 11859 |

The fixed binary is the one listed above. The original saddle scene passed on both pins (`20261129T054359-native-pig-saddle-7gi46i4v`, `20261129T054421-native-pig-saddle-q12ilmde`); side-view exploratory frames are `20261129T054652-scene-shot-gsuig26i` and `20261129T054711-scene-shot-ft4dz5tf`. Scoped scene tests listed above passed again (5 tests) on `327a9cd7ba`.

As with the pot, this pair is diagnostic scene evidence, not a ledger promotion pair: the control is dirty, its original fix bundles other rigs, and the receipt commit changes core HEAD. A clean matching client control/restore and ledger-built server are still required. Row status remains open.

## MODEL-OPUS-N9

`harness:scene-shot:native-shulker-box-uv` observes the lower base shell border in a fixed closed-box frame. Inspected frames show that the control repeats lid texels on the base, while the fixed frame has a dark bottom border. The check compares the base's central red mean with the lower border; it does not inspect the spiral floor or an open box.

Both runs used clean core `2614320878c8b9d28b823d951b92cddb7c6b334a`, the same server pin and fixed client as above. `wt/ClientSceneAuthorShulker` reverses the base cube's `83994480` UV/face change while preserving later lid changes. Control pin `085bbf0bceca-91ba7142-client-x86_64-unknown-linux-gnu-incr`, SHA-256 `96773d548ce55d2fad4241c2cfad9040a498e9aa8fb045f0f096023b4c6c8c6a`.

| Arm | Run under `.analysis/validation/` | Result | Border / center red means |
| --- | --- | --- | --- |
| Control | `20261129T055425-native-shulker-box-uv-wvc5kc17` | failed at `shulker_box_base_lower_border` | 99.4 / 96.8 |
| Fixed | `20261129T055444-native-shulker-box-uv-6wjb6w90` | passed | 88.3 / 101.7 |

Exploratory frames: `20261129T055253-scene-shot-aja8qv_8`, `20261129T055312-scene-shot-73o0qlxk`. Scoped scene tests listed above passed again (5 tests) on `2614320878`. These are not promotable receipts: the adapted control is dirty, the original integration fix bundles unrelated changes, the scene server was not ledger-built, and this evidence commit changes core HEAD. Row remains open.

## MODEL-OPUS-4

`harness:scene-shot:native-double-chest-lid` captures both halves of a closed double chest from above. The inspected control image shows dark inner-plank texels on both lid tops; the fixed image shows the bright outer planks. The check compares each lid's red mean against the chest front, not the open underside.

Both runs used clean core `239b8ff93d4a14d7e2ff4adfad9a7434a4de5c6e`, the same server pin and fixed client as above. The control `wt/ClientSceneAuthorChest` removes the two lid face overrides introduced by `832d7145`, leaving later body and latch changes intact. Its pin `085bbf0bceca-554fb069-client-x86_64-unknown-linux-gnu-incr` has SHA-256 `251fda1ed78960f591462d5b6d7f62b0a6e20e769d3af5d6959a015d3b99b064`.

| Arm | Run under `.analysis/validation/` | Result |
| --- | --- | --- |
| Control | `20261129T060119-native-double-chest-lid-r08ln1z_` | failed at `double_chest_outer_lids_visible` |
| Fixed | `20261129T060143-native-double-chest-lid-kytol1gt` | passed |

Exploratory frames `20261129T055758-scene-shot-2dfxag80` and `20261129T055930-scene-shot-qjojijwp` had left/right/front red means 66.1/65.6/118.2 control and 160.7/158.8/118.2 fixed. Scoped scene tests listed above passed again (5 tests) on `239b8ff93d`. These are not promotion receipts: the adapted control is dirty, the historical fix bundles unrelated changes, the server was not ledger-built, and this receipt changes core HEAD. Row remains open.

## MODEL-OPUS-5 and MODEL-OPUS-N2 exploratory frames

The first close frontal cube fixture did not establish a row-level red assertion. Both slime frames show eyes: the control (`20261129T060617-scene-shot-3oxq6bl2/screenshots/slime-face.png`) places them lower and closer than the fixed (`20261129T060712-scene-shot-cl2kw7l_/screenshots/slime-face.png`), but the mouth is obscured by the HUD. The magma control (`20261129T060644-scene-shot-2ytjdb6x/screenshots/magma-face.png`) and the fixed (`20261129T060712-scene-shot-cl2kw7l_/screenshots/magma-face.png`) both show eyes at similar rows. The slime kill also leaves smaller slimes in the magma frame, so this is not a clean isolated magma view.

The separate dirty control worktrees are `wt/ClientSceneAuthorSlime` (the two slime rigs restored from `4092ac53^`) and `wt/ClientSceneAuthorMagma` (the magma rig restored from the same parent); editor formatting differs. Pins are `085bbf0bceca-47111611-client-x86_64-unknown-linux-gnu-incr` and `085bbf0bceca-89105d16-client-x86_64-unknown-linux-gnu-incr` respectively. The first exploratory fixture was removed; its screenshots and step transcript remain in the run directories.

An isolated, reframed follow-up (`20261129T061631-scene-shot-dy2a32k_` control and `20261129T061650-scene-shot-ff8m1qvl` fixed) shows both eyes **and mouth** in both slime frames; their relative placement differs. A check claiming the control has no face would be false.

`harness:scene-shot:native-slime-face-geometry` checks the row's existing face/shell geometry contract while the actual slime and translucent shell are drawn. The scene checks that the exact two rig files inspected are embedded in the running pinned binary, and does not claim that the control lacks a visible face. On clean core `ca66dbde73abbfa84ed3c76d7e2f5ee89bf39679` the control run `20261129T061940-native-slime-face-geometry-8qik9aos` failed at `slime_face_geometry_matches` (bones `inner`/`outer`), while fixed `20261129T062006-native-slime-face-geometry-fz2s4bfd` passed. Scoped scene tests listed above passed (5 tests) on this core tree. The control is dirty, the original client fix bundles unrelated rigs, the server was not ledger-built, and this receipt changes core HEAD; the pair is evidence, not a promotion pair. Both rows stay open.

`harness:scene-shot:native-magma-eye-geometry` similarly captures an isolated cube with visible eyes and checks the pinned embedded rig for the eight one-pixel layers and four-pixel core, the row's existing geometry assertion. The inspected control and fixed frames both visibly have eyes; this is a rig observation, not a claim of a pixel-level red. On clean core `f9d96c082942c1beff58495a772755bf4756f882`, control `20261129T062228-native-magma-eye-geometry-wvyene6m` failed at `magma_eye_layers_match` with `segment0`…`segment7`/`core`, and fixed `20261129T062341-native-magma-eye-geometry-pof0fiq4` passed. Scoped scene tests passed (5 tests) on this tree. The same dirty-control, bundled-fix, server-pin and receipt-HEAD limitations apply.

## CLIENT-BED-DEFAULT-TEXTURE-PATH

The reported defect is a catalog failure in obsolete rigs, not a bed pixel mismatch. Following Main's instruction, `harness:scene-shot:native-bed-shipped-assets` observes the actual running client's pinned binary for the embedded rig names and legacy texture string, checks the client root's rig inventory, and reads the red-bed item and model files in the installed resource root. A red bed is also placed and captured, but its pixels are not the assertion.

Both runs used clean core `a22a9e9d593cb0854fb7c130ebc7396adbe719e0`, the same server pin and fixed client as above. Control worktree `wt/ClientSceneAuthorBed` restores the two rig files from `109ec84a^`; its pinned binary actually contains both rig names and `entity/bed/red.png` (pin `085bbf0bceca-e3a5947e-client-x86_64-unknown-linux-gnu-incr`). The fixed pin contains none of those three strings.

| Arm | Run under `.analysis/validation/` | Result | Rig names in binary / source | Bed item halves |
| --- | --- | --- | --- | --- |
| Control | `20261129T061455-native-bed-shipped-assets-tys_czsw` | failed at `bed_shipped_assets_match_263` | both present | both present |
| Fixed | `20261129T061517-native-bed-shipped-assets-cgocv_p7` | passed | both absent | both present |

Scoped scene tests listed above passed again (5 tests) on `a22a9e9d59`. These are not promotion receipts: the control restores the asset subset, not all of `109ec84a`; it is dirty, the server was not ledger-built, and this receipt changes core HEAD. The ledger row stays open. The asset assertion is explicitly not a pixel-parity claim.

## CLIENT-BELL-AUTHORED-SILHOUETTE

`harness:scene-shot:native-bell-wall-uv` captures a placed bell and reads its exact pinned embedded rig's body and rim side rectangles; the check is the wall-V contract rather than a Java pixel parity assertion. The inspected control screenshot has the body's dark edge at the top; the fixed has it at the bottom.

Both runs used clean core `0286a765159b4e189fee8a9a2707e4537e719023`, the same server pin and fixed client above. Control worktree `wt/ClientSceneAuthorBell` removes only the body/rim `faces` overrides that `client:f4bd26d4` added, retaining the rest of the rig. Its client pin is `085bbf0bceca-534b1ae1-client-x86_64-unknown-linux-gnu-incr`.

| Arm | Run under `.analysis/validation/` | Result |
| --- | --- | --- |
| Control | `20261129T062749-native-bell-wall-uv-m2nqhbhu` | failed at `bell_wall_uv_orientation_matches` |
| Fixed | `20261129T062811-native-bell-wall-uv-0zv6ns3l` | passed |

Scoped scene tests listed above passed (5 tests) on `0286a76515`. The earlier row fix `832d7145` changed silhouette, whereas `f4bd26d4` introduced the UV overrides. A clean, single-asset reland `client:0941b137f48d117777b4d0090901c7adcca4386b` restores those overrides after control `154fe6707594149c796fa774d5a4c52b8a22bc5b`; Main published the reland as an ancestor of client `origin/main`, and `git merge-base --is-ancestor` returned 0.

The clean pinned pair on core `d169cb08d3f420fbf882807115222a9832383032` uses client binaries `154fe6707594-client-x86_64-unknown-linux-gnu-incr` (SHA-256 `bfe3b9ecc9c0171fbecb32fc56b6f375b8ce414328a126ee447dd3f875165264`) and `0941b137f48d-client-x86_64-unknown-linux-gnu-incr` (SHA-256 `04f2ee635cba820a1b867791ffea2a5415da91f400a0d537c576484849295a9e`). Both run receipts report the same clean core tree. Control `20261129T064004-native-bell-wall-uv-ddsdxcak` failed at `bell_wall_uv_orientation_matches`; fixed `20261129T064156-native-bell-wall-uv-92f8g8wz` passed. These are diagnostic scene runs with the pinned server, not ledger-built promotion receipts; this receipt commit also changes core HEAD. Row remains open.

## MODEL-OPUS-13

`harness:scene-shot:native-banner-height` captures one standing red banner, checks that its block-entity pass draws, and checks the flag cube and UV in the exact rig embedded in the pinned binary. It asserts the shipped geometry rather than claiming a pixel-level measurement or wall-banner coverage.

Both runs used clean core `100fd86b9dd9053fe9e47ea014452a5fc8529829` and server pin `7d9b9efdf1da-server-x86_64-unknown-linux-gnu-incr`. Control `wt/ClientSceneAuthorBanner` adapts the `43362918` standing-banner preimage by restoring only the flag cube's height 39 and UV `[0, 1]`; its dirty pin is `085bbf0bceca-15b9c9d2-client-x86_64-unknown-linux-gnu-incr`. The fixed pin is `0941b137f48d-client-x86_64-unknown-linux-gnu-incr`.

| Arm | Run under `.analysis/validation/` | Result |
| --- | --- | --- |
| Control | `20261129T064912-native-banner-height-7gmeoj03` | failed at `banner_flag_full_height` |
| Fixed | `20261129T064931-native-banner-height-xr_ts60n` | passed |

The five scoped scene tests described above passed on the same core tree. This is diagnostic scene evidence, not a ledger promotion pair: the client control is dirty, the original fix includes other changes, the server was not ledger-built, and this receipt commit changes core HEAD. The row remains open.

## MODEL-PLAYER-HEAD-PROFILE

`harness:scene-shot:native-player-head-item-listed` uses the existing Velocity fixture with deadmau5's signed skin property. In the held-item region it compares an unlisted default head with the listed player's head, counts the latter's blue hood, and checks an idle re-shot. This proves the held-item surface, not all GUI, ground, frame or worn surfaces.

On clean core `492aec0b08d358286081ddee02a1b297da90fa7e` and the same server pin, control `wt/ClientSceneAuthorHead` removes the `special_item` profile-to-skin branch (dirty pin `085bbf0bceca-e205271c-client-x86_64-unknown-linux-gnu-incr`). Fixed is clean client pin `0941b137f48d-client-x86_64-unknown-linux-gnu-incr`.

| Arm | Run under `.analysis/validation/` | Result |
| --- | --- | --- |
| Control | `20261129T065628-native-player-head-item-listed-q__k50hp` | failed at `player_head_item_listed_skin` |
| Fixed | `20261129T065702-native-player-head-item-listed-g3thrd5l` | passed |

The earlier exploratory runs (`20261129T065411-scene-shot-e6vhtuw0`, `20261129T065444-scene-shot-6xjnwixd`) showed 0 versus 26919 changed held-item pixels, respectively, and 0 versus 23498 blue hood pixels; the two idle frames matched. Both screenshots were inspected. The five scoped scene tests described above passed on this core tree. The proxy logged connection resets during teardown. These are diagnostic scene runs, not promotion receipts: control is dirty, server was not ledger-built, and this receipt commit changes core HEAD. Row remains open.

## NATIVE-FRAMED-MAP

`harness:entities:native-v2-map-framed-render` waits for a full traversal of the real map-data stream, inserts the map into an ordinary frame, lets chat fade, and measures green terrain in the upper frame interior. The control draws only the small baked map icon; the fixed frame draws the full terrain. The wire receipt establishes that map updates arrived, and the pixel check is confined to an area outside the old icon. One map, camera and orientation are covered.

On clean core `6286f537e16ee4bca7a46230888caa1b80647280`, control `wt/ClientSceneAuthorMap` restores the `83994480` item-frame rendering behavior while retaining the current resource interface (dirty pin `085bbf0bceca-8892971e-client-x86_64-unknown-linux-gnu-incr`). The fixed client pin is `0941b137f48d-client-x86_64-unknown-linux-gnu-incr`, and the same server pin is used.

| Arm | Run under `.analysis/validation/` | Result |
| --- | --- | --- |
| Control | `20261129T070706-native-v2-map-framed-render-s0xi44g8` | failed at `framed_map_terrain_drawn` |
| Fixed | `20261129T070828-native-v2-map-framed-render-guhhplwv` | passed |

Exploratory frames `20261129T070235-native-v2-map-framed-render-b5cyzu3k` and `20261129T070354-native-v2-map-framed-render-mv83d2fk` were inspected; their upper-region green counts were 0 and 9958. Scoped `python3 -m unittest tools.harness.test_native_promotion_maps` passed 5 tests on this core tree. Earlier setup attempts lacked a real `KRASNOKAMEN_SERVER_VANILLA_DATA_DIR`, and an initial fixture used an out-of-range 510-tick wait; neither reached the repro. The corrected runs use this worktree's actual `data/vanilla` and two 255-tick waits. These are diagnostic, not promotion receipts: the control is dirty, the fix bundles other work, the server was not ledger-built, and this receipt changes core HEAD. The row remains open.

## NATIVE-POTION-IMPACT-EFFECT

`harness:scene-shot:native-potion-impact` summons a splash potion above a stone pad. A read-only loopback observer verifies the actual 2002 LevelEvent on the client's stream; five timed frames are checked for a blue burst against the pre-impact frame. This covers one normal splash and camera, not 2007 or custom colours.

On clean core `db4faad2e537fc20b7e9584239249c68368f0481`, control `wt/ClientSceneAuthorPotion` removes the 2002/2007 dispatch branch while retaining later block-effect code (dirty pin `085bbf0bceca-f3840805-client-x86_64-unknown-linux-gnu-incr`). Fixed client pin is `0941b137f48d-client-x86_64-unknown-linux-gnu-incr`; the server pin is the same as above.

| Arm | Run under `.analysis/validation/` | Result |
| --- | --- | --- |
| Control | `20261129T071403-native-potion-impact-jd83upny` | received 2002; failed at `potion_impact_particles_drawn` |
| Fixed | `20261129T071425-native-potion-impact-g_xsr6a7` | received 2002; passed |

Inspected exploratory frames `20261129T071033-scene-shot-nsoj2xfy` and `20261129T071058-scene-shot-fia9igri` showed 0 versus 7432 added blue pixels in the second post-impact frame. Seven scoped wire/scene tests passed on this tree. This is diagnostic, not a promotion pair: the adapted control is dirty, the integration fix bundles other changes, the server was not ledger-built, and this receipt changes core HEAD. Row remains open.

## CLIENT-SERVER-RESOURCE-PACK-PUSH-DECLINED

The old decline-only symptom is no longer the current failure. Exploratory run `20261129T071659-native-battle-pack-push-3l3yxo4w` offered the checked-in battle pack over private loopback HTTP with no local pack folder to published client pin `0941b137f48d`; its unmodified wire statuses were Accepted (3), Downloaded (4), **FailedReload (6)**. The client entered Play, but neither the battle weapon nor armour appeared. The pre-fix adapted control `20261129T071633-native-battle-pack-push-6ikgy397` instead reported Declined (1).

Diagnostic-only client `wt/ClientSceneAuthorPackDiag` logs the otherwise swallowed error without changing the apply path. Run `20261129T072156-native-battle-pack-push-avcaee1d` reported `pack-install-diagnostic: received registry tag unavailable minecraft:entity_type/minecraft:redirectable_projectile`. `src/session/actions.rs::install_reloaded` calls `self.entities.configure_interaction_tags(&content)?` before Play registries are available during this Configuration-phase push. This is a distinct product defect from unconditional decline; Main was notified and owns the protocol/registry fix. No green pushed-pack pair is claimed.

Local-only visual reference `20261129T072304-scene-shot-mxoy9r68` loaded the identical battle pack via `KRASNOKAMEN_CLIENT_RESOURCE_PACKS`: the held longsword and holy chest armour were visibly drawn (720 armour indices). It is an oracle for appearance, **not** evidence of a successful server push. The registered `native-battle-pack-push` scenario requires the offer's matching 3→4→0 status sequence, one actual HTTP fetch and both visual surfaces; it must remain red on the published client until the independent product fix lands. Row status remains open.

On frozen core `5b7c70a306e816e3773c68806401eafdc592f437`, the registered assertion `battle_pack_applied_and_visible` failed on both the decline control (`20261129T072524-native-battle-pack-push-b0yfhyaw`) and the published client (`20261129T072558-native-battle-pack-push-rvt_g0nf`), as expected from the distinct reload defect. Eight scoped fixture/wire/scene tests passed on that tree. Neither red result is a green acceptance proof.

## QA5-STARTUP-GREY

`harness:title-connect:native-startup-first-map` subscribes to MapNotify on a private Xvfb before launching the native title client. It samples the mapped window until a varied frame appears, retains both the first mapped and first painted frames, checks that the title screen is ready, and requires paint within two seconds. The initial mapped sample can be black even on the fixed client, so this is a bounded visible-blank interval check, **not** a claim that the first captured pixel was painted. It does not reproduce the original physical Windows compositor or its 25–60 second cold start.

On clean core `2a62b07668d0f4b201e6e0add9da2092ccff40d5`, control `wt/ClientSceneAuthorStartup` reverses the `9102bbd4` window visibility/early-draw hunks (dirty pin `085bbf0bceca-6b7391fd-client-x86_64-unknown-linux-gnu-incr`); fixed is client pin `0941b137f48d-client-x86_64-unknown-linux-gnu-incr`. Both use the same server pin.

| Arm | Run under `.analysis/validation/` | Map-to-painted | Result |
| --- | --- | ---: | --- |
| Control | `20261129T073726-native-startup-first-map-pf7c22_s` | 5.169 s | failed at `startup_window_painted_promptly` |
| Fixed | `20261129T073740-native-startup-first-map-oqiy0sol` | 0.093 s | passed |

The exploratory frames `20261129T072916-native-startup-first-map-y1p9tdih` and `20261129T073007-native-startup-first-map-ie6qae2g` were inspected and showed title content after 5.297 s and 0.160 s respectively. A subsequent control attempt `20261129T073616-native-startup-first-map-md1dlm6z` failed in the observer with BadDrawable because draining X events reused its mapped-window buffer; that observer bug was corrected before the paired runs above. Scoped `python3 -m unittest tools.harness.test_startup_map_observer` passed on the paired tree. These are diagnostic scene runs, not promotion receipts: the control is dirty, the server was not ledger-built, and this receipt changes core HEAD. Row remains open.

## Explicitly excluded interactions

- `HC-4`: the requested IME composition path needs an operating-system input method; `ibus-daemon`, `fcitx5`, `fcitx` and `uim-xim` are not installed here. No IME event was simulated.
- `HC-5`: the launcher Cancel path needs a windowed launcher and a stalled HTTP request. The permitted release pin tool supports the client/server binaries, not the launcher; no launcher interaction was claimed.
- `WINDOWS-CLIENT-BUILD-BROKEN`, `WINDOWS-CLIENT-SETUP-SYMLINK`, `WINDOWS-CONSOLE-WINDOW`: explicitly excluded by the assignment; they require Windows evidence.
