# Krasnokamen

Rust server for Minecraft Java 26.1.2–26.3 (canonical 26.3).
Owner: kaiserproger. Main coordinates agents. `CLAUDE.md` links here.

@docs/RULES.md
@docs/PITFALLS.md

Read [rules](docs/RULES.md) and [pitfalls](docs/PITFALLS.md) first if `@`
is not expanded. Then use [status](docs/STATUS.md), [decisions](DECISIONS.md),
[contributing](CONTRIBUTING.md) and the [docs index](docs/README.md).

- **EVERYTHING IS A VECTOR.** Design inputs, work and outputs as bounded
  batches. Separate [pure kernels from ordered effects](docs/ARCHITECTURE.md#everything-is-a-vector).
- **Shared work:** follow the [brief](docs/development/agent-fleet.md#briefs).
  Use your assigned [worktree](docs/development/worktrees-and-integration.md)
  (`tools/dev/wt-new`) and absolute paths in commands and file tools. Main
  coordinates staffing under current owner instructions and available resources.
- **Heavy work:** use Main's [runner](docs/development/heavy-commands-and-memory.md)
  for Cargo, harness and Gradle: `mem-run.sh -m 6G` (`12G` for full tests
  or correctness). Graphical runs take `scene-slot.sh` first. Use
  `tools/dev/pin-release` for release gates.
- **Keep local:** `.analysis/`, `data/vanilla*`, `.serena/`, `.opencode/`,
  `x-ui-pro/`, `YOLO_MODE.md`, `log.log`, `opencode.json`. Never stage ignored state.
- **Finish:** the implementer runs the [smallest test that proves the
  outcome](docs/DEFINITION_OF_DONE.md#feature-acceptance), normally a game
  test. A patch alone is not done. [L1](CONTRIBUTING.md#validation) for code;
  Main runs `python3 -m tools.harness run correctness` once per compatible batch,
  never per worker. Markdown only: `python3 tools/doclinks.py`.
  Update status for changed behavior and
  pitfalls for reusable lessons.
