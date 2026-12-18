# Development playbooks

Follow the [owner rules](../RULES.md#which-rule-wins) and [pitfalls](../PITFALLS.md).
Correct docs that disagree with code, tests or observed behavior.
History: `git log -p -- docs/development/<page>.md`.

## When to read what

| Task | Guides |
|---|---|
| Contribute | [Forks](../../CONTRIBUTING.md#coding-agents-on-a-fork) · [Outside agents](outside-agents.md) · [Validation and receipts](../AGENT_TOOLING.md) · [Done criteria](../DEFINITION_OF_DONE.md) · [Bugs](../bugs/README.md) |
| Change code | [Gameplay](adding-a-feature.md) · [Packets](protocol-changes.md) · [Minecraft version](minecraft-version-bump.md) · [Extraction and audits](refactoring-and-audits.md) |
| Coordinate | [Owner contract](owner-contract.md) · [Agent roles and handoff](agent-fleet.md) · [Review, breaker and committee](review-committee-and-breaker.md) |
| Build or integrate | [Runner, waits and memory](heavy-commands-and-memory.md) · [Worktrees, patches and pins](worktrees-and-integration.md) · [Tools](../../tools/dev/README.md) |
| Check a client | [Real-client and vanilla gates](real-client-gates.md) · [Windows and macOS](windows-and-macos-client-qa.md) · [Horizon LOD](horizon-lod-acceptance.md) |
| Diagnose a gate | [Receipts](../AGENT_TOOLING.md#receipts-and-failure-diagnosis) · [Live gates and plugins](../PITFALLS.md#live-gates-and-plugins) |
| Measure or run fixtures | [Performance windows and profiling](performance-windows-and-profiling.md) · [Catalog load](catalog-load.md) · [Constantinople](constantinople-fixture.md) |
| Ship or operate | [Core, client and Loader releases; failed tags](release-and-tags.md) · [Public test server](test-server-ops.md) |

## Conventions on these pages

- `<work>` is the parent of Main's `solaris/` checkout, not the parent of a
  linked worktree. `tools/dev/wtlib.py` takes it two levels above the absolute
  `git rev-parse --git-common-dir` result. It also holds `solaris-client/`,
  `solaris-loader/`, `solaris-default-plugins/`, `wt/`, `targets/`, `pins/`
  and `receipts/`. Use your own paths on a fork.
- Keep addresses, SSH details and credentials private. Test-server commands
  take `KRASNOKAMEN_TEST_HOST`. Ignored `.analysis/` holds local state, not
  startup instructions; see [handoff](agent-fleet.md#handoff-across-context-loss-or-to-another-person).
- The owner chooses models for the roles described here.
