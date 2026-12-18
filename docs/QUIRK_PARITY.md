# Vanilla differential oracle (quirk, farm and gameplay parity)

Compare player-visible behavior, quirks, farm rates and restart state against
real Mojang vanilla (D128), not memory, wiki text or duplicate unit tests.
Record each case on two fresh vanilla worlds. Gates replay Krasnokamen only.

```sh
# the gate today: the 14 recorded cases (every family except `farm`; needs a built mc-core test binary)
python3 -m tools.harness run quirk-parity -- --family blocks --family containers --family entities \
  --family persistence --family quasi-connectivity --family redstone --family smelting --family tnt-duping
# full gate (verify the corpus, run Krasnokamen only, compare); red until the 35 `farm-*`
# variants are recorded: an unrecorded case fails with "not recorded: run `record` first"
python3 -m tools.harness run quirk-parity [-- --scenario ID ... --family F ...]
# record every scenario not recorded yet (real vanilla, twice per case)
python3 -m tools.harness run quirk-parity -- record [--scenario ID ...] [--fuzz-seed N --fuzz-cells C --fuzz-style S]
# a recorded case changes only through an explicit, versioned re-record with a reason
python3 -m tools.harness run quirk-parity -- re-record --scenario ID --reason "why the recording must change"
# corpus integrity only (no servers)
python3 -m tools.harness run quirk-parity -- verify
```

The module runs the same way directly: `python3 -m tools.harness.quirk_parity
[replay|record|re-record|verify] --out DIR ...`; every command takes
`--mc-version` (default `26.3`, the canonical release), `--corpus DIR` and the
optional `--trusted-ref REF` (a further lock this tree may only extend).

## Toolchain and inputs

| what | default | override |
|---|---|---|
| Java 25 | `<work>/tools-cache/jdk/temurin-25/bin/java` (Eclipse Temurin from the Adoptium API, SHA-256 checked) | `--java`, `KRASNOKAMEN_ORACLE_JAVA` |
| vanilla server | `<work>/tools-cache/minecraft/<version>/server.jar` (the Mojang bundler, SHA-1 from Mojang's version manifest) | `--jar` |
| corpus | `<work>/oracle-corpus/<version>/` | `--corpus`, `KRASNOKAMEN_ORACLE_CORPUS` |

`<work>` is the work root (`KRASNOKAMEN_WORK` elsewhere). Only recording needs
the jar and Java (never from `PATH`). For 26.3, `krasnokamen content import`
supplies local `data/vanilla`: expand bare default-state IDs using that release's
`reports/blocks.json`. Keep Mojang bytes out of Git and jar, worlds and derived
corpus outside the repo ([ADR 0022](decisions/0022-content-without-java.md)).

## Record once, replay always

`record` processes selected unrecorded scenarios. Both fresh runs must accept
all commands, pass `vanilla_expect` and agree on phases, cells and trace lengths.
Match **one whole recording** within tolerance. Never mix block and entity
results across samples, even within epsilon. On failure report against the
first recording. Seeded farms instead compare distributions across both runs
of every seed.

`replay` (default):

1. Verify integrity, recording presence and unchanged scenario hashes first.
2. Run native tick in-process via the ignored test in
   `crates/mc-core/src/quirk_parity_tests.rs` (`KRASNOKAMEN_QUIRK_SCENARIOS`,
   `KRASNOKAMEN_QUIRK_RECEIPT`). Wait for ticks, not sleeps; vanilla uses
   log events ("Sprint completed", "Saved the game").
3. Compare state, not logs. Group each independent cell timeline by first
   differing path: phases in order, per-tick trace before end snapshot, then
   blocks, containers, entity counts, positions and fields. Mismatch ID =
   first 12 hex digits of `sha256("<case id>\n<path>")`.

| Output | Contents |
|---|---|
| `DIR/receipt.json` | Per-case `status` (`pass`, `fail`, `known-divergence`, fuzz `findings`), diffs, `mismatches` (ID, path, values, dependent rows, `new`/`known`), exact waiver `difference_rows`, integrity and every Krasnokamen rejection. Top-level `mismatches` aggregates cases. |
| `DIR/krasnokamen/` | Replayed scenarios, driver receipt, `krasnokamen.log` |
| Harness `result.json` | `details.quirk_parity` verdicts and mismatch IDs |

## Corpus and cheat guards

```
<corpus>/<version>/manifest.jsonl         append-only; each line names one case version, its file's
                                          SHA-256, its scenario hash and the SHA-256 of the line before
<corpus>/<version>/cases/<case>/vNNN.json one immutable file per recorded version: the resolved scenario,
                                          both recordings, jar and Java identity
<corpus>/<version>/manifests/             the whole manifest as it stood before each re-record
tools/harness/quirk_parity/corpus-lock.jsonl   (Git) one line per case version this tree replays
```

- **Append only.** Reject missing or changed locked files, edited, removed or
  reordered manifest lines and missing historical locks. Add new cases freely;
  anchor another tree's matching scenario hash by appending its lock line
  without rerunning vanilla. Changes require `re-record --reason`, a new
  version and manifest reason. Keep old files, lock lines and a manifest copy
  in `manifests/`.
- **Full history.** `record`, `replay` and `verify` require every committed
  `corpus-lock.jsonl` line from HEAD and ancestors (`git rev-list --full-history`),
  even after a rollback lands. Refuse shallow clones; fetch full history.
  `--trusted-ref REF` adds required lines and reports `re_recorded_since_trusted`
  with reasons and `added_since_trusted`.
- **Scenario hash.** Covers setup, phases, boxes, seeds, comparison rules,
  tolerances and self-checks. Changing any requires a reasoned re-record.

**Promotion** (`ledger promote`, `tools/harness/quirk_parity/guard.py`):

1. Compare the actual core candidate (HEAD plus uncommitted state) with that
   same tree minus the entire fix (commit or `patch:`, including tests).
   Never substitute a historical tree. If reversal fails use `patch:` mode.
   Refuse uncommitted changes in index or candidate to tests (inline and
   conditional included), Cargo manifests, lockfiles, `build.rs`, `.cargo/`,
   toolchain pins or nextest config. Other non-test edits are allowed.
2. On both trees run `cargo nextest list --all-targets` separately for `default`
   and configured `ci`. Cover touched packages; any `Cargo.toml` or path outside
   `crates/` triggers the whole workspace, including docs/data changes. Reject
   failed listings or any baseline runnable test missing, filtered or ignored.
   Identity changes on move. Move/prune only in separate listed, reviewed
   commits. Scope is current platform and Cargo settings; package-local fixes
   do not automatically include dependents.
3. Reject duplicate `(Minecraft version, case, version)` keys, removed locks or
   new lines for existing baseline cases. Distinct new cases are allowed.
   `promote.json` records `test_guard`: runnable identities and lock structure,
   not assertion semantics or independent coverage.

Negative controls cover corpus tampering/rollback, missing reasons, shallow
history, mixed samples, waiver drift, renamed/ignored or dirty tests, profile
filters, listing/reversal failures and removed/duplicate/re-recorded locks:
`python3 -m unittest tools.harness.test_quirk_oracle tools.harness.test_quirk_compare`
and `tools.harness.test_regressions` for promotion.

## Known differences

Fix behavior, not recordings or tolerances. Never tighten beyond vanilla.
For intended or unresolved differences, put a reason with repro or ledger row
in [`known-diffs.json`](../tools/harness/quirk_parity/known-diffs.json) per case.
Copy **all** exact `[path, vanilla, krasnokamen]` triples from `difference_rows`
into `rows`, including grouped later rows. IDs are diagnostic only. Unlisted,
changed or stale rows fail; remove closed gaps. Seeded fuzz rejects waivers.

## Scenario file (`tools/harness/quirk_parity/scenarios/*.json`)

```json
{
  "id": "qc-piston-bud", "family": "quasi-connectivity", "description": "...",
  "box": [x1,y1,z1,x2,y2,z2],              // or "boxes": [[...],...] - independent cells on one timeline
  "prelude": true,                         // default: spawn_mobs/random ticks/time/weather frozen identically on both sides
  "seed": 1, "seeds": [1,2,3],             // seeds => one case per seed (rate scenarios)
  "setup": ["fill ...", "setblock ..."],   // before tick 0
  "settle_ticks": 1,                       // ticks run after setup, before the first snapshot (default 1)
  "phases": [{"name": "p", "commands": ["..."], "ticks": 20},
             {"name": "q", "restart": true, "ticks": 1}],   // restart: clean stop and reopen before the phase
  "trace": false,                          // snapshot every tick of every phase (small scenarios only)
  "compare": {"blocks": "exact", "entities": "counts", "containers": "exact",
              "phases": ["p"], "entity_types": ["minecraft:tnt"], "ignore_entity_types": [],
              "entity_tolerance": 0, "ignore_blocks": ["minecraft:fire"],
              "entity_positions": {"types": ["minecraft:tnt"], "epsilon": 0.05},
              "entity_fields": {"types": ["minecraft:pig"], "fields": ["health", "fuse"], "epsilon": 0.01}},
  "vanilla_expect": [                      // record-time self-check: vanilla shows what the scenario encodes
    {"phase": "p", "check": "block", "pos": [x,y,z], "equals": "minecraft:piston[extended=true,facing=east]", "cell": 0},
    {"phase": "p", "check": "count", "key": "minecraft:tnt", "min": 1, "max": 1, "cell": 0}],
  "rate": {"metric": {"kind": "container_items", "item": "minecraft:iron_ingot"},   // farm rate scenarios
           "baseline_phase": "warmup", "phase": "run", "tolerance_pct": 5, "min_vanilla": 1},
  "allow_krasnokamen_command_errors": false
}
```

Run identical console strings. Krasnokamen uses `run_tick` and the same snapshot
format. Rejection of vanilla-accepted commands fails. Fill via `setblock` SNBT
unless testing same-tick follow-up commands (`container-command-same-tick`).

Vanilla driver:

1. Void superflat, `tick freeze`, `forceload` every box. For N phase ticks,
   sprint N−1: `tick sprint N` adds an extra tick after a frozen tick, not a
   running one, and commands land between ticks. If game time advanced N−1,
   add `tick step 1`. An auto command block at the bottom of the first box's
   column signals the otherwise silent step. Require exactly N by `time query gametime`.
2. `save-all flush`, then decode Anvil blocks, entities and container items
   (`tools/harness/quirk_parity/anvil.py`). Restart uses `stop` (saves loaded
   chunks) and reopens the same world; settle beforehand as freeze is not saved.

`rate.direction: "drop"` measures a metric that shrinks (consumption/harvest) as
baseline minus end value. Metric kinds: `container_items` (all hoppers, chests,
barrels...), `item_entities`, `entity_count`, `block_count` (by block name),
`block_state_count` (`equals`: exact `name[sorted props]`). Rate comparison: mean
production per run, Krasnokamen vs every vanilla recording of every seed; passes
inside `tolerance_pct` of the vanilla mean or two standard errors of the noise,
whichever is wider. Every recording of every seed must pass `vanilla_expect`.

Blocks are compared as full `name[sorted props]` states (non-air only); entities
by count per type (item entities per item id, weighted by stack size);
`entity_positions` and `entity_fields` compare sorted per-type lists within their
epsilon. Randomised quantities (TNT launch direction, explosion block selection)
belong in counts, not positions; keep exact-state scenarios shorter than any fuse
that ends in an explosion (80 ticks). Missing or extra phases, unequal cell lists
and missing or unequal traces are differences, never silently skipped.

## Scenario families

| family | scenarios | what must match vanilla |
|---|---|---|
| quasi-connectivity | `qc-*` | piston/dropper/dispenser powered through the block above, only reacting on a neighbour update |
| tnt-duping | `tnt-*` | BUD TNT duplication through piston push order (destroy-list/shape-update), controls |
| update-order | `fuzz-*` (recorded from `--fuzz-seed`) | seeded piston/TNT/rail/carpet/coral/observer contraptions: every vanilla duplication cell must match, other differences are `findings` |
| zero-tick | `fuzz-timing-*` | 0-tick behaviours that still exist |
| redstone | `redstone-*` | lamp, repeater, torch, comparator and dust timing per tick |
| blocks | `block-*`, `fluid-flow`, `gravity-blocks` | tool-less drops, attached blocks popping, neighbour shape updates, fluid spread, falling blocks |
| containers | `container-*` | hopper transfers, locking and item pickup |
| smelting | `smelting-*` | furnace, blast furnace and smoker cook times, fuel and automation |
| entities | `entity-*` | fall damage, item landing and merging, TNT fuse, minecart on powered rails |
| persistence | `save-restart` | blocks, containers and entities across a clean stop and restart |
| farm | `farm-*` | production over several seeds within tolerance |

Player-quirk probes (`player_scenarios/*`, diagonal sprint speed and attribute
swapping) run through `tools/harness/quirk_parity/player.py` and the
`matrix-random --differential` profile against a live vanilla server; they are not
part of the recorded corpus.

## Native block interaction regressions (26.1.2)

`mc-core`'s `interact_parity_tests` covers axe stripping/scraping/unwaxing,
held-use brushing of suspicious sand/gravel, decorated-pot and chiseled-bookshelf
custody, bounded sponge absorption, dragon-egg teleportation, eternal-fire
supports, spawn protection, and painting placement/support removal. These are
focused native regressions, not a claim that the graphical-client parity gate
has exercised every interaction.

Brush loot is revealed into retained block-entity NBT before completion; book
and pot contents use native inventory custody and hydrate from retained NBT.
Painting variants/directions are retained in entity metadata and native saves;
the protocol regression pins the registry-holder wire encoding to local
26.1.2 `javap` evidence.

`server.spawn_protection` (vanilla `spawn-protection`, default 16) protects the
Overworld spawn square only when the persisted operator list is nonempty.
Operators bypass it even when other operators are offline; zero disables it.

