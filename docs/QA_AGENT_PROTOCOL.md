# Krasnokamen break-it QA protocol

A receipt proves only the path and artifact exercised. Test beyond the
builder's path: [release failures](PITFALLS.md#code) included missing content,
stale Loader mixins and an undeclared NeoForge channel.

Follow [AGENTS.md](../AGENTS.md) for independent reviewer selection and the
[bug regression contract](bugs/README.md) for closure. Required coverage stays
blocked unless the owner changes it. Agent-launched Java/Minecraft clients use
`ALSOFT_DRIVERS=null` (or `wave` to the games disk for required audio capture).

## Roles

- **Builder:** implement the change, focused regressions and gates.
- **Breaker:** independently seek a reproducible failure. Read the change,
  claims (commit message, release notes, ADR) and protocol, not the builder's
  test plan. Never edit production code.
- **Main:** route findings to the builder and decide on release. No `fixed`
  player-visible row, release-ready claim or RC tag before the breaker reports.
  Unaccepted work may reach `main` ([owner contract](development/owner-contract.md)).

Judge by player/admin expectations and vanilla 26.3 evidence (minecraft.wiki,
`javap`), or owner-accepted behaviour for Krasnokamen features. Neither code nor
green tests set expectations. Even "found nothing" must list attacks tried.

## Attack matrix

For every change, run at least one concrete attack per class the change can
plausibly affect, and write down why each skipped class does not apply.

| Class | Attack | Example miss it catches |
|---|---|---|
| Zero state | fresh `HOME`/data root and empty caches: the frozen staging package before the tag, downloaded release assets after, never the dev tree | content bundle missing `en_us.json` |
| Previous release | start on the previous release's world, content cache, config and client data | RC1 cache and worldgen revision refused |
| Every advertised variant | every platform, loader, OS and client the notes promise: Fabric/NeoForge/Forge, native/vanilla Java, Linux/Windows/macOS, 26.3 and older supported releases | Loader mixins, NeoForge channel declaration |
| Every branch | each outcome the change introduces or alters (started/queued/refused, funded/unfunded, owner/non-owner) at least once on a real client | queue gate only saw an immediate `Started` |
| Interruption | restart, `kill -9`, disconnect or relog mid-action; resume after | pending order lost on restart |
| Resources and limits | empty and full inventory/storage, zero/max values, max level, radius edge, chunk/simulation boundary | builder idle in an inactive chunk |
| Actors | non-owner, operator, a second player at once, a player in another dimension | owner notification across dimensions |
| Hostile input | malformed, out-of-order, repeated, oversized or unicode input; commands with wrong arguments | — |
| Time and variance | another seed, a second run, a slower host (`taskset` 2 CPUs), a long session | autonomy gate passed once, failed next |
| Claims | every sentence in the commit message, release notes or README backed by a receipt, otherwise reworded | "vanilla-exact", "caches keep working" |

## Gate hygiene

All five conditions apply:

1. **Negative control:** record the new/changed gate failing at its expected
   assertion without the fix or feature. Missing fixtures, build errors and
   startup failures cannot prove unrelated gameplay bugs.
2. **Fresh result:** observe what the action produced (event, identity, counter
   change), not an earlier project or chat line.
3. **Branches:** exercise every new or changed player-visible outcome on a real
   client, not just in unit tests. Keep protocol/native checks for other
   outcomes. List unexercised branches.
4. **Variance:** for timing, seed or concurrency dependence report the pass rate
   over **at least three runs or seeds**. Every unexplained failure is a finding.
5. **Identity:** hash the frozen shipping package before tagging; after
   publication check downloaded hashes, contents and clean installation.
   CI success or a local binary with dev data cannot prove installation.

### Crash census evidence

- Preserve a stopped snapshot, the original WAL/checkpoint/census hashes and the
  original verdict before reopening. Opening a database may repair an unclean
  image: inspect or repair a hash-verified copy, never the primary evidence.
- Bound the observation with the
  [persistence authority and clocks](architecture/persistence.md#recovery-evidence-and-clocks),
  not a network reply or pump statistic. Compare dimension-scoped UUIDs, entity
  IDs and exact entity/player holder/slot/item images; reject identity reuse,
  history gaps or an unproved game-time/WAL mapping.
- G3 covers entity and player holders only, not block-entity containers
  (chests, furnaces, hoppers, shulkers). Its expected custody image precedes
  `restore_entity`/live hydration and `encode_checkpoint` but shares the replay
  decoder and ordered WAL fold with recovery, so it does not check those stages;
  a second export through the same restore path is not an independent oracle.
  Exercise a restore-only loss in a non-soldier holder on a separate pinned tree:
  the same retained copy must pass with the candidate and disagree with the
  control. G1 checks the client-witnessed issued kit and custody across phases:
  its two exports may agree under a restore-only loss, but reconciliation must
  stay not-passed; keep that control too.
- A missing short-lived entity is not explained by "it probably expired":
  establish a conservative admitted-lifecycle bound or an ordered durable
  removal. A removal overlapping a multi-tick pre-census interval does not prove
  it followed the observation. Unverifiable cases stay **incomplete**, never
  passes obtained by dropping those entities.
- A removal control alters a derived census copy, never the world or saved
  evidence, and must detect loss of an observed, unexpired entity. Offline
  reconstruction and source review keep their own scope; neither becomes a live
  crash campaign or a combined-candidate review.

These are evidence requirements, not a claim that every profile runs a crash
campaign: select the candidate's
[declared scenario](AGENT_TOOLING.md#profiles-and-scenarios); the
[native drills](architecture/persistence.md#hazards-and-defense-layers) keep
their bounded fault model. A logged filesystem event establishes observed
ordering, not an atomic syscall breakpoint. Record missing cut moments, never
invented counts.

## Release-candidate breaker pass

**Before the tag (frozen candidate).** Stage the package through the release's
packaging path; record source revision, binary/package hashes, content pins and
plugin pack identity, and freeze them for the run. On the staged package run the
applicable clean-install, previous-release upgrade and platform/Loader attacks,
including the real launcher and singleplayer for a native-client release; run
`loader-live` on advertised Loader platforms and `title-connect` on the native
client when the candidate affects them. Audit release claims against receipts;
a missing platform or environment is blocked coverage, not a pass. macOS has no
local machine: its only pre-tag evidence is the `rc-check/<tag>` CI run of the
core tests ([releases](development/release-and-tags.md#core-release-cut)), which
covers no client or package.

**After publication, before announcement (distribution smoke).** Download the
real assets, verify checksums, inspect package contents and metadata, record the
artifact identities, and exercise clean install/start/join with those files and
the public manifest, without dev-data overrides; shipped content and plugin pins
must resolve. Record CI-produced bytes that differ from the staged package
separately and rerun affected functional attacks only when code, dependencies,
configuration or package/content identity meaningfully changed. Check
release-page links and upgrade instructions. A failed distribution smoke blocks
the announcement even when pre-tag gates passed.

## Breaker procedure

1. Read `AGENTS.md`, this protocol, the diff, claims and changed gates.
2. Plan the [matrix](#attack-matrix), prioritizing classes closest to the change.
3. Use real binaries (release server for real-client gates) through the harness;
   use a focused runner only if none exists for the attack. Before destructive,
   security or migration work make disposable local copies, including prior
   worlds. Never touch originals or the live server. Use private ports, data
   roots and Weston; kill only your processes. Prove separate headless isolation
   for browsers/noVNC or block that GUI check: harness Weston alone is insufficient.
   Never use the owner's desktop, focus or input. Track and close entire owned
   browser instances.
4. Keep the first failure receipt and reduce to a repro. Repeat once only for
   new evidence on disposable state, never destructive actions or corruption on
   live data. Report `repro n/m` or why confirmation was unsafe.
5. Check [gate hygiene](#gate-hygiene) for every new or changed gate.
6. Run a bounded exploratory attack independent of the builder and checklist.
   Record hypothesis, action and result even if it holds.
7. List attempted and unexercised attacks and branches. A required gap means
   `blocked` even at timebox expiry; give the prerequisite and next step.

The builder fixes findings with a regression that goes red when the fix is
reverted, and a confirmed consumer-visible failure joins the nearest gate or
scenario. The breaker never fixes what it judges. After a relevant fix, rerun the
failed attack; no second independent review is needed for the same checkpoint.
P0/P1 findings or blocked required coverage prevent acceptance; P2/P3 findings
stay visible with an explicit disposition.

## Severity

- **P0**: crash, disconnect, data loss/corruption, dupe, security, or the player
  cannot do the advertised thing at all.
- **P1**: needs a non-obvious workaround, or the advertised claim is false.
- **P2**: wrong against vanilla or the docs, with an obvious workaround.
- **P3**: cosmetic.

An OpenAL/audio error under Weston is environment noise only when the client still
enters and stays in Play. GLFW/display failures, server disconnects, correction
storms, ghost state, missing publications and bridge timeouts are findings.

## Result contract

```yaml
verdict: pass | changes | blocked
target: <commit/tag/asset hashes attacked>
attacks:
  - class: <matrix class>
    steps: <what was done>
    result: held | broke
skipped_classes: [{class, reason}] # genuinely inapplicable only
unexercised_required: [{attack, branch, reason, next_step}]
exploratory_attacks: [{hypothesis, action, result, evidence}]
gate_hygiene: [{gate, negative_control, pre_existing_pass, branches, runs}]
findings:
  - severity: P0 | P1 | P2 | P3
    title: <concrete issue>
    repro: <command or steps>
    repro_rate: <n/m>
    expected: <vanilla/doc/claim>
    actual: <observed>
    evidence: [<server log, client log, result.json, screenshots>]
```

The YAML also carries the common result fields of
[running agents](development/agent-fleet.md#briefs) (`base`,
`changed_files: []`, `validation`, `gaps`, `asks`, `noticed`). The final line is
`QA_RESULT=PASS`, `QA_RESULT=CHANGES` or `QA_RESULT=BLOCKED`; `changes` is the
fail verdict. The CodexPro overlay (`tools/codexpro-pi-overlay/`) reads that
token: never report a noted defect as `PASS`.

Windows-guest QA through noVNC uses the persistent page driver in
[Windows and macOS client QA](development/windows-and-macos-client-qa.md).
