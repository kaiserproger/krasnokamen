# A10 ATM worldgen finding

**Verdict: A10 FAILS on this run.** This is real-client evidence of substantial
MVS generation, not full selected-pack acceptance. The public caption remains
**“adapted data from 0 ATM10 mods, EXPERIMENTAL”** for A10; this run does not
support a whole-mod, whole-modpack, or NeoForge-compatibility claim.

## Candidate and actual content

- Core head: `301ca6a1ae7e107f9b1b718c15fbd7171c298e9c` (clean candidate diff).
- Candidate server: `pins/301ca6a1ae7e-server-x86_64-unknown-linux-gnu-incr/krasnokamen`,
  SHA-256 `b28a141b07a0335c11a57efc34793f15cc95a042556779a654cc1d9cff5b42df`.
- Real client: Horizon 26.3, SHA-256
  `ac184266f83a910d2455da8ee75c23d66a227bc4cb3aee707492dea60094abf3`,
  running its actual offscreen renderer on llvmpipe (CPU), not a protocol bot.
- Fresh seed `20261115`, initial origin chunk `(-16,-16)`, full converted MVS
  5.1.3 pack. Input jar SHA-256
  `07dba4e4d81bd342bf5000be19da1e5132a242d6c591da46e6d2e73aeebe5103`;
  `META-INF/neoforge.mods.toml` declares GNU Lesser General Public License v3.0.
  Converted manifest SHA-256
  `1ab09f91d283dfb0f75f1c9ccc72e699b9d36c608b0e0df0ca623e358aee26b9`.
  No jar, converted pack, or Mojang bytes are committed.

I censused the files under the actual retained `server-adapted` pack, rather
than relying on prior reports. It declares **130 structures: 127 Overworld and
3 Nether**, with 116 structure sets, 170 template pools, 355 NBT templates, 13
processor lists, 32 loot tables, and four MVS biome-tag files. The types are
`moogs_structures:moogs_structures_generic_jigsaw_structure` (127) and
`moogs_structures:moogs_structures_generic_nether_jigsaw_structure` (3).
The Nether definitions are `mvs:crimson_enchanting_table` (biome selector
`#mvs:primary_wood_type/crimson`), `mvs:nether_devil` (`#c:is_nether`), and
`mvs:nether_well` (`#c:is_nether`).

The pack declares **no new `dimension` or `dimension_type` files**. Its worldgen
targets the existing `minecraft:overworld` and `minecraft:the_nether`; the End
was present in exports but has no selected MVS definition. Overworld biome
selectors actually used are `#c:is_beach`, `#c:is_birch_forest`,
`#c:is_desert`, `#c:is_floral`, `#c:is_forest`, `#c:is_jungle`,
`#c:is_mountain`, `#c:is_mushroom`, `#c:is_ocean`, `#c:is_overworld`,
`#c:is_plains`, `#c:is_savanna`, `#c:is_snowy`, `#c:is_swamp`, `#c:is_taiga`,
`#mvs:is_dark_forest`, `#mvs:primary_wood_type/cherry`, and
`#mvs:primary_wood_type/mangrove`.

## Runs and controls

Candidate artifact:

`/run/media/kaiserroman/games/solaris-work/wt/A10ATMWorldgen/.analysis/validation/20261129T190419-horizon-atm-full-86vwrhe8`

Control artifact:

`/run/media/kaiserroman/games/solaris-work/wt/A10ATMControl/.analysis/validation/20261129T170651-horizon-atm-full-k9zlist0`

Both ran `python3 -m tools.harness run scenario horizon-atm-full
--timeout-seconds 600` through `scene-slot.sh` and `mem-run.sh -m 12G`.
The timeout applies to individual client/server operations, not to the whole
multi-session campaign.

The separate control pin was built from the same head with diff SHA-256
`0a2af39b6246cc9af0802e87b865d4994df762d47958af1812dc26cb322b89c6`
and binary SHA-256
`1a2ba8b7018e4239770edf12236a4ce7801d92f365af541af7aa6218b81cdefa`.
Its only source change skips `PlanElement::Single` template writes when
`structure.namespace() == "mvs"`; plans, starts, terrain, and other content stay
enabled. The all-ID control completed in 7,011.0 s: **129 measurable IDs each
had zero eligible differential blocks**. `mvs:tall_house` had no unobstructed
matching control start and therefore no control measurement. The control's
expected `findings` status is not a candidate pass.

The candidate generated pack-present and same-seed pack-absent worlds, located
and visited exact IDs through the real client, and retained discovery, coverage,
and Anvil exports. “Generated and differential-proven” below means an exact-ID
persisted start and bounds were present, required chunks were covered, the
size-aware non-natural template-palette differential threshold passed, and the
placement-disabled control count was below that threshold. Locate output alone
is not counted as generation.

## Present versus missing

| Dimension | Declared | Exact starts + passing differential | Real-client block observation + PNG | Not photographed | Unproven |
|---|---:|---:|---:|---:|---:|
| Overworld | 127 | 126 | 40 | 86 | 1 (`mvs:tall_house`) |
| Nether | 3 | 3 | 1 | 2 | 0 |
| **Total** | **130** | **129** | **41** | **88** | **1** |

No definition returned an ID-matched `not_found`. `mvs:tall_house` was located
at `[-3239, ~, 6652]`, but every candidate start available through the five
fixed search origins overlapped another exported start; it is **unproven**, not
proven absent and not counted as generated.

### Real-client observed and photographed (41)

The following each have a client-received matching block at the recorded
coordinate and a retained 1280×720 PNG under `full-atm/photographs/`:

`mvs:acacia_log_pile`, `mvs:acacia_tree`, `mvs:acacia_well`,
`mvs:azelea_house`, `mvs:barn`, `mvs:beach_bar`, `mvs:bee_dome`, `mvs:bench`,
`mvs:big_oak_tree`, `mvs:birch_log_pile`, `mvs:birch_tree`,
`mvs:birch_well`, `mvs:blue_stall`, `mvs:boulder`, `mvs:campsite`, `mvs:cart`,
`mvs:cartographer_tower`, `mvs:castle_ruins`, `mvs:cathedral`,
`mvs:cherry_tree`, `mvs:crimson_enchanting_table` (Nether), `mvs:crystal`,
`mvs:dark_oak_log_pile`, `mvs:dark_oak_tree`, `mvs:dark_oak_well`,
`mvs:dead_tree_acacia`, `mvs:dead_tree_birch`, `mvs:dead_tree_cherry`,
`mvs:dead_tree_dark_oak`, `mvs:dead_tree_jungle`, `mvs:dead_tree_mangrove`,
`mvs:dead_tree_oak`, `mvs:dead_tree_spruce`, `mvs:deepslate_house`,
`mvs:desert_house`, `mvs:desert_pump`, `mvs:desert_well`,
`mvs:diorite_and_deepslate_house`, `mvs:diorite_tower`, `mvs:duck`, and
`mvs:fire_camp`.

I visually reviewed all 41 PNGs via the three retained contact sheets in
`/run/media/kaiserroman/games/solaris-work/receipts/A10ATMWorldgen/`.
They show actual client-rendered targeted blocks and nearby terrain, including
the Nether enchanting table. Many are dark or deliberately close-up proof-block
views, not establishing shots; they do not establish whole-building or exact
piece-layout fidelity.

### Generated and differential-proven, but not photographed (88)

`mvs:floating_islands`, `mvs:flower_hole`, `mvs:fox_hut`, `mvs:gallows`,
`mvs:haystack`, `mvs:horse_campsite`, `mvs:horse_pen`, `mvs:house`,
`mvs:jungle_log_pile`, `mvs:jungle_palm_tree`, `mvs:jungle_tower`,
`mvs:jungle_tree`, `mvs:jungle_well`, `mvs:lamp_chest`, `mvs:large_cart_1`,
`mvs:large_cart_2`, `mvs:large_floating_island`, `mvs:large_mushroom`,
`mvs:large_warped_tower`, `mvs:lecturn_garden`, `mvs:lil_house`, `mvs:log_ruin`,
`mvs:medium_bamboo_cart`, `mvs:medium_igloo_1`, `mvs:medium_igloo_2`,
`mvs:medium_oak_lantern`, `mvs:mine_with_campsite`, `mvs:mud_brick_house_1`,
`mvs:mushroom_pond`, `mvs:mushroom_statue`, `mvs:mushroom_well`,
`mvs:nether_devil` (Nether), `mvs:nether_well` (Nether), `mvs:oak_log_pile`,
`mvs:oak_tree`, `mvs:oak_well`, `mvs:ocean_tower`, `mvs:orange_stall`,
`mvs:out_house`, `mvs:paths`, `mvs:pile`, `mvs:pink_stall`,
`mvs:prismarine_house_1`, `mvs:prismarine_house_2`, `mvs:railway`,
`mvs:rare_well`, `mvs:red_stall`, `mvs:red_tower`, `mvs:rocky_well`,
`mvs:ruined_beacon`, `mvs:shed`, `mvs:small_acacia_lantern`,
`mvs:small_bamboo_lantern`, `mvs:small_birch_lantern`,
`mvs:small_campfire_lantern`, `mvs:small_cherry_lantern`,
`mvs:small_copper_well`, `mvs:small_dark_oak_lantern`, `mvs:small_igloo`,
`mvs:small_jungle_lantern`, `mvs:small_mangrove_lantern`,
`mvs:small_oak_lantern`, `mvs:small_oak_pond`, `mvs:small_pillager_tower`,
`mvs:small_ruin`, `mvs:small_ship`, `mvs:small_spruce_lantern`,
`mvs:small_swamp_house`, `mvs:small_tower_well`, `mvs:small_well`,
`mvs:snowy_dog_hut`, `mvs:snowy_fossil`, `mvs:snowy_well`,
`mvs:spruce_log_pile`, `mvs:spruce_tree`, `mvs:spruce_well`,
`mvs:statue_ruins`, `mvs:stone_fountain`, `mvs:stone_pillars`, `mvs:stone_rock`,
`mvs:sunzi_gate`, `mvs:tree_monument`, `mvs:villager_statue`,
`mvs:warped_house`, `mvs:well`, `mvs:wheat_grain_bin`, `mvs:windmill`, and
`mvs:wooden_wheat_farm`.

### Unproven (1)

- `mvs:tall_house`: no unobstructed matching start; no differential,
  photograph, or restart verdict.

## Where the candidate stopped

After 41 photographs, while working on `mvs:floating_islands`, the client was
teleported to `[-1979.5,170,-1222.5]` and switched to survival. Its observed Y
fell from 170 to 136 and then 125. The following `gamemode spectator @s` wait
failed after 600 s with `{"error":"timed out after 600 s; the screen is
dead","kind":"timeout"}`. The harness then shut down the server cleanly and
reported `failed` after **9,537.5 s**.

Consequently the run did **not** photograph the remaining 88 definitions, did
not perform the scenario's final after-export checks, and did not start its
final real-client restart session. That session was supposed to revisit every
tenth sorted Overworld ID and all three Nether IDs. No final restart client
observation is claimed.

## Additional stopped-world persistence check

After the failed scenario had stopped its server, I used the same candidate pin
to export the retained world to `full-atm/post-shutdown-export` (export receipt
`post-shutdown-export.json`, PASS, checkpoint/replay tick 93,298, 18,673 chunks,
zero regenerated-structure losses). A separate offline comparison found:

- all **129/129** previously proven exact starts retained their ID, anchor,
  bounds, and chunk;
- **1,871/1,880** sampled block states were byte-for-byte equal as exported
  states;
- nine samples of `mvs:cherry_tree` changed state but kept the same block type:
  eight cherry-leaf `distance` values changed at `(-3253,100,5323)`,
  `(-3253,100,5324)`, `(-3254,101,5323)`, `(-3253,100,5325)`,
  `(-3251,99,5325)`, `(-3252,100,5325)`, `(-3251,100,5325)`, and
  `(-3251,99,5326)`; the cherry fence at `(-3252,99,5325)` changed
  `east=false` to `east=true`.

Thus starts survived the intermediate server restarts and final clean shutdown,
but this offline check neither replaces the missed real-client restart visits
nor turns the failed scenario green. The nine state changes would also violate
the scenario's exact sampled-state comparison.

## Available timings

- Full all-ID placement control: **7,011.0 s**.
- Failed full candidate: **9,537.5 s**.
- Post-shutdown export command: **44.42 s** wall time.
- Candidate initial registry stages: `registries` → `game_data_ready` took
  **0.355 s**; game-data-ready → listening took **10.472 s**.
- Candidate photograph-session registry stages took **0.417 s**;
  game-data-ready → listening took **12.391 s**.
- Horizon reported `worldgen data loaded in 340.380903 ms` in its photograph
  session.
- The server emitted checkpoint `total_ms`/`chunk_ms`, not per-chunk worldgen
  stage timings. No finer generator-stage timing is claimed.

## A10 decision

**Fail / blocked.** The evidence establishes genuine generation in both target
dimensions and 41 real-client visual observations, with strong controls for 129
IDs. It does not establish the full 127+3 target end to end: `mvs:tall_house` is
unproven, 88 generated IDs were not shown, the campaign aborted at
`mvs:floating_islands`, and the required final real-client restart visits did
not run. No product code was changed and no assertion or acceptance threshold
was relaxed.
