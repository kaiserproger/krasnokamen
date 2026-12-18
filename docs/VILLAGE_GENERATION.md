# Village Generation

Quality label: `draft`.

At startup `mc-core` (`core.rs`) loads `minecraft:villages` through
`mc_worldgen::village`, compiles decor and gives the generator one
`VillagePlanSource`. `villager/generated.rs` adopts inhabitants.
See [operations](OPERATING.md), [evidence](STATUS.md) and the source map below.

## Modern jigsaw structures

Readers resolve IDs in `data/<namespace>/worldgen` and `data/<namespace>/structure`.
Structure discovery and step order include supplied namespaces. Library support
does not bypass [server datapack limits](OPERATING.md#datapacks-and-command-blocks).

**Moog subset:** advanced random spread, start liquid/terrain/biome checks,
versioned pools, piece-limited weighted growth, centering and Overworld
average-land burial. Effective biomes route each set to Overworld or Nether.
Mixed dimensions, End consumers and codec/dimension mismatches fail.

- Nether `HIGHEST_LAND` searches unmodified noise below bedrock and above lava.
  Use occupied ground, not first-free Y. Reject absent land; never substitute
  sea level. After growth and recentering, move the whole layout to that ground
  within Y 0..127. Both dimensions share plan lookup, templates and start metadata.
- Weighted spawner processors write the chosen mob and timing NBT. Reject custom
  piece counts, ignored-boundary pools, unsupported burial, custom mob NBT,
  replacement blocks, capped spawners and other Nether search directions.
- Authored air remains. Neither Moog layout parity nor a full Nether density
  beardifier is proven. Generation/reload tests prove no modpack playability,
  live footage or inventory acceptance for the ATM caption.

Nether regression coverage includes fixed-seed placement and native close/reopen
for the three selected MVS starts (`nether_well`, `crimson_enchanting_table`,
`nether_devil`). Starts are persisted in their raw placement chunk; all chunks
reached by the pieces are also compared after reopening, including block entities
and opaque metadata with the native codec's canonical root defaults. Removing
the Nether occupied-land override makes all three starts fail admission.
The local-input tests `licensed_mvs_nether_templates_place_and_reload_from_native_store`
and `selected_mvs_nether_sets_route_to_the_serving_nether_generator` are ignored
by default: they require `MVS_NETHER_INPUT_ROOT` and the canonical content cache.
They exercise real templates and the serving dimension router, without tracking
licensed input bytes or establishing crash-custody or live-client acceptance.


Missing template resources follow vanilla's `StructureTemplateManager.getOrCreate`:
the closure caches a zero-sized empty template and logs its identifier once during
loading. This is required by the shipped ancient-city `walls/no_corners` pool,
which references the absent `intact_horizontal_wall_stairs_5` resource in 26.1.2.
Malformed templates and other I/O failures still fail closed.
The ignored licensed-cache regression
`mc-core::core_tests::canonical_startup_loads_modern_jigsaw_and_nether_bastions`
opens and shuts down the native core through the serving startup path, covering
the three modern Overworld closures and the Nether bastion closure together.

The native overworld startup also loads the `ancient_cities`, `trail_ruins`,
and `trial_chambers` structure sets from the licensed content cache. Each has
its own random-spread grid and the structure JSON's three-dimensional biome
gate. Ancient cities require `deep_dark`; their start is not tested against the
surface biome.

| Structure | Spacing / separation / salt | Maximum depth | Start height |
| --- | --- | --- | --- |
| Ancient city | 24 / 8 / 20083232 | 7 | −27, anchored on `city_anchor` |
| Trail ruins | 34 / 8 / 83469867 | 7 | surface height −15 |
| Trial chambers | 34 / 12 / 94251327 | 20 | uniform −40 through −20 |

- Lists use one bounding box and the first child's connectors. Place children
  in authored order. Heights support constant, uniform and trapezoid sampling
  with dimension-relative anchors. Resolve pool aliases once per structure;
  random groups correlate trial ranged and slow-ranged spawners.
- `block_rot`, `capped` and rule `append_loot` handle degradation and trail
  archaeology. Apply caps to the whole template before clipping. Single elements
  place air and solids. Structure liquid settings keep trial dry blocks dry.
- `sculk_patch` uses bounded charge/spread, `sculk_replaceable_world_gen`,
  surface veins, catalyst chance and naturally summoning shriekers. This is a
  [surface approximation](https://minecraft.wiki/w/Sculk_Patch), not vanilla's
  exact charge-cursor simulation.
- Keep chest table and seed until first open, then resolve in the shared catalog
  with player/world context. Relocate other block-entity NBT, including trial
  spawner presets and vault configuration. Entities use generated markers.
- Each source caches bounded assemblies and queries grid cells within template
  reach. Village and modern starts store union bounds and a separate locate
  anchor in the start chunk. Unloaded lookup returns the same ID, start and 3D anchor.

See `terrain/modern_jigsaw_tests.rs` and processor tests. Run the licensed-cache
test with `--ignored`: it searches seeded biome/height fields, checks depth and
dimension bounds, repeats chunks and counts pieces, candidates, template cells
and pasted blocks. No graphical encounter or exact RNG claim. Underground
adaptation uses authored air, not full `beard_box`/`encapsulate` kernels.


## Vanilla overworld routing

The cache supplies 26.1.2 Overworld noise settings, density functions, noise
parameters and expanded multi-noise biomes. `tools/extract-vanilla-data.sh`
uses `tools/extract-vanilla-worldgen.sh`; keep Mojang data outside Git.
`krasnokamen content import` embeds the Java exporter. Cache discovery requires
native routing outputs; export alone needs no biome tags or templates.

`vanilla_climate/` samples seeded noise at quart coordinates and picks the
nearest target. `vanilla_density/` evaluates the router, including interpolated
caves and overhangs. Chunk filling, palettes, heights, spawn search and village
biome checks (including stub Y) use the same fields.

Generation scratch stays local to each call. Reuse lattice vertices and flat-cache
quart columns across cells. The ore halo shares vertices in a bounded sampler
and keeps heights in completed plans. Climate evaluates six fields together
in bounded stack scratch, sharing nodes without per-sample heap caches.
Fixtures pin climate/biomes and compare every density bit to independent
columns for aligned, negative and unaligned extents. Halo tests cross negative
boundaries and query outside the cache.

The headless Java oracle (`tools/VanillaWorldgenOracle.java`) constructs real
26.1.2 `RandomState`, `NoiseBasedChunkGenerator` and structure starts. The
`vanilla_worldgen_compare` binary compares Krasnokamen with its output and also
records the old analogue baseline. Observed results for 1,089 biome/climate and
height columns per seed (XZ −2,048 through 2,048, step 128, climate Y 64):

| Seed | Old analogue biome agreement | Native biome/climate agreement | Mean height error | P95 height error | Village starts |
| --- | --- | --- | --- | --- | --- |
| 0 | 0.83% | 100% | 0.021 blocks | 0 blocks | 4/4, no extras |
| 81 | 4.04% | 100% | 0.102 blocks | 0 blocks | 1/1, no extras |
| 497625 | 3.12% | 100% | 0.056 blocks | 0 blocks | 3/3, no extras |

Village starts were compared over the 25 placement-grid cells at grid
coordinates −2 through 2 on each axis. Generating a village start chunk for
each seed produced villager markers; seed 497625's plains village starts at
chunk `(42, -33)` (block centre `(680, -520)`).

These measurements are not a claim of complete vanilla worldgen parity.
Aquifer pressure/fluid decisions, configured carvers and the full surface-rule
executor are not implemented in the native density lane; the maximum sampled
height errors were 12, 30 and 27 blocks respectively. Surface decoration and
ores still use the existing analogues, and village terrain adaptation remains
the column-height analogue described below. The oracle records other surface
structure sets and separately audits stronghold rings, but Krasnokamen does not
yet generate those common structures or concentric-ring starts. The start
agreement above is specifically for villages, not all structures.

## What generates a village

Vanilla villages are a single structure set, `minecraft:villages`, holding five
structures at equal weight, each gated by a biome tag:

| Structure | Biome tag | Biomes it may start in |
| --- | --- | --- |
| `minecraft:village_plains` | `#minecraft:has_structure/village_plains` | `plains`, `meadow` |
| `minecraft:village_desert` | `#minecraft:has_structure/village_desert` | `desert` |
| `minecraft:village_savanna` | `#minecraft:has_structure/village_savanna` | `savanna` |
| `minecraft:village_snowy` | `#minecraft:has_structure/village_snowy` | `snowy_plains` |
| `minecraft:village_taiga` | `#minecraft:has_structure/village_taiga` | `taiga` |

`minecraft:random_spread` picks one deterministic candidate per 34×34-chunk
cell (separation 8, salt 10387312). Seed `WorldgenRandom` with
`setLargeFeatureSeed(seed, chunkX, chunkZ)`. **Draw without replacement**:
assemble a weighted entry, check its biome tag at the reported `StructureStart`
stub (start box center), then remove failures and redraw on the same stream.
Any eligible entry suffices; one roll would space villages roughly 170 chunks
apart instead of 34.

All five use `minecraft:jigsaw`, `size` 6, `max_distance_from_center` 80,
`start_pool` `minecraft:village/<type>/town_centers`, absolute `start_height` 0,
`project_start_to_heightmap` `WORLD_SURFACE_WG`, `step` `surface_structures`,
`use_expansion_hack` true and `terrain_adaptation` `beard_thin`.

1. Draw a weighted start and rotation from the growth random. Anchor at the
   start chunk's center-column surface, using the named start jigsaw if specified.
2. Rotate source positions and `orientation` faces, shuffle, then process by
   descending `selection_priority`. Below full depth, shuffle a weight-expanded
   target list. Append a separately shuffled fallback list.
3. Try four rotations and shuffled connectors per candidate. Expand the target
   box first (`use_expansion_hack`). On the first `canAttach` pair fitting free
   space, write both junctions, queue the child at the source's
   `placement_priority` and stop trying that source.
4. Update shared free space in place: one shape for the village plus one per
   piece for internal attachments.

Apply rotation, projection and processors. `feature_pool_element` leaves use
the placed-feature executor and `FEATURES` seeding ([Village decor](#village-decor)).

The production terrain adapter must distinguish solid terrain height from
`WORLD_SURFACE_WG`: that heightmap includes water. Start/child assembly and
`terrain_matching` gravity therefore use the top of the water column when the
solid terrain lies below it, not the ocean or river bed. Rigid children retain
their parent's jigsaw-relative Y; they are not independently projected.

The column-height beard analogue is not a full vanilla density beardifier.
At a rigid template's authored `minecraft:building_entrance`, its step column
and the immediately outward approach are capped below the step, so ignored
template air cannot leave hillside dirt blocking the entrance. This is a
bounded terrain cut at the rotated connector, not flattening the entire village
to one height.

The later terrain-tree pass keeps three blocks of headroom above those caps,
across the connector and approach and one porch column on either side. Authored
porches can offset their door from the connector centreline. Tree trunk/crown
candidates crossing this space are refused and canopy leaves are clipped there;
the terrain caps themselves do not change. The seed-24 production-content
regression `seed24_village_entrance_keeps_headroom_after_decoration` checks the
offset doorway while retaining its authored stair and adjacent tree.

Regression `terrain::village_water_tests::owner_seed_village_floors_stay_above_water`
uses the production content/router/tag wiring on seed `8674276330747006396`,
checking starts `(16, 6)`, `(-18, 0)`, and `(18, 69)` for submerged rigid floors
and terrain blocking their entrances. It needs the local content cache.
Only new chunks change; saved terrain and structures remain.

`krasnokamen content import` supplies all village data through the normal
[cache](OPERATING.md#vanilla-content-cache): `data/minecraft/worldgen/structure_set/villages.json`,
`data/minecraft/worldgen/structure/village_*.json`,
`data/minecraft/tags/worldgen/biome/has_structure/village_*.json` and referenced
`worldgen/template_pool/`, `worldgen/processor_list/` and `structure/` data.

| Source | Responsibility |
|---|---|
| `crates/mc-data/src/village_data.rs` | Resolve references; report unsupported type and referring entry. Enumerate IDs and steps for decor seed order. |
| `crates/mc-worldgen/src/village/placement.rs` | Candidate chunk and shared selection/growth seed |
| `village/solver.rs` | Selection, growth, biome gate and `VillagePlan` |
| `village/decor.rs` | Compile feature entries and seed their stream |
| `village/plan_source.rs` | Shared lookup, chunk writes and inhabitant markers |
| `village/processors.rs`, `crates/mc-worldgen/src/structures.rs` | Processors, template placement and `entities` lists |

## Village decor

Revision 36 changes natural decoration in new chunks. Mushroom fields have
mycelium on dry land, dirt underwater, and small and huge mushrooms instead
of meadow plants and oaks. Bees in newly generated nests start with 0–598
ticks toward a minimum stay of 600. Existing nests keep their timers.

Since revision 35, natural trees can grow beside a village door without
blocking it. A crown that crosses the reserved approach can lose leaves at
the entrance and the house, but not wood. The remaining leaves must still
have support. Bee nests also stay out of the passage. Existing chunks are
not replanted.

A `minecraft:feature_pool_element` is a one-block leaf with a synthetic jigsaw
pointing to the empty pool. Its chunk places one feature: oak/spruce/pine/acacia,
plain flowers, berry bushes, taiga grass, cactus or hay/ice/melon/pumpkin/snow piles.

1. Use the `FEATURES` stream: `WorldgenRandom` wraps `XoroshiroRandomSource`.
   The wrapper applies `LegacyRandomSource` formulas; raw Xoroshiro differs.
2. Seed each chunk with `setDecorationSeed(worldSeed, chunkX × 16, chunkZ × 16)`,
   then `setFeatureSeed(decorationSeed, index, step)` with the registry index
   within `GenerationStep.Decoration.SURFACE_STRUCTURES`.
3. Share one stream per (chunk, structure) in plan and piece order.
   `StructureTemplate.placeInWorld` draws one `nextLong` for `LootTableSeed`
   after writing each container block entity, before subsequent decor.
   Skipped pieces and clipped containers consume no draws.

The seeding is pinned by tests against numbers read from the real 26.1.2
classes: seed 4242 at chunk (427, 0) gives decoration seed
3 979 914 027 210 390 498, and `village_plains`'s index 22 at step 4 draws
−5 071 117 971 071 978 252.

The features themselves are the data-driven executor's: their types, states,
tokens, noise and placement modifiers come from the derived cache, resolved by
reference from the pool entries the closure reaches, and anything outside that
closure fails the startup load by name.

## Declared divergence: terrain adaptation

**This is a documented divergence, not parity.** The placement grid, the piece
block layout and the ground-level targets follow vanilla's data; the terrain
around a village is not shaped with vanilla's arithmetic.

### What vanilla does

`terrain_adaptation = beard_thin` is a **density** term inside the noise router
(`net.minecraft.world.level.levelgen.Beardifier`). For the village pieces near a
chunk it collects the RIGID piece boxes and their jigsaw junctions, computes an
affected box as the union of those boxes inflated by 24, and inside that box
adds, per 3D sample:

- per rigid piece, `0.8 × getBeardContribution(dx, dy, dz, dyToGround)`, where
  `dx`/`dz` are the distances outside the piece's bounding box and
  `dyToGround = y − (box.minY + groundLevelDelta)`;
- per junction, `0.4 × getBeardContribution(...)` around the junction's ground
  position.

`getBeardContribution` multiplies the precomputed 24³ kernel (radius 12,
offsets `+12`, `e^(−d²/16)`) by `−dyWithOffset × fastInvSqrt(distance²/2) / 2`.
Because the result is a density value, it flows through the normal surface and
solidity pipeline and can add or remove material at any height in the box.

### What Krasnokamen does instead

`crates/mc-worldgen/src/village/beard.rs` applies the same public contribution
function to **column height**, not 3D density. It keeps the kernel, weights and
`box.minY + groundLevelDelta` target. Move each surface toward the target,
round to whole blocks, clamp within generated Y and leave zero offsets alone.
The plan reports moved columns. See `TerrainGenerator::surface_height` in
`crates/mc-worldgen/src/terrain/sampling.rs`.

### Where the analogue runs

`TerrainGenerator::village_plans_for_chunk` finds all overlapping grid starts
once per chunk. Piece placement and surface columns share those plans;
`OreColumnCache::plans` does the same for neighboring ore and cave columns.
`TerrainGenerator::surface_height` and `TerrainGenerator::diagnostic_sample`
use the same lookup outside generation.

`VillagePlanSource` keeps a per-world `AssemblyCache` (64 entries) keyed by
start chunk. Cache successful assemblies and biome refusals: both require
terrain projection. Skip cheap placement-grid misses. Seed, free height and
biome belong to that world, so eviction changes cost, not results.

Measured on the live village proof (`cargo test -p mc-worldgen --lib
live_village_plan_moves_columns_and_writes_blocks`, debug, one plains village of
123 pieces): the test's 110 moved columns cost 78.4 s before the memo and 0.18 s
after, and generating the house chunk 2.19 s before and 0.05 s after.

A generator with no village plan source is unchanged: it assembles nothing,
places nothing and blends nothing, byte for byte. A build that does place
villages emits the typed notice
`village_terrain_adaptation_beard_thin_is_a_column_height_analogue` at startup,
so the divergence is reported rather than left to be found in a diff.

### What that means on sloped ground

Expect whole-block steps instead of a smooth 3D skirt. Small contributions
round away. One height cannot create caves or overhangs or bury terrain under
a piece. The approximation affects relief, not target levels, footprints,
piece blocks or chest positions.

### Interiors, streets and farm water on slopes

Revision 27 adds three deliberate differences:

- **Clear rigid interiors.** Before placing blocks, clear solid terrain in
  template air above the floor. Keep fluids. Legacy elements ignore air,
  so hills could otherwise trap residents. The loader retains
  `StructureTemplate::air_cells` separately from `blocks()`.
- **Write streets first.** A projected `terrain_matching` street can cross a
  hillside house despite disjoint 3D boxes. Write rigid pieces and decor last
  to protect doors and walls. Streets draw no chest seeds.
- **Seal exposed farm water.** On seed 100, sloping savanna farms produced
  about 1,600 flowing blocks in 3,000 ticks. Replace a source with dry farmland
  if any side or the cell below is neither solid, water nor waterlogged.
  Read piece blocks, then cleared footprint, then chunk or surface height.
  Repeat until no source is exposed.

### What full parity would require

A real vanilla version has to carry a 3D density/solidity field through chunk
generation and evaluate the beard contribution where the router evaluates the
`BeardifierOrMarker` density function, instead of adjusting column heights after
the surface is known. It would also need the other adaptation modes vanilla
defines (`bury`, `beard_box`, `encapsulate`), which this analogue does not
implement; no structure in the villages set uses them.

## Declared divergence: decor writes stay in their chunk

Vanilla `WorldGenRegion` can write to neighbors. Here a decor leaf belongs
to one chunk; writes beyond its edge drop permanently. Expect clipped canopies,
piles (hay, melon, snow or ice spread 2–3 blocks) and plain flowers (64 attempts
up to six blocks away). Piece blocks already use vanilla chunk clipping.
Heightmaps use the column plan and are unaffected.

## More than one village over a chunk

`minecraft:random_spread` uses `grid * spacing + spread` with
`spread` in `0..spacing - separation`. Neighboring starts can be 9 chunks
apart (`separation + 1`), each reaching eight chunks. For overlaps:

- Use every reaching plan in ascending start-chunk order. Sum contributions
  before deciding the surface, like vanilla `Beardifier`. No plan means
  identical blocks, heightmaps and surfaces to generation without villages.
- Place only intersecting pieces, clipping to each generated chunk.
  `terrain_matching` streets, terminators and plazas snap each block to its
  own column. Slopes can take blocks outside the vertical box; locality is horizontal.
- Vanilla uses registry order and independent streams for different structures.
  For villages of the same type, sharing one decor stream in ascending start
  order is an assumption.

## Village inhabitants

Village templates author entity markers alongside pieces; the generator transforms
their positions and clips them to the generated chunk. Native
[`generated.rs`](../crates/mc-core/src/villager/generated.rs) adopts markers
when chunks are loaded. A claim yields a deterministic UUID; the claim and
entity share journal/checkpoint transactions, so reloading or death cannot
duplicate an adopted inhabitant. Unknown entity types, missing blueprints or
unrecognized villager kind/profession are not adopted.

Villager markers retain type, profession, level, age and orientation; native
adoption initializes the schedule and trades. Other blueprint-backed generated
entities also use this claim path. Creature-generation claims are consumed
without spawning when mob spawning is disabled. See the
[native adoption regressions](../crates/mc-core/src/villager/generated_tests.rs).

## World identity and reusing a world

The current server persists native state plus one tick WAL and validates its
generation identity before recovery/generation. It does not serve an unversioned
Anvil world or use `krasnokamen/world.json` as an operator migration API. Use explicit
offline Anvil conversion, retain source worlds, back up before upgrades and never
bypass an identity refusal by hand-editing metadata. See [OPERATING.md](OPERATING.md).

### Keeping a world across a revision bump

An older revision alone triggers `identity mismatch` with the upgrade command.
**Stop and back up** before `krasnokamen --config server.toml world upgrade-worldgen`.
It refuses running worlds, newer revisions and any other seed, format or
dimension mismatch. It idempotently updates native header identity and
`generation`/`dimensions` records.

**Hard seam:** existing chunks retain their original layout (including
revision-26 interiors, water and streets). Only new chunks use the new rules.
Villages across the border are not repaired. [Policy G1–G3](../DECISIONS.md#world-generation).

Revision 37 limits Nether fungus caps and other overhangs to air before
placing ground cover. Roots keep the soil under them. Saved Nether chunks
are not replanted or repaired.

Revision 38 changes the Nether's galleries, lava basins, ore deposits, fungal
canopies and both floor-grown and hanging glowstone formations. Fortresses
have linked halls, split-level bridges and a high spawner chamber. Bastions
have four layouts. Generation resolves conflicting starts before decorating,
reserves the selected footprints across chunk borders and writes the surviving
structures in a stable order. Saved fortress crosses keep their original
spawn volumes; a location on today's placement grid is not a saved start.

Revision 39 reshapes the End. The main island now hangs above the void,
with a sloping approach from the arrival platform to the arena. The pillars
generated with the island and those rebuilt during the fight have the same
footprints. The outer islands have tapered undersides and support for city
foundations. A previously saved island does not acquire the new approach;
bring building blocks when returning to an old platform.

In new Nether chunks the lower galleries follow dry banks between lava
basins. Look both up and down for glowstone: branching formations hang from
the roof and separate tree-like formations grow from the floor. Fortress
quays meet graded banks and covered stairs have continuous roofs. Bastion
entrances and inhabitant landings have new supports. This does not guarantee
a wide exit at every portal or change the spawn rules for saved structures.

`WORLDGEN_REVISION` is 39 (`crates/mc-worldgen/src/lib.rs`). The upgrade above
only applies when the revision is the **only** mismatch. It cannot add the
[finite-liquid state](architecture/persistence.md#finite-liquids) to an
older store or regenerate visited chunks.

The settlement
real-client gates play in generated villages; there is no dedicated village-walk
gate for silhouettes on generated terrain, chest contents or decor.

## Not implemented

- **Village mobs:** [villagers](#village-inhabitants) do not imply support
  for meeting-point golems, livestock, cats, butcher animals, desert camels,
  taiga armorer stands or zombie villagers in weight-1 zombie centers.
  These need species state and spawn paths. Startup logs unsupported IDs;
  `spawn_overrides` is parsed but unused.
- **Behavior:** placement provides `VillagerData`, `Age`, initial POIs and
  age-selected schedules. It does not claim neighboring beds, stations or bells.
  Later POI acquisition, breeding, trading, raids and patrols are outside this guide.
- **Structures:** non-jigsaw algorithms belong to other paths. Only `beard_thin`
  has an analogue; `none` needs no work. No village uses `bury`, `beard_box`
  or `encapsulate`.
- **Content:** unsupported processors and predicates fail on resolution.
  The placed-feature executor supports types, states, modifiers, predicates
  and integer providers reachable from village pools, not arbitrary datapacks.
  Unsupported inputs fail at load or compile, including `schedule_tick` on
  `simple_block`, double plants and foliage states without `distance`.
- **Evidence:** assembly tests establish neither exact vanilla RNG, full
  density kernels nor live encounter acceptance.
