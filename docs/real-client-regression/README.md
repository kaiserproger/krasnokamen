# Real-client regression manifests

A manifest describes a scenario, not a pass. Use `mc-edge`'s `krasnokamen`
over native `mc-core` and the [real-client playbook](../development/real-client-gates.md).

## Manifests

- [`core-replay-seed-81.json`](manifests/core-replay-seed-81.json): owner-deferred;
  check `python3 -m tools.harness explain core-replay-seed-81` for availability.
- `wasm-p2-*`, `wasm-p3-*`: plugin scenarios. See `python3 -m tools.harness list`.
- [`m94-regression-pack.json`](manifests/m94-regression-pack.json): historical
  26.1.2 default, not native-runtime proof. Some broad cases remain blocked by design.

## Runner contract

`python3 -m tools.harness run regression` invokes `tools/harness/backends/regression.sh`
and the sibling Loader's `:fabric-agent:runClientAgent` in-client driver.
Set `KRASNOKAMEN_LOADER_ROOT`, `KRASNOKAMEN_REAL_CLIENT_MANIFEST`,
`KRASNOKAMEN_REAL_CLIENT_AGENT_SCENARIO` and `KRASNOKAMEN_REAL_CLIENT_SERVER_CONFIG`
for checkout, manifest, scenario and config.

Only `--run` executes; `--check`, `--prepare` and `--validate-run DIR` cannot
pass. Require a graphical client, scenario assertions and review, not bots,
mocks, a bridge or screenshots alone. No operator grants for no-debug manifests.
Keep the manifest, both logs, observations and required PNGs locally. Validation
checks shape, IDs and PNG structure, not authenticity or visual content.
