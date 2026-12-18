# Block-level world generation comparison

Compare **saved Overworld blocks** with stock Minecraft **26.1.2**: the 26.3
protocol release retains that gameplay pack.

From the repository root use Python 3.11+, NumPy, Pillow, Java 25+, a local
26.1.2 Mojang `server.jar`, release `krasnokamen` and the 26.3 content cache
(`krasnokamen content import --version 26.3 --download`; see `docs/OPERATING.md`).
Never redistribute the bundle, cache or worlds.

```sh
tools/dev/mem-run.sh -m 6G \
  python3 -m tools.worldgen_diff \
  --server-bin /absolute/path/to/release/krasnokamen \
  --vanilla-jar /absolute/path/to/server.jar \
  --data-dir /absolute/path/to/data/vanilla \
  --out .analysis/worldgen-diff/run
```

- Defaults: seeds **0, 81, 497625**, **32×32 chunks each**. Keep `report.json`,
  `report.md` and six PNGs. `--seeds` and `--chunks` reduce diagnostics only;
  state the scope of committed results.
- A cached one-chunk bootstrap centers each rectangle on **vanilla spawn**
  (seed 81: X −576, Z 432). Receipts record spawn and chunk bounds. Compare
  equal absolute coordinates, not spawn selection.
- Use a new `--out`. `--vanilla-cache` (default `.analysis/worldgen-diff/vanilla-cache`)
  keys worlds by seed and rectangle; use a fresh cache if bundle SHA-256 differs.
  Bundled jars unpack into a local content-addressed runtime cache. Krasnokamen
  pregenerates a fresh native world and exports Anvil. Keep ignored worlds for
  before/after comparison; never stage them.

## What is measured

- Exact full block-state agreement, including properties, over Y −64..319.
- All-cell and **non-air-union** denominators. Shared air can inflate all-cell
  agreement; non-air agreement excludes cells that are air on both sides.
- `no_decor_state`: full states after small plants (grass, flowers, kelp,
  vines, snow layers, etc.) become air/source water; air variants merge.
  Other properties remain significant. `no_decor` additionally drops all
  properties. The explicit plant set lives in `diff.py`.
- Block-name agreement, terrain-without-trees agreement and four-class
  air/water/lava/solid shape agreement. These are separate, looser metrics,
  **not exact parity**.
- Surface-height error: top solid terrain per column, with plants and trees
  removed. Also top non-air height (including water and trees), 3D biome-quart
  agreement, layer breakdowns, per-block confusion/count differences.
- Structure **start metadata**, by type and start chunk. This does not prove
  structure pieces, loot, entities, or block-entity contents agree. Block
  comparisons do include placed structure blocks.

Missing chunks or non-FULL vanilla chunks fail. Decode Anvil as padded longs
(no cross-word indices), including signed NBT longs and negative region coordinates.

A datapack freezes vanilla before world ticks. Confirm with `tick query`,
force-load the rectangle, then wait on console/datapack events for every chunk
to reach FULL before `save-all flush` and `stop`. Vanilla also generates a FULL
halo, so requested chunks/s is not raw throughput. Krasnokamen CLI timings
include lighting and storage but exclude reported setup. Shared-host times
are descriptive, not controlled A/B results.

## Focused tests

```sh
python3 -m unittest discover -s tools/worldgen_diff -p 'test_*.py'
```

The tests use synthetic blocks/jars only. The real three-seed command above is
the acceptance gate; unit tests do not substitute for it.

## Single-threaded generation A/B

Build `cargo test --release -p mc-worldgen --lib --no-run` at the baseline and
candidate revisions, preserving each reported test executable separately.
Builds go through the shared memory wrapper, not a measurement lane. On the
coordinator's approved measurement GO:

```sh
tools/dev/mem-run.sh -m 6G \
  python3 -m tools.worldgen_diff.profile \
  --before /absolute/path/to/before-test \
  --after /absolute/path/to/after-test \
  --out .analysis/worldgen-diff/ab
```

A,B,A,B,A,B: one thread, 36 chunks per seed (0, 81, 497625), test-only stage
timers excluding setup and lighting. `measurements.json` records samples,
binary SHA-256s, per-seed medians/ranges and chunks/s. Claim speedup only if
the median improvement exceeds the larger run-to-run range (recorded flag).
These are **contended shared-lane** results, not quiet-window or server throughput.

The climate-column optimization removes repeated evaluation of Y-independent
noise subgraphs when filling the 3D biome palette. Independence is proven once
from the router DAG; unknown/Y-dependent nodes still evaluate normally. Raw
marker semantics and stateless first-leaf biome ties remain unchanged. Four
consecutive heights share one column cache; original palette insertion order
is retained. Removing this optimization means restoring stateless samples in
`assign_biomes` and deleting the dedicated raw-column sampler, not maintaining
a second generation mode.

Collect a sampling profile from the same frozen executable separately:

```sh
tools/dev/mem-run.sh -m 6G \
  perf record -F 199 -e cycles:u -g --call-graph dwarf,32768 \
  -o .analysis/worldgen-diff/before.perf -- \
  /absolute/path/to/before-test --ignored --exact \
  terrain::profile_tests::parity_stages --nocapture --test-threads=1
perf report --stdio --no-children -i .analysis/worldgen-diff/before.perf
```

Re-run the full block diff with the candidate and compare each seed's `diff`
object against the baseline. For a stronger fence, use `diff.compare` directly
on the retained baseline/candidate exported worlds: `exact_state_mismatch_cells`
and `biome_mismatch_cells` must be zero, and `biome_cells` must cover every quart.
Rounded percentages are insufficient as an exact fence.
Timing improvements never justify relaxed parity.
