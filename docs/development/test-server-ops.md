# Public test server operations

**Owner only.** Batch deploys until explicitly authorized. The owner holds
`KRASNOKAMEN_TEST_HOST` (SSH destination with user), key, RCON helper and
`/root` access. Never track addresses, SSH details, credentials or private
receipt paths. Others can rehearse locally. See [operations](../OPERATING.md)
and [tool variables](../../tools/dev/test-server/README.md).

## Host

- Debian 13, 2 AVX2 vCPUs, ~4 GB RAM, no swap, glibc ≥2.41, JDK 25.
  Use `ssh -o LogLevel=ERROR "$KRASNOKAMEN_TEST_HOST"`, not `ssh://`.
- Verify installed unit and overrides. The [sample](../../tools/dev/test-server/solaris.service)
  uses `krasnokamen:krasnokamen`, `/opt/solaris` as server directory and
  `HOME`, `--no-console`, `MemoryMax=3G`, `Restart=on-failure`. Stop a
  confirmed restart loop before debugging. Check for the `RUST_BACKTRACE=1`
  drop-in when needed.
- Import and verify as the actual unit account with its `HOME`. Sample:
  `runuser -u krasnokamen -- env HOME=/opt/solaris ./krasnokamen content import --config server.toml --version <ver> --download`,
  then `content verify --config server.toml` (no `--version`). Cache:
  `/opt/solaris/.local/share/krasnokamen/content/<version>`.
- `server.toml`: RC in `motd`, view 16, simulation 6, `0.0.0.0:25565`.
  Owner-selected `online_mode = false` for native clients requires
  `krasnokamen-auth` and `[auth] require_plugin_login = true`.
  Dashboard `127.0.0.1:25580` and RCON stay loopback-only. Use the RCON
  helper over SSH for `op`; `ops.json` loads only at startup. Never op bots.
- Caddy serves `/srv` on 8080. `/srv/static/` holds `krasnokamen-content.json`
  and `krasnokamen-content-<ver>-r<N>.tar.zst` ([bundle](release-and-tags.md#client-release-and-the-singleplayer-content-bundle)).

## Redeploy, keeping the world

1. Use Main's `tools/dev/pin-release <tree>`. Check `KRASNOKAMEN_SERVER_BINARY`
   compatibility: `objdump -T <bin> | grep -oE "GLIBC_[0-9.]+" | sort -Vu | tail -1`.
2. Smoke locally with **the exact plugin set** and copied `server.toml` in
   a temporary directory. Use loopback and private game/dashboard ports.
   Require supervised readiness on port and `is listening`, plus expected
   `loaded_packages=N`. `failed to convert function to given type` can mean
   plugin ABI drift.
3. Save a SHA-named binary copy in ignored `.analysis/deploy-test-server/`.
   Upload `krasnokamen.next`. Prepare plugin changes in `plugins.next`.
   Confirm zero players via dashboard `/stats` before restart.
4. In one SSH command flush metrics (`systemctl start solaris-metrics.service`),
   stop the verified unit, back up (`tar czf /root/world-backup-<stamp>.tgz world`),
   retain `krasnokamen.prev` and `plugins.prev`, swap `.next` into place,
   set ownership (`chown krasnokamen:` for the sample), bump MOTD, start
   and [watch only the new process](#watching-a-restart).
5. Externally ping status (current protocol, next state 1); check version,
   description and logged plugin count. For auth, the plugin repo's
   `tools/auth_live_check.py` expects a register prompt and successful login;
   supply absolute `--output-dir` and `XDG_DATA_HOME` with cached content.
6. On failure immediately restore `krasnokamen.prev`, restart and fix forward.
   Restart disconnects everyone; tell attached agents to relaunch.

## Fresh-world reset

**Do not run [deploy-reset.sh](../../tools/dev/test-server/deploy-reset.sh).**
A reset wipes every `krasnokamen-auth` account. Require a corrected helper,
explicit approval for the exact reset, verified installed unit, account and
world, and a proven restorable backup. Approval alone is insufficient.

The script stops/checks `solaris`, refuses surviving `krasnokamen` processes
and reads the full `tar tzf` listing. It still runs `rm -rf world`; a listing
does not prove quiescence or recovery. `KRASNOKAMEN_SERVER_USER` defaults
to `krasnokamen` like the sample, **not** the unit name. Verify live ownership.
The script leaves `metrics/.cursor` for instance tracking. For upgrades and
`WORLDGEN_REVISION`, follow [release guidance](release-and-tags.md#core-release-cut).

## Watching a restart

- `set -e` scripts follow the [pipeline pitfall](../PITFALLS.md#claims-commits-and-pipelines):
  a `| grep -v` filter with empty output exits 1.
- Follow from `-n 0` at startup:
  `timeout 400 journalctl -u solaris -f -n 0 -o cat | grep -m1 -E "is listening|panic|failed to start"`.
  Only the new process's `is listening` means ready. Old shutdown errors
  can overlap `--since`'s one-second resolution.
- Default journal output truncates lines: use
  `journalctl -o cat --no-pager | sed 's/\x1b\[[0-9;]*m//g'`.

## Metrics (no perf on the host)

- `/stats` gives TPS, tick percentiles, entities, chunks, players and plugin
  data. `/load-metrics?after_tick=N` holds 16,384 ticks with total and phase
  microseconds; `instance_started_unix_ns` changes at restart. Also `/profile`.
- `solaris-metrics.timer` runs [collect-metrics.py](../../tools/dev/test-server/collect-metrics.py)
  every 5 minutes, below the ~13-minute ring span. Emit **closed UTC minutes
  only** to `/opt/solaris/metrics/YYYY-MM-DD.jsonl`: p50/p95/p99/max, phase
  means/maxima, slowest ticks, `/stats`. Cursor: `<instance> <last emitted tick>`.
  Advancing into an open minute duplicates partial rows. Ship collector and
  new phase binaries together.
- A daily local timer pulls to ignored `.analysis/testserver-metrics/`.
  Phases do not identify functions; profile locally.

## Clients and bots against the server

- Use one long-lived headless native client service per agent, not shell `&`:
  `play --headless --profile offline-test --server "${KRASNOKAMEN_TEST_HOST#*@}:25565" --username <unique, <=16> --automation --mcp-http 127.0.0.1:0 --artifact-dir <dir>`.
  No GPU or display needed; windowed captures only on private GPU-backed Weston
  ([real-client gates](real-client-gates.md)).
- **No bots on the live world without owner approval.** For authorized
  [soak.py](../../tools/dev/test-server/soak.py), match exact JSON events:
  `ready` → send `{"event":"run"}`; `schedule_complete` → send
  `{"event":"stop"}`; require `final` and exit 0. A `failure` ends the run;
  reconnect loops are not soaks. Do not confuse `ready_clients` with `ready`.
- Older bots may trigger anti-fly; unassisted survival bots never edit blocks.
  One TCP reset can end the group. Check `panic`, `NRestarts` and
  `ActiveEnterTimestamp` before attributing `Connection reset by peer` to a
  server failure.
