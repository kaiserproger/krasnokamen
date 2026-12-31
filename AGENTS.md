# Krasnokamen

Rust server for Minecraft Java 26.1.2–26.3 (canonical 26.3).
Owner: kaiserproger. Main coordinates agents. `CLAUDE.md` links here.

@docs/RULES.md

Read the [rules](docs/RULES.md) if not expanded. Start with the
[current tasks and parallel work](docs/STATUS.md#priorities). Read the
[pitfalls](docs/PITFALLS.md) and [decisions](DECISIONS.md) for the affected
area, not the entire project history. On a separate machine use the
[fork workflow](CONTRIBUTING.md#coding-agents-on-a-fork), not the shared host's
paths or fleet. [Docs index](docs/README.md).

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
- **Finish:** run the [smallest check that proves the outcome](docs/DEFINITION_OF_DONE.md#feature-acceptance)
  and covers affected callers. For routine worker changes, [L0](CONTRIBUTING.md#validation)
  suffices for handoff. Main runs the shared checks once per integrated batch.
  Markdown only: `python3 tools/doclinks.py`. Report the change, result and gaps.
- **Clean up before handoff:** remove [your own finished test output](docs/development/heavy-commands-and-memory.md#disk)
  as soon as its last consumer finishes, including failures and controls.
  Keep unique source and a short reproduction record. Never remove a live
  world, shared cache, protected input or another worker's data.
