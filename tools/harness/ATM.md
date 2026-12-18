# ATM local carry and graphical structure gate

Experimental adapted **data only**. No server mod code or NeoForge/modpack
compatibility claim. Keep jars, licences, converted packs, worlds and footage
local under `targets/`; never stage or redistribute. Publication requires owner
approval. Jar metadata overrides the ATM census. Local evaluation permits
MIT/Apache/BSD/CC0/CC-BY and LGPL/GPL/MPL, not NC, ND, AI restrictions or missing licences.

## Carry

Build `horizon-port-pack` from Horizon commit
`0a4dc7ca2923da8f3629c57706e44ad4bc59915f` in a private checkout/target directory.
On the owner host use Main's absolute `tools/dev/mem-run.sh -m 6G` for builds and
harness commands. No server or client release build is performed by this tool;
Main supplies those pins separately.

Create a local JSON input manifest with a nonempty `packs` array. Each row has:

- `id`, `version`: exact ATM census entry and jar metadata version;
- `jar`: absolute locally downloaded jar path;
- `sha256`, `source_url`: pinned jar digest and provenance;
- `licence_entry`: jar's `META-INF/neoforge.mods.toml` (or `mods.toml`);
- `licence_sha256`: digest of that exact metadata entry;
- `licence`: normalized licence, checked against metadata (MVS 5.1.3 is
  `LGPL-3.0`, not the census's MIT);
- `structures`: exact namespaced building IDs to generate, at most 12 across
  the selection. Select overworld buildings with constructed block palettes;
  the current scenario does not travel to Nether/End.

```sh
python3 -m tools.harness.atm_carry \
  --inputs /absolute/targets/atm/inputs.json \
  --horizon /absolute/targets/atm/build/debug/horizon-port-pack \
  --horizon-root /absolute/targets/atm/horizon \
  --output /absolute/targets/atm/converted
```

Use a new directory per run. Run Horizon `check` (1.21.1 recipes, loot,
custom worldgen) before `upgrade-datapack` (26.3 registry changes including
structure spawn counts). The latter alone cannot convert 1.21.1. Retain
failure receipts for SHA/licence mismatch, invalid JSON/source format,
missing data, lost or unsupported rules and dropped processors.

Outputs per pack:

- `datapack-26.3`: format 121 data, including explicitly recorded Horizon
  extensions. **Not a vanilla-only data pack.**
- `server-adapted`: converted 26.3 gameplay data with original worldgen, NBT,
  tags and custom library data preserved byte-for-byte for Krasnokamen's
  internal 26.1.2 codec. It is intentionally described as **mixed grammar**,
  not disguised as vanilla 26.3 compatibility. The server must implement the
  original custom Moog structure/placement/pool/processor semantics.
- `conversion.json`: exact source/converted file hashes and counts, jar
  licence/dependencies, Horizon reports, required extensions and limitations.
- root `result.json`: manifest consumed by the graphical gate. A successful
  carry is `converted-unproven`, never gameplay acceptance.

Horizon retains original assets and NBT versions. No client asset install,
custom block/item registration, Java dependency execution, DataFixer/oracle
comparison or full-fidelity claim. Unsupported registrations block the
vanilla-client path.

### Explicit partial fixtures

`python3 -m tools.harness.atm_partial --full /absolute/full/result.json --output
/absolute/targets/atm/partial` preserves the full carry and emits separately named
no-Nether and no-Nether/no-loot variants. Every exclusion records path, original
SHA-256 and reason. `--crystal-only` instead retains exactly the crystal structure,
set, two pools and two NBT templates; all other data files are listed as excluded.
LootTable references inside templates remain unchanged. No-loot variants are
**generation tests only**: the Horizon runner stops after native-start evidence
with `generated-only`, without entering its photograph session; the native
photograph scenario refuses them. Neither status is footage or loot acceptance.

`--crystal-loot` separately hashes seven files: crystal generation plus
`mvs:crystal` loot. The no-loot fixture stays unchanged. `container_loot_probe`
requires Horizon; the native screenshot-only backend refuses this manifest.

1. Find a persisted unopened barrel with that table inside the proven start.
   Try standable cells in recorded container distance/coordinate order without
   breaking blocks. Horizon's clip ray must see a face within 4.5 blocks of
   survival eye position. Skip blocked barrels, never count them.
2. Open with a real client. Require a nonempty 27-slot menu with only permitted
   items, excluding player inventory. Capture and reopen without item input;
   require unchanged loot. This proves one table's admission/roll, not RNG
   fidelity or all mod loot.

Only the private short-lived control socket lives outside durable output.

### Horizon offscreen client

The independent Horizon GPU client uses the same native export/start/block
evidence, without the native client's MCP wrapper:

```sh
python3 -m tools.harness.atm_horizon \
  --server /absolute/release-pin/krasnokamen \
  --client /absolute/horizon-client --ctl /absolute/horizon-ctl \
  --resources /absolute/horizon-resources/26.3 \
  --cache /absolute/vanilla/26.3 \
  --manifest /absolute/targets/atm/converted/result.json \
  --output /absolute/targets/atm/run
```

It owns a private Weston and runs Horizon `--offscreen` (GPU rendering, not a
headless protocol bot). Use `--vanilla-root /absolute/vanilla/26.3` instead of
`--manifest` to calibrate with a vanilla village; this is explicitly not ATM
evidence. `--without-packs --candidates /absolute/positive/candidates.json`
selects the same pack-absent negative control. Wrap graphical commands in Main's
absolute `scene-slot.sh` followed by `mem-run.sh -m 6G` on the owner host.

### Full selected MVS campaign

`python3 -m tools.harness run scenario horizon-atm-full` consumes the full
converted MVS manifest in `KRASNOKAMEN_ATM_MANIFEST`, vanilla cache in
`KRASNOKAMEN_ATM_CACHE`, and `KRASNOKAMEN_SERVER_BINARY`,
`KRASNOKAMEN_BATTLE_HORIZON_CLIENT`, `KRASNOKAMEN_BATTLE_HORIZON_CTL` and
`KRASNOKAMEN_BATTLE_HORIZON_RESOURCES`. It refuses anything other than 127
Overworld and three Nether structure definitions and records their start pools
and templates. The fresh-world seed is 20261115; the client uses normal
`execute in <dimension> run tp` commands, not a portal or placement commands.
It locates each ID, then generates both pack-present and same-seed pack-absent
worlds across the expanded start bounds and verifies exported chunk coverage.
For an overlapping exported start, the control campaign tries up to five
deterministic locate origins and records rejected IDs and bounds; exhaustion
is an unprovable finding. A candidate must locate the same selected anchor and
bounds as its control and must also be unobstructed. Collision checks cover
persisted starts present in the discovery export, not ungenerated start chunks.
Only a start-template palette type that differs at the same position, is
absent from the pack-free vocabulary within 16 blocks of the bounds, and
already had the identical state in the discovery export counts. Missing
discovery chunks fail closed.
Snow layers and ice are also treated as natural everywhere because weather can
create them before discovery; snow blocks and other ice variants remain eligible.
Each ID needs `min(8, K)` such blocks, where K is the smallest selected start
template's cell count after excluding air, structure voids, structure blocks,
jigsaws, natural-vocabulary types and the weather exclusions. K and the
threshold are recorded per ID; K=0 is unprovable. Natural-only or otherwise insufficient
starts remain findings, not passes. The pack-absent self-diff must be zero.
Candidate runs also require `KRASNOKAMEN_ATM_CONTROL_REPORT`, a matching
placement-disabled report with a measured control count for each ID; the
count must be below that ID's threshold. A visible differential block is
photographed from a grounded survival position within 4.5 blocks.
The per-ID palette audit records chunk counts by DataVersion and encoding for
each discovery, candidate and baseline read. The Anvil reader requires `Name`/`Properties`
through DataVersion 4790 and `id`/`properties` or a bare identifier at 5023;
unknown versions and mixed or mismatched encodings fail closed.

After restart it checks every recorded start and sampled blocks offline and
revisits every tenth sorted Overworld ID starting at zero plus all three Nether
IDs with the client. Missing locate results remain per-ID findings, not silently
removed successes; infrastructure failures leave unrun rows. For a separate
placement-disabled negative-control pin, `KRASNOKAMEN_ATM_CONTROL_SUBSET=1`
limits execution to that same deterministic subset; `all` measures every ID.
A subset never accepts the full target; inspect each differential count before
calling the control successful.
Screenshots still require visual review; other time-dependent changes can occur
before discovery, and start metadata does not identify individual piece poses,
so this differential does not prove exact piece attribution, complete template
fidelity or mod compatibility.

## Fresh world, real client, generated starts

Set the normal native graphical environment documented in
[real-client gates](../../docs/development/real-client-gates.md), including
immutable `KRASNOKAMEN_SERVER_BINARY`, `KRASNOKAMEN_CLIENT_BINARY` and the server
content cache. The pin must include the namespace loader, generator semantics,
startup/recovery pack lifecycle and namespaced `/locate` admission.

```sh
export KRASNOKAMEN_ATM_MANIFEST=/absolute/targets/atm/converted/result.json
python3 -m tools.harness run scenario native-atm-structures \
  --client native --windowed --timeout-seconds 600
```

The harness owns/reaps both server/client sessions and their private Weston.
Each run uses seed 20261115 and a fresh world. It verifies every converted pack
hash before copying packs into `<world>/datapacks/` before startup. No fixture
places a structure or a block. It visits `/locate` candidates with a real
client, saves and stops, exports the actual native world through the pinned
server's offline `world export-anvil`, and requires:

1. a persisted start with the **exact selected ID**, native anchor and bounds;
2. at least eight constructed blocks of at least two kinds from that
   structure's template palette inside its generated bounds;
3. after reopening the same world, those sampled blocks received by the real
   client at the saved coordinates;
4. a completed actual-window GPU screenshot aimed at the generated bounds.

Run **at least three fresh repetitions**, keeping separate receipts. Retain
`candidates.json`, `generated-sites.json`, export/receipt, both session logs,
`photographs/structure-*-coordinates.json` and `result.json` (commands, exits,
pins, errors). Inspect the PNGs yourself; no screenshot, no graphical claim.
Exact IDs and generated starts exclude unrelated buildings. Samples prove
neither all blocks nor other structures, processors, loot tables or mobs.

## Negative control

Use the identical pin, manifest and seed with a prior successful run's
`candidates.json`. No packs are installed in the new control world; it visits
the same coordinates, exports, and must **fail at missing persisted selected
starts**, not pass on unrelated terrain or a `/locate` prediction:

```sh
export KRASNOKAMEN_ATM_WITHOUT_PACKS=1
export KRASNOKAMEN_ATM_CANDIDATES=/absolute/previous-run/candidates.json
python3 -m tools.harness run scenario native-atm-structures \
  --client native --windowed --timeout-seconds 600
```

A launch/connection/export failure is not a meaningful negative control.
Unset both control variables before another positive run. The unit regression
`python3 -m unittest tools.harness.test_atm_carry` also proves absent/wrong starts
and terrain-only blocks fail, using original synthetic fixtures, not pack bytes.
This is offline tool coverage, not a substitute for the real-client runs.

Only after live evidence and visual review may the caption say
“adapted data from N ATM10 mods, EXPERIMENTAL”, with N the number of actually
proved packs. Never use “N of 495”: 495 is the metadata jar census.

Native reconnects verify spectator mode with a conditional command, not a
mode-change notification: reopening an already-spectator player emits no change.
