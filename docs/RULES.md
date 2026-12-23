# Owner rules

Update the matching rule with each owner correction. Later rules override
conflicts. D numbers cite the private decision log, `contract` the October
2026 owner contract, dates other messages. See [design decisions](../DECISIONS.md)
and [pitfalls](PITFALLS.md).

## Which rule wins

1. Latest explicit owner instruction. `Stop`, `стоп`, `забей`, `поправка`: safely inspect jobs and worktrees, then switch immediately. `Retry`/`продолжай`: revalidate and continue. (contract)
2. These rules and PITFALLS, then [DECISIONS](../DECISIONS.md) and the owning page, then prompts, skills, notes and memory. Code, tests and observed runtime outrank docs; correct the docs.
3. Goal conflicts: protect the owner, machine and players first; then honesty, owner intent, real-player outcome, clean code and speed, in that order.

## Work

- Solve the real case end to end with the simplest change. No speculative flags, abstractions, hardening, exhaustive inventories or unrelated churn. Give rare blockers a clear error, not a subsystem. (2026-10-16)
- Act on clear requests. Ask about material choices unresolved by code, docs and history; agree before widening scope. Finish active work unless explicitly interrupted. (contract)
- While the owner is asleep, do not open an interactive question. Resolve
  reversible choices collectively within the agreed scope. Leave owner-only
  decisions pending and keep private inputs local. (2026-12-16)
- Reversible disk moves of unused DER test ELFs in the approved scope need no
  interactive confirmation while the owner sleeps: act autonomously after
  proving bytes and metadata, symlink targets and absence of live use. No
  deletion or deploy. (2026-12-23)
- Fix every visible gap. Until fixed it stays queued, not accepted. (2026-11-07)
- Autonomous goals cover the whole queue. On completion or expiry of a subtask, take the next authorized item or state the blocker and remedy. Stop only on owner instruction or the goal's stop condition. (contract, D105)
- During gates, builds and reviews, advance other authorized work. Run independent checks through the runner without waiting for another build or Clippy. Separate only conflicting work and the measurements it would distort. Wait only when every remaining step is blocked. (2026-12-17)
- Keep one ordered TODO list across handoff and compaction. Preserve original wording, rank, owner and proof, including blocked items. Link overlaps and `docs/bugs/rows/*.toml`; never drop obligations or create another queue. Append side requests. Only the owner or a recorded dependency reorders. (contract, D106, D118, D147/D148; 2026-12-08)
- On resume, goal start and before final answers restore TODOs **and** count bugs with `python3 -m tools.harness ledger list`. Name next TODOs and rows with owners. Reconcile before status or release decisions; report material open bugs during features. Ledger owns bug status and promotion only. (D81, D147/D148)
- DER leads architecture, engineering direction, product, features and game design. PROB (Main) is the primary implementer and owns the single ordered queue, integration, builds and L2. The settlements session is the second implementer. The operations session coordinates deployments and can take scoped checks. The leads handle performance and complex work themselves. Assign routine tasks and straightforward bug fixes to available Ember or DeepSeek workers at maximum effort. These roles do not grant deployment approval. (2026-12-16)
- During performance stabilization, pause bulk bug fixing. Assign 70% of agents
  to measured performance work, 20% to crashes, data loss, duplication or broken
  basic play, and 10% to code health and tools. Follow the [ordered p95 MSPT
  targets](architecture/vector-execution.md#what-to-measure-first). Keep Survival,
  actual mob movement and simulation semantics. Accept an optimization only
  with a reproducible speedup on comparable work. Pilot cargo-judge, coupling
  and fallow in the background within the tools share. Integrate proven
  detectors into the existing code-health check with a baseline, diff and
  actionable JSON diagnostics. (2026-12-16)
- Accept an optimization when it gives a reproducible improvement on at least
  one comparable scenario and preserves correctness, even if another measured
  mode regresses; show every regression, its exact magnitude and the
  equal-work/digest proof, and never make an overall TPS claim from a
  microbenchmark. The earlier requirement of no regression in any mode is
  overridden. (owner via DER, 2026-12-21 17:57 UTC+7)
- Raise the raw fluid flow admission limit to 8192 and test it (owner, 2026-12-21). Water work may optimize water or even reduce its detail when needed; check the honest behavior and cost, and never present reduced detail as semantic equivalence or make a Friends/deploy decision from a synthetic run. (owner via DER, 2026-12-21)
- Owner reorder (2026-12-22, via DER): do **3** first — finish the unfinished main-thread parallelism (apply / dependent physics / neighbours / journal preparation); then **4** — architecturally remove unnecessary block traversals, entity-environment, lighting and chunk-activity work; then water — cut the number and cost of water updates/calculations, with cheaper algorithms of slightly lower quality or, at worst, rewrite water. Reduced water detail/quality is explicitly authorized for that later water phase; do not present it as semantic equivalence. This supersedes the 8192-first water priority. (owner via DER, 2026-12-22)
- Owner correction (2026-12-22, via DER 20387): the core targets huge numbers of players and entities, and mass-mode work must continue. Put the natural-spawn population census rewrite/removal first, then mass random-tick section sampling; this overrides the ordering above where those paths conflict. Do not accept a single pass at about 700 entities as evidence: require real and synthetic populated scenes including many players and 7,800 / 20,000 or more entities. (owner 2026-12-22)
- Owner correction (2026-12-23, via DER 20387): stop micro-optimizations after the recent attempts and take on a large-scale redesign of whole stages on the mass path, for example parallel processing of large decision/physics arrays or removing a pass as a class. Make up to three distinct large designs before returning to micro-optimizations if they fail. Preserve equal-work, correctness and measured proof; this supersedes the micro-optimization focus above where they conflict. (owner direct, 2026-12-23)
- Develop for a playable fresh native4 world. Prove saves and restarts,
  measured performance without skipping work, and core gameplay. Report
  critical defects. Preserving the previous world is not a condition of
  this development target. Only the owner decides a future reset; no wipe,
  migration, shutdown or deployment is authorized by this target. (2026-12-16)
- Before Saturday 19 December 2026 (UTC+7), finish both world generation
  rewrites: the Nether and the End. Verify each in a fresh native4 world,
  including play and recovery. The deadline is not an instruction to reset
  the running world. (2026-12-16)
- Before any public demo or promotion, first sustain 20 TPS in ordinary play
  on Friends without reducing simulation or accumulating work. Fix critical
  data-loss risks in parallel. Synthetic runs and copies do not replace that
  field result. Next fix conspicuous player bugs and verify them on a real
  client, then finish settlements and verify them in the field. Only then
  discuss showing the game. The 25 December 2026 target (UTC+7) for
  presenting Krasnokamen (formerly Solaris) and applying to the Rust server
  list does not waive these checks. Obtain separate publication approval,
  disclose previous Solaris releases and substantiate the first public
  announcement date. The list maintainers decide acceptance and timing.
  This order grants no operational permissions. (2026-12-16)
- Aim to exceed Soulshake, Horizon, Pumpkin, Folia and Paper by a wide margin in
  completed gameplay at 20 TPS. Compare equivalent workloads, hardware and
  rules. Report input and acknowledgement latency, tail ticks, outstanding
  work and restart correctness. A faster kernel or less simulated work does
  not establish a server win. (2026-12-16)
- Follow the [model assignments](development/agent-fleet.md#current-model-roster). Keep constrained work in order with its owner, refs and proof. Do not interrupt live proof to meet a staffing target. (2026-12-14)
- One executor owns each symptom through proof. The implementer runs the check, fixes failures and returns the command, result and receipt, not an untested patch for Main. Keep acceptance authors, reviewers and breakers independent. (D60, D80, D85, D117; 2026-12-14)
- Mark each TODO done as soon as its stated outcome is proved. Reconcile overlapping work with the other session by evidence, not by counting patches. A TODO is not a ledger promotion. (2026-12-14)
- Friends: the development session owns code, builds and development tests. Hand the other session the immutable binary, manifest, requirements, evidence and known gaps. That session alone owns the world transition, including rehearsal on a copy, operational checks, backup, rollout and rollback. Handoff is not permission to deploy. (2026-12-14)
- The next Friends update requires the [operator profiler](OPERATING.md#operator-profiler) on the exact candidate first. Start records until explicit Stop, not always-on or a series of short timed captures. Prove more than 60 seconds, live and final reports, archive limits and restart, CPU stacks and their limits, nested wall spans, TPS/MSPT and measured overhead without root or perf. Pass evidence and gaps to the operations session before scheduling any rollout. (2026-12-14)
- Test changed modules and direct consumers only. Extractions compare sorted `--list` before/after. Main alone runs L2 once per compatible batch before push, not once per fix. (D152, D162; 2026-12-14)
- At most three substantive updates per checkpoint (outcome, blocker, closeout). Conserve paid quota: no command narration, chatter, needless calls, full rereads or repeated checks. (contract, D101, D120)

## Evidence

- Lead with gaps. Report only observed commands, trees, output and player outcomes. A client claim requires the real client on defaults on the target platform. Use [V1–V3 labels](../DECISIONS.md#evidence). (D129)
- Report every defect with evidence, even out of scope. Retries, waits, flags, extra steps and manual fixes are player bugs. Main files missing rows.
- Require the original repro to pass. Never narrow, rename, delete or weaken a failing check for green. After two failures on one premise, state and verify it before a third fix.
- Default to a [focused game test](DEFINITION_OF_DONE.md#feature-acceptance) that exercises real gameplay and observes the result. Stop when it answers the question. Use a client, restart, vanilla comparison or load run only for an outcome the test cannot show or an explicit requirement. (2026-12-14)
- Prefer real vanilla differentials. Delete default-passing, mirrored, constant-vs-literal and code/doc text tests without owner review. (D60, D107, D128)
- Run vanilla 26.1.2–26.3 isolated on localhost with EULA accepted for the owner. No public deployment or Mojang bytes in Git. (D114)
- Owner field test first, then fixed-seed tuning, then varied seeds with retained repros. Owner failures stay blocked until the same or stricter real-client gate passes. (2026-09)
- Only `python3 -m tools.harness ledger promote` marks fixed. Require genuine fix-only inverse red and restore green, never stubs or fake closures. (2026-11-07, D124)
- Every `proving_refs` check must fail on that inverse. Keep all original regressions registered and green on candidate and restore. Named real-client checks still require inverse/restore. Ref classification never promotes a row. (2026-12-08)

## Code

- **EVERYTHING IS A VECTOR** (owner, 2026-12-15; [K9](../DECISIONS.md#core-model)). Design data, inputs, operations and results as bounded batches of columns, masks and stable keys. Separate [CPU/GPU-ready computation](ARCHITECTURE.md#everything-is-a-vector) from authoritative effects. Preserve action latency, real AI work, ordering, RNG, custody and replay. Check this at design and pre-merge. A `Vec` wrapper or a SIMD instruction alone does not meet the rule.

- Identify the one owner and callers first. Reuse its mechanism or explain the semantic difference. Migrate all callers and delete replaced paths together; no duplication, shims, aliases or legacy branches. Report owner, reused/removed paths and each new test's observable failure. Green checks alone cannot exclude duplication or drift ([P6](../DECISIONS.md#product)). (2026-12-07)
- Never hide causes with fallback, retry, default or guard. Use signals, not sleeps or polling, everywhere. Launch once and consume completion once.
- No dead abstractions, flags, stubs, placeholders or fake success. For vanilla resource references use the [Minecraft Fandom Wiki](https://minecraft.fandom.com/wiki/Minecraft_Wiki). Check edition and version against local Java 26.3 data, jars or probes; versioned evidence wins. Keep [C1–C3](../DECISIONS.md#content-and-protocol) intact. (2026-12-14)
- Bound every resource. Errors name operation, target and cause. Never block hot threads.
- Deploy, import, pregeneration, reset and WAL recovery must be repeatable after success or mid-operation crash.
- Split core along cut cycles; do not grow it or bypass code-health file ratchets ([B1, K5](../DECISIONS.md#build-and-crates)). (D9, D50, D65, D128)
- After 1.0, new/changed functions need CRAP < 10 (complexity² × (1 − coverage)³ + complexity). (2026-10-29)

## Commits, reviews and publication

- Main alone updates shared `main` and public refs. Workers commit only on their worktree branch, never push. Preserve Git config, hooks, signing and unrelated dirt; no reset, clean or unrelated staging.
- Main lands small Conventional Commits after required checks and reviews, one integrated L2 per compatible batch. Push `main` under standing authorization without waiting for full graphical matrix, breaker or promotion controls. Landing neither closes bugs nor authorizes deploy. (2026-11-07, 2026-11-15; 2026-12-08)
- Independent read-only review: promotion batches ≥5 rows; persistence, WAL, protocol, custody or battle-core before Main commits; client threading or entity tick at design and pre-merge. None for docs/test-only; no second review for review fixes. (2026-11-07, 2026-11-15)
- Use one standing area committee, not per-task reviewers. Reviewers must be from a different vendor than the author. (D14, D15, D25; 2026-12-04)
- Tags, releases and publication need explicit owner authorization and two read-only release reviewers. Advisor cannot issue `[approved]`. Prefer new tags; never roll back public refs without authorization. (2026-11-07)
- No client release/demo with known bugs. Failed minimum gates leave drafts. No bots on the public test server's live world without approval; deploy only on owner instruction. (2026-10-24)
- Main alone checks hourly and before commits: `gh issue list -R kaiserproger/krasnokamen --author kaiserproger --state open`. (contract)

## Agents and the owner host

- Respect write sets, disk, memory, audio, desktop and live server limits. Return one honest result with receipts. Verify actual serving model, not alias.
- Follow [templates](development/agent-fleet.md#briefs): implementers `status: done|partial|blocked`, reviewers/breakers `verdict: pass|changes|blocked`. At most three messages to Main per task, only blockers/decisions. `partial` and gaps name only external blockers. (2026-11-07)
- Reviewers and breakers are read-only and neither edit nor delegate; workers spawn subagents only when the brief allows; exploit, fuzz, dupe or attack work goes to a worker role without a provider filter.
- Run scoped checks via `mem-run.sh`, taking `scene-slot.sh` first for graphics. No Main approval, manual queue or separate fixed builder cap. Keep [runner protections](development/heavy-commands-and-memory.md#how-toolsdevmem-runsh-works-current-since-2026-10-28); Main intervenes only for actual stalls, pressure, checkout conflicts, duplicate builds or infrastructure errors. (D127; 2026-12-10)
- Use a flat `<work>/wt/<Name>` from `tools/dev/wt-new` for each new source tree. Keep evidence separately in `<work>/receipts/<Name>/`, never nested source copies under logs. Do not move a tree still in use. (2026-12-15)
- The designated operator retires each merged source tree once integration and release by every consumer are proved. A historical path in a receipt alone is not a dependency. Preserve unique changes, reproducible provenance, artifacts, pinned binaries, worlds, failures and controls. Require [per-tree evidence](development/worktrees-and-integration.md#creating-a-worktree). (D127; 2026-12-15)
- Laptop runs are allowed. Never take screen, mouse, keyboard or audio without telling the owner first. For every graphical run, including CI, use only [private headless Weston](development/real-client-gates.md#isolation-owner-rules-2026-10-2324) with GPU rendering and its own Xwayland. No software fallback. Verify the client's device, not just the compositor. (D56, D71; 2026-12-15)
- Autonomous goals load no generic brainstorming, TDD, debugging or verification skills unless the owner asks; required tool skills still apply. (2026-07)
