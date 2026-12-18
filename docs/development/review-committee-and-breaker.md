# Advisor, reviewer, breaker and committee

Follow the [owner rules](../RULES.md#commits-reviews-and-publication),
[fleet verdict counts](agent-fleet.md#announcement-stabilization-mode) and
[QA protocol](../QA_AGENT_PROTOCOL.md). Reviewers and breakers are independent,
read-only and never delegate. Use the standing committee by area.

| When | Required review |
|---|---|
| Before Main commits | Persistence/WAL, protocol, custody or battle core. Two independent verdicts for persistence and D7 changes. |
| Design and before merge | Client threading or entity tick |
| Ledger promotion | Batches of five or more rows |
| Before every tag | Two release reviewers |
| Docs or tests only; fixes to review findings | No additional review unless the owner requests it |

Agent definitions use Markdown frontmatter (`name`, `description`, model,
thinking level, `tools`, optional `spawns`). Record who actually served the task.

## Advisor (watchdog)

The owner configures the independent advisor in ignored `WATCHDOG.yml`.
Current owner instructions win. Prioritize correctness, diagnosability,
simplicity and performance in the [owner's product order](owner-contract.md).

| Boundary | Rule |
|---|---|
| Action | Check current files and pinned definitions/callers before escalating. May correct and report small factual docs errors, message workers (`write agent://<id>`) or stop looping/duplicate jobs (`write proc://<id>/kill`). For production code cite `file:line`, never edit. |
| STOP | Only imminent or ongoing irreversible harm the advisor cannot prevent: data/work loss, stopping protected jobs, unauthorized publication, direct-order/AGENTS violation or misinformation already sent to owner. Name minimal correction. |
| Complexity | Challenge unnecessary abstractions, queues, retries, flags, duplicated authority, invented invariants, widened scope or unit-only concurrency/disk/client proof. Ask which invariant fails, why the existing mechanism cannot work, what is replaced and the simplest alternative. |
| Publication | The advisor grants no `[approved]`. Only owner authorization covers pushes, tags, releases, deploys, GitHub comments and third-party messages. |
| Classification | `blocker` for STOP or wasted work (loops, extra agents, parallel same-file edits); `concern` for needless complexity; `nit` for minor effects. No style issues without correctness impact. |
| Disposition | One STOP per topic; repeat only with new evidence. Do not reopen fixed or reasoned rejections. Append concerns/blockers with disposition (adopted, rejected with reason, ignored) to ignored `.analysis/advisor-ledger.jsonl`. |

## Release reviewers (owner, 2026-11-07)

Before every tag, Main requests two independent read-only reviews, no builds/edits:

1. **Contents:** previous-tag diff, introduced/remaining bugs, each release-note
   claim against code/receipts, upgrade traps, sibling pins.
2. **Whole core:** 1.0 readiness in owner order—ordinary play, saves, plugin API,
   performance, client-input security; player-reachable ledger bugs and ADR
   violations that cause real bugs.

Each finding: `file:line`, reachable path, severity. P0/P1 introduced or left open
**in release scope** blocks the tag. Save both YAMLs to `.analysis/releases/<tag>/`.

## Independent reviewer

Use a reviewer from a **different vendor** than the implementer. No self-review.
If a required independent verdict is unavailable, review stays blocked.
An explicit owner assignment applies only to its named task: D119 (2026-11-23)
required actual Fable 5.2 for that documentation consolidation, not a fallback.
Use Fable for architecture design only at the owner's explicit request.

Record actual agent/model, independence, base, candidate, diff and critical
source coverage. Prior reviews count only for covered hunks, not a combined
candidate. Review never replaces correctness, controls, original-consumer
or client evidence, breaker or release reviews.

Apply [negative-code gate](../AGENT_TOOLING.md) and
[Main's integration checklist](agent-fleet.md#mains-integration-checklist):

| Review | Required question / output |
|---|---|
| Scope | One candidate: literal acceptance items, path-limited diff, compact evidence. No parent history or north-star redesign |
| Design and pre-merge | [EVERYTHING IS A VECTOR](../ARCHITECTURE.md#everything-is-a-vector): identify bounded columns, masks, keys and CPU/GPU boundaries. Check tails and contested actions against owner order, RNG, custody, WAL, actual AI work and latency. Count preparation, transfers and drain in speed claims. |
| Reachability | Authority, CAS/publication order, conservation, persistence, races/refusals, write scope, fake parity, pass-by-construction tests, sleeps/polling, timeout-as-success, stale artifacts; missing required client/oracle/perf/storage/concurrency evidence. Style only if it hides a defect |
| Newly allowed state | For persistence, custody and protocol, identify newly reachable states, paths and orderings. Check for loss and duplication ([Cook, point 14](https://how.complexsystems.fail/)). |
| Second mechanism | Reject parallel infrastructure without same-change cutover. Distinguish repeated calls from duplicate authority and caller-specific modes ([mechanisms](adding-a-feature.md#mechanisms-not-code), [open transitions](../STATUS.md#open-transitions)). |
| Evidence budget | At most one small read-only confirmation batch; never rerun an unchanged green identity. At most eight concrete findings with file/symbol or repro evidence |
| Verdict | `pass` only with no material finding **and** no missing required evidence; `verdict: pass\|changes\|blocked`, `findings`, `validation_gaps`, `confidence` and [common fields](agent-fleet.md#briefs) |

## Breaker

Before accepting player-visible work and before tag/announcement, require
[breaker acceptance](../QA_AGENT_PROTOCOL.md#roles). Pushing unaccepted work
to `main` does not accept it.

- Brief with exact target/base, absolute `<work>/wt/` path, immutable server
  and hashes, claims, ADR, area owner and [client environment](real-client-gates.md).
- Independently seek reproducible failures of that commit/branch/tag/assets,
  not just the author's happy path. No target edits, commits or publication.
  Use isolated ignored scratch and disposable control copies. Copy **all**
  affected state, including previous-release worlds, before destructive,
  security or migration checks. Never target originals or live services.
- Use loopback, private ports/data/`XDG`/`HOME`/Weston and Main's runner for
  Cargo. No sleeps. Prove headless isolation for browser/noVNC; close whole
  instances. Stop only owned processes.
- Return protocol YAML and final `QA_RESULT`. Main deduplicates, routes
  confirmed failures and reruns failed cases after fixes.

### Large bug hunts ("QA armada", owner request only)

Use QA severity P0–P3.

| Stage | Procedure |
|---|---|
| Freeze | CI-style client `packaging/stage-singleplayer.sh` output plus release server in one package; hash every binary, no rebuild during hunt |
| Unpublished CDN | One loopback `python3 -m http.server <port> --bind 127.0.0.1` named service with `krasnokamen-content.json`, facts/content names, sizes and SHA from launcher pins. Canary: `env -i HOME=... XDG_DATA_HOME=<fresh> PATH=/usr/bin:/bin krasnokamen-launcher --headless-bootstrap --manifest <mirror>`; expected `Game content ready` (~650 MB historically). Copy to `template-data/` with mirror in `launcher.json` (`--manifest` is not persisted); workers copy template |
| Worker isolation | Harness-owned headless Weston with accelerated GL and private Xwayland, null audio per gate guide, ports `42000+10*N`, private dirs, read-only repos. XTest via `python-xlib` in `uv` venv (host Python lacks pip); on rootful Xwayland, focus mapped top-level window before input, take fresh screenshot after |
| Destination | Launcher `--play` defaults to public test server: explicitly use `--server 127.0.0.1:<port>` or Direct Connect/Singleplayer |
| Shared brief | Read first: [bug blindness](https://danluu.com/bug-blind/), normal player/admin and vanilla oracle (not our code/docs/tests), workarounds are bugs, “nothing found” needs coverage. Ordered phases: fresh-user docs/UI (~45 min in RC2), code hypotheses, then restart/disconnect mid-action, full inventories, borders, two players, odd inputs; include known issues |
| Evidence | `findings/s<N>-<area>.yaml`: id/severity/title/phase/steps/expected/actual/repro n/m/evidence/`file:line` |
| Coverage | Install, singleplayer, UI/rendering, survival, inventory/crafting, containers/items, redstone/physics, mobs/combat, vanilla-jar worldgen, dimensions, persistence kill-9/WAL, multiplayer/admin, previous-version clients, settlements/plugins/security, two-CPU (`taskset`) lag feel, robustness/misc. Batch briefs share “read the brief first” |
| Close | Deduplicate; Main re-verifies severe findings, routes by area, reports counts/top findings |

## Core Committee (collective design decisions)

For delegated decisions Main organizes and records, never decides alone or
returns a resolvable ballot to the owner. Use normal read-only subagents,
one per owner-selected model, not shell loops. Tools: read, grep, glob, LSP.

1. Main writes `.analysis/committee/q<NNN>-<slug>.md` with facts,
   measurements, sources, lettered questions and exact votes. Brief all
   members together with path, roster and collective authority.
2. Members read AGENTS first. No writes. Answer independently from current
   source/docs with `file:line`, checking prior claims. Prefer the simplest
   correct design. Flag duplication, double application, crash atomicity,
   rollback, client artifacts and 1–2-core budget gaps. No repo survey.
   In Russian, ≤1500 words, end each item with
   `VOTE <item>: approve|amend|reject — <one sentence>`.
3. Late/expensive members read prior answers and add only new evidence.
   Main saves raw answers in `.analysis/committee/q<NNN>/<m>.md`, checks
   disputed claims and considers advisor warnings. Correct wrong citations
   even if unanimous. Measure disputed causes first. Batch p99/count is
   not per-item p99; shared tick budgets do not scale with population.
4. Record votes, majority/minority, amendments `<NNN>-a`, `-b`, rejections
   with reasons and ordered slices with measurable criteria in
   `decision-<NNN>-<slug>.md`. Send it to the implementer.
5. Small amendments need one-line approve/amend from idle members. Send
   owner addenda to all active members. Roster changes require one ballot
   ratifying all open decisions and cancellation of removed members' jobs.

## Worker role prompt

Use [AGENTS](../../AGENTS.md) and the [brief and result fields](agent-fleet.md#briefs).
Unless the brief overrides these defaults:

- No commits. Use absolute assigned paths, `wt-new`, authorized `wt-done`,
  `pin-release` and Main's [runner](heavy-commands-and-memory.md).
  Report `git diff <base> --binary | sha256sum`.
- Name the input and result batches, compute boundary and ordered owner
  of effects. Do not delay a single action to fill a batch.
- State the invariant, simplest design and replacement before design-heavy
  changes. Add regression and repro refs, not a fixed status. Record fail-first
  if observed; a fix-only negative control is required. Main promotes.
- Close reachable gaps, including harness and observers. For external limits
  (owner, hardware, credentials), return `partial` with the exact blocker.
  After two failed graphical starts repair or return `blocked` with receipts.
- At most three messages to Main. Send peer acknowledgements by `write`,
  not as the final YAML. Read-only audits give `pass|changes` with
  `file:line` failure scenarios.
- Delegate only when authorized, never for parts under 30 minutes. Give each
  child disjoint paths and acceptance, review its diff and run its tests.
