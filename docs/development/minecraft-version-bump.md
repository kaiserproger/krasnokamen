# Bumping the Minecraft version

**Add an adjacent step; keep every supported release** (26.1.2–26.3,
775/776/777, canonical 777). Only real clients prove a bump: in 2026-10 unit
and TCP tests passed while clients disconnected. See [support](../OPERATING.md#client-protocol-compatibility)
and [ADR 0015](../decisions/0015-multiversion-protocol-translation.md).

## Sources of truth

- `reports/packets.json` and `registries.json` from the **new** content cache;
  the previous version's reports for legacy packet ids.
- `javap` on the new server jar for concrete ambiguities, with a classpath of
  the bundle's `META-INF/versions` and `META-INF/libraries` jars and JDK 25.
- Never ids or layouts from memory. Facts may be read from local jars; Mojang
  bytes and values copied from decompiled or `javap` output never enter Git
  ([decision C1](../../DECISIONS.md#content-and-protocol); client provenance rule in [real-client gates](real-client-gates.md)).

## Server (this repository)

1. **Tags:** list synchronized registries with `javap`. Publish every referenced
   tag in every tag registry. Fail closed at import, verify and startup; missing
   tags disconnect vanilla at FinishConfiguration. Bind bundle tags before
   extraction (suffocation and view blocking depend on them).
2. **Wire:** diff changed codecs (26.3 slot displays, light masks, block-entity
   NBT). Compare decoded wire forms. Refresh fixtures and ordinals from each
   release's own reports.
3. **Translation:** enumerate Mojang manifest releases and retain adjacent
   `javap` deltas in `.analysis/`. Add new→previous in `crates/mc-edge/src/translation/`.
   Preserve older steps, profiles and caches. Pair packets/registries by name,
   not ordinal. Check component payloads, duplicate patches and entity metadata.
   Above canonical implement explicit clientbound-up and serverbound-down
   codecs, never invert lossy mappings.
4. **Install:** extend `mc_data::protocol_versions::SUPPORTED`, run
   `content import --download` for all endpoints and missing step snapshots.
   Keep step mappings separate: canonical re-import must not churn valid steps.
   Rebuild and re-pin [singleplayer content](release-and-tags.md#client-release-and-the-singleplayer-content-bundle).
5. **Test:** extend Status/handshake, synthetic reports per step, both directions
   relative to canonical and `translation::join_tests` on every real cache.
   Remove one changed-packet translation and demonstrate red.

## Native client (`krasnokamen-client`)

1. In one test compare every sent/dispatched Login, Configuration and Play
   packet ID by name against `packets.json`, both directions.
2. Use one version constant per source; scan protocol/content loaders for literals.
3. **Owner-local facts:** the twelve files in the client's
   `dist/facts` (listed in `tools/publish_facts.sh` of the client repository:
   `action-state-facts.json`, `block-state-predicates.json`,
   `block-use-classes.json`, `block_collision_shapes_26_3.bin`,
   `creative-facts.json`, `entity-use-static.json`, `interaction-facts.json`,
   `item-placement-facts.json`, `item-properties.json`, `item-use-owners.json`,
   `placement-state-facts.json`, `terrain-facts.json`) need ~11 untracked Java
   programs under client `.analysis/{player-research,evidence,inventory-contract,ui-contract}`.
   **Blocked from repositories alone:** obtain them from the owner or write
   equivalents per file. Follow `tools/extract-block-collision-shapes.sh`,
   `tools/extract-block-collision-shapes/CollisionShapeExtractor.java` and
   `tools/extract-block-{light,mining,explosion,map-colors}.sh` in this repo.
   Port to the JDK 25 bundle classpath above. Group captures, bind tags first,
   read live registries and resolve real overrides through renames/delegators.
   Require every state ID, item and new block; diff by name against the old
   capture and explain every difference.
4. Entity metadata: check serializer registration order against the new jar;
   holder-typed serializers encode id + 1 with 0 meaning an inline value.
5. Strict clippy: compare diagnostics by (lint, path) against the baseline
   commit, not totals.
6. Bump `KRASNOKAMEN_REVISION` in the client's `release.yml` to the pushed
   new-protocol core commit and smoke the packaged singleplayer.

## Gates (release server binary as `KRASNOKAMEN_SERVER_BINARY`)

- Java, new version: `run core-client|inventory|survival|entities --client java`
  with `KRASNOKAMEN_LOADER_ROOT` pointing at a Loader checkout for the new version.
  Prewarm Gradle once (`:fabric-agent:classes`) or the first runs time out.
- Java, **every retained version**: the same gate with that version's Loader
  automation checkout and the automatically installed endpoint caches. An
  intermediate version without automation must name its exact blocker; TCP is
  not a substitute for graphical acceptance.
- Native: `native-lifecycle --client native` to Play with chunks rendered, one
  interaction, clean exit, on the release client with the real published
  content and facts.
- Read `result.json`, and grep `client.log` for nonfatal decode errors: they
  reveal NBT or format drift even on a pass.
- The Loader needs its own bump: mixin targets and channel declarations (see
  [releases](release-and-tags.md#loader-release)).

## Pareto approximations

When the new version adds a contextual rule the facts schema cannot hold (for
example near-plane view blocking or a contextual composter chance): keep the
old-style value, list the affected states, record it as a known gap in the
release notes, and describe the real impact by checking which code reads the
field. No new subsystem for it.
